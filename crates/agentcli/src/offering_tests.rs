use serde_json::json;

use super::{claude_models, codex_models};

#[test]
fn an_alias_says_the_model_it_runs_and_its_efforts() {
    let models = claude_models(&json!([
        { "value": "default", "resolvedModel": "claude-opus-5-6", "displayName": "Default (recommended)" },
        { "value": "opus", "resolvedModel": "claude-opus-5-6", "displayName": "Opus 5.6",
          "supportedEffortLevels": ["low", "high"] },
        { "displayName": "no value, no model" },
    ]));
    assert_eq!(models.len(), 2);
    assert_eq!(models[1].id, "opus");
    assert_eq!(models[1].resolved.as_deref(), Some("claude-opus-5-6"));
    assert_eq!(models[1].efforts, ["low", "high"]);
}

#[test]
fn an_alias_listed_only_with_the_wide_window_is_known_without_it() {
    let models = claude_models(&json!([
        { "value": "opus[1m]", "resolvedModel": "glm-5.3[1m]", "displayName": "Opus (1M context)" },
    ]));
    let bare = models.iter().find(|one| one.id == "opus").expect("opus");
    assert_eq!(bare.resolved.as_deref(), Some("glm-5.3"));
}

#[test]
fn codex_lists_what_it_does_not_hide_with_each_models_own_efforts() {
    let models = codex_models(&json!([
        { "id": "gpt-a", "displayName": "GPT-A", "hidden": false,
          "supportedReasoningEfforts": [{ "reasoningEffort": "low" }, { "reasoningEffort": "ultra" }] },
        { "id": "gpt-b", "displayName": "GPT-B", "hidden": true },
    ]));
    assert_eq!(models.len(), 1);
    assert_eq!(models[0].name, "GPT-A");
    assert_eq!(models[0].efforts, ["low", "ultra"]);
}

/// A stand-in CLI over the real pipes: asked, it answers, and is gone after.
#[cfg(unix)]
#[test]
fn a_cli_is_asked_without_a_turn_and_one_that_never_answers_is_let_go() {
    use std::os::unix::fs::PermissionsExt;
    use std::time::{Duration, Instant};

    let dir = tempfile::tempdir().expect("tempdir");
    let cli = |name: &str, body: &str| {
        let path = dir.path().join(name);
        std::fs::write(&path, format!("#!/bin/sh\n{body}\n")).expect("write");
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755)).expect("mode");
        crate::running::Runner {
            program: path.to_string_lossy().into_owned(),
            args: Vec::new(),
            env: Vec::new(),
        }
    };
    let answering = cli(
        "answering",
        r#"read hello
case "$hello" in *initialize*) echo '{"type":"control_response","response":{"response":{"models":[{"value":"opus","displayName":"Opus 5.6","resolvedModel":"claude-opus-5-6"}]}}}';; esac
cat >/dev/null"#,
    );
    let found = super::ask("claude", &answering, dir.path(), Duration::from_secs(10));
    assert_eq!(found.expect("models")[0].id, "opus");

    let silent = cli("silent", "exec sleep 60");
    let started = Instant::now();
    let wait = Duration::from_millis(200);
    assert_eq!(super::ask("claude", &silent, dir.path(), wait), None);
    assert!(started.elapsed() < Duration::from_secs(20));
}
