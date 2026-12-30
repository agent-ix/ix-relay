// SPDX-License-Identifier: AGPL-3.0-or-later
// Copyright (C) 2026 Agent-IX
//! Whether the input line of a Codex terminal is empty.
//!
//! Herdr has no field for it, so it is read from the visible screen: Codex marks the
//! input line with `›` and draws its placeholder faint, and typed text at normal
//! intensity. What cannot be recognised is reported as unreadable, never as empty.

use std::time::Duration;

use herdr_cli::ProcessRunner;
use ix_trace_rs::implements;
use relay_core::PaneId;

/// What Codex draws before its input line.
const INPUT_MARK: char = '›';
/// What Codex closes the input area with on a terminal whose background it does not know;
/// elsewhere it is a blank row.
const RULE: char = '─';

/// What a Codex input line holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Composer {
    /// Nothing but the placeholder.
    Empty,
    /// Text that was not submitted.
    Draft,
    /// No input line was recognised, or the screen could not be read.
    Unreadable,
}

/// Reads the input line of `pane` from its visible screen.
pub(super) fn read(runner: &impl ProcessRunner, pane: &PaneId, timeout: Duration) -> Composer {
    let args = [
        "agent",
        "read",
        pane.as_str(),
        "--source",
        "visible",
        "--format",
        "ansi",
    ];
    match runner.run("herdr", &args, timeout) {
        Ok(output) if output.success => parse(&String::from_utf8_lossy(&output.stdout)),
        Ok(_) | Err(_) => Composer::Unreadable,
    }
}

/// The input line is the last one that starts with the mark: submitted prompts in the
/// transcript above it carry the same mark. A blank row or a rule closes the input area,
/// so other text on the row below the mark is a second line of a draft.
#[implements("FR-075-AC-16")]
fn parse(screen: &str) -> Composer {
    let rows: Vec<Vec<(char, bool)>> = screen.lines().map(visible).collect();
    let marked = |row: &Vec<(char, bool)>| row.first().is_some_and(|(c, _)| *c == INPUT_MARK);
    let Some(at) = rows.iter().rposition(marked) else {
        return Composer::Unreadable;
    };
    let typed = rows
        .get(at)
        .is_some_and(|row| row.iter().skip(1).any(|(_, faint)| !faint));
    match rows.get(at + 1) {
        None => Composer::Unreadable,
        Some(below) if typed || below.iter().any(|(c, _)| *c != RULE) => Composer::Draft,
        Some(_) => Composer::Empty,
    }
}

/// The characters a row shows other than spaces, each with whether it is drawn faint.
fn visible(row: &str) -> Vec<(char, bool)> {
    let mut shown = Vec::new();
    let mut faint = false;
    let mut chars = row.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\u{1b}' {
            if !c.is_whitespace() && !c.is_control() {
                shown.push((c, faint));
            }
            continue;
        }
        if chars.next_if_eq(&'[').is_none() {
            continue;
        }
        let mut parameters = String::new();
        let end = loop {
            match chars.next() {
                Some(end @ '\u{40}'..='\u{7e}') => break Some(end),
                Some(other) => parameters.push(other),
                None => break None,
            }
        };
        if end == Some('m') {
            faint = is_faint(&parameters, faint);
        }
    }
    shown
}

/// The faint attribute after one `SGR` sequence. The numbers of an extended colour
/// (`38;2;r;g;b`, `48;5;n`) are not attributes.
fn is_faint(parameters: &str, mut faint: bool) -> bool {
    let mut codes = parameters.split(';');
    while let Some(code) = codes.next() {
        match code {
            "" | "0" | "22" => faint = false,
            "2" => faint = true,
            "38" | "48" | "58" => {
                let skipped = match codes.next() {
                    Some("2") => 3,
                    Some("5") => 1,
                    _ => 0,
                };
                for _ in 0..skipped {
                    codes.next();
                }
            }
            _ => {}
        }
    }
    faint
}

#[cfg(test)]
mod tests {
    use ix_trace_rs::trace;

    use super::*;

    const MARK: &str = "\u{1b}[0m\u{1b}[1m\u{1b}[48;2;49;52;57m›\u{1b}[0m\u{1b}[48;2;49;52;57m ";
    const BLANK: &str = "\u{1b}[0m\u{1b}[48;2;49;52;57m          \u{1b}[0m\r";
    const RULED: &str = "\u{1b}[0m\u{1b}[38;2;128;128;128m──────────\u{1b}[0m\r";
    const STATUS: &str = "  \u{1b}[38;2;246;226;183mGPT-6-Luna high\u{1b}[0m · ~/dev\r";

    fn screen(input: &str, edge: &str) -> String {
        [
            "\u{1b}[0m\u{1b}[1m›\u{1b}[0m an earlier prompt in the transcript\r",
            "\r",
            "• Working (2m 04s • esc to interrupt)\r",
            edge,
            &format!("{MARK}{input}\r"),
            edge,
            STATUS,
        ]
        .join("\n")
    }

    #[test]
    #[trace("FR-075-AC-16")]
    fn only_a_faint_placeholder_or_nothing_is_an_empty_input_line() {
        let placeholder =
            "\u{1b}[0m\u{1b}[2m\u{1b}[48;2;49;52;57mAsk Codex to do anything\u{1b}[0m   ";
        for (input, held) in [
            (placeholder.to_owned(), Composer::Empty),
            (String::new(), Composer::Empty),
            ("please also check the".to_owned(), Composer::Draft),
            (
                "\u{1b}[38;2;2;2;2mcoloured draft".to_owned(),
                Composer::Draft,
            ),
            (
                format!("{placeholder}\r\n  second draft line"),
                Composer::Draft,
            ),
        ] {
            for edge in [BLANK, RULED] {
                assert_eq!(parse(&screen(&input, edge)), held, "{input:?} {edge:?}");
            }
        }
        assert_eq!(parse("a shell prompt\n$ "), Composer::Unreadable);
        assert_eq!(parse(""), Composer::Unreadable);
        assert_eq!(parse(&format!("{MARK}{placeholder}")), Composer::Unreadable);
    }
}
