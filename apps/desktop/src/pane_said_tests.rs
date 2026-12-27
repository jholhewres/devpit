use super::*;

#[test]
fn a_pane_whose_agent_works_is_not_read() {
    let mut states = PaneStates::default();
    states.heard("leaf_a", Doing::Working);
    assert!(!states.should_look("leaf_a", Instant::now()));
}

#[test]
fn a_pane_whose_agent_waits_is_read_every_time() {
    let mut states = PaneStates::default();
    states.heard("leaf_a", Doing::Waiting);
    assert!(states.should_look("leaf_a", Instant::now()));
    assert!(states.should_look("leaf_a", Instant::now()));
    states.heard("leaf_a", Doing::Working);
    assert!(
        !states.should_look("leaf_a", Instant::now()),
        "answered, so read no more"
    );
}

#[test]
fn a_pane_never_heard_from_is_read_again_while_it_shows_a_prompt() {
    let mut states = PaneStates::default();
    let now = Instant::now();
    assert!(
        states.should_look("leaf_old", now),
        "a pane alive from before the app"
    );
    states.read("leaf_old", true, now);
    assert!(states.should_look("leaf_old", now), "still on its prompt");
    states.read("leaf_old", false, now);
    assert!(!states.should_look("leaf_old", now), "read a moment ago");
}

#[test]
fn a_question_asked_after_a_silent_pane_was_read_is_still_found() {
    let mut states = PaneStates::default();
    let read = Instant::now();
    states.read("leaf_old", false, read);
    assert!(states.should_look("leaf_old", read + LOOK_AGAIN));
    states.heard("leaf_old", Doing::Working);
    assert!(
        !states.should_look("leaf_old", read + LOOK_AGAIN),
        "its hooks speak for it from now on"
    );
}
