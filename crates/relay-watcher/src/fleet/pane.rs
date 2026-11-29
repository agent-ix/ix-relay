//! Pane-tail classification (FR-069): what a lane's pane is waiting on, from the
//! last 80 lines (at most 16 KiB) of its output.
//!
//! The patterns are a typed catalogue, one entry per class and harness. A
//! classification names the class only: the matched text is never returned,
//! stored or exported.

use ix_trace_rs::implements;
use std::collections::HashMap;

/// The most lines of a pane read.
pub const TAIL_LINES: usize = 80;

/// The most bytes of a pane read.
pub const TAIL_BYTES: usize = 16 * 1024;

/// The harness a pane runs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Harness {
    /// Claude Code.
    Claude,
    /// Codex.
    Codex,
}

impl Harness {
    /// Both harnesses.
    #[cfg(test)]
    pub const ALL: [Harness; 2] = [Harness::Claude, Harness::Codex];

    /// The harness for a herdr or registration `kind`; anything but `codex` is
    /// read with the Claude catalogue.
    #[must_use]
    pub fn from_kind(kind: &str) -> Self {
        if kind.eq_ignore_ascii_case("codex") {
            Harness::Codex
        } else {
            Harness::Claude
        }
    }
}

/// What a pane tail shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PaneClass {
    /// A live working footer, including while follow-up inputs are queued.
    Working,
    /// A confirmation prompt awaiting input.
    Dialog,
    /// An authentication prompt.
    Login,
    /// A usage or rate limit notice.
    UsageLimit,
    /// A queued follow-up inputs notice.
    QueuedQuestion,
    /// A sleep or poll wait repeated over the tail.
    WaitLoop,
    /// None of the above.
    None,
}

impl PaneClass {
    /// Every class.
    #[cfg(test)]
    pub const ALL: [PaneClass; 7] = [
        PaneClass::Working,
        PaneClass::Dialog,
        PaneClass::Login,
        PaneClass::UsageLimit,
        PaneClass::QueuedQuestion,
        PaneClass::WaitLoop,
        PaneClass::None,
    ];

    /// The `ix.fleet.lane.blocked` reason of this class; `none` has none.
    #[must_use]
    pub fn reason(self) -> Option<BlockedReason> {
        match self {
            PaneClass::Dialog => Some(BlockedReason::Dialog),
            PaneClass::Login => Some(BlockedReason::Login),
            PaneClass::UsageLimit => Some(BlockedReason::UsageLimit),
            PaneClass::QueuedQuestion => Some(BlockedReason::QueuedQuestion),
            PaneClass::WaitLoop => Some(BlockedReason::WaitLoop),
            PaneClass::None | PaneClass::Working => None,
        }
    }
}

/// The values of the `reason` attribute of `ix.fleet.lane.blocked`: every pane
/// class and hook cause maps to exactly one.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlockedReason {
    /// A `blocked` hook event with reason `permission`.
    Permission,
    /// Pane class `dialog`.
    Dialog,
    /// Pane class `login`.
    Login,
    /// Pane class `usage_limit`.
    UsageLimit,
    /// A `Stop` with `last_class=question`.
    Question,
    /// Pane class `queued_question`.
    QueuedQuestion,
    /// Pane class `wait_loop`.
    WaitLoop,
}

impl BlockedReason {
    /// Every reason.
    #[cfg(test)]
    pub const ALL: [BlockedReason; 7] = [
        BlockedReason::Permission,
        BlockedReason::Dialog,
        BlockedReason::Login,
        BlockedReason::UsageLimit,
        BlockedReason::Question,
        BlockedReason::QueuedQuestion,
        BlockedReason::WaitLoop,
    ];

    /// The attribute value.
    #[must_use]
    pub fn name(self) -> &'static str {
        match self {
            BlockedReason::Permission => "permission",
            BlockedReason::Dialog => "dialog",
            BlockedReason::Login => "login",
            BlockedReason::UsageLimit => "usage_limit",
            BlockedReason::Question => "question",
            BlockedReason::QueuedQuestion => "queued_question",
            BlockedReason::WaitLoop => "wait_loop",
        }
    }
}

/// One catalogue entry: lines containing any needle (case-insensitive) put the
/// tail in `class` for `harness`.
struct Pattern {
    harness: Harness,
    class: PaneClass,
    needles: &'static [&'static str],
}

/// The prompt catalogue. Current usage-limit prompts are structural, below,
/// and outrank these entries. Login outranks dialog, then queued notices.
const CATALOGUE: &[Pattern] = &[
    Pattern {
        harness: Harness::Claude,
        class: PaneClass::Login,
        needles: &[
            "please run /login",
            "invalid api key",
            "oauth token has expired",
            "not logged in",
        ],
    },
    Pattern {
        harness: Harness::Codex,
        class: PaneClass::Login,
        needles: &["sign in with chatgpt", "run `codex login`", "not signed in"],
    },
    Pattern {
        harness: Harness::Claude,
        class: PaneClass::Dialog,
        needles: &[
            "do you want to proceed?",
            "do you want to make this edit",
            "(y/n)",
        ],
    },
    Pattern {
        harness: Harness::Codex,
        class: PaneClass::Dialog,
        needles: &[
            "would you like to run the following command",
            "yes, proceed",
            "(y/n)",
        ],
    },
    Pattern {
        harness: Harness::Claude,
        class: PaneClass::QueuedQuestion,
        needles: &[
            "queued follow-up inputs",
            "press up to edit queued messages",
        ],
    },
    Pattern {
        harness: Harness::Codex,
        class: PaneClass::QueuedQuestion,
        needles: &["queued follow-up inputs"],
    },
];

/// Words that make a repeated line a wait.
const WAIT_WORDS: &[&str] = &["sleep ", "sleeping", "waiting", "polling", "checking again"];

/// How many times the same wait line must repeat to be a loop.
const WAIT_REPEATS: usize = 3;

/// A usage notice must still occupy the prompt, not merely appear in scrollback.
const LIMIT_PROMPT_LINES: usize = 8;

#[implements("FR-069-AC-23")]
fn current_usage_limit(tail: &str, harness: Harness) -> bool {
    let mut fenced = false;
    let lines: Vec<_> = tail
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
            }
            (!line.is_empty()).then_some((line, fenced))
        })
        .collect();
    let start = lines.len().saturating_sub(LIMIT_PROMPT_LINES);
    for (index, &(line, fenced)) in lines.iter().enumerate().skip(start) {
        if fenced {
            continue;
        }
        let following = &lines[index + 1..];
        if harness == Harness::Codex && line == "approaching rate limits" {
            // The real selection dialog can wrap its third option onto another line.
            let expected = [
                "switch to ",
                "1. switch to ",
                "2. keep current model",
                "3. keep current model (never show again)",
            ];
            if following.len() >= 5
                && expected
                    .iter()
                    .zip(following)
                    .all(|(prefix, (line, fenced))| {
                        !fenced && line.strip_prefix("› ").unwrap_or(line).starts_with(prefix)
                    })
                && following[4..].iter().all(|(line, fenced)| {
                    !fenced && matches!(*line, "switching models" | "enter select · esc back")
                })
                && following
                    .last()
                    .is_some_and(|(line, _)| *line == "enter select · esc back")
            {
                return true;
            }
        }
        let banner = match harness {
            Harness::Claude => line.strip_prefix("⎿ ").is_some_and(|line| {
                let Some((notice, reset)) = line.trim_start().split_once(" · resets ") else {
                    return false;
                };
                matches!(
                    notice,
                    "you've hit your limit"
                        | "you've hit your weekly limit"
                        | "5-hour limit reached"
                        | "usage limit reached"
                        | "rate limit reached"
                ) && !reset.is_empty()
            }),
            Harness::Codex => {
                line.starts_with("■ you've hit your usage limit.")
                    && (line.contains("try again at") || line.contains("upgrade"))
            }
        };
        if banner
            && following.iter().all(|(line, fenced)| {
                !fenced
                    && match harness {
                        Harness::Claude => *line == "❯",
                        Harness::Codex => *line == "›",
                    }
            })
        {
            return true;
        }
    }
    false
}

/// Only a current, unquoted harness prompt may match the catalogue.
#[implements("FR-069-AC-23")]
fn current_prompt(tail: &str, pattern: &Pattern) -> bool {
    let mut fenced = false;
    let lines: Vec<_> = tail
        .lines()
        .filter_map(|line| {
            let line = line.trim();
            if line.starts_with("```") || line.starts_with("~~~") {
                fenced = !fenced;
            }
            (!line.is_empty()).then_some((line, fenced))
        })
        .collect();
    let start = lines.len().saturating_sub(LIMIT_PROMPT_LINES);
    lines
        .iter()
        .enumerate()
        .skip(start)
        .any(|(index, (line, fenced))| {
            if *fenced || line.starts_with('>') {
                return false;
            }
            let text = line
                .strip_prefix("⎿ ")
                .or_else(|| line.strip_prefix("■ "))
                .unwrap_or(line);
            let matched = pattern
                .needles
                .iter()
                .any(|needle| text.starts_with(needle));
            if !matched {
                return false;
            }
            let following = &lines[index + 1..];
            let option = |line: &str| {
                let line = line.trim_start_matches(['❯', '›']).trim();
                line.starts_with("1. ")
                    || line.starts_with("2. ")
                    || line.starts_with("3. ")
                    || line.starts_with("yes, proceed")
                    || line == "enter select · esc back"
                    || line == "esc to cancel"
            };
            let command_end = if pattern.class == PaneClass::Dialog
                && following
                    .first()
                    .is_some_and(|(line, _)| line.starts_with("$ "))
            {
                following
                    .iter()
                    .position(|(line, _)| option(line))
                    .unwrap_or(0)
            } else {
                0
            };
            following[..command_end]
                .iter()
                .all(|(line, fenced)| !fenced && !line.starts_with('>'))
                && following[command_end..].iter().all(|(line, fenced)| {
                    !fenced
                        && match pattern.class {
                            PaneClass::Dialog => option(line),
                            PaneClass::Login => matches!(*line, "❯" | "›"),
                            PaneClass::QueuedQuestion => option(line),
                            PaneClass::UsageLimit
                            | PaneClass::WaitLoop
                            | PaneClass::None
                            | PaneClass::Working => false,
                        }
                })
                && (pattern.class != PaneClass::Dialog
                    || following.iter().any(|(line, _)| option(line)))
        })
}

/// The last [`TAIL_LINES`] lines of `text`, and of those the last [`TAIL_BYTES`]
/// bytes: all a classification ever reads.
#[must_use]
pub fn bound_tail(text: &str) -> &str {
    let mut start = 0;
    let mut seen = 0;
    for (index, byte) in text.bytes().enumerate().rev() {
        if byte == b'\n' && index + 1 != text.len() {
            seen += 1;
            if seen == TAIL_LINES {
                start = index + 1;
                break;
            }
        }
    }
    let mut tail = &text[start..];
    if tail.len() > TAIL_BYTES {
        let mut cut = tail.len() - TAIL_BYTES;
        while !tail.is_char_boundary(cut) {
            cut += 1;
        }
        tail = &tail[cut..];
    }
    tail
}

/// Classifies a pane `tail` read from a `harness` pane. Only the bounded tail is
/// read, and only the class is returned.
#[must_use]
#[implements("FR-069-AC-7", "FR-069-AC-23")]
pub fn classify(tail: &str, harness: Harness) -> PaneClass {
    let tail = bound_tail(tail).to_lowercase();
    let tail = if tail.trim_end().ends_with("⇧← edit last queued message") {
        tail.rsplit_once("\nqueued follow-up inputs")
            .map_or(tail.as_str(), |(current, _)| current)
    } else {
        tail.as_str()
    };
    let current = tail
        .lines()
        .rev()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take(LIMIT_PROMPT_LINES)
        .find(|line| {
            !line.is_empty()
                && !matches!(*line, "›" | "❯" | "? for shortcuts")
                && !(line.contains("% left") && line.contains(" · "))
        });
    let mut fenced = false;
    let mut current_fenced = false;
    for line in tail.lines() {
        let line = line.trim();
        if line.starts_with("```") || line.starts_with("~~~") {
            fenced = !fenced;
        }
        if Some(line) == current {
            current_fenced = fenced;
        }
    }
    if !current_fenced
        && harness == Harness::Codex
        && current.is_some_and(|line| {
            line.starts_with("• working (") && line.contains("esc to interrupt)")
        })
    {
        return PaneClass::Working;
    }
    if current_usage_limit(tail, harness) {
        return PaneClass::UsageLimit;
    }
    for pattern in CATALOGUE
        .iter()
        .filter(|p| p.harness == harness && p.class != PaneClass::QueuedQuestion)
    {
        if current_prompt(tail, pattern) {
            return pattern.class;
        }
    }
    let mut repeats: HashMap<String, usize> = HashMap::new();
    for line in tail.lines() {
        if WAIT_WORDS.iter().any(|w| line.contains(w)) {
            let shape: String = line
                .trim()
                .chars()
                .map(|c| if c.is_ascii_digit() { '#' } else { c })
                .collect();
            let n = repeats.entry(shape).or_insert(0);
            *n += 1;
            if *n >= WAIT_REPEATS {
                return PaneClass::WaitLoop;
            }
        }
    }
    PaneClass::None
}

#[cfg(test)]
mod tests {
    use super::*;
    use ix_trace_rs::trace;

    /// The fixture tail of each class for each harness.
    fn fixture(harness: Harness, class: PaneClass) -> String {
        let body = match (harness, class) {
            (_, PaneClass::Working) => "• Working (1s • esc to interrupt)",
            (Harness::Claude, PaneClass::Dialog) => {
                include_str!("../../fixtures/pane-tail/claude-dialog.txt")
            }
            (Harness::Codex, PaneClass::Dialog) => {
                include_str!("../../fixtures/pane-tail/codex-dialog.txt")
            }
            (Harness::Claude, PaneClass::Login) => {
                include_str!("../../fixtures/pane-tail/claude-login.txt")
            }
            (Harness::Codex, PaneClass::Login) => {
                include_str!("../../fixtures/pane-tail/codex-login.txt")
            }
            (Harness::Claude, PaneClass::UsageLimit) => {
                include_str!("../../fixtures/pane-tail/claude-usage-limit.txt")
            }
            (Harness::Codex, PaneClass::UsageLimit) => {
                include_str!("../../fixtures/pane-tail/codex-approaching-limit.txt")
            }
            (Harness::Claude, PaneClass::QueuedQuestion) => {
                include_str!("../../fixtures/pane-tail/claude-queued-question.txt")
            }
            (Harness::Codex, PaneClass::QueuedQuestion) => {
                include_str!("../../fixtures/pane-tail/codex-queued-question.txt")
            }
            (_, PaneClass::WaitLoop) => {
                "sleep 30 # wait for ci\nsleep 30 # wait for ci\nsleep 30 # wait for ci"
            }
            (_, _) => "compiling relay-core v0.3.4\nfinished dev profile",
        };
        format!("earlier output\n{body}\n")
    }

    #[trace("FR-069-AC-7")]
    #[test]
    fn tc_069_07_each_fixture_classifies_to_its_class_for_both_harnesses() {
        for harness in Harness::ALL {
            for class in PaneClass::ALL {
                assert_eq!(
                    classify(&fixture(harness, class), harness),
                    if class == PaneClass::QueuedQuestion
                        || (class == PaneClass::Working && harness != Harness::Codex)
                    {
                        PaneClass::None
                    } else {
                        class
                    },
                    "{harness:?} {class:?}"
                );
            }
        }
    }

    #[trace("FR-069-AC-7")]
    #[test]
    fn tc_069_07_a_tail_over_the_bound_is_read_only_to_the_bound() {
        // A dialog marker beyond 80 lines, then plain output: not seen.
        let mut text = String::from("Do you want to proceed?\n");
        for i in 0..TAIL_LINES {
            text.push_str(&format!("line {i}\n"));
        }
        assert_eq!(classify(&text, Harness::Claude), PaneClass::None);
        // Beyond 16 KiB inside the last 80 lines: not seen either.
        let long = "x".repeat(TAIL_BYTES);
        let text = format!("Do you want to proceed?\n{long}\nlast\n");
        assert_eq!(classify(&text, Harness::Claude), PaneClass::None);
        assert!(bound_tail(&text).len() <= TAIL_BYTES);
        // Inside the bound it is seen.
        let text = format!("{long}\nDo you want to proceed?\n❯ 1. Yes\n  2. No\n");
        assert_eq!(classify(&text, Harness::Claude), PaneClass::Dialog);
        // A multi-byte character at the cut does not panic.
        let wide = "é".repeat(TAIL_BYTES);
        assert!(bound_tail(&wide).len() <= TAIL_BYTES);
    }

    #[trace("FR-069-AC-23")]
    #[test]
    fn usage_limit_requires_a_current_harness_prompt() {
        let codex = include_str!("../../fixtures/pane-tail/codex-approaching-limit.txt");
        let exhausted = include_str!("../../fixtures/pane-tail/codex-usage-limit.txt");
        let claude = include_str!("../../fixtures/pane-tail/claude-usage-limit.txt");
        for (harness, fixture) in [
            (Harness::Codex, codex),
            (Harness::Codex, exhausted),
            (Harness::Claude, claude),
        ] {
            assert_eq!(classify(fixture, harness), PaneClass::UsageLimit);
            for suffix in [
                "test limit_notice ... ok\n",
                "test suite ... ok\n".repeat(30).as_str(),
                "• Working (1s • esc to interrupt)\n",
            ] {
                assert_ne!(
                    classify(&format!("{fixture}{suffix}"), harness),
                    PaneClass::UsageLimit,
                    "later output must clear {harness:?}: {suffix}"
                );
            }
            assert_ne!(
                classify(&format!("```text\n{fixture}```\n"), harness),
                PaneClass::UsageLimit
            );
            let quoted = fixture
                .lines()
                .map(|line| format!("> {line}\n"))
                .collect::<String>();
            assert_ne!(classify(&quoted, harness), PaneClass::UsageLimit);
            for other in Harness::ALL {
                if other != harness {
                    assert_ne!(classify(fixture, other), PaneClass::UsageLimit);
                }
            }
        }
        let selected_second = codex.replace("› 1.", "  1.").replace("  2.", "› 2.");
        assert_eq!(
            classify(&selected_second, Harness::Codex),
            PaneClass::UsageLimit
        );
        for harness in Harness::ALL {
            for text in [
                "test says usage limit reached: expected false\n",
                "usage limit reached in unit test; resets mock timer\n",
                "You've hit your limit · resets 4am (UTC)\n",
                "let message = \"You've hit your limit · resets 4am\";\n",
                "try again at 4am\n",
                "Approaching rate limits\nSwitch to a different model?\n",
            ] {
                assert_ne!(classify(text, harness), PaneClass::UsageLimit);
            }
        }
        let old = format!("{codex}{}", "\n❯\n".repeat(8));
        assert_ne!(classify(&old, Harness::Codex), PaneClass::UsageLimit);
    }

    #[trace("FR-069-AC-23")]
    #[test]
    fn every_prompt_requires_current_unquoted_footer() {
        for harness in Harness::ALL {
            for class in [PaneClass::Dialog, PaneClass::Login] {
                let prompt = fixture(harness, class);
                assert_eq!(classify(&prompt, harness), class);
                for text in [
                    format!("{prompt}test codegen ... ok\n"),
                    format!("{prompt}{}", "test codegen ... ok\n".repeat(30)),
                    format!("```text\n{prompt}```\n"),
                    prompt.lines().map(|line| format!("> {line}\n")).collect(),
                    format!("test says {}", prompt.lines().nth(1).unwrap()),
                ] {
                    assert_eq!(
                        classify(&text, harness),
                        PaneClass::None,
                        "{harness:?}/{class:?}: {text}"
                    );
                }
            }
        }
    }

    #[trace("FR-069-AC-12")]
    #[test]
    fn tc_069_12_every_class_has_a_reason_and_every_reason_is_reachable() {
        for class in PaneClass::ALL {
            match class {
                PaneClass::None | PaneClass::Working => assert_eq!(class.reason(), None),
                other => assert!(other.reason().is_some(), "{other:?} has no reason"),
            }
        }
        let from_classes: Vec<_> = PaneClass::ALL.iter().filter_map(|c| c.reason()).collect();
        for reason in BlockedReason::ALL {
            let hook_cause = matches!(reason, BlockedReason::Permission | BlockedReason::Question);
            assert!(
                hook_cause || from_classes.contains(&reason),
                "{} is neither a class nor a hook cause",
                reason.name()
            );
        }
    }

    #[test]
    fn the_catalogue_has_an_entry_for_every_pattern_class_and_harness() {
        for harness in Harness::ALL {
            for class in [
                PaneClass::Dialog,
                PaneClass::Login,
                PaneClass::QueuedQuestion,
            ] {
                assert!(
                    CATALOGUE
                        .iter()
                        .any(|p| p.harness == harness && p.class == class),
                    "{harness:?} {class:?}"
                );
            }
        }
        assert_eq!(Harness::from_kind("codex"), Harness::Codex);
        assert_eq!(Harness::from_kind("claude"), Harness::Claude);
    }
}

#[cfg(test)]
mod working_tests {
    use super::*;
    use ix_trace_rs::trace;

    #[test]
    #[trace("FR-069-AC-23")]
    fn working_footer_outranks_queued_input_and_never_reads_it_as_a_prompt() {
        let tail = include_str!("../../fixtures/pane-tail/codex-working-queued.txt");
        assert_eq!(classify(tail, Harness::Codex), PaneClass::Working);
        assert_eq!(
            classify("Queued follow-up inputs\n", Harness::Codex),
            PaneClass::None
        );
        let later = format!("{tail}\nNot signed in\n›\n");
        assert_eq!(classify(&later, Harness::Codex), PaneClass::Login);
        for quoted in [
            "```text\n• Working (1s • esc to interrupt)\n",
            "~~~text\n• Working (1s • esc to interrupt)\n",
            "> • Working (1s • esc to interrupt)\n",
        ] {
            assert_eq!(classify(quoted, Harness::Codex), PaneClass::None);
        }
    }
}
