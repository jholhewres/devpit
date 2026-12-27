//! One hand on an orchestrator's routines. The list the person set is
//! rewritten by the window (a routine saved, paused or gone), by the clock
//! (a warning's time come, a proposal taken, the zone's offset moved) and
//! by a turn settling — and every one of those rewrites goes through here,
//! read and write under the same lock, so a change made while another held
//! the list is kept, not written over with what that one read before it.

use std::path::Path;
use std::sync::{Mutex, MutexGuard};

use devpit_core::Store;
use devpit_rpc::{Kept, Routine, RpcError};
use serde_json::{json, Value};

use crate::routine_history::All;
use crate::routine_runs::Runs;
use crate::routine_schedule::{paused, saved};

/// Where the routines are kept, among an orchestrator's settings. Named
/// here and nowhere else: any other write of the array would be a second
/// writer no lock holds against the first.
///
/// Two keys, so a rollback loses nothing. `routines` holds the four
/// warnings in the closed shape a devpit before free prompts reads — and
/// reads whole or not at all: one entry it cannot read and its list is
/// empty, and its next save writes the empty list over every routine.
/// Free prompts, which it has no shape for, live under `promptRoutines`,
/// a key it never reads nor writes. Each key is the one place its
/// routines live, so a warning paused or deleted on the older devpit is
/// read as it left it. An entry this devpit cannot read — written by a
/// newer one — is written back as it was found.
const ROUTINES: &str = "routines";
const PROMPTS: &str = "promptRoutines";

/// The one hand, taken by every rewrite of the routines and by the clock's
/// opening of executions ([`crate::routine_delivery`]), so two writers that
/// each read the list before the other wrote cannot both land.
static CLOSING: Mutex<()> = Mutex::new(());

pub(crate) fn closing() -> MutexGuard<'static, ()> {
    CLOSING
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
}

/// The routines the person set, as they stand: the warnings, then the
/// free prompts. Read entry by entry, so one this devpit cannot read costs
/// nothing but itself; an id met twice is the first one.
pub(crate) fn routines(store: &Store, folder: &Path) -> Vec<Kept> {
    let settings = store.orchestrator_settings(folder).unwrap_or_default();
    let mut all: Vec<Kept> = Vec::new();
    for entry in entries(&settings, ROUTINES).chain(entries(&settings, PROMPTS)) {
        if let Ok(kept) = serde_json::from_value::<Kept>(entry.clone()) {
            if !all.iter().any(|one| one.id == kept.id) {
                all.push(kept);
            }
        }
    }
    all
}

/// The entries kept under `key`, read or not.
fn entries<'a>(settings: &'a Value, key: &str) -> impl Iterator<Item = &'a Value> {
    settings[key].as_array().into_iter().flatten()
}

/// The two keys as `all` writes them: each warning in the closed shape
/// under [`ROUTINES`], each free prompt under [`PROMPTS`], and beside them
/// every entry this devpit could not read, as it was.
fn written(store: &Store, folder: &Path, all: &[Kept]) -> [(&'static str, Value); 2] {
    let settings = store.orchestrator_settings(folder).unwrap_or_default();
    let unread = |key: &str| {
        entries(&settings, key)
            .filter(|entry| serde_json::from_value::<Kept>((*entry).clone()).is_err())
            .cloned()
            .collect::<Vec<Value>>()
    };
    let (mut warnings, mut prompts) = (unread(ROUTINES), unread(PROMPTS));
    for kept in all {
        match closed(kept) {
            Some(warning) => warnings.push(warning),
            None => prompts.push(json!(kept)),
        }
    }
    [(ROUTINES, json!(warnings)), (PROMPTS, json!(prompts))]
}

/// A warning in the closed shape — `kind` its name, the time beside it —
/// as a devpit before free prompts reads it; a free prompt has none.
fn closed(kept: &Kept) -> Option<Value> {
    let Routine::Warning {
        warning,
        minute,
        days,
        zone,
        offset_minutes,
    } = &kept.routine
    else {
        return None;
    };
    Some(json!({
        "id": kept.id,
        "kind": warning,
        "minute": minute,
        "days": days,
        "zone": zone,
        "offsetMinutes": offset_minutes,
        "paused": kept.paused,
        "lastRun": kept.last_run,
        "nextAt": kept.next_at,
    }))
}

/// The one write of the list, from under the hand only.
fn keep(store: &Store, folder: &Path, all: &[Kept]) -> Result<(), RpcError> {
    Ok(store.set_orchestrator_settings(folder, &written(store, folder, all))?)
}

/// Every rewrite of the routines goes through here: the list is read and
/// written with the hand held, so `how` sees what every rewrite before it
/// left, and what it leaves is not written over. A `how` that changes
/// nothing writes nothing. Nothing `how` calls may take the hand again —
/// no rewrite, no settle, no clock step — or the two wait on each other
/// forever. Answers what `how` answered, with the list as it left it.
pub(crate) fn rework<T>(
    store: &Store,
    folder: &Path,
    how: impl FnOnce(&mut Vec<Kept>) -> Result<T, RpcError>,
) -> Result<(T, Vec<Kept>), RpcError> {
    let _one = closing();
    let mut all = routines(store, folder);
    let before = all.clone();
    let done = how(&mut all)?;
    if all != before {
        keep(store, folder, &all)?;
    }
    Ok((done, all))
}

/// A routine the person saved, new or changed, kept whole: the one path
/// every save takes, under the hand, so a save landing while a turn
/// settles keeps both.
pub(crate) fn routine_saved(
    store: &Store,
    folder: &Path,
    id: Option<&str>,
    routine: Routine,
    now: i64,
) -> Result<String, RpcError> {
    rework(store, folder, |all| saved(all, id, routine, now)).map(|(kept, _)| kept)
}

/// A routine paused or resumed: the one path every pause takes.
pub(crate) fn routine_paused(
    store: &Store,
    folder: &Path,
    id: &str,
    pause: bool,
    now: i64,
) -> Result<(), RpcError> {
    rework_kept(store, folder, |all, runs, _history| {
        paused(all, id, pause, now)?;
        // Resumed, it has its three tries again.
        if let Some(run) = runs.of.get_mut(id).filter(|_| !pause) {
            run.failures = 0;
        }
        Ok(())
    })
    .map(|_| ())
}

/// A routine gone: the one path every deletion takes. The run it held
/// and its past go with it, in the same write — an orphan run is never a
/// delivery again, and it would hold a slot of the day for good.
pub(crate) fn routine_deleted(store: &Store, folder: &Path, id: &str) -> Result<(), RpcError> {
    rework_kept(store, folder, |all, runs, history| {
        all.retain(|one| one.id != id);
        runs.of.remove(id);
        history.remove(id);
        Ok(())
    })
    .map(|_| ())
}

/// Every step that settles the routines and what they keep — the runs,
/// the history — goes through here: the three are read under the one
/// hand together, `how` settles them as one step, and everything it
/// changed lands in one write, so a fall between writes cannot leave
/// half a step behind — a run closed while its routine is still due, the
/// delivery that repeats after the restart. A `how` that changes nothing
/// writes nothing. Nothing `how` calls may take the hand again — no
/// rewrite, no settle, no clock step — or the two wait on each other
/// forever. Answers what `how` answered, with the list as it left it.
pub(crate) fn rework_kept<T>(
    store: &Store,
    folder: &Path,
    how: impl FnOnce(&mut Vec<Kept>, &mut Runs, &mut All) -> Result<T, RpcError>,
) -> Result<(T, Vec<Kept>), RpcError> {
    let _one = closing();
    let mut all = routines(store, folder);
    let mut runs = crate::routine_runs::read(store, folder);
    let mut history = crate::routine_history::read(store, folder);
    let (before, runs_before, history_before) = (all.clone(), runs.clone(), history.clone());
    let done = how(&mut all, &mut runs, &mut history)?;
    let mut changed: Vec<(&str, Value)> = Vec::new();
    if all != before {
        changed.extend(written(store, folder, &all));
    }
    if runs != runs_before {
        changed.push((crate::routine_runs::KEPT, json!(runs)));
    }
    if history != history_before {
        changed.push((crate::routine_history::CONVERSATIONS, json!(history)));
    }
    if !changed.is_empty() {
        store.set_orchestrator_settings(folder, &changed)?;
    }
    Ok((done, all))
}

#[cfg(test)]
#[path = "schedules_boundary_tests.rs"]
mod tests;
