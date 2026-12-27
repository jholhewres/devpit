//! What each pane's agent last said through its hooks, so the live sessions
//! read a pane's screen only when its agent says it waits on a person — or, for
//! an agent that says nothing, when the pane wrote something new.

use std::collections::HashMap;
use std::sync::Mutex;
use std::time::{Duration, Instant};

use crate::card_activity::Doing;

/// How long a pane no hook speaks for is left alone after it showed no prompt.
/// Its next question is announced by nothing, so it has to be looked for.
pub(crate) const LOOK_AGAIN: Duration = Duration::from_secs(6);

/// The last read of a pane no hook spoke for.
struct Look {
    at: Instant,
    prompt: bool,
    /// The pane's last output the read is sure to have seen, in seconds since
    /// the epoch. `None` when it wrote in the second it was read, or when its
    /// terminal keeps no such time.
    seen: Option<u64>,
}

#[derive(Default)]
pub(crate) struct PaneStates {
    heard: HashMap<String, Doing>,
    /// Panes no hook spoke for, alive from before the app or an agent with
    /// none.
    looked: HashMap<String, Look>,
}

impl PaneStates {
    pub(crate) fn heard(&mut self, leaf: &str, doing: Doing) {
        self.heard.insert(leaf.to_owned(), doing);
    }

    /// What a read of a pane no hook spoke for showed. `activity` is its last
    /// output as listed before the read, `clock` the second the read began in.
    pub(crate) fn read(
        &mut self,
        leaf: &str,
        prompt: bool,
        at: Instant,
        activity: Option<u64>,
        clock: u64,
    ) {
        if !self.heard.contains_key(leaf) {
            let seen = activity.filter(|wrote| *wrote < clock);
            let look = Look { at, prompt, seen };
            self.looked.insert(leaf.to_owned(), look);
        }
    }

    /// What the pane's agent last said through a hook, if it ever spoke.
    pub(crate) fn heard_of(&self, leaf: &str) -> Option<Doing> {
        self.heard.get(leaf).copied()
    }

    /// Whether the screen is worth reading: the agent said it waits, or it has
    /// said nothing and was never read, was last seen on a prompt, or has
    /// written something since a read [`LOOK_AGAIN`] ago or more.
    pub(crate) fn should_look(&self, leaf: &str, now: Instant, activity: Option<u64>) -> bool {
        match self.heard.get(leaf) {
            Some(Doing::Waiting) => true,
            Some(_) => false,
            None => self.looked.get(leaf).is_none_or(|look| {
                let quiet = look.seen.is_some() && look.seen == activity;
                look.prompt || (!quiet && now.saturating_duration_since(look.at) >= LOOK_AGAIN)
            }),
        }
    }
}

fn states() -> &'static Mutex<PaneStates> {
    static STATES: std::sync::OnceLock<Mutex<PaneStates>> = std::sync::OnceLock::new();
    STATES.get_or_init(Mutex::default)
}

pub(crate) fn heard(leaf: &str, doing: Doing) {
    if let Ok(mut states) = states().lock() {
        states.heard(leaf, doing);
    }
}

pub(crate) fn read(leaf: &str, prompt: bool, activity: Option<u64>, clock: u64) {
    if let Ok(mut states) = states().lock() {
        states.read(leaf, prompt, Instant::now(), activity, clock);
    }
}

pub(crate) fn heard_of(leaf: &str) -> Option<Doing> {
    states().lock().ok()?.heard_of(leaf)
}

pub(crate) fn should_look(leaf: &str, activity: Option<u64>) -> bool {
    states()
        .lock()
        .is_ok_and(|states| states.should_look(leaf, Instant::now(), activity))
}

#[cfg(test)]
#[path = "pane_said_tests.rs"]
mod tests;
