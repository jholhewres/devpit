use super::*;
use devpit_rpc::{LayoutNode, SplitDirection};

#[test]
fn a_target_says_whether_tmux_or_the_daemon_holds_the_pane() {
    assert_eq!(
        holder("devpit_p1:leaf_a"),
        Holder::Tmux {
            session: "devpit_p1",
            window: "leaf_a"
        }
    );
    assert_eq!(
        holder(&crate::ptyd_link::target("leaf_a")),
        Holder::Ptyd(crate::ptyd_link::pane_number("leaf_a"))
    );
}

#[test]
fn a_ptyd_pane_leaves_the_wheel_to_the_window_that_holds_its_history() {
    assert!(!scroll(&crate::ptyd_link::target("leaf_a"), -3).unwrap());
}

#[test]
fn a_tmux_leaf_is_reached_by_its_names_and_a_ptyd_leaf_by_its_target() {
    let tree = LayoutNode::leaf("leaf_a", "an-older-spelling")
        .split_leaf(
            "leaf_a",
            SplitDirection::Vertical,
            LayoutNode::leaf("leaf_b", crate::ptyd_link::target("leaf_b")),
        )
        .expect("split");
    let layout = SessionLayout {
        project_id: "p1".into(),
        focused_id: "leaf_a".into(),
        tree,
    };
    let session = devpit_tmux::Server::session_name("p1");
    assert_eq!(
        target_in(&layout, "leaf_a"),
        devpit_tmux::Server::target(&session, "leaf_a")
    );
    assert_eq!(target_in(&layout, "leaf_b"), "ptyd:leaf_b");
}

#[test]
fn a_submitted_line_clears_the_line_and_screen_then_runs() {
    assert_eq!(submitted("ls -la", false), b"\x05\x15\x0cls -la\r");
    assert_eq!(
        submitted("for x in 1 2\ndo echo $x; done", true),
        b"\x05\x15\x0c\x1b[200~for x in 1 2\rdo echo $x; done\x1b[201~\r"
    );
}

#[test]
fn a_paste_is_bracketed_as_the_program_asked_or_when_unknown_when_it_is_several_lines() {
    let asked = |bracketed_paste| {
        Some(Modes {
            bracketed_paste,
            ..Modes::default()
        })
    };
    assert!(bracketing(asked(true), "one line"));
    assert!(!bracketing(asked(false), "a\nb"));
    assert!(!bracketing(None, "one line"));
    assert!(bracketing(None, "a\nb"));
    assert_eq!(pasted("one line", false, false), b"one line");
    assert_eq!(
        pasted("one line", true, true),
        b"\x1b[200~one line\x1b[201~\r"
    );
    assert_eq!(pasted("a\r\nb", true, false), b"a\rb\r");
    assert_eq!(pasted("a\r\nb", true, true), b"\x1b[200~a\rb\x1b[201~\r");
}

#[test]
fn a_paste_cannot_end_its_own_bracket() {
    assert_eq!(
        pasted("a\x1b[201~\nrm -rf ~", false, true),
        b"\x1b[200~a\rrm -rf ~\x1b[201~"
    );
}

#[test]
fn keys_are_the_bytes_a_terminal_sends_for_them_in_the_mode_it_is_in() {
    let keys = [Key::Up, Key::Down, Key::Enter, Key::Escape];
    assert_eq!(pressed(&keys, false), b"\x1b[A\x1b[B\r\x1b");
    assert_eq!(pressed(&keys, true), b"\x1bOA\x1bOB\r\x1b");
}

/// Over the real socket: what is written reaches the pane's program, with
/// no answer waited for.
#[cfg(unix)]
#[test]
fn a_line_written_to_a_ptyd_pane_runs_in_it() {
    use devpit_ptyd::frame::{self, Frame, Kind};

    let daemon = crate::ptyd_link::tests::serving();
    let home = daemon.home.path();
    let pane = 41;
    let asked = devpit_ptyd::pane::Asked {
        rows: 24,
        cols: 80,
        cwd: home.to_string_lossy().into_owned(),
        argv: vec!["/bin/sh".into()],
        env: Vec::new(),
    };
    crate::ptyd_link::spawn(home, pane, &asked).expect("spawn");
    let mut watching = crate::ptyd_link::connect(home).expect("connect");
    frame::write(&mut watching, &Frame::new(pane, Kind::Attach, Vec::new())).expect("attach");
    watching
        .set_read_timeout(Some(std::time::Duration::from_secs(5)))
        .expect("timeout");

    write_at(home, pane, &pasted("echo pane-io-$((40+2))", true, false)).expect("written");
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(10);
    let mut seen = Vec::new();
    while std::time::Instant::now() < deadline && !seen.windows(10).any(|w| w == b"pane-io-42") {
        match frame::read(&mut watching) {
            Ok(Some(one)) if matches!(one.kind(), Some(Kind::Output | Kind::Replay)) => {
                seen.extend(one.bytes)
            }
            Ok(Some(_)) => {}
            _ => break,
        }
    }
    crate::ptyd_link::kill(home, pane);
    assert!(
        seen.windows(10).any(|w| w == b"pane-io-42"),
        "{}",
        String::from_utf8_lossy(&seen)
    );
}

#[test]
fn a_typed_line_goes_as_it_is_then_enter() {
    assert_eq!(typed("claude --name x"), b"claude --name x\r");
}

/// A ptyd pane's settle: an idle shell named on consecutive looks is at its
/// prompt; anything else named is busy; nothing named is not known.
#[test]
fn a_ptyd_pane_is_ready_once_the_daemon_names_an_idle_shell_twice() {
    let quick = std::time::Duration::from_secs(2);
    let mut said = vec![None, Some("zsh"), Some("zsh")].into_iter();
    assert!(matches!(
        settled_on(
            || said.next().flatten().map(str::to_owned),
            || None,
            || None,
            quick
        ),
        Ready::Prompt
    ));
    let mut said = vec![Some("zsh"), Some("claude")].into_iter();
    assert!(matches!(
        settled_on(|| said.next().flatten().map(str::to_owned), || None, || None, quick),
        Ready::Busy(program) if program == "claude"
    ));
    assert!(matches!(
        settled_on(
            || None,
            || None,
            || None,
            std::time::Duration::from_millis(300)
        ),
        Ready::Unknown
    ));
}

/// No layout holds this leaf in the store: only the tap's places can answer.
#[cfg(unix)]
#[test]
fn a_pane_the_tap_placed_is_aimed_at_without_reading_its_layout() {
    let leaf = "leaf_placed_by_the_tap";
    if let Ok(mut fronts) = crate::ptyd_tap::tap().fronts.lock() {
        fronts.place(std::collections::HashMap::from([(
            crate::ptyd_link::pane_number(leaf),
            ("p-placed".to_owned(), leaf.to_owned()),
        )]));
    }
    assert_eq!(
        placed_target_of("p-placed", leaf).expect("placed"),
        crate::ptyd_link::target(leaf)
    );
    assert!(placed_target_of("p-elsewhere", leaf).is_err());
}

#[test]
fn a_shell_at_its_prompt_is_drawn_by_its_replay_and_not_resized_to_redraw() {
    assert!(drawn_by_its_replay(Some("zsh")));
    assert!(drawn_by_its_replay(Some("bash")));
    assert!(!drawn_by_its_replay(Some("claude")));
    assert!(!drawn_by_its_replay(Some("vim")));
    assert!(
        !drawn_by_its_replay(None),
        "a pane not heard from yet is redrawn"
    );
}

/// Only an `ssh:` target reaches a host; tmux and ptyd targets keep their
/// meaning, whatever their names hold.
#[test]
fn only_an_ssh_target_is_held_by_a_host() {
    let on_host = crate::host_panes::target("host_1", "devpit_p1__leaf_a");
    assert_eq!(holder(&on_host), Holder::Host(&on_host));
    assert_eq!(
        holder("devpit_p1:ssh"),
        Holder::Tmux {
            session: "devpit_p1",
            window: "ssh"
        }
    );
    assert!(matches!(
        holder(&crate::ptyd_link::target("leaf_a")),
        Holder::Ptyd(_)
    ));
}

/// A host's leaf is reached by the target it was stored with: its host is
/// nowhere else, while its neighbours are rebuilt as before.
#[test]
fn a_host_leaf_is_reached_by_its_stored_target() {
    let on_host = crate::host_panes::target("host_1", "devpit_p1__leaf_b");
    let tree = LayoutNode::leaf("leaf_a", "an-older-spelling")
        .split_leaf(
            "leaf_a",
            SplitDirection::Vertical,
            LayoutNode::leaf("leaf_b", on_host.clone()),
        )
        .expect("split");
    let layout = SessionLayout {
        project_id: "p1".into(),
        focused_id: "leaf_a".into(),
        tree,
    };

    assert_eq!(target_in(&layout, "leaf_b"), on_host);
    assert_eq!(
        target_in(&layout, "leaf_a"),
        devpit_tmux::Server::target(&devpit_tmux::Server::session_name("p1"), "leaf_a")
    );
}

/// A host's folder is the host's: nothing on this machine reads it as one of
/// its own.
#[test]
fn a_host_pane_has_no_folder_on_this_machine() {
    assert_eq!(
        cwd(&crate::host_panes::target("host_1", "devpit_p1__leaf_a")),
        None
    );
}

#[cfg(unix)]
#[test]
fn a_startup_question_never_receives_the_first_letter_of_the_launch() {
    use devpit_tmux::Server;

    if !Server::available() {
        eprintln!("skip: tmux not on PATH");
        return;
    }
    let dir = tempfile::tempdir().expect("home");
    let home = dir.path();
    let rc = r#"
read -k 1 'reply?Choose an option: '
print -r -- "$reply" > answer
PROMPT='ready> '
"#;
    let Some(launch) = crate::shell_launch::tests::zsh(home, rc) else {
        return;
    };
    let socket = home.join("tmux.sock");
    let _guard = Server::scratch(&socket);
    let server = Server::new(socket).with_shell(devpit_tmux::Shell {
        program: launch.program,
        args: launch.args,
        env: launch.env,
    });
    let marks = home.join("marks");
    server
        .ensure_session_piped(
            "devpit_test",
            "leaf_read",
            home,
            Some(&devpit_tmux::copy_to(&marks, false)),
        )
        .unwrap();
    let target = "devpit_test:leaf_read";
    let screen = || server.capture_pane(target).ok();
    let deadline = Instant::now() + Duration::from_secs(5);
    while !screen().unwrap().contains("Choose an option") {
        assert!(Instant::now() < deadline, "{:?}", screen());
        std::thread::sleep(Duration::from_millis(20));
    }
    let prompt = || {
        let mut segmenter = devpit_pty::blocks::Segmenter::new();
        segmenter.feed(
            &std::fs::read(&marks).unwrap_or_default(),
            1,
            |_| {},
            |_, _| {},
        );
        segmenter.prompt()
    };
    let ready = |within| {
        settled_on(
            || server.format_of(target, "#{pane_current_command}").ok(),
            prompt,
            screen,
            within,
        )
    };
    let waiting = ready(Duration::from_millis(350));
    assert!(matches!(waiting, Ready::Question));
    assert!(waiting.check().is_err());
    assert_eq!(prompt(), Some(false));
    assert!(!home.join("answer").exists());
    server.type_literal(target, "n").unwrap();
    assert!(matches!(ready(Duration::from_secs(5)), Ready::Prompt));
    assert_eq!(prompt(), Some(true));
    send_to_tmux(&server, target, "command printf '%s' intact > result").unwrap();
    let deadline = Instant::now() + Duration::from_secs(5);
    while std::fs::read_to_string(home.join("result")).as_deref().ok() != Some("intact") {
        assert!(Instant::now() < deadline, "{:?}", screen());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(std::fs::read_to_string(home.join("answer")).unwrap(), "n\n");

    send_to_tmux(&server, target, "devpit_missing_command").unwrap();
    let failed = crate::pane_sessions::pane_answer(
        serde_json::json!({"name": "missing", "kept": true}),
        || server.shell_in_front(target).ok().map(|shell| !shell),
        screen,
    );
    assert_eq!(failed["up"], false);
    assert!(
        failed["tail"]
            .as_str()
            .unwrap()
            .contains("command not found: devpit_missing_command"),
        "{failed}"
    );
}

#[test]
fn a_missing_first_letter_retries_once_before_any_brief_or_enter() {
    use std::cell::RefCell;
    let brief = format!("claude 'first\n{}'", "long line\n".repeat(800));
    for recovers in [true, false] {
        let sent = RefCell::new(Vec::<String>::new());
        let write = |s: &str| {
            sent.borrow_mut().push(s.to_owned());
            Ok(())
        };
        let result = checked_line(
            &brief,
            write,
            || {
                Some(
                    match sent.borrow().len() {
                        0 => "old claude\n$ ",
                        3 if recovers => "old claude\n$ cla\nude",
                        _ => "old claude\n$ laude",
                    }
                    .into(),
                )
            },
            || write("clear"),
            |rest| {
                write(rest)?;
                write("enter")
            },
        );
        let sent = sent.into_inner();
        assert_eq!(&sent[..3], ["claude", "clear", "claude"]);
        if recovers {
            result.unwrap();
            assert_eq!(sent[3], &brief["claude".len()..]);
            assert_eq!(sent[4], "enter");
        } else {
            assert!(result.unwrap_err().message.contains("Enter"));
            assert_eq!(sent.len(), 3);
        }
    }
}

#[test]
fn an_unmarked_update_or_compinit_question_is_not_a_prompt() {
    for line in [
        "Would you like to update? [Y/n] ",
        "Ignore insecure directories and continue [y] or abort compinit [n]? ",
    ] {
        assert!(question(line));
    }
    assert!(!question("Would you like to update? [Y/n] n\nwork % "));
}

#[test]
fn an_old_command_in_the_prompt_cannot_stand_in_for_the_echo() {
    assert!(!echoed("claude > ", "claude > laude", "claude"));
    assert!(!echoed("$ ", "$ xclaude", "claude"));
    assert!(echoed("$ ", "$ cla\nude", "claude"));
    // Suggestions listed under the line being typed.
    assert!(echoed("$ ", "$ claude\n  claude  claude-monitor", "claude"));
}

#[test]
fn a_new_terminal_on_a_shell_devpit_does_not_know_is_started_in() {
    assert!(Ready::Busy("oursh".into()).check_new().is_ok());
    assert!(Ready::Busy("oursh".into()).check().is_err());
    assert!(Ready::Busy("claude".into()).check_new().is_err());
    assert!(Ready::Question.check_new().is_err());
}

/// A `.bashrc` that ends in `exec fish` never marks a prompt: the line is
/// typed as it always was, its echo checked.
#[test]
fn startup_files_that_hand_over_to_another_shell_do_not_refuse_the_start() {
    let looked = |screen: &'static str| {
        settled_on(
            || Some("fish".to_owned()),
            || Some(false),
            || Some(screen.to_owned()),
            Duration::from_millis(300),
        )
    };
    assert!(matches!(looked("me@here ~/work> "), Ready::Unknown));
    assert!(matches!(looked("Choose an option: "), Ready::Question));
}

/// A script the startup files run is in front under its own name, and may be
/// the one asking: a new terminal is not typed into over its question.
#[test]
fn a_startup_script_that_asks_is_a_question_whatever_runs_it() {
    for front in ["bash", "python3"] {
        let ready = settled_on(
            || Some(front.to_owned()),
            || Some(false),
            || Some("Continue? ".to_owned()),
            Duration::from_millis(300),
        );
        assert!(matches!(ready, Ready::Question), "{front}");
    }
}
