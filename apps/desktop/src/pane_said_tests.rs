use super::*;

/// The second a pane wrote in, and a read begun well after it.
const WROTE: Option<u64> = Some(100);
const LATER: u64 = 200;

#[test]
fn a_pane_whose_agent_works_is_not_read() {
    let mut states = PaneStates::default();
    states.heard("leaf_a", Doing::Working);
    assert!(!states.should_look("leaf_a", Instant::now(), WROTE));
}

#[test]
fn a_pane_whose_agent_waits_is_read_every_time() {
    let mut states = PaneStates::default();
    let now = Instant::now();
    states.heard("leaf_a", Doing::Waiting);
    assert!(states.should_look("leaf_a", now, WROTE));
    assert!(states.should_look("leaf_a", now, WROTE));
    states.heard("leaf_a", Doing::Working);
    assert!(
        !states.should_look("leaf_a", now, WROTE),
        "answered, so read no more"
    );
}

#[test]
fn a_pane_never_heard_from_is_read_every_time_while_it_shows_a_prompt() {
    let mut states = PaneStates::default();
    let now = Instant::now();
    assert!(
        states.should_look("leaf_old", now, WROTE),
        "a pane alive from before the app"
    );
    states.read("leaf_old", true, now, WROTE, LATER);
    assert!(
        states.should_look("leaf_old", now, WROTE),
        "still on its prompt"
    );
    states.read("leaf_old", false, now, WROTE, LATER);
    assert!(
        !states.should_look("leaf_old", now, Some(LATER)),
        "read a moment ago"
    );
}

#[test]
fn a_silent_pane_that_wrote_nothing_since_is_left_alone() {
    let mut states = PaneStates::default();
    let read = Instant::now();
    states.read("leaf_old", false, read, WROTE, LATER);
    assert!(!states.should_look("leaf_old", read + LOOK_AGAIN * 100, WROTE));
}

#[test]
fn a_question_asked_after_a_silent_pane_was_read_is_still_found() {
    let mut states = PaneStates::default();
    let read = Instant::now();
    states.read("leaf_old", false, read, WROTE, LATER);
    assert!(states.should_look("leaf_old", read + LOOK_AGAIN, Some(LATER)));
    states.heard("leaf_old", Doing::Working);
    assert!(
        !states.should_look("leaf_old", read + LOOK_AGAIN, Some(LATER)),
        "its hooks speak for it from now on"
    );
}

/// tmux keeps the time to the second: what it wrote after the read, in that
/// same second, would look like nothing new.
#[test]
fn a_pane_that_wrote_in_the_second_it_was_read_is_read_again() {
    let mut states = PaneStates::default();
    let read = Instant::now();
    states.read("leaf_old", false, read, Some(LATER), LATER);
    assert!(states.should_look("leaf_old", read + LOOK_AGAIN, Some(LATER)));
}

#[test]
fn a_terminal_that_keeps_no_time_is_read_again() {
    let mut states = PaneStates::default();
    let read = Instant::now();
    states.read("leaf_old", false, read, None, LATER);
    assert!(states.should_look("leaf_old", read + LOOK_AGAIN, None));
}
