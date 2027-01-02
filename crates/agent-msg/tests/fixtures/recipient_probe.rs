// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2027 Agent-IX
//! Existing exact recipient-probe stall, shared by command and process contracts.
#![expect(
    clippy::unwrap_used,
    reason = "test fixture failures must fail their contract"
)]

use std::{
    io::{Read, Write},
    net::{SocketAddr, TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    thread,
};

/// Classify only the exact read-only probe keys, never unrelated enqueue Lua.
pub(crate) fn is_recipient_probe(command: &[Vec<u8>], inbox: &[u8], heartbeat: &[u8]) -> bool {
    command.len() >= 5
        && command[0].eq_ignore_ascii_case(b"EVAL")
        && matches!(command[2].as_slice(), b"2" | b"4")
        && command[3] == inbox
        && command[4] == heartbeat
}

/// Forwards complete commands until the recipient-probe EVAL names the expected
/// inbox and heartbeat keys, then stalls after the message was queued.
pub(crate) fn stall_on_recipient_probe(
    upstream: SocketAddr,
    inbox: String,
    heartbeat: String,
) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let addr = listener.local_addr().unwrap();
    thread::spawn(move || {
        for client in listener.incoming() {
            let Ok(client) = client else { return };
            let Ok(server) = TcpStream::connect(upstream) else {
                return;
            };
            let stalled = Arc::new(AtomicBool::new(false));
            let (mut client_r, mut client_w) = (client.try_clone().unwrap(), client);
            let (mut server_r, mut server_w) = (server.try_clone().unwrap(), server);
            let flag = Arc::clone(&stalled);
            let inbox = inbox.clone();
            let heartbeat = heartbeat.clone();
            thread::spawn(move || {
                let mut parser = redis::Parser::new();
                while let Ok(value) = parser.parse_value(&mut client_r) {
                    let Ok(command) = redis::from_redis_value::<Vec<Vec<u8>>>(value) else {
                        return;
                    };
                    if is_recipient_probe(&command, inbox.as_bytes(), heartbeat.as_bytes()) {
                        flag.store(true, Ordering::SeqCst);
                        continue;
                    }
                    if server_w.write_all(&redis::pack_command(&command)).is_err() {
                        return;
                    }
                }
            });
            thread::spawn(move || {
                let mut buf = [0u8; 16 * 1024];
                while let Ok(n @ 1..) = server_r.read(&mut buf) {
                    if !stalled.load(Ordering::SeqCst) && client_w.write_all(&buf[..n]).is_err() {
                        return;
                    }
                }
            });
        }
    });
    format!("redis://{addr}")
}
