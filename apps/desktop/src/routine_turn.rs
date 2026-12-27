//! How a routine's turn is assembled: its prompt marked as devpit's message,
//! its origin carried by the environment, and the process that runs it held
//! to the tools it was started with.
//!
//! Apart from `chat.rs`, which is at its ceiling, though none of this is
//! `chat.rs`'s to hold: a routine's turn is not the person's, and the rules
//! that follow from that — the mark that keeps it from counting as their
//! word, the origin every process it spawns inherits, the tool list a
//! resident process must have been started with — are one subject, and they
//! live together here.

use devpit_agentapi::origin::{ORIGIN_ENV, ROUTINE};
use devpit_agentcli::head::Head;
use devpit_rpc::{RpcError, TurnFrom};

/// `prompt` as a routine's message: marked as devpit's, above the prompt,
/// because the whole of it is devpit's word — the person wrote the prompt
/// once, when they saved the routine, and nothing they scheduled counts as
/// something they said now.
pub(crate) fn marked(from: Option<&TurnFrom>, prompt: &str) -> String {
    match from {
        Some(TurnFrom::Routine { id }) => {
            let mark = devpit_agentcli::person::by_devpit(&format!(
                "the routine {id}'s turn, as the person scheduled it"
            ));
            format!("{mark}\n\n{prompt}")
        }
        _ => prompt.to_owned(),
    }
}

/// What a turn in a conversation opened as `head` says is held to: a
/// routine's conversation stays one whoever speaks in it next — the person,
/// a channel, devpit — because its session holds what the routine read, and
/// a pull request's text must never reach a turn with every tool.
pub(crate) fn origin(head: Option<&Head>, from: Option<&TurnFrom>) -> Option<TurnFrom> {
    match (head.and_then(|head| head.routine.clone()), from) {
        (Some(id), _) => Some(TurnFrom::Routine { id }),
        (None, from) => from.cloned(),
    }
}

/// `opening`, kept as a routine's when `origin` is one, written to `file`. A
/// routine's turn is refused when that cannot be kept: unmarked, the next
/// turn there would run with every tool.
pub(crate) fn opened(
    file: &std::path::Path,
    opening: &mut Head,
    origin: Option<&TurnFrom>,
) -> Result<bool, RpcError> {
    let routine = match origin {
        Some(TurnFrom::Routine { id }) => Some(id.clone()),
        _ => None,
    };
    let held = routine.is_some();
    opening.routine = routine;
    match devpit_agentcli::head::write_head(file, opening) {
        Err(err) if held => Err(RpcError::internal(err.to_string())),
        _ => Ok(held),
    }
}

/// `env` with the turn's origin in it, when the turn is a routine's: the
/// named variable, which every process the CLI spawns — a tool's command, a
/// subagent, a hook — inherits as-is, and which the agent API reads back
/// with every question. A turn that is not a routine's carries no origin at
/// all: the variable is the turn's to set or to clear, never the profile's.
pub(crate) fn with_origin(
    mut env: Vec<(String, String)>,
    from: Option<&TurnFrom>,
) -> Vec<(String, String)> {
    env.retain(|(key, _)| key != ORIGIN_ENV);
    if let Some(TurnFrom::Routine { .. }) = from {
        env.push((ORIGIN_ENV.to_owned(), ROUTINE.to_owned()));
    }
    env
}

#[cfg(test)]
#[path = "routine_turn_tests.rs"]
mod tests;
