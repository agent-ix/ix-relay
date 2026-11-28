//! Literal send bodies and conservative checks for shell-damaged argv.

use std::{
    io::{self, Read},
    path::Path,
};

use ix_trace_rs::implements;
use relay_core::{MAX_MESSAGE_BYTES, text::first_unsafe};

const LITERAL_HINT: &str = "use --file PATH or --file - with a quoted heredoc to send literal text";

/// Reads exactly one body source, without trimming, expanding or normalizing it.
#[implements("FR-010-AC-8")]
#[implements("FR-010-AC-9")]
#[implements("FR-010-AC-4")]
pub(crate) fn read(args: &[String], file: Option<&Path>, stdin: impl Read) -> io::Result<String> {
    let text = match file {
        Some(path) if path == Path::new("-") => literal(stdin)?,
        Some(path) => literal(std::fs::File::open(path).map_err(|error| {
            io::Error::new(error.kind(), format!("cannot read message file: {error}"))
        })?)?,
        None if args == ["-"] => literal(stdin)?,
        None => {
            let body = args.join(" ");
            match inspect(&body) {
                Suspicion::Refuse(reason) => {
                    return Err(io::Error::new(
                        io::ErrorKind::InvalidInput,
                        format!("possible shell-damaged message: {reason}; {LITERAL_HINT}"),
                    ));
                }
                Suspicion::Warn(reason) => eprintln!(
                    "agent-msg: warning: possible shell-damaged message: {reason}; {LITERAL_HINT}"
                ),
                Suspicion::Clear => {}
            }
            body
        }
    };
    if text.trim().is_empty() {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message body is empty; nothing queued",
        ));
    }
    if text.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message too large; nothing queued",
        ));
    }
    if let Some((offset, ch)) = first_unsafe(&text) {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!(
                "message text contains an unsafe character (U+{:04X}) at byte {offset}; nothing queued",
                u32::from(ch)
            ),
        ));
    }
    Ok(text)
}

#[implements("FR-010-AC-8")]
#[implements("FR-010-AC-4")]
fn literal(reader: impl Read) -> io::Result<String> {
    let mut bytes = Vec::new();
    reader
        .take(
            u64::try_from(MAX_MESSAGE_BYTES)
                .unwrap_or(u64::MAX)
                .saturating_add(1),
        )
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_MESSAGE_BYTES {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "message too large; nothing queued",
        ));
    }
    String::from_utf8(bytes).map_err(|_| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            "message body must be UTF-8; nothing queued",
        )
    })
}

#[derive(Debug, PartialEq, Eq)]
enum Suspicion {
    Clear,
    Warn(&'static str),
    Refuse(&'static str),
}

// An argv string cannot prove what the shell removed. Refuse only strong
// artefacts; ambiguous punctuation warns and preserves the body unchanged.
#[implements("FR-010-AC-9")]
fn inspect(body: &str) -> Suspicion {
    let body = body.trim();
    if body.is_empty() {
        return Suspicion::Refuse("empty body after expansion");
    }
    if !body.chars().any(char::is_whitespace)
        && (body.starts_with('/')
            || body.starts_with("./")
            || body.starts_with("../")
            || body.starts_with("~/")
            || body.starts_with(r"\\")
            || body
                .as_bytes()
                .get(1..3)
                .is_some_and(|prefix| prefix == b":\\" || prefix == b":/"))
    {
        return Suspicion::Refuse("body is only a path (did you mean --file?)");
    }
    let ticks = backticks(body);
    if body.contains("$()") || matches!(ticks, Suspicion::Refuse(_)) {
        return Suspicion::Refuse("empty command substitution or empty inline code");
    }
    let mut stack = Vec::new();
    let mut unmatched = false;
    for ch in body.chars() {
        match ch {
            '[' | '{' | '(' => stack.push(ch),
            ']' | '}' | ')' => {
                let expected = match ch {
                    ']' => '[',
                    '}' => '{',
                    _ => '(',
                };
                if stack.pop() != Some(expected) {
                    unmatched = true;
                }
            }
            _ => {}
        }
    }
    // Apostrophes inside words are prose, not shell quote delimiters.
    let chars: Vec<_> = body.chars().collect();
    let single_quotes = chars
        .iter()
        .enumerate()
        .filter(|(i, ch)| {
            **ch == '\''
                && !(i
                    .checked_sub(1)
                    .and_then(|j| chars.get(j))
                    .is_some_and(|c| c.is_alphanumeric())
                    && chars.get(i + 1).is_some_and(|c| c.is_alphanumeric()))
        })
        .count();
    let odd_quote = single_quotes % 2 != 0
        || matches!(ticks, Suspicion::Warn(_))
        || ['"']
            .into_iter()
            .any(|quote| body.matches(quote).count() % 2 != 0);
    if unmatched || !stack.is_empty() || odd_quote {
        return Suspicion::Warn("unbalanced quotes, backticks or brackets");
    }
    if !body.chars().any(char::is_whitespace)
        && !body.contains("://")
        && (body.contains(['/', '\\']) || body.ends_with(".md") || body.ends_with(".txt"))
    {
        return Suspicion::Warn("body may be only a relative path (did you mean --file?)");
    }
    Suspicion::Clear
}

/// Distinguish an isolated empty run from paired Markdown code delimiters.
#[implements("FR-010-AC-9")]
fn backticks(body: &str) -> Suspicion {
    let mut runs = Vec::new();
    let mut chars = body.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch != '`' {
            continue;
        }
        let mut width = 1;
        while chars.peek() == Some(&'`') {
            chars.next();
            width += 1;
        }
        runs.push(width);
    }
    let mut open = None;
    for (i, &width) in runs.iter().enumerate() {
        match open {
            Some(delimiter) if width == delimiter => open = None,
            Some(_) => {}
            None => {
                if width == 2 && !runs[i + 1..].contains(&2) {
                    return Suspicion::Refuse("empty inline code or command substitution");
                }
                open = Some(width);
            }
        }
    }
    if open.is_some() {
        Suspicion::Warn("unbalanced backticks")
    } else {
        Suspicion::Clear
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    #[trace("FR-010-AC-9")]
    #[test]
    fn handwritten_damage_and_legitimate_punctuation() {
        for body in [
            "",
            "   ",
            "/tmp/message.txt",
            "./message.md",
            "../message.md",
            "~/message.md",
            r"C:\Temp\message.md",
            r"\\server\share\message.md",
            "fixed `` today",
            "fixed $() today",
            "```rust\nfn main() {}\n``` then fixed `` today",
        ] {
            assert!(matches!(inspect(body), Suspicion::Refuse(_)), "{body:?}");
        }
        for body in [
            "docs/message.md",
            "message.txt",
            "fixed [module",
            "fixed module]",
            "fixed \"module",
            "fixed `module",
            "fixed {module)",
            "fixed 'module",
        ] {
            assert!(matches!(inspect(body), Suspicion::Warn(_)), "{body:?}");
        }
        for body in [
            "don't retry",
            "Peter's fix",
            "fixed [module]",
            "fixed `module`",
            "check ``a ` b`` today",
            "check ``function`` today",
            "call $(printf ok)",
            "```rust\nfn main() {}\n```",
            "see /tmp/message.txt",
        ] {
            assert_eq!(inspect(body), Suspicion::Clear, "{body:?}");
        }
    }

    #[trace("FR-010-AC-8")]
    #[trace("FR-010-AC-4")]
    #[test]
    fn literal_reader_preserves_bytes_and_bounds_allocation() {
        let body = " leading [ \" `` $()\nλ\ttrailing \n";
        assert_eq!(literal(body.as_bytes()).unwrap_or_default(), body);
        assert!(literal(&vec![b'x'; MAX_MESSAGE_BYTES + 1][..]).is_err());
        assert!(literal(&[0xff][..]).is_err());
    }
}
