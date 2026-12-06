//! The one hand proved: a routine saved, paused or deleted while a turn
//! settles neither disappears nor drags the list back to what the settle
//! read, its pending run goes with its deletion, and the kept keys are
//! named nowhere but their homes and the boundary.

use std::path::{Path, PathBuf};

use devpit_core::Store;
use devpit_rpc::{Cadence, Routine, RoutineKind, TurnEnd, Warning};
use serde_json::{json, Value};

use crate::routine_delivery::landed;

use super::{routine_deleted, routine_paused, routine_saved};

/// Friday 2026-11-13, 00:00 UTC.
const FRIDAY: i64 = 1_794_528_000;
const MINUTE: i64 = 60;
/// The window's zone, as the window last said it.
const ZONE: (&str, i32) = ("America/Sao_Paulo", -180);

/// A store, and the path of its own file, for the connections the
/// interleavings open.
fn state() -> (tempfile::TempDir, Store, PathBuf) {
    let dir = tempfile::tempdir().expect("tmp");
    let db = dir.path().join("state.db");
    let store = Store::open(&db).expect("store");
    (dir, store, db)
}

/// A free prompt on an interval, as a person saves one.
fn every(minutes: u32) -> Routine {
    Routine::Prompt {
        prompt: format!("Read the CI of every open pull request, every {minutes} minutes."),
        cadence: Cadence::Interval {
            every_minutes: minutes,
        },
    }
}

/// Runs `what` from its own thread with its own connection, as the app's
/// writers run: a settle from the session bus, a save from the window.
fn elsewhere<T: Send + 'static>(
    db: &Path,
    folder: &Path,
    what: impl FnOnce(&Store, &Path) -> T + Send + 'static,
) -> std::thread::JoinHandle<T> {
    let (db, folder) = (db.to_path_buf(), folder.to_path_buf());
    std::thread::spawn(move || {
        let store = Store::open(&db).expect("store");
        what(&store, &folder)
    })
}

/// One due prompt routine with its execution opened, as the clock opens
/// one: the letter that is out while the person's change lands. Answers
/// its id and when it is due.
fn letter_out(store: &Store, folder: &Path) -> (String, i64) {
    let id = routine_saved(store, folder, None, every(5), FRIDAY).expect("saved");
    let all = super::routines(store, folder);
    let due = all
        .iter()
        .find(|kept| kept.id == id)
        .expect("the routine")
        .next_at
        .expect("a next run");
    let ones = crate::routine_delivery::step(store, folder, ZONE, false, due).expect("step");
    assert_eq!(ones.len(), 1, "the due routine's letter, and only it");
    (id, due)
}

#[test]
fn saving_a_routine_while_a_turn_settles_keeps_both() {
    let (dir, store, db) = state();
    let folder = dir.path();
    let (a, due) = letter_out(&store, folder);
    let settled_at = due + MINUTE;

    // Both in flight at once: the hand holds each one's step until it has
    // read, so neither writes over the other's change.
    let held = super::closing();
    let settling = {
        let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
        elsewhere(&db, &folder, move |store, folder| {
            landed(
                store,
                folder,
                ZONE,
                &id,
                Some(&TurnEnd::default()),
                settled_at,
            )
        })
    };
    let saving = elsewhere(&db, folder, move |store, folder| {
        routine_saved(store, folder, None, every(7), settled_at)
    });
    drop(held);
    settling.join().expect("settled").expect("landed");
    let saved = saving.join().expect("saved").expect("kept");

    let after = super::routines(&store, folder);
    assert_eq!(
        after.len(),
        2,
        "the settled routine and the saved one both stay"
    );
    let one = after
        .iter()
        .find(|kept| kept.id == a)
        .expect("the settled one");
    assert_eq!(one.last_run, Some(settled_at), "the settle landed on it");
    assert_eq!(one.next_at, Some(settled_at + 5 * MINUTE), "it moved on");
    assert!(
        after.iter().any(|kept| kept.id == saved),
        "the saved routine is there, not written over"
    );

    // The same two racing, unprompted: whichever way the threads land, both
    // changes stand.
    for round in 0..30 {
        let at = settled_at + (round + 1) * 10 * MINUTE;
        let settling = {
            let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
            elsewhere(&db, &folder, move |store, folder| {
                landed(store, folder, ZONE, &id, Some(&TurnEnd::default()), at)
            })
        };
        let added = routine_saved(&store, folder, None, every(5), at).expect("saved");
        settling.join().expect("settled").expect("landed");
        let after = super::routines(&store, folder);
        assert_eq!(after.len(), 3, "no save is lost to the settle");
        let one = after
            .iter()
            .find(|kept| kept.id == a)
            .expect("the settled one");
        assert_eq!(one.last_run, Some(at), "no settle is lost to the save");
        routine_deleted(&store, folder, &added).expect("gone");
        assert_eq!(super::routines(&store, folder).len(), 2, "back to two");
    }
}

#[test]
fn pausing_or_deleting_while_a_turn_settles_never_restores_stale_times() {
    let (dir, store, db) = state();
    let folder = dir.path();
    let (a, due) = letter_out(&store, folder);
    let settled_at = due + MINUTE;

    // Paused while its turn settles: the pause stands, and the settle's own
    // last run and next time stand — the list is not dragged back to what
    // either read before the other wrote.
    let held = super::closing();
    let settling = {
        let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
        elsewhere(&db, &folder, move |store, folder| {
            landed(
                store,
                folder,
                ZONE,
                &id,
                Some(&TurnEnd::default()),
                settled_at,
            )
        })
    };
    let pausing = {
        let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
        elsewhere(&db, &folder, move |store, folder| {
            routine_paused(store, folder, &id, true, settled_at)
        })
    };
    drop(held);
    settling.join().expect("settled").expect("landed");
    pausing.join().expect("paused").expect("kept");

    let after = super::routines(&store, folder);
    let one = after
        .iter()
        .find(|kept| kept.id == a)
        .expect("the paused one");
    assert!(one.paused, "the pause survives the settle");
    assert_eq!(
        one.last_run,
        Some(settled_at),
        "the settle's run is not undone"
    );
    assert_eq!(
        one.next_at,
        Some(settled_at + 5 * MINUTE),
        "the settle's next time is not undone"
    );

    // Deleted while its turn settles: what is gone stays gone — the settle
    // must not write its snapshot of the list back.
    let (b, b_due) = letter_out(&store, folder);
    let b_settled_at = b_due + MINUTE;
    let held = super::closing();
    let settling = {
        let (id, db, folder) = (b.clone(), db.clone(), folder.to_path_buf());
        elsewhere(&db, &folder, move |store, folder| {
            landed(
                store,
                folder,
                ZONE,
                &id,
                Some(&TurnEnd::default()),
                b_settled_at,
            )
        })
    };
    let deleting = {
        let (id, db, folder) = (b.clone(), db.clone(), folder.to_path_buf());
        elsewhere(&db, &folder, move |store, folder| {
            routine_deleted(store, folder, &id)
        })
    };
    drop(held);
    settling.join().expect("settled").expect("landed");
    deleting.join().expect("deleted").expect("kept");
    let after = super::routines(&store, folder);
    assert!(
        after.iter().all(|kept| kept.id != b),
        "a deleted routine is not written back by the settle"
    );
    assert_eq!(after.len(), 1, "only the paused one is left");

    // Racing, unprompted: a pause and a deletion against each settle, and
    // neither comes undone.
    for round in 0..12 {
        let at = b_settled_at + i64::from(round) * 10 * MINUTE + 10 * MINUTE;
        let one = routine_saved(&store, folder, None, every(5), at).expect("saved");
        let settling = {
            let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
            elsewhere(&db, &folder, move |store, folder| {
                landed(store, folder, ZONE, &id, Some(&TurnEnd::default()), at)
            })
        };
        routine_paused(&store, folder, &one, true, at).expect("paused");
        settling.join().expect("settled").expect("landed");
        let read = super::routines(&store, folder);
        let kept = read
            .iter()
            .find(|kept| kept.id == one)
            .expect("the fresh one");
        assert!(kept.paused, "a pause is never undone by the settle");

        let two = routine_saved(&store, folder, None, every(5), at).expect("saved");
        let settling = {
            let (id, db, folder) = (a.clone(), db.clone(), folder.to_path_buf());
            elsewhere(&db, &folder, move |store, folder| {
                landed(
                    store,
                    folder,
                    ZONE,
                    &id,
                    Some(&TurnEnd::default()),
                    at + MINUTE,
                )
            })
        };
        routine_deleted(&store, folder, &two).expect("gone");
        settling.join().expect("settled").expect("landed");
        assert!(
            super::routines(&store, folder)
                .iter()
                .all(|kept| kept.id != two),
            "a deletion is never undone by the settle"
        );
    }
}

/// #5292 — deleting a routine drops the run it held, in the same write:
/// an orphan run is never a delivery again, but it would hold a slot of
/// the day for good.
#[test]
fn deleting_a_routine_drops_its_pending_run() {
    let (dir, store, _db) = state();
    let folder = dir.path();
    let (id, _due) = letter_out(&store, folder);

    routine_deleted(&store, folder, &id).expect("gone");

    let runs = crate::routine_runs::read(&store, folder);
    assert!(
        !runs.of.contains_key(&id),
        "the deleted routine's pending run goes with it"
    );
}

#[test]
fn every_write_of_the_routines_array_goes_through_one_boundary() {
    // The keys of the routines and what they keep are named by the
    // boundary and the modules that own them — and by the boundary's one
    // writer through those names, nothing else. The compiler does half
    // the guarding — the writes live behind the boundary — and this does
    // the other half: no other module spells a key, so no other module
    // can write its array outside the one hand. The kept state's keys are
    // searched by their path, for `KEPT` is a word other modules have
    // their own constants for, and the runs' own literal is a word the
    // whole shell spells — a card's field among others.
    let mut outside = Vec::new();
    let mut files = Vec::new();
    gather(
        &Path::new(env!("CARGO_MANIFEST_DIR")).join("src"),
        &mut files,
    );
    for file in files {
        let name = file
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if matches!(
            name.as_str(),
            "schedules_boundary.rs" | "schedules_boundary_tests.rs"
        ) {
            continue;
        }
        let text = std::fs::read_to_string(&file).unwrap_or_default();
        let words = text.split(|c: char| !(c.is_ascii_alphanumeric() || c == '_'));
        let named = words.clone().any(|word| word == "ROUTINES")
            || text.contains("\"routines\"")
            || text.contains("\"promptRoutines\"")
            || text.contains("routine_runs::KEPT")
            || text.contains("routine_history::CONVERSATIONS")
            || (!matches!(
                name.as_str(),
                "routine_history.rs" | "routine_history_tests.rs"
            ) && text.contains("\"conversations\""));
        if named {
            outside.push(name);
        }
    }
    assert!(
        outside.is_empty(),
        "a kept-state key is named outside the boundary and its home: {outside:?}"
    );
}

/// Every Rust file under `of`, whatever depth.
fn gather(of: &Path, files: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(of).expect("read dir").flatten() {
        let path = entry.path();
        if path.is_dir() {
            gather(&path, files);
        } else if path.extension().is_some_and(|one| one == "rs") {
            files.push(path);
        }
    }
}

/// A routine as devpit 0.1.54 reads its orchestrator's `routines`: the
/// closed shape, the whole list at once or nothing.
#[derive(Debug, PartialEq, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
struct Before {
    id: String,
    #[serde(flatten)]
    routine: Warning,
    #[serde(default)]
    paused: bool,
    #[serde(default)]
    last_run: Option<i64>,
    #[serde(default)]
    next_at: Option<i64>,
}

/// One setting of the orchestrator's, raw.
fn raw(store: &Store, folder: &Path, key: &str) -> Value {
    store.orchestrator_settings(folder).expect("settings")[key].clone()
}

/// The morning warning as 0.1.54 saved it.
fn morning_as_saved() -> Value {
    json!({
        "id": "r-morning", "kind": "morning", "minute": 540, "days": [1, 2, 3],
        "zone": "America/Sao_Paulo", "offsetMinutes": -180,
        "paused": false, "lastRun": null, "nextAt": FRIDAY,
    })
}

/// A rollback loses no routine: the clock rewriting a carried warning, and
/// a free prompt saved beside it, leave `routines` in the closed shape
/// 0.1.54 reads whole — the warning as it moved on — while the prompt
/// lives under a key 0.1.54 never touches, and both read back here.
#[test]
fn a_rollback_to_the_closed_format_still_reads_every_warning() {
    let (dir, store, _db) = state();
    let folder = dir.path();
    store
        .set_orchestrator_setting(folder, "routines", json!([morning_as_saved()]))
        .expect("0.1.54's list");

    // The clock's tick moves the warning on, as `assistant_watch` does.
    super::rework(&store, folder, |all| {
        all[0].next_at = Some(FRIDAY + 24 * 60 * MINUTE);
        Ok(())
    })
    .expect("ticked");
    let prompt = routine_saved(&store, folder, None, every(15), FRIDAY).expect("saved");

    let before: Vec<Before> =
        serde_json::from_value(raw(&store, folder, "routines")).expect("0.1.54 reads it whole");
    assert_eq!(
        before,
        [Before {
            id: "r-morning".to_owned(),
            routine: Warning {
                kind: RoutineKind::Morning,
                minute: 540,
                days: vec![1, 2, 3],
                zone: "America/Sao_Paulo".to_owned(),
                offset_minutes: -180,
            },
            paused: false,
            last_run: None,
            next_at: Some(FRIDAY + 24 * 60 * MINUTE),
        }]
    );
    let prompts = raw(&store, folder, "promptRoutines");
    assert_eq!(
        prompts[0]["id"],
        json!(prompt),
        "the prompt lives beside: {prompts}"
    );

    let all = super::routines(&store, folder);
    let ids: Vec<&str> = all.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["r-morning", prompt.as_str()], "both read back");
}

/// What 0.1.54 changed while it ran is what is read after it: a warning
/// it paused stays paused, one it deleted stays gone, and the free
/// prompts it never saw are all still there.
#[test]
fn what_the_closed_format_changed_is_read_back_as_it_left_it() {
    let (dir, store, _db) = state();
    let folder = dir.path();
    store
        .set_orchestrator_setting(folder, "routines", json!([morning_as_saved()]))
        .expect("0.1.54's list");
    let prompt = routine_saved(&store, folder, None, every(15), FRIDAY).expect("saved");

    // 0.1.54 pauses the warning: its own write of its own key, whole.
    let mut paused = morning_as_saved();
    paused["paused"] = json!(true);
    store
        .set_orchestrator_setting(folder, "routines", json!([paused]))
        .expect("paused there");
    let all = super::routines(&store, folder);
    assert!(all[0].paused, "the pause made there holds");
    assert_eq!(all[1].id, prompt);

    // And deletes it: gone here too, the prompt untouched.
    store
        .set_orchestrator_setting(folder, "routines", json!([]))
        .expect("deleted there");
    let all = super::routines(&store, folder);
    assert_eq!(all.len(), 1);
    assert_eq!(all[0].id, prompt);
}

/// The open format this branch wrote under `routines` still reads, and its
/// first write moves each entry to its key; an entry this devpit cannot
/// read — a newer devpit's — is written back as it was found, and costs
/// the rest nothing.
#[test]
fn the_open_format_still_reads_and_an_unreadable_entry_is_kept() {
    let (dir, store, _db) = state();
    let folder = dir.path();
    let newer = json!({ "id": "r-newer", "kind": "a-kind-from-later" });
    store
        .set_orchestrator_setting(
            folder,
            "routines",
            json!([
                {
                    "id": "r-open", "kind": "prompt", "prompt": "Read the CI.",
                    "cadence": { "kind": "interval", "everyMinutes": 30 },
                    "paused": false,
                },
                {
                    "id": "r-warn", "kind": "warning", "warning": "ci", "minute": 600,
                    "days": [], "zone": "UTC", "offsetMinutes": 0, "paused": true,
                },
                newer,
            ]),
        )
        .expect("the open format");
    let all = super::routines(&store, folder);
    let ids: Vec<&str> = all.iter().map(|one| one.id.as_str()).collect();
    assert_eq!(ids, ["r-open", "r-warn"], "both open entries read");

    routine_paused(&store, folder, "r-open", true, FRIDAY).expect("paused");
    let routines = raw(&store, folder, "routines");
    assert_eq!(routines[0], newer, "the unreadable entry, as it was");
    assert_eq!(routines[1]["kind"], json!("ci"), "the warning, closed");
    assert_eq!(routines[1]["paused"], json!(true));
    let prompts = raw(&store, folder, "promptRoutines");
    assert_eq!(prompts[0]["id"], json!("r-open"), "the prompt moved");
    assert_eq!(prompts[0]["paused"], json!(true));
}
