//! The models a CLI says it offers, asked without a turn: nothing is sent to
//! a model and nothing is spent. A table kept here goes stale at every launch.

use std::collections::HashSet;
use std::io::Write;
use std::path::Path;
use std::process::{ChildStdin, Stdio};
use std::sync::mpsc;
use std::time::{Duration, Instant};

use devpit_rpc::OfferedModel;
use serde_json::{json, Value};

use crate::running::Runner;

/// More than any CLI lists; the answer comes from outside.
const MOST_MODELS: usize = 100;
/// How long the CLI gets to leave on its own once its stdin closes.
const GRACE: Duration = Duration::from_secs(2);
const WIDE: &str = "[1m]";

/// What `driver`'s CLI offers the account `runner` runs as; nothing when it
/// has no such question, or did not answer within `wait`.
pub fn ask(driver: &str, runner: &Runner, cwd: &Path, wait: Duration) -> Option<Vec<OfferedModel>> {
    let (argv, hello): (Vec<&str>, Value) = match driver {
        "claude" => (
            vec![
                "-p",
                "--input-format",
                "stream-json",
                "--output-format",
                "stream-json",
                "--verbose",
                "--strict-mcp-config",
                "--no-session-persistence",
                // The person's hooks are for their sessions, and this is none.
                "--settings",
                r#"{"disableAllHooks":true}"#,
            ],
            json!({ "type": "control_request", "request_id": "models", "request": { "subtype": "initialize" } }),
        ),
        "codex" => (
            vec!["app-server"],
            json!({ "id": 1, "method": "initialize", "params": {
                "clientInfo": { "name": "devpit", "title": "devpit", "version": env!("CARGO_PKG_VERSION") },
                "capabilities": { "experimentalApi": false, "requestAttestation": false },
            } }),
        ),
        _ => return None,
    };
    let argv: Vec<String> = argv.into_iter().map(str::to_owned).collect();
    let mut child = devpit_pty::host_env::command(&runner.program)
        .args(runner.argv(&argv))
        .current_dir(cwd)
        .envs(runner.env.iter().map(|(name, value)| (name, value)))
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let found = match (child.stdin.take(), child.stdout.take()) {
        (Some(stdin), Some(stdout)) => {
            let (tell, told) = mpsc::channel();
            std::thread::spawn(move || {
                for line in crate::bounded_lines::bounded_lines(stdout).0 {
                    if tell.send(line).is_err() {
                        break;
                    }
                }
            });
            conversation(stdin, &told, &hello, wait)
        }
        _ => None,
    };
    let closing = Instant::now();
    while matches!(child.try_wait(), Ok(None)) && closing.elapsed() < GRACE {
        std::thread::sleep(Duration::from_millis(20));
    }
    let _ = child.kill();
    let _ = child.wait();
    found.filter(|models| !models.is_empty())
}

/// Says hello and reads until the list comes; stdin closes on the way out,
/// which is how both CLIs are told to leave.
fn conversation(
    mut stdin: ChildStdin,
    told: &mpsc::Receiver<String>,
    hello: &Value,
    wait: Duration,
) -> Option<Vec<OfferedModel>> {
    let deadline = Instant::now() + wait;
    writeln!(stdin, "{hello}").ok()?;
    loop {
        let left = deadline.checked_duration_since(Instant::now())?;
        let Ok(said) = serde_json::from_str::<Value>(&told.recv_timeout(left).ok()?) else {
            continue;
        };
        if said["type"] == "control_response" {
            return Some(claude_models(&said["response"]["response"]["models"]));
        }
        if said["id"] == 1 {
            writeln!(stdin, "{}", json!({ "method": "initialized" })).ok()?;
            let list = json!({ "id": 2, "method": "model/list", "params": {} });
            writeln!(stdin, "{list}").ok()?;
        } else if said["id"] == 2 {
            return Some(codex_models(&said["result"]["data"]));
        }
    }
}

fn words(list: &Value, of: impl Fn(&Value) -> Option<&str>) -> Vec<String> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter_map(|one| of(one).map(str::to_owned))
        .collect()
}

/// Claude Code's own list: each alias with the model it runs on this account.
pub(crate) fn claude_models(list: &Value) -> Vec<OfferedModel> {
    let mut all: Vec<OfferedModel> = list
        .as_array()
        .into_iter()
        .flatten()
        .take(MOST_MODELS)
        .filter_map(|one| {
            let id = one["value"].as_str()?;
            Some(OfferedModel {
                id: id.to_owned(),
                name: one["displayName"].as_str().unwrap_or(id).to_owned(),
                unavailable: None,
                resolved: one["resolvedModel"].as_str().map(str::to_owned),
                efforts: words(&one["supportedEffortLevels"], Value::as_str),
            })
        })
        .collect();
    // An account that lists only `opus[1m]` still takes `opus`.
    let known: HashSet<String> = all.iter().map(|one| one.id.clone()).collect();
    let bare: Vec<OfferedModel> = all
        .iter()
        .filter_map(|one| {
            let id = one.id.strip_suffix(WIDE)?;
            let resolved = one.resolved.as_deref();
            (!known.contains(id)).then(|| OfferedModel {
                id: id.to_owned(),
                resolved: resolved.map(|to| to.strip_suffix(WIDE).unwrap_or(to).to_owned()),
                ..one.clone()
            })
        })
        .collect();
    all.extend(bare);
    all
}

/// Codex's list, without what it hides. Nothing is said of `default`: the
/// account's own config may name another model than the list's.
pub(crate) fn codex_models(list: &Value) -> Vec<OfferedModel> {
    list.as_array()
        .into_iter()
        .flatten()
        .filter(|one| one["hidden"] != true)
        .take(MOST_MODELS)
        .filter_map(|one| {
            let id = one["id"].as_str()?;
            Some(OfferedModel {
                id: id.to_owned(),
                name: one["displayName"].as_str().unwrap_or(id).to_owned(),
                unavailable: None,
                resolved: None,
                efforts: words(&one["supportedReasoningEfforts"], |level| {
                    level["reasoningEffort"].as_str()
                }),
            })
        })
        .collect()
}

#[cfg(test)]
#[path = "offering_tests.rs"]
mod tests;
