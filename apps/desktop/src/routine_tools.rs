//! The tools a routine's turn runs with: two read-only `gh` commands and
//! the one card claim — and nothing else, on every layer that can refuse.
//! One thing gets past the prompt: Claude Code runs a read-only command
//! inside a folder the turn was given without asking (`ls`, `cat`),
//! whatever the permission mode — measured on 2.1.337. So the turn is given
//! its own folder alone, the orchestrator's, and none of the projects': it
//! reads that one, and writes and reaches nothing.
//!
//! The CLI is started confined (`talk_args`): the shell its only built-in
//! tool, none of the person's settings files — so no allow rule of theirs
//! answers first — no MCP server but devpit's, which lists the routine the
//! claim alone, and no permission mode, so every call reaches the prompt.
//! That prompt is answered here rather than put to the person, because
//! nobody is watching a routine. The `gh` that runs is the machine's own,
//! already signed in: no token is read or passed to reach it, and the
//! arguments that reach it carry none of the shell.

use std::sync::Arc;

use devpit_agentapi::origin::{ORIGIN_ENV, ROUTINE};
use devpit_agentcli::control::{Asker, Control, Prompt};
use serde_json::{json, Value};

/// The CLI's own tools a routine's turn is offered: the shell alone, whose
/// every call is held to [`shell_runs`] on the prompt. `--tools` takes
/// built-in names only — measured on 2.1.337, `Bash(gh pr list:*)` there
/// offers no built-in tool at all.
pub(crate) const OFFERED: [&str; 1] = ["Bash"];

/// The claim, the only write a routine's turn makes, by the name its
/// prompt arrives with: devpit's MCP lists the routine nothing else.
pub(crate) const CLAIM: &str = "mcp__devpit__devpit_claim_pull_request";

/// What a refusal says: the routine's whole allowance, so the model can
/// read why and stay inside it.
const REFUSED: &str =
    "a routine's turn only lists and views pull requests with gh, and claims one as a card";

/// Whether `env` carries a routine's origin: the one fact both halves of
/// the wiring hang on, read the way the resident key and the agent API
/// read it.
fn routine(env: &[(String, String)]) -> bool {
    env.iter()
        .any(|(key, value)| key == ORIGIN_ENV && value == ROUTINE)
}

/// The only built-in tools the turn is offered, when its environment
/// carries a routine's origin — which also confines it: a person's turn
/// names none, and is offered them all.
pub(crate) fn for_origin(env: &[(String, String)]) -> &'static [&'static str] {
    match routine(env) {
        true => &OFFERED,
        false => &[],
    }
}

/// Whether the routine's shell may run `command`: `gh pr list` or
/// `gh pr view`, by name and subcommand, each flag one this module names
/// with a value of the shape it takes, and nothing of the shell's.
///
/// Every word is held to a charset with no quote, `$`, backtick, `;`, `|`,
/// `&`, redirection, glob, tilde or line break, so the words the shell
/// splits are the words read here. Of `gh`'s own flags, those that run
/// something or reach elsewhere are absent — `--jq` and `--template`
/// evaluate an expression, and `env` reads the environment, tokens and
/// all; `--web` opens a browser — and `--repo` names a repository on
/// github.com only.
pub(crate) fn shell_runs(command: &str) -> bool {
    let words: Vec<&str> = command.split_whitespace().collect();
    if command.contains(['\n', '\r']) || !words.iter().all(|word| plain(word)) {
        return false;
    }
    match words.as_slice() {
        ["gh", "pr", "list", rest @ ..] => flags_hold(rest, LIST, false),
        ["gh", "pr", "view", rest @ ..] => flags_hold(rest, VIEW, true),
        _ => false,
    }
}

/// How a flag's value is read: the shape it must have, or none taken.
#[derive(Clone, Copy)]
enum Takes {
    Nothing,
    Count,
    Fields,
    Repository,
    Text,
}

/// `gh pr list`'s flags a routine may pass, long and short.
const LIST: &[(&str, &str, Takes)] = &[
    ("--state", "-s", Takes::Text),
    ("--limit", "-L", Takes::Count),
    ("--author", "-A", Takes::Text),
    ("--assignee", "-a", Takes::Text),
    ("--label", "-l", Takes::Text),
    ("--search", "-S", Takes::Text),
    ("--base", "-B", Takes::Text),
    ("--head", "-H", Takes::Text),
    ("--app", "", Takes::Text),
    ("--draft", "-d", Takes::Nothing),
    ("--json", "", Takes::Fields),
    ("--repo", "-R", Takes::Repository),
];

/// `gh pr view`'s flags a routine may pass, long and short.
const VIEW: &[(&str, &str, Takes)] = &[
    ("--comments", "-c", Takes::Nothing),
    ("--json", "", Takes::Fields),
    ("--repo", "-R", Takes::Repository),
];

/// Whether a word holds only what the shell passes through as written.
fn plain(word: &str) -> bool {
    word.chars().all(|c| {
        c.is_ascii_alphanumeric()
            || matches!(c, '-' | '_' | '.' | ',' | ':' | '/' | '=' | '@' | '+')
    })
}

/// Whether `words`, after the subcommand, are flags of `known` with values
/// of their shape and, when `target` allows it, one pull request: by
/// number or by its github.com URL.
fn flags_hold(words: &[&str], known: &[(&str, &str, Takes)], target: bool) -> bool {
    let mut words = words.iter();
    let mut targets = 0;
    while let Some(word) = words.next() {
        if !word.starts_with('-') {
            targets += 1;
            if !target || targets > 1 || !pull_request(word) {
                return false;
            }
            continue;
        }
        let (name, inline) = match word.split_once('=') {
            Some((name, value)) if name.starts_with("--") => (name, Some(value)),
            Some(_) => return false,
            None => (*word, None),
        };
        let Some(&(_, _, takes)) = known
            .iter()
            .find(|(long, short, _)| name == *long || (!short.is_empty() && name == *short))
        else {
            return false;
        };
        let held = match (takes, inline) {
            (Takes::Nothing, None) => true,
            (Takes::Nothing, Some(_)) => false,
            (takes, Some(value)) => value_holds(takes, value),
            (takes, None) => words.next().is_some_and(|value| value_holds(takes, value)),
        };
        if !held {
            return false;
        }
    }
    true
}

/// Whether `value` has the shape `takes` asks for.
fn value_holds(takes: Takes, value: &str) -> bool {
    if value.is_empty() || value.starts_with('-') {
        return false;
    }
    match takes {
        Takes::Nothing => false,
        Takes::Count => value.bytes().all(|b| b.is_ascii_digit()),
        Takes::Fields => value
            .split(',')
            .all(|field| !field.is_empty() && field.bytes().all(|b| b.is_ascii_alphabetic())),
        Takes::Repository => repository(value.strip_prefix("github.com/").unwrap_or(value)),
        Takes::Text => true,
    }
}

/// Whether `value` is `OWNER/REPO`, nothing before or after it.
fn repository(value: &str) -> bool {
    let named = |part: &str| {
        !part.is_empty()
            && !part.starts_with(['-', '.'])
            && part
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.'))
    };
    matches!(value.split_once('/'), Some((owner, name)) if named(owner) && named(name))
}

/// Whether `word` names one pull request: its number, or its URL on
/// github.com.
fn pull_request(word: &str) -> bool {
    let number = |n: &str| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit());
    if number(word) {
        return true;
    }
    let Some(path) = word.strip_prefix("https://github.com/") else {
        return false;
    };
    let mut parts = path.splitn(4, '/');
    match (parts.next(), parts.next(), parts.next(), parts.next()) {
        (Some(owner), Some(name), Some("pull"), Some(n)) => {
            repository(&format!("{owner}/{name}")) && number(n)
        }
        _ => false,
    }
}

/// Whether a permission prompt for `tool` with `input` is allowed: the two
/// `gh` reads and the claim, and nothing else — a tool the list hides,
/// called by name, is refused here all the same, because the list is an
/// offer, not a door.
pub(crate) fn allows(tool: &str, input: &Value) -> bool {
    if tool == CLAIM {
        return true;
    }
    tool == "Bash"
        && input
            .get("command")
            .and_then(Value::as_str)
            .is_some_and(shell_runs)
}

/// The answer a routine's permission prompt gets, in the CLI's own shape:
/// an allow for what the routine may do, and for anything else a denial
/// that says the routine's whole allowance.
pub(crate) fn answer_for(allowed: bool) -> Value {
    match allowed {
        true => json!({ "behavior": "allow" }),
        false => json!({ "behavior": "deny", "message": REFUSED }),
    }
}

/// The asker a routine's turn answers its prompts with, in place of the
/// one that would put them to the person: every prompt is answered here,
/// at once, and nothing is forwarded. A turn that is not a routine's keeps
/// the asker it was given.
pub(crate) fn held(env: &[(String, String)], asking: Asker) -> Asker {
    if !routine(env) {
        return asking;
    }
    Arc::new(move |prompt: Prompt, control: &Control| {
        control.answer(
            &prompt.request_id,
            answer_for(allows(&prompt.tool, &prompt.input)),
        );
        true
    })
}

#[cfg(test)]
#[path = "routine_tools_tests.rs"]
mod tests;
