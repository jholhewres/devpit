use devpit_rpc::{OfferedModel, Profile};

use super::{is_old, keep, told};

fn offer(id: &str, resolved: Option<&str>) -> OfferedModel {
    OfferedModel {
        id: id.to_owned(),
        name: id.to_owned(),
        resolved: resolved.map(str::to_owned),
        ..OfferedModel::default()
    }
}

fn profile(driver: &str) -> Profile {
    let declared = devpit_rpc::Declared {
        id: driver.to_owned(),
        label: driver.to_owned(),
        base: driver.to_owned(),
        command: String::new(),
        args: Vec::new(),
        models: Vec::new(),
        env: Vec::new(),
    };
    let base = |id: &str| crate::agent_profiles::base_of(id);
    devpit_agentcli::profile::profiles(&[declared], base, &std::collections::HashSet::new())
        .into_iter()
        .next()
        .expect("a profile")
}

#[test]
fn claude_keeps_its_aliases_and_learns_what_they_run() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut claude = profile("claude");
    let aliases = claude.models.clone();
    keep(
        home.path(),
        "claude",
        &[
            offer("opus", Some("claude-opus-5-6")),
            offer("claude-opus-5", None),
        ],
    );
    told(home.path(), &mut claude);
    assert_eq!(claude.models, aliases);
    assert_eq!(
        claude.offered[0].resolved.as_deref(),
        Some("claude-opus-5-6")
    );
}

#[test]
fn codex_offers_the_models_it_listed_after_its_default() {
    let home = tempfile::tempdir().expect("tempdir");
    let mut codex = profile("codex");
    told(home.path(), &mut codex);
    assert_eq!(codex.models, ["default"], "nothing said yet");
    keep(home.path(), "codex", &[offer("gpt-a", None)]);
    told(home.path(), &mut codex);
    assert_eq!(codex.models, ["default", "gpt-a"]);
}

#[test]
fn an_answer_just_kept_is_not_asked_again() {
    let home = tempfile::tempdir().expect("tempdir");
    assert!(is_old(home.path(), "claude"));
    keep(home.path(), "claude", &[]);
    assert!(!is_old(home.path(), "claude"));
    super::forget(home.path(), "claude");
    assert!(
        is_old(home.path(), "claude"),
        "an edited profile is asked again"
    );
    keep(home.path(), "../escape", &[]);
    assert!(!home.path().join("escape.json").exists());
}
