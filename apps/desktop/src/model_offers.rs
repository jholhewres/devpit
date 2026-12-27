//! What each profile's CLI last said of its models, kept between starts and
//! asked again in the background: a menu never waits for it.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use devpit_agentcli::{offering, running};
use devpit_rpc::{OfferedModel, Profile};

/// A CLI updates itself while devpit runs, and its models with it.
const ASKED_EVERY: Duration = Duration::from_secs(6 * 60 * 60);
const ANSWERS_WITHIN: Duration = Duration::from_secs(20);

static ASKING: AtomicBool = AtomicBool::new(false);

fn file(home: &Path, profile_id: &str) -> Option<PathBuf> {
    crate::slash::plain(profile_id)
        .then(|| home.join("cli-models").join(format!("{profile_id}.json")))
}

fn kept(home: &Path, profile_id: &str) -> Vec<OfferedModel> {
    file(home, profile_id)
        .and_then(|path| std::fs::read_to_string(path).ok())
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default()
}

fn keep(home: &Path, profile_id: &str, models: &[OfferedModel]) {
    let Some(path) = file(home, profile_id) else {
        return;
    };
    if let (Some(parent), Ok(text)) = (path.parent(), serde_json::to_string(models)) {
        let _ = std::fs::create_dir_all(parent);
        let _ = std::fs::write(path, text);
    }
}

/// Lets go of a profile's answer: edited, it may run another account.
pub(crate) fn forget(home: &Path, profile_id: &str) {
    if let Some(path) = file(home, profile_id) {
        let _ = std::fs::remove_file(path);
    }
}

/// Puts what the CLI said on `profile`. Claude Code's aliases stay the list
/// and only learn what they run; Codex has no aliases, so its list is used.
pub(crate) fn told(home: &Path, profile: &mut Profile) {
    let models = kept(home, &profile.id);
    match profile.driver.as_str() {
        "claude" => profile.offered = models,
        "codex" if !models.is_empty() => crate::agent_profiles::reported(profile, models),
        _ => {}
    }
}

fn is_old(home: &Path, profile_id: &str) -> bool {
    file(home, profile_id)
        .and_then(|path| path.metadata().ok()?.modified().ok()?.elapsed().ok())
        .is_none_or(|age| age > ASKED_EVERY)
}

/// Asks, off this thread, each CLI whose answer is old; every one when `all`.
/// One round at a time.
pub(crate) fn refresh(profiles: &[Profile], all: bool) {
    let home = crate::chat::home();
    let due: Vec<Profile> = profiles
        .iter()
        .filter(|one| one.enabled && one.spawnable())
        .filter(|one| matches!(one.driver.as_str(), "claude" | "codex"))
        .filter(|one| all || is_old(&home, &one.id))
        .cloned()
        .collect();
    if due.is_empty() || ASKING.swap(true, Ordering::SeqCst) {
        return;
    }
    std::thread::spawn(move || {
        for one in &due {
            let runner = running::runner(one);
            let said = offering::ask(&one.driver, &runner, &home, ANSWERS_WITHIN);
            // One that said nothing keeps its last answer, and its turn passes.
            keep(
                &home,
                &one.id,
                &said.unwrap_or_else(|| kept(&home, &one.id)),
            );
        }
        ASKING.store(false, Ordering::SeqCst);
    });
}

#[cfg(test)]
#[path = "model_offers_tests.rs"]
mod tests;
