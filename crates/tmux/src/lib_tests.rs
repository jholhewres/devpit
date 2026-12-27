//! The server's tests, kept beside it.

use super::*;

#[test]
fn session_names_are_safe_for_tmux() {
    assert_eq!(Server::session_name("prj_01HXYZ"), "devpit_prj_01HXYZ");
    assert_eq!(
        Server::session_name("prj/weird:name"),
        "devpit_prj_weird_name"
    );
    assert!(Server::session_name("x").starts_with("devpit_"));
}

/// A program that exits zero, wherever this system keeps it.
///
/// `/bin/true` is Linux's; macOS ships it as `/usr/bin/true` and has no
/// `/bin/true` at all, which is how this test failed a release on a Mac while
/// saying nothing about tmux.
#[cfg(unix)]
fn a_program_that_exits_zero() -> std::path::PathBuf {
    ["/bin/true", "/usr/bin/true"]
        .iter()
        .map(std::path::PathBuf::from)
        .find(|path| path.exists())
        .expect("no `true` on this system")
}

/// Windows has no `true`: a script that exits zero stands in.
#[cfg(windows)]
fn a_program_that_exits_zero() -> std::path::PathBuf {
    let path = std::env::temp_dir().join("devpit-exits-zero.cmd");
    std::fs::write(&path, "@exit /b 0\r\n").expect("write the stand-in");
    path
}

/// psmux has no grouped sessions: a pane attaches to the project's own
/// session, at its window, on the same server every other verb talks to.
#[cfg(windows)]
#[test]
fn a_pane_attaches_to_the_project_session_at_its_window() {
    let server = Server::new(PathBuf::from(r"C:\devpit\tmux.sock"));
    let argv = server.attach_argv("devpit_prj", "leaf_a");
    // The tmux found on PATH, named whole: a pty is started with Windows'
    // own environment for the user, where devpit's bundled one is not.
    assert_eq!(argv[0], crate::naming::program());
    // `-u` on Unix: UTF-8 even when the app was opened with no locale.
    let rest = if cfg!(unix) {
        assert_eq!(argv[1], "-u");
        &argv[2..]
    } else {
        &argv[1..]
    };
    assert_eq!(
        rest,
        [
            "-S",
            r"C:\devpit\tmux.sock",
            "attach-session",
            "-t",
            "devpit_prj:leaf_a"
        ]
    );
}

#[test]
fn availability_follows_the_program_exit() {
    assert!(Server::available_at(&a_program_that_exits_zero()));
    assert!(!Server::available_at(Path::new(
        "/path/that/does/not/contain/tmux"
    )));
}

#[test]
fn a_session_survives_and_echoes_through_send_keys() {
    if !Server::available() {
        eprintln!("skip: tmux not on PATH");
        return;
    }

    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("tmux.sock");
    let server = Server::scratch(socket);
    let session = "devpit_test_session";
    let window = "leaf_test";

    server
        .ensure_session(session, window, dir.path())
        .expect("ensure");
    server
        .ensure_session(session, window, dir.path())
        .expect("ensure again");

    let windows = server.list_windows(session).expect("list");
    assert!(
        windows.iter().any(|name| name == window),
        "missing window: {windows:?}"
    );

    let target = Server::target(session, window);
    server
        .send_keys(&target, "echo devpit-tmux-ok")
        .expect("send");

    // Asked until it is there: a shell that starts slowly — PowerShell takes
    // seconds — is not a shell that did not echo.
    let mut shot = String::new();
    for _ in 0..100 {
        shot = server.capture_pane(&target).expect("capture");
        if shot.contains("devpit-tmux-ok") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    assert!(
        shot.contains("devpit-tmux-ok"),
        "capture missed the echo: {shot:?}"
    );

    server
        .new_window(session, "leaf_two", dir.path())
        .expect("split window");
    let windows = server.list_windows(session).expect("list after split");
    assert!(windows.iter().any(|name| name == "leaf_two"));

    server.kill_server().expect("kill");
}

#[test]
fn a_window_with_no_shell_configured_is_started_as_tmux_always_did() {
    let server = Server::new(PathBuf::from("/tmp/s.sock"));
    /* Only the pane's name. A person who types `claude` into an unwrapped
    shell has to be as visible as one who picks it from the menu, and the
    environment is the only thing that reaches the agent's own hooks. */
    assert_eq!(
        server.shell_args("leaf_one"),
        ["-e", "DEVPIT_PANE=leaf_one", "-e", "COLORTERM=truecolor"]
    );
}

#[test]
fn a_wrapped_shell_rides_in_after_the_double_dash() {
    /* `--` is what stops tmux reading the shell's own flags as its own. */
    let server = Server::new(PathBuf::from("/tmp/s.sock")).with_shell(Shell {
        program: "/bin/bash".to_owned(),
        args: vec!["--rcfile".to_owned(), "/w/bash/rcfile".to_owned()],
        env: vec![("DEVPIT_SHELL_FEATURES".to_owned(), "marks".to_owned())],
    });
    assert_eq!(
        server.shell_args("leaf_one"),
        [
            "-e",
            "DEVPIT_PANE=leaf_one",
            "-e",
            "COLORTERM=truecolor",
            "-e",
            "DEVPIT_SHELL_FEATURES=marks",
            "--",
            "/bin/bash",
            "--rcfile",
            "/w/bash/rcfile",
        ]
    );
}

#[test]
fn a_pane_reports_its_window_its_terminal_and_its_program() {
    let seen = parse_running("leaf_a /dev/pts/8 zsh\nleaf_b /dev/pts/9 node\n");
    assert_eq!(seen[0].leaf_id, "leaf_a");
    assert_eq!(seen[0].tty, "/dev/pts/8");
    assert_eq!(seen[0].command, "zsh");
    assert_eq!(seen[1].leaf_id, "leaf_b");
    assert_eq!(seen[1].command, "node");
}

#[test]
fn a_line_it_cannot_read_is_dropped_rather_than_guessed_at() {
    /* tmux prints one line per pane and a session with none prints nothing;
    neither is an error worth failing the whole list over. */
    assert!(parse_running("\n  \nleaf_a\nleaf_b /dev/pts/1\n").is_empty());
}

/*
 * Which profile devpit started in a pane.
 *
 * `glm` and `claude2` are the same binary run with the same arguments; they
 * differ in environment alone. Nothing outside the process can tell them
 * apart without reading its environ, which is where its token lives. So the
 * answer is recorded at the moment devpit starts one — in tmux, because tmux
 * is what outlives the app.
 */

#[test]
fn a_pane_devpit_did_not_start_has_no_profile() {
    // tmux prints nothing at all for an unset user option, so the line is one
    // field shorter rather than malformed.
    let rows = crate::shell::parse_running("w1 /dev/pts/3 zsh");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].profile, "");
}

#[test]
fn a_pane_devpit_started_carries_the_profile_id() {
    let rows = crate::shell::parse_running("w1 /dev/pts/3 node 01JGLM");
    assert_eq!(rows[0].profile, "01JGLM");
    assert_eq!(rows[0].command, "node", "the rest still parses");
}

#[test]
fn the_format_asks_tmux_for_the_option() {
    // The parser and the format have to agree, and they are written apart.
    assert!(crate::shell::RUNNING_FORMAT.contains("@devpit_profile"));
}

#[test]
fn one_listing_says_session_pane_window_terminal_program_and_profile() {
    let rows = crate::shell::parse_snapshot(
        "devpit_p1\t%3\tleaf_a\t/dev/pts/8\tWeb Content\t01JGLM\t1798411182\ndevpit_p1\t%4\tleaf_b\t/dev/pts/9\tzsh\t\n",
    );
    assert_eq!(rows.len(), 2);
    assert_eq!(
        (rows[0].session.as_str(), rows[0].pane_id.as_str()),
        ("devpit_p1", "%3")
    );
    assert_eq!(
        rows[0].running.command, "Web Content",
        "a space does not shift the fields"
    );
    assert_eq!(rows[0].running.profile, "01JGLM");
    assert_eq!(
        (
            rows[1].running.leaf_id.as_str(),
            rows[1].running.profile.as_str()
        ),
        ("leaf_b", "")
    );
    assert_eq!(
        (rows[0].activity, rows[1].activity),
        (Some(1_798_411_182), None)
    );
}

#[test]
fn a_snapshot_row_missing_a_field_is_dropped() {
    assert!(crate::shell::parse_snapshot("devpit_p1\t%3\t\t/dev/pts/8\tzsh\n\n").is_empty());
}

#[cfg(unix)]
#[test]
fn one_spawn_lists_every_pane_of_every_session() {
    if !Server::available() {
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let server = Server::scratch(dir.path().join("tmux.sock"));
    assert!(!server.socket_exists(), "no server yet");
    server
        .ensure_session("devpit_one", "leaf_x", dir.path())
        .expect("one");
    server
        .ensure_session("devpit_two", "leaf_y", dir.path())
        .expect("two");
    let rows = server.snapshot().expect("snapshot");
    let _ = server.kill_server();
    let seen: Vec<(&str, &str)> = rows
        .iter()
        .map(|row| (row.session.as_str(), row.running.leaf_id.as_str()))
        .collect();
    assert!(seen.contains(&("devpit_one", "leaf_x")), "{seen:?}");
    assert!(seen.contains(&("devpit_two", "leaf_y")), "{seen:?}");
    assert!(rows.iter().all(|row| row.pane_id.starts_with('%')));
    assert!(rows.iter().all(|row| row.activity.is_some()), "{rows:?}");
}

/// A window is started with the variables it was given, one `-e` each, and
/// with none when it was given none.
#[test]
fn a_window_is_given_its_variables() {
    let plain = Server::new(std::path::PathBuf::from("/nowhere.sock"));
    assert!(plain.window_env_args().is_empty());
    let given = plain.with_window_env(vec![("CARGO_TARGET_DIR".to_owned(), "/cache/t".to_owned())]);
    assert_eq!(given.window_env_args(), ["-e", "CARGO_TARGET_DIR=/cache/t"]);
}

/// A server that takes the connection and never answers, as one buried under
/// panes that flood does: a command gives up on it rather than holding its
/// thread for good.
#[cfg(unix)]
#[test]
fn a_server_that_never_answers_is_given_up_on() {
    if !Server::available() {
        eprintln!("skip: tmux not on PATH");
        return;
    }
    let dir = tempfile::tempdir().expect("tempdir");
    let socket = dir.path().join("tmux.sock");
    let _deaf = std::os::unix::net::UnixListener::bind(&socket).expect("bind");
    let mut server = Server::new(socket);
    server.patience = std::time::Duration::from_millis(300);

    // On a thread of its own, so a regression fails here instead of hanging.
    let (said, heard) = std::sync::mpsc::channel();
    std::thread::spawn(move || said.send(server.running("devpit_x")).ok());
    let answer = heard
        .recv_timeout(std::time::Duration::from_secs(10))
        .expect("the command was still waiting on the server");
    assert!(
        matches!(answer, Err(TmuxError::Unanswered { .. })),
        "{answer:?}"
    );
}
