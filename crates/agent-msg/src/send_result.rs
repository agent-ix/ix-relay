//! Send errors retain the stage and distinguish pre-enqueue from uncertain writes.
use std::fmt;

use ix_trace_rs::implements;

use crate::BoxError;

/// Stage reached by a send; only enqueue can have written the message.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Stage {
    Configuration,
    Body,
    Connect,
    Resolve,
    Sender,
    Enqueue,
}

impl Stage {
    #[implements("FR-039-AC-5")]
    fn label(self) -> &'static str {
        match self {
            Self::Configuration => "configuration",
            Self::Body => "body validation",
            Self::Connect => "relay connection",
            Self::Resolve => "recipient resolution",
            Self::Sender => "sender enrollment",
            Self::Enqueue => "enqueue",
        }
    }
}

#[derive(Debug, thiserror::Error)]
struct Failure {
    stage: Stage,
    #[source]
    cause: BoxError,
}

impl fmt::Display for Failure {
    #[implements("FR-039-AC-5")]
    fn fmt(&self, out: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            out,
            "send failed during {}: {}; ",
            self.stage.label(),
            self.cause
        )?;
        if matches!(self.stage, Stage::Enqueue)
            && !matches!(
                self.cause.downcast_ref::<relay_core::Error>(),
                Some(relay_core::Error::DirectoryChanged | relay_core::Error::HandoffRejected(_))
            )
        {
            write!(
                out,
                "enqueue outcome unknown; the message may already be queued; no automatic retry; check agent-msg log --since 1h --json and agent-msg log --json --receipts before resending"
            )
        } else {
            write!(out, "nothing queued")
        }
    }
}

/// Wrap an error without losing its original typed cause.
#[implements("FR-039-AC-5")]
pub(crate) fn failure(stage: Stage, cause: BoxError) -> BoxError {
    Box::new(Failure { stage, cause })
}
