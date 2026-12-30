// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (c) 2026 Agent-IX

use std::{path::PathBuf, process::ExitCode};

#[derive(clap::Args)]
pub(crate) struct Args {
    /// Program of the verified local coordinator launching this process.
    #[arg(long)]
    program: String,
    /// Exact local server:workspace:tab address. Repeat to add another lane.
    #[arg(long = "lane", required = true)]
    lanes: Vec<String>,
    /// Private persistent directory for this consumer's Codex delivery state.
    #[arg(long)]
    state_dir: PathBuf,
}

pub(crate) fn run(args: Args, url: Option<String>, prefix: Option<String>) -> ExitCode {
    #[cfg(target_os = "linux")]
    let result = linux::serve(args, url, prefix);
    #[cfg(not(target_os = "linux"))]
    let result = {
        let Args {
            program,
            lanes,
            state_dir,
        } = args;
        let _ = (program, lanes, state_dir, url, prefix);
        Err("scoped Codex wake delivery needs Linux embedded Codex process verification")
    };
    match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(reason) => {
            eprintln!("relay-watcher codex-wake: {reason}");
            ExitCode::FAILURE
        }
    }
}

#[cfg(target_os = "linux")]
mod linux;
