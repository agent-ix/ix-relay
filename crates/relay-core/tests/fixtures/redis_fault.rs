//! Bounded RESP proxy for an explicitly isolated Redis fixture.
#![allow(clippy::unwrap_used, reason = "Redis fixture assertions")]

use std::{
    collections::VecDeque,
    io::{self, BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    os::unix::net::UnixStream,
    thread,
    time::Duration,
};

use redis::{ConnectionAddr, IntoConnectionInfo};
use relay_core::Relay;

type Change = Box<dyn FnOnce() -> bool + Send>;

fn resp_frame(reader: &mut impl BufRead) -> Vec<u8> {
    let mut frame = Vec::new();
    reader.read_until(b'\n', &mut frame).unwrap();
    assert!(
        !frame.is_empty(),
        "Redis frame must not end before its header"
    );
    let length = || {
        std::str::from_utf8(&frame[1..frame.len() - 2])
            .unwrap()
            .parse::<i64>()
            .unwrap()
    };
    match frame[0] {
        b'$' => {
            let length = length();
            if length >= 0 {
                let mut body = vec![0; usize::try_from(length).unwrap() + 2];
                reader.read_exact(&mut body).unwrap();
                frame.extend(body);
            }
        }
        b'*' => {
            for _ in 0..length().max(0) {
                frame.extend(resp_frame(reader));
            }
        }
        b'+' | b'-' | b':' => {}
        other => panic!("unsupported isolated fixture RESP frame {other}"),
    }
    frame
}

enum FixtureStream {
    Tcp(TcpStream),
    Unix(UnixStream),
}

impl FixtureStream {
    fn set_read_timeout(&self, timeout: Option<Duration>) -> io::Result<()> {
        match self {
            Self::Tcp(stream) => stream.set_read_timeout(timeout),
            Self::Unix(stream) => stream.set_read_timeout(timeout),
        }
    }
}

impl Read for FixtureStream {
    fn read(&mut self, output: &mut [u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(stream) => stream.read(output),
            Self::Unix(stream) => stream.read(output),
        }
    }
}

impl Write for FixtureStream {
    fn write(&mut self, input: &[u8]) -> io::Result<usize> {
        match self {
            Self::Tcp(stream) => stream.write(input),
            Self::Unix(stream) => stream.write(input),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self {
            Self::Tcp(stream) => stream.flush(),
            Self::Unix(stream) => stream.flush(),
        }
    }
}

/// Invoke `before` at the first matching command. True drops the committed reply.
pub(crate) fn intercept(
    url: &str,
    prefix: &str,
    command: &str,
    before: impl FnOnce() -> bool + Send + 'static,
) -> (Relay, thread::JoinHandle<()>) {
    intercept_sequence(url, prefix, vec![(command, Box::new(before))])
}

/// Apply each scheduled change before forwarding its matching command.
pub(crate) fn intercept_sequence(
    url: &str,
    prefix: &str,
    changes: Vec<(&str, Change)>,
) -> (Relay, thread::JoinHandle<()>) {
    let address = url.into_connection_info().unwrap().addr().clone();
    let mut changes: VecDeque<_> = changes
        .into_iter()
        .map(|(command, change)| {
            (
                format!("\r\n${}\r\n{command}\r\n", command.len()).into_bytes(),
                change,
            )
        })
        .collect();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let worker = thread::spawn(move || {
        let (client, _) = listener.accept().unwrap();
        client
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut client = BufReader::new(client);
        let upstream = match address {
            ConnectionAddr::Tcp(host, port) => {
                FixtureStream::Tcp(TcpStream::connect((host.as_str(), port)).unwrap())
            }
            ConnectionAddr::Unix(path) => FixtureStream::Unix(UnixStream::connect(path).unwrap()),
            other => panic!("unsupported isolated Redis transport: {other:?}"),
        };
        upstream
            .set_read_timeout(Some(Duration::from_secs(3)))
            .unwrap();
        let mut upstream = BufReader::new(upstream);
        while !client.fill_buf().unwrap().is_empty() {
            let request = resp_frame(&mut client);
            let mut drop_reply = false;
            if changes.front().is_some_and(|(marker, _)| {
                request.windows(marker.len()).any(|bytes| bytes == marker)
            }) && let Some((_, change)) = changes.pop_front()
            {
                drop_reply = change();
            }
            upstream.get_mut().write_all(&request).unwrap();
            let response = resp_frame(&mut upstream);
            if drop_reply {
                assert!(
                    !response.starts_with(b"-") && response != b"*-1\r\n",
                    "backend command must commit before its reply is lost"
                );
                break;
            }
            client.get_mut().write_all(&response).unwrap();
        }
        assert!(changes.is_empty(), "expected Redis command did not arrive");
    });
    let relay = Relay::connect(&format!("redis://127.0.0.1:{port}"), Duration::from_secs(2))
        .unwrap()
        .with_prefix(prefix);
    (relay, worker)
}
