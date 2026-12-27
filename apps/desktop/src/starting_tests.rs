use std::time::{Duration, Instant};

use devpit_rpc::LiveSession;

use super::{once_up, shown, Starting};

const TRUST: &str = "\
 Do you trust the files in this folder?

 /home/ana/work/interface

 ❯ 1. Yes, proceed
   2. No, exit

 Enter to confirm · Esc to exit
";

fn begun(name: &str, at: Instant) -> Starting {
    Starting {
        profile: "claude".to_owned(),
        name: name.to_owned(),
        project_id: "prj_ui".to_owned(),
        project_name: Some("interface".to_owned()),
        cwd: "/home/ana/work/interface".to_owned(),
        pane_id: "leaf_9".to_owned(),
        at,
    }
}

fn listed(name: &str) -> LiveSession {
    serde_json::from_value(serde_json::json!({
        "name": name, "pid": 1, "job": null, "status": "idle", "kind": "interactive",
        "cwd": "/w", "projectId": null, "projectName": null, "cardId": null, "since": null,
        "inDevpit": true, "waiting": null, "pane": null, "sessionId": null, "step": null,
        "draft": null, "remote": { "on": false, "url": null },
    }))
    .expect("a session")
}

/// The case that started this: a session handed to a new project stops on
/// the folder's trust question before the CLI lists it, and the question is
/// shown where every other one is.
#[test]
fn a_session_stopped_before_it_is_listed_shows_its_question() {
    let now = Instant::now();
    let mut held = vec![begun("interface-c7tf", now)];
    let rows = shown(&mut held, "claude", &[], now, |_| Some(TRUST.to_owned()));
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.name, "interface-c7tf");
    assert_eq!(row.status, "starting");
    let waiting = row.waiting.as_ref().expect("its question");
    assert!(
        waiting.question.contains("trust the files"),
        "{}",
        waiting.question
    );
    assert_eq!(waiting.options.len(), 2);
    assert_eq!(
        row.pane.as_ref().map(|pane| pane.pane_id.as_str()),
        Some("leaf_9")
    );
}

/// Nothing to show while it is only starting, and it is let go once the CLI
/// lists it, or once it has been gone too long — and another account's are
/// neither shown nor let go.
#[test]
fn a_session_is_let_go_once_listed_or_long_gone() {
    let now = Instant::now();
    let mut held = vec![begun("quiet", now)];
    assert!(shown(&mut held, "claude", &[], now, |_| Some(
        "Starting…".to_owned()
    ))
    .is_empty());
    assert_eq!(held.len(), 1, "still looked for");

    shown(&mut held, "claude", &[listed("quiet")], now, |_| {
        Some(TRUST.to_owned())
    });
    assert!(held.is_empty(), "listed by the CLI: its own row now");

    let mut held = vec![begun("old", now - Duration::from_secs(11 * 60))];
    assert!(shown(&mut held, "claude", &[], now, |_| Some(TRUST.to_owned())).is_empty());
    assert!(held.is_empty());

    let mut held = vec![begun("theirs", now)];
    assert!(shown(&mut held, "claudin", &[], now, |_| Some(TRUST.to_owned())).is_empty());
    assert_eq!(
        held.len(),
        1,
        "another account's session is not this one's to let go"
    );
}

#[test]
fn a_start_answers_once_its_session_listens_and_says_to_wait_when_it_does_not() {
    let dir = tempfile::tempdir().expect("tempdir");
    let sessions = dir.path().join("sessions");
    std::fs::create_dir_all(&sessions).expect("mkdir");
    let socket = dir.path().join("me.sock");
    let listing = serde_json::json!({ "pid": std::process::id(), "name": "api-worker",
        "status": "idle", "kind": "interactive", "cwd": "/w",
        "messagingSocketPath": socket.display().to_string() });
    std::fs::write(sessions.join("1.json"), listing.to_string()).expect("listing");
    let started = || serde_json::json!({ "name": "api-worker", "next": "" });

    // Listed, but not listening yet.
    let early = once_up(started(), std::slice::from_ref(&sessions), Duration::ZERO);
    assert_eq!(early["up"], false);
    assert!(early["next"]
        .as_str()
        .unwrap_or_default()
        .contains("devpit_sessions"));

    std::fs::write(&socket, "").expect("socket");
    let up = once_up(started(), &[sessions], Duration::from_secs(5));
    assert_eq!(up["up"], true);
    assert!(up["next"].as_str().unwrap_or_default().contains("is up"));
}

/// The launch line stays on screen when its CLI fails, and the answer goes
/// to a model: what the profile keeps secret does not go with it.
#[test]
fn a_failed_starts_tail_hides_the_profiles_secrets_even_wrapped() {
    let secrets = vec!["sk-abcdef-123456".to_owned()];
    let shown = "$ KEY='sk-abc\ndef-123456' codex\nzsh: command not found: codex";
    let said = super::masked(shown, &secrets);
    assert_eq!(
        said,
        "$ KEY='[hidden]' codex\nzsh: command not found: codex"
    );
    assert_eq!(super::masked("nothing here", &secrets), "nothing here");
}
