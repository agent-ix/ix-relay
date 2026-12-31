//! Invalid send inputs fail before contacting any relay.
mod support;

use ix_trace_rs::trace;
use support::{Scratch, base_cmd, run};

#[trace("FR-010-AC-8")]
#[trace("FR-010-AC-9")]
#[test]
fn bad_sources_fail_before_connecting() {
    let scratch = Scratch::new("send-body-inputs-");
    let invalid = scratch.join("invalid.txt");
    std::fs::write(&invalid, [0xff]).unwrap();
    let large = scratch.join("large.txt");
    std::fs::write(&large, vec![b'x'; relay_core::MAX_MESSAGE_BYTES + 1]).unwrap();
    let unsafe_text = scratch.join("unsafe.txt");
    std::fs::write(&unsafe_text, b"escape\x1b").unwrap();
    let cases: Vec<(Vec<&str>, &str, &str)> = vec![
        (vec!["send", "hub:EA:code"], "", "required"),
        (
            vec!["send", "hub:EA:code", "hi", "--file", "missing.txt"],
            "",
            "cannot be used",
        ),
        (
            vec!["send", "hub:EA:code", "--file", "missing.txt"],
            "",
            "cannot read message file",
        ),
        (
            vec!["send", "hub:EA:code", "--file", invalid.to_str().unwrap()],
            "",
            "UTF-8",
        ),
        (
            vec!["send", "hub:EA:code", "--file", large.to_str().unwrap()],
            "",
            "too large",
        ),
        (
            vec![
                "send",
                "hub:EA:code",
                "--file",
                unsafe_text.to_str().unwrap(),
            ],
            "",
            "unsafe character",
        ),
        (vec!["send", "hub:EA:code", "-"], "", "empty"),
        (vec!["send", "hub:EA:code", "--file", "-"], " \n\t", "empty"),
        (
            vec!["send", "hub:EA:code", "/tmp/message.txt"],
            "",
            "only a path",
        ),
        (
            vec!["send", "hub:EA:code", "fixed `` today"],
            "",
            "empty command",
        ),
        (
            vec!["send", "hub:EA:code", "fixed $() today"],
            "",
            "empty command",
        ),
    ];
    for (args, input, expected) in cases {
        let result = run(base_cmd(&args, None), input);
        assert_ne!(result.status, 0, "{args:?}");
        assert!(
            result.stderr.contains(expected),
            "{args:?}: {}",
            result.stderr
        );
        assert!(
            !result.stderr.contains("Connection refused"),
            "validation must precede connect: {}",
            result.stderr
        );
        assert!(result.stdout.is_empty());
    }
}

#[trace("FR-010-AC-8")]
#[test]
fn help_recommends_literal_sources() {
    let result = run(base_cmd(&["send", "--help"], None), "");
    assert_eq!(result.status, 0);
    for expected in ["--file", "recommended", "stdin", "heredoc"] {
        assert!(result.stdout.contains(expected), "{}", result.stdout);
    }
}

#[trace("FR-081-AC-6")]
#[test]
fn invalid_validity_fails_before_identity_or_relay_access() {
    for duration in ["0s", "-1h", "+1s", "1", "1.5h", "99999999999999999h"] {
        let result = run(
            base_cmd(
                &[
                    "send",
                    "hub:EA:code",
                    "valid body",
                    &format!("--valid-for={duration}"),
                ],
                None,
            ),
            "",
        );
        assert_ne!(result.status, 0, "{duration}");
        assert!(result.stderr.contains("invalid value"), "{}", result.stderr);
        assert!(!result.stderr.contains("Connection refused"));
        assert!(!result.stderr.contains("caller location"));
        assert!(result.stdout.is_empty());
    }
}
