// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! One-shot, namespace-bound faults for the M15/M16 COMMIT EVAL only.
#![expect(clippy::expect_used, reason = "bounded fault fixture assertions")]

use std::{
    io::{self, BufRead, BufReader, Read, Write},
    net::{IpAddr, Shutdown, SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

use redis::{ConnectionAddr, IntoConnectionInfo, ProtocolVersion};
use relay_core::Relay;

const MAX_FRAME: usize = 4 * 1024 * 1024;
const MAX_HEADER: u64 = 128;
const IO_TIMEOUT: Duration = Duration::from_secs(3);
const CONTROL_TIMEOUT: Duration = Duration::from_secs(15);

/// Exactly one fault at the protected machine write boundary.
#[derive(Clone, Copy)]
#[expect(
    dead_code,
    reason = "the shared fixture modes are used by separate contract test binaries"
)]
pub(crate) enum Fault {
    /// Forward COMMIT, read integer 1, then close without that reply.
    DropSuccessfulReply,
    /// Stop before forwarding COMMIT until the test releases it.
    PauseBeforeForward,
    /// Stop the governed handoff EVAL after all reads and before queueing it.
    PauseBeforeProtectedHandoff,
    /// Stop the exact private credential CAS before its only write.
    PauseBeforeNativeCredential,
}

/// Backend observation, containing no command or record payload.
pub(crate) struct Report {
    /// Exact machine COMMIT commands intercepted.
    pub(crate) commits: usize,
    /// Actual integer reply read from Redis for the intercepted COMMIT.
    pub(crate) reply: i64,
    /// Only a verified successful reply may be deliberately dropped.
    pub(crate) dropped: bool,
}

/// Owns the bounded worker and its one-shot pause/release channels.
pub(crate) struct Control {
    paused: Receiver<()>,
    release: Sender<()>,
    worker: Option<JoinHandle<io::Result<Report>>>,
    stop: Arc<AtomicBool>,
}

impl Control {
    /// Observe that all reads finished and the exact COMMIT is not forwarded yet.
    pub(crate) fn wait_paused(&self) {
        self.paused
            .recv_timeout(CONTROL_TIMEOUT)
            .expect("exact machine COMMIT must pause within bounded fixture budget");
    }

    /// Release the single protected command after a separately committed change.
    pub(crate) fn release(&self) {
        self.release
            .send(())
            .expect("paused machine COMMIT worker is still owned");
    }

    /// Join after dropping the associated Relay connection; no worker is detached.
    pub(crate) fn finish(mut self) -> Report {
        let _ = self.release.send(());
        self.worker
            .take()
            .expect("one owned fault worker")
            .join()
            .expect("fault worker must not panic")
            .expect("bounded machine fault protocol")
    }
}

impl Drop for Control {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
        let _ = self.release.send(());
        if let Some(worker) = self.worker.take() {
            // Socket and control timeouts bound failure teardown too.
            let _ = worker.join();
        }
    }
}

fn invalid(message: &'static str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, message)
}

fn line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut bytes = Vec::new();
    (&mut *reader)
        .take(MAX_HEADER + 1)
        .read_until(b'\n', &mut bytes)?;
    if bytes.is_empty() {
        return Ok(None);
    }
    if bytes.len() > usize::try_from(MAX_HEADER).expect("bounded header")
        || !bytes.ends_with(b"\r\n")
    {
        return Err(invalid("invalid or oversized fixture RESP header"));
    }
    Ok(Some(bytes))
}

fn number(header: &[u8]) -> io::Result<i64> {
    let value = header
        .get(1..header.len().saturating_sub(2))
        .ok_or_else(|| invalid("short fixture RESP header"))?;
    std::str::from_utf8(value)
        .ok()
        .and_then(|value| value.parse().ok())
        .ok_or_else(|| invalid("invalid fixture RESP length"))
}

fn extend(target: &mut Vec<u8>, value: &[u8]) -> io::Result<()> {
    if target
        .len()
        .checked_add(value.len())
        .is_none_or(|length| length > MAX_FRAME)
    {
        return Err(invalid("fixture RESP frame exceeds bound"));
    }
    target.extend_from_slice(value);
    Ok(())
}

fn bulk(reader: &mut impl BufRead, length: i64) -> io::Result<Vec<u8>> {
    let length = usize::try_from(length)
        .ok()
        .filter(|length| *length <= MAX_FRAME - 2)
        .ok_or_else(|| invalid("invalid fixture RESP bulk length"))?;
    let mut bytes = vec![0; length + 2];
    reader.read_exact(&mut bytes)?;
    if !bytes.ends_with(b"\r\n") {
        return Err(invalid("invalid fixture RESP bulk terminator"));
    }
    Ok(bytes)
}

type CommandFrame = (Vec<u8>, Vec<Vec<u8>>);

fn command(reader: &mut impl BufRead) -> io::Result<Option<CommandFrame>> {
    let Some(header) = line(reader)? else {
        return Ok(None);
    };
    if header.first() != Some(&b'*') {
        return Err(invalid("fixture client command must be a RESP array"));
    }
    let count = usize::try_from(number(&header)?)
        .ok()
        .filter(|count| (1..=256).contains(count))
        .ok_or_else(|| invalid("fixture command argument count exceeds bound"))?;
    let mut raw = header;
    let mut arguments = Vec::with_capacity(count);
    for _ in 0..count {
        let header = line(reader)?.ok_or_else(|| invalid("truncated fixture command"))?;
        if header.first() != Some(&b'$') {
            return Err(invalid("fixture command arguments must be bulk strings"));
        }
        let bytes = bulk(reader, number(&header)?)?;
        extend(&mut raw, &header)?;
        extend(&mut raw, &bytes)?;
        arguments.push(bytes[..bytes.len() - 2].to_vec());
    }
    Ok(Some((raw, arguments)))
}

fn response(reader: &mut impl BufRead, depth: usize) -> io::Result<Vec<u8>> {
    if depth > 16 {
        return Err(invalid("fixture RESP response nesting exceeds bound"));
    }
    let header = line(reader)?.ok_or_else(|| invalid("Redis reply ended before its header"))?;
    let mut raw = header.clone();
    match header.first() {
        Some(b'$') => {
            let length = number(&header)?;
            if length >= 0 {
                extend(&mut raw, &bulk(reader, length)?)?;
            } else if length != -1 {
                return Err(invalid("invalid nil bulk reply"));
            }
        }
        Some(b'*') => {
            let count = number(&header)?;
            if !(-1..=32_768).contains(&count) {
                return Err(invalid("fixture RESP response count exceeds bound"));
            }
            for _ in 0..count.max(0) {
                extend(&mut raw, &response(reader, depth + 1)?)?;
            }
        }
        Some(b'+' | b'-' | b':') => {}
        _ => return Err(invalid("unsupported fixture RESP response kind")),
    }
    Ok(raw)
}

fn machine_commit(arguments: &[Vec<u8>], prefix: &[u8], authority_key: &[u8]) -> bool {
    let [verb, script, count, first_key, ..] = arguments else {
        return false;
    };
    let keys = std::str::from_utf8(count)
        .ok()
        .and_then(|count| count.parse::<usize>().ok());
    let Some(keys) = keys.filter(|keys| *keys > 0 && keys.checked_add(4) == Some(arguments.len()))
    else {
        return false;
    };
    verb.eq_ignore_ascii_case(b"EVAL")
        && first_key.as_slice() == authority_key
        && arguments[3..3 + keys]
            .iter()
            .all(|key| key.starts_with(prefix))
        && [
            b"local plan = cjson.decode(ARGV[1])".as_slice(),
            b"plan.external".as_slice(),
            b"redis.call('HSET', KEYS[1], unpack(args))".as_slice(),
        ]
        .iter()
        .all(|marker| script.windows(marker.len()).any(|part| part == *marker))
}

fn protected_handoff(arguments: &[Vec<u8>], prefix: &[u8], authority_key: &[u8]) -> bool {
    let [verb, script, count, first_key, ..] = arguments else {
        return false;
    };
    let Some(keys) = std::str::from_utf8(count)
        .ok()
        .and_then(|count| count.parse::<usize>().ok())
        .filter(|keys| *keys > 0 && keys.checked_add(3).is_some_and(|end| end < arguments.len()))
    else {
        return false;
    };
    verb.eq_ignore_ascii_case(b"EVAL")
        && first_key.as_slice() == authority_key
        && arguments[3..3 + keys]
            .iter()
            .all(|key| key.starts_with(prefix))
        && [
            b"if not machine_cut_valid(KEYS[1], ARGV[1]) then return 0 end".as_slice(),
            b"protected command bound".as_slice(),
            b"for _, command in ipairs(commands) do redis.call(unpack(command)) end".as_slice(),
        ]
        .iter()
        .all(|marker| script.windows(marker.len()).any(|part| part == *marker))
}

fn native_credential(arguments: &[Vec<u8>], prefix: &[u8], authority_key: &[u8]) -> bool {
    let [verb, script, count, first_key, second_key, ..] = arguments else {
        return false;
    };
    verb.eq_ignore_ascii_case(b"EVAL")
        && count == b"2"
        && first_key.as_slice() == authority_key
        && second_key == &[prefix, b"openshell:recipients"].concat()
        && [
            b"if not machine_cut_valid(KEYS[1], ARGV[1]) then return 0 end".as_slice(),
            b"redis.call('HSET', KEYS[2], ARGV[2], ARGV[4], ARGV[5], ARGV[6])".as_slice(),
            b"ARGV[7]".as_slice(),
        ]
        .iter()
        .all(|marker| script.windows(marker.len()).any(|part| part == *marker))
}

fn serve(
    listener: TcpListener,
    address: SocketAddr,
    prefix: String,
    fault: Fault,
    paused: Sender<()>,
    release: Receiver<()>,
    stop: Arc<AtomicBool>,
) -> io::Result<Report> {
    listener.set_nonblocking(true)?;
    let started = Instant::now();
    let client = loop {
        match listener.accept() {
            Ok((client, _)) => break client,
            Err(error)
                if error.kind() == io::ErrorKind::WouldBlock
                    && started.elapsed() < CONTROL_TIMEOUT =>
            {
                thread::yield_now()
            }
            Err(error) => return Err(error),
        }
    };
    client.set_read_timeout(Some(IO_TIMEOUT))?;
    client.set_write_timeout(Some(IO_TIMEOUT))?;
    let upstream = TcpStream::connect_timeout(&address, IO_TIMEOUT)?;
    upstream.set_read_timeout(Some(IO_TIMEOUT))?;
    upstream.set_write_timeout(Some(IO_TIMEOUT))?;
    let mut client = BufReader::new(client);
    let mut upstream = BufReader::new(upstream);
    let authority_key = format!("{prefix}machine-authority:v2");
    let mut report = Report {
        commits: 0,
        reply: 0,
        dropped: false,
    };
    let session_started = Instant::now();
    let mut commands = 0_usize;
    let mut awaiting_protected_exec = false;
    loop {
        if stop.load(Ordering::Acquire)
            || session_started.elapsed() > Duration::from_secs(30)
            || commands == 256
        {
            return Err(invalid(
                "owned machine fault session stopped or exceeded its bounded command budget",
            ));
        }
        let Some((request, arguments)) = command(&mut client)? else {
            break;
        };
        commands += 1;
        let targeted = report.commits == 0
            && if matches!(fault, Fault::PauseBeforeNativeCredential) {
                native_credential(&arguments, prefix.as_bytes(), authority_key.as_bytes())
            } else if matches!(fault, Fault::PauseBeforeProtectedHandoff) {
                protected_handoff(&arguments, prefix.as_bytes(), authority_key.as_bytes())
            } else {
                machine_commit(&arguments, prefix.as_bytes(), authority_key.as_bytes())
            };
        if targeted {
            report.commits += 1;
            if matches!(
                fault,
                Fault::PauseBeforeForward
                    | Fault::PauseBeforeProtectedHandoff
                    | Fault::PauseBeforeNativeCredential
            ) {
                paused
                    .send(())
                    .map_err(|_| invalid("fixture pause receiver was dropped"))?;
                release
                    .recv_timeout(CONTROL_TIMEOUT)
                    .map_err(|_| invalid("fixture COMMIT release timed out"))?;
            }
        }
        upstream.get_mut().write_all(&request)?;
        let reply = response(&mut upstream, 0)?;
        if targeted {
            if matches!(fault, Fault::PauseBeforeProtectedHandoff) {
                if reply != b"+QUEUED\r\n" {
                    return Err(invalid(
                        "protected handoff was not inside its existing MULTI",
                    ));
                }
                awaiting_protected_exec = true;
            } else {
                if reply.first() != Some(&b':') {
                    client.get_mut().write_all(&reply)?;
                    return Err(invalid("machine COMMIT did not return an integer"));
                }
                report.reply = number(&reply)?;
                if matches!(fault, Fault::DropSuccessfulReply) {
                    if report.reply != 1 {
                        client.get_mut().write_all(&reply)?;
                        return Err(invalid(
                            "targeted COMMIT was not successful; no success reply was dropped",
                        ));
                    }
                    report.dropped = true;
                    client.get_mut().shutdown(Shutdown::Both)?;
                    return Ok(report);
                }
            }
        } else if awaiting_protected_exec
            && arguments
                .first()
                .is_some_and(|verb| verb.eq_ignore_ascii_case(b"EXEC"))
        {
            report.reply = match reply.as_slice() {
                b"*1\r\n:1\r\n" => 1,
                b"*1\r\n:0\r\n" | b"*-1\r\n" => 0,
                _ => return Err(invalid("unexpected protected handoff EXEC disposition")),
            };
            awaiting_protected_exec = false;
        }
        client.get_mut().write_all(&reply)?;
    }
    if report.commits != 1 {
        return Err(invalid(
            "exact one-shot machine COMMIT target did not arrive",
        ));
    }
    Ok(report)
}

/// Connect only to the explicitly supplied unauthenticated loopback test Redis.
/// Read-only DUMP/SHA1 EVALs cannot satisfy the exact COMMIT predicate.
pub(crate) fn intercept(url: &str, prefix: &str, fault: Fault) -> (Relay, Control) {
    assert!(
        (prefix.starts_with("test:machine-store:") || prefix.starts_with("test:machine-adapters:"))
            && prefix.ends_with(':'),
        "fault is confined to the owned test namespace"
    );
    let info = url
        .into_connection_info()
        .expect("explicit isolated Redis URL");
    let settings = info.redis_settings();
    assert!(
        settings.username().is_none()
            && settings.password().is_none()
            && settings.db() == 0
            && settings.protocol() == ProtocolVersion::RESP2,
        "machine fault fixture supports unauthenticated RESP2 test DB zero only"
    );
    let address = match info.addr() {
        ConnectionAddr::Tcp(host, port) => {
            let ip: IpAddr = host
                .parse()
                .expect("explicit numeric loopback test address");
            assert!(
                ip.is_loopback(),
                "fault upstream must be the loopback disposable service"
            );
            SocketAddr::new(ip, *port)
        }
        _ => panic!("machine fault fixture supports the explicit loopback TCP route only"),
    };
    let listener = TcpListener::bind("127.0.0.1:0").expect("owned ephemeral fault listener");
    let port = listener
        .local_addr()
        .expect("owned listener address")
        .port();
    let (paused_tx, paused) = mpsc::channel();
    let (release, release_rx) = mpsc::channel();
    let stop = Arc::new(AtomicBool::new(false));
    let worker_stop = Arc::clone(&stop);
    let owned_prefix = prefix.to_owned();
    let worker = thread::spawn(move || {
        serve(
            listener,
            address,
            owned_prefix,
            fault,
            paused_tx,
            release_rx,
            worker_stop,
        )
    });
    let control = Control {
        paused,
        release,
        worker: Some(worker),
        stop,
    };
    let relay = Relay::connect(&format!("redis://127.0.0.1:{port}"), Duration::from_secs(2))
        .expect("owned proxy connection")
        .with_prefix(prefix);
    relay
        .set_timeout(Duration::from_secs(8))
        .expect("bounded controlled-COMMIT read budget");
    (relay, control)
}
