//! Typing into a pane and asking where it stands, whichever holds it.
//!
//! A pane is tmux's or devpit-ptyd's, told apart by its target
//! ([`crate::ptyd_link::is_ptyd`]). What types into a pane comes through
//! here, so nothing hands tmux a target it has never heard of.

use std::path::PathBuf;
use std::time::{Duration, Instant};

use devpit_rpc::{ErrorCode, RpcError, SessionLayout};
use devpit_tmux::Key;

use crate::shell_launch::Ready;

/// Who holds a pane, read off its target.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Holder<'a> {
    Tmux {
        session: &'a str,
        window: &'a str,
    },
    /// devpit-ptyd, by its number for the pane.
    Ptyd(u32),
    /// tmux on a host, by the whole target ([`crate::host_panes`]).
    Host(&'a str),
}

pub(crate) fn holder(target: &str) -> Holder<'_> {
    if crate::host_panes::is_host(target) {
        return Holder::Host(target);
    }
    match target.strip_prefix(crate::ptyd_link::TARGET_PREFIX) {
        Some(leaf) => Holder::Ptyd(crate::ptyd_link::pane_number(leaf)),
        None => {
            let (session, window) = target.split_once(':').unwrap_or((target, ""));
            Holder::Tmux { session, window }
        }
    }
}

/// The leaf a target names: tmux's window, or the ptyd pane's leaf.
pub(crate) fn leaf_of(target: &str) -> &str {
    match target.strip_prefix(crate::ptyd_link::TARGET_PREFIX) {
        Some(leaf) => leaf,
        None => target.split_once(':').map_or("", |(_, window)| window),
    }
}

/// The target of `leaf_id`, in whichever of the project's tabs holds it.
pub(crate) fn target_of(project_id: &str, leaf_id: &str) -> Result<String, RpcError> {
    let layout = crate::sessions::holding(project_id, leaf_id)?;
    Ok(target_in(&layout, leaf_id))
}

/// [`target_of`], answered without the store for a pane the tap has placed.
/// A project switch asks it for every pane it attaches and redraws, and
/// opening the store each time was most of what an attach cost the backend.
pub(crate) fn placed_target_of(project_id: &str, leaf_id: &str) -> Result<String, RpcError> {
    #[cfg(unix)]
    if crate::ptyd_watch::holds(project_id, leaf_id) {
        return Ok(crate::ptyd_link::target(leaf_id));
    }
    target_of(project_id, leaf_id)
}

/// A tmux leaf's target is rebuilt from its names rather than read back, so
/// a layout stored by an older build still reaches its window.
pub(crate) fn target_in(layout: &SessionLayout, leaf_id: &str) -> String {
    // A host's leaf is read back: its host is nowhere else.
    let stored = layout
        .tree
        .leaves()
        .into_iter()
        .find(|(id, _)| *id == leaf_id);
    if let Some((_, target)) = stored.filter(|(_, target)| crate::host_panes::is_host(target)) {
        return target.to_owned();
    }
    match crate::ptyd_link::leaf_is_ptyd(layout, leaf_id) {
        true => crate::ptyd_link::target(leaf_id),
        false => devpit_tmux::Server::target(
            &devpit_tmux::Server::session_name(&layout.project_id),
            leaf_id,
        ),
    }
}

/// Runs `line` at a pane's prompt: the line and the screen cleared first.
pub(crate) fn submit(target: &str, line: &str) -> Result<(), RpcError> {
    match holder(target) {
        Holder::Tmux { .. } => tmux()?.submit(target, line).map_err(internal),
        Holder::Ptyd(pane) => write(pane, submitted(line, bracketing(modes(pane), line))),
        Holder::Host(target) => on_host(target, |server, at| server.submit(at, line)),
    }
}

/// Types `line` at a pane, as it is, and presses Enter.
pub(crate) fn send_line(target: &str, line: &str) -> Result<(), RpcError> {
    send_line_at(None, target, line)
}

/// [`send_line`], a ptyd pane's to the daemon of `home` when one is given.
pub(crate) fn send_line_at(
    home: Option<&std::path::Path>,
    target: &str,
    line: &str,
) -> Result<(), RpcError> {
    #[cfg(not(unix))]
    let _ = home;
    match holder(target) {
        Holder::Tmux { .. } => send_to_tmux(&tmux()?, target, line),
        Holder::Host(_) => {
            let (server, at) = crate::host_panes::server_of(target)?;
            send_to_tmux(&server, &at, line)
        }
        Holder::Ptyd(pane) => {
            let send = |bytes: Vec<u8>| {
                #[cfg(unix)]
                if let Some(home) = home {
                    return write_at(home, pane, &bytes);
                }
                write(pane, bytes)
            };
            checked_line(
                line,
                |start| send(start.as_bytes().to_vec()),
                || drawn(pane),
                || send(b"\x05\x15".to_vec()),
                |rest| send(typed(rest)),
            )
        }
    }
}

fn send_to_tmux(server: &devpit_tmux::Server, target: &str, line: &str) -> Result<(), RpcError> {
    checked_line(
        line,
        |start| server.type_literal(target, start).map_err(internal),
        || server.capture_pane(target).ok(),
        || server.clear_input(target).map_err(internal),
        |rest| server.send_keys(target, rest).map_err(internal),
    )
}

/// How long a shell has to draw what was typed: a busy machine or a far host
/// takes its time, and only a start that is failing waits it out.
const ECHOED_WITHIN: Duration = Duration::from_secs(2);

/// Check the first few keystrokes while they are still on screen. A brief
/// can scroll them away, and a newline can already enter a continuation.
pub(crate) fn checked_line(
    line: &str,
    send: impl Fn(&str) -> Result<(), RpcError>,
    screen: impl Fn() -> Option<String>,
    clear: impl Fn() -> Result<(), RpcError>,
    finish: impl FnOnce(&str) -> Result<(), RpcError>,
) -> Result<(), RpcError> {
    let len = line
        .bytes()
        .take(16)
        .take_while(u8::is_ascii_graphic)
        .count();
    let (start, rest) = line.split_at(len);
    if !start.is_empty() {
        let before = screen();
        let try_once = || -> Result<bool, RpcError> {
            send(start)?;
            let deadline = Instant::now() + ECHOED_WITHIN;
            loop {
                std::thread::sleep(Duration::from_millis(25));
                let Some(now) = screen() else {
                    return Ok(before.is_none());
                };
                if echoed(before.as_deref().unwrap_or_default(), &now, start) {
                    return Ok(true);
                }
                if Instant::now() >= deadline {
                    return Ok(false);
                }
            }
        };
        if !try_once()? {
            clear()?;
            if !try_once()? {
                return Err(RpcError::new(
                    ErrorCode::Conflict,
                    "The terminal did not echo the command prefix after a retry. Enter was not pressed.",
                ));
            }
        }
    }
    finish(rest)
}

fn echoed(before: &str, screen: &str, start: &str) -> bool {
    let prompt = before.trim_end().lines().next_back().unwrap_or_default();
    let mut rows = screen.trim_end().lines().rev();
    let last = rows.next().unwrap_or_default();
    if let Some(input) = last.strip_prefix(prompt).filter(|_| !prompt.is_empty()) {
        return input.trim_start().starts_with(start);
    }
    // The prompt can be redrawn, have suggestions listed under it, or share
    // the last column with the first letter.
    screen.matches(start).count() > before.matches(start).count()
        || rows.next().is_some_and(|previous| {
            (1..start.len())
                .any(|at| previous.ends_with(&start[..at]) && last.starts_with(&start[at..]))
        })
}

/// Records which profile devpit started in a pane, where it is recorded:
/// a tmux pane option. Nothing on a ptyd pane; the store keeps the launch
/// for both, and a missing label is cosmetic.
pub(crate) fn label(target: &str, profile: &str) {
    if let (Holder::Tmux { .. }, Ok(server)) = (holder(target), tmux()) {
        let _ = server.name_pane(target, profile);
    }
}

/// Whether a pane is ready to be typed into.
pub(crate) fn settled(target: &str) -> Ready {
    match holder(target) {
        Holder::Tmux { session, window } => crate::shell_launch::settled(session, window),
        Holder::Ptyd(_) | Holder::Host(_) => settled_on(
            || front(target),
            || crate::blocks::prompt(leaf_of(target)),
            || screen(target),
            crate::shell_launch::AT_MOST,
        ),
    }
}

fn question(screen: &str) -> bool {
    let line = screen
        .trim_end()
        .lines()
        .next_back()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let line = line.trim_end_matches([' ', ':']);
    line.ends_with('?')
        || line.ends_with("[y/n]")
        || line.ends_with("(y/n)")
        || line.ends_with("[n/y]")
        || line.ends_with("[yn]")
        || line.ends_with("[y] or [n]")
}

/// A startup child (even `sleep`) may own the tty before the first mark.
/// Never answer a question on the user's behalf.
pub(crate) fn settled_on(
    mut front: impl FnMut() -> Option<String>,
    marked: impl Fn() -> Option<bool>,
    screen: impl Fn() -> Option<String>,
    at_most: Duration,
) -> Ready {
    let deadline = Instant::now() + at_most;
    let mut settling = devpit_pty::Settling::new();
    let mut last = Ready::Unknown;
    while Instant::now() < deadline {
        let program = front();
        let prompt = marked();
        let idle = program
            .as_deref()
            .is_some_and(devpit_pty::agents::idle_shell);
        if settling.looked(idle && prompt != Some(false)) {
            if prompt == Some(true) || !screen().as_deref().is_some_and(question) {
                return Ready::Prompt;
            }
            last = Ready::Question;
        } else if let Some(program) = program.filter(|_| !idle) {
            if devpit_pty::agents::recognise(std::slice::from_ref(&program)).is_some() {
                return Ready::Busy(program);
            }
            last = Ready::Busy(program);
        } else if idle {
            last = Ready::Unknown;
        }
        std::thread::sleep(
            crate::shell_launch::BETWEEN_LOOKS
                .min(deadline.saturating_duration_since(Instant::now())),
        );
    }
    // Startup files that never reach a marked prompt: a question, or a shell
    // they handed over to. Only what is on screen tells the two apart.
    let asks =
        |text: &str| question(text) || (marked() == Some(false) && text.trim_end().ends_with(':'));
    let unsure = match &last {
        Ready::Unknown => true,
        Ready::Busy(program) => {
            devpit_pty::agents::recognise(std::slice::from_ref(program)).is_none()
        }
        _ => false,
    };
    if unsure && screen().as_deref().is_some_and(asks) {
        return Ready::Question;
    }
    last
}

/// Hands `text` to whatever runs in a pane as one paste, and Enter after it
/// when `enter`.
pub(crate) fn paste(target: &str, text: &str, enter: bool) -> Result<(), RpcError> {
    match holder(target) {
        Holder::Tmux { .. } if enter => tmux()?.paste_and_send(target, text).map_err(internal),
        Holder::Tmux { .. } => tmux()?.paste(target, text).map_err(internal),
        Holder::Ptyd(pane) => write(pane, pasted(text, enter, bracketing(modes(pane), text))),
        Holder::Host(target) if enter => {
            on_host(target, |server, at| server.paste_and_send(at, text))
        }
        Holder::Host(target) => on_host(target, |server, at| server.paste(at, text)),
    }
}

/// Presses `keys` on the program in a pane, in order.
pub(crate) fn press(target: &str, keys: &[Key]) -> Result<(), RpcError> {
    match holder(target) {
        Holder::Tmux { .. } => tmux()?.press(target, keys).map_err(internal),
        Holder::Ptyd(pane) => {
            let application = modes(pane).is_some_and(|modes| modes.application_cursor);
            write(pane, pressed(keys, application))
        }
        Holder::Host(target) => on_host(target, |server, at| server.press(at, keys)),
    }
}

/// Whether a pane's shell is what is in front, rather than a program it runs.
pub(crate) fn shell_in_front(target: &str) -> Result<bool, RpcError> {
    match holder(target) {
        Holder::Tmux { .. } => tmux()?.shell_in_front(target).map_err(internal),
        Holder::Ptyd(_) => Ok(front(target)
            .as_deref()
            .is_some_and(devpit_pty::agents::idle_shell)),
        Holder::Host(target) => on_host(target, |server, at| server.shell_in_front(at)),
    }
}

/// An Enter where the shell is idle in front, so it draws its prompt again.
/// Answers whether it pressed one.
pub(crate) fn nudge(target: &str) -> Result<bool, RpcError> {
    match holder(target) {
        Holder::Tmux { .. } => tmux()?.nudge(target).map_err(internal),
        Holder::Ptyd(_) => {
            if !shell_in_front(target)? {
                return Ok(false);
            }
            press(target, &[Key::Enter])?;
            Ok(true)
        }
        Holder::Host(target) => on_host(target, |server, at| server.nudge(at)),
    }
}

/// The folder a pane's shell stands in: tmux asks the kernel, the daemon
/// says what the shell last told it.
pub(crate) fn cwd(target: &str) -> Option<PathBuf> {
    match holder(target) {
        Holder::Tmux { session, window } => tmux().ok()?.pane_path(session, window),
        Holder::Ptyd(pane) => told_cwd(pane).map(PathBuf::from),
        // A folder on the host, which this machine's readers would take as
        // one of its own.
        Holder::Host(_) => None,
    }
}

/// Scrolls a pane's history. Nothing for a ptyd pane: no tmux client draws
/// it, so xterm holds the history and its own wheel scrolls it.
pub(crate) fn scroll(target: &str, lines: i32) -> Result<bool, RpcError> {
    match holder(target) {
        Holder::Tmux { .. } => tmux()?
            .scroll(target, lines)
            .map(|()| true)
            .map_err(internal),
        Holder::Ptyd(_) => Ok(false),
        Holder::Host(target) => {
            on_host(target, |server, at| server.scroll(at, lines)).map(|()| true)
        }
    }
}

/// A shell at its prompt, which its replay draws whole. A redraw is a resize,
/// and after a SIGWINCH zsh's line editor now and then fails a read and exits.
pub(crate) fn drawn_by_its_replay(front: Option<&str>) -> bool {
    front.is_some_and(devpit_pty::agents::idle_shell)
}

/// Has a pane's screen drawn again whole. Answers whether there was a window
/// on it to draw; the page asks again when there was not yet.
pub(crate) fn redraw(app: &tauri::AppHandle, target: &str) -> Result<bool, RpcError> {
    match holder(target) {
        Holder::Tmux { session, window } => tmux()?.redraw(session, window).map_err(internal),
        Holder::Ptyd(pane) if drawn_by_its_replay(told_front(pane).as_deref()) => Ok(true),
        Holder::Ptyd(_) => {
            let leaf = target
                .strip_prefix(crate::ptyd_link::TARGET_PREFIX)
                .unwrap_or_default();
            jiggle(app, leaf)
        }
        // Its attach is a tmux client, which draws the screen whole.
        Holder::Host(_) => Ok(true),
    }
}

/// A ptyd pane drawn again: one column narrower and back is a SIGWINCH,
/// which every full-screen program answers by drawing itself whole. The
/// size is the attached window's; without one there is nothing to draw on.
fn jiggle(app: &tauri::AppHandle, leaf: &str) -> Result<bool, RpcError> {
    let state = tauri::Manager::state::<crate::sessions::SessionState>(app);
    let Ok(live) = state.claims.live(leaf) else {
        return Ok(false);
    };
    let Some(size) = live.ptyd_size() else {
        return Ok(false);
    };
    if size.cols > 1 {
        live.resize(size.rows, size.cols - 1)?;
    }
    live.resize(size.rows, size.cols)?;
    Ok(true)
}

/// What a pane runs in front: the program tmux finds on its tty, or the one
/// the daemon last named.
pub(crate) fn front(target: &str) -> Option<String> {
    match holder(target) {
        Holder::Tmux { session, window } => {
            let panes = tmux().ok()?.running(session).ok()?;
            let pane = panes.into_iter().find(|one| one.leaf_id == window)?;
            let fronts = devpit_pty::looking(std::slice::from_ref(&pane.tty));
            let program = devpit_pty::front_on(&fronts, &pane.tty)
                .and_then(|front| devpit_pty::agents::program_of(&front.argv));
            Some(program.unwrap_or(pane.command))
        }
        Holder::Ptyd(pane) => told_front(pane),
        Holder::Host(target) => on_host(target, |server, at| {
            server.format_of(at, "#{pane_current_command}")
        })
        .ok()
        .filter(|program| !program.is_empty()),
    }
}

/// A pane's screen as it is now, as text: tmux's capture, or what the ptyd
/// tap has drawn. Nothing when neither can say.
pub(crate) fn screen(target: &str) -> Option<String> {
    match holder(target) {
        Holder::Tmux { .. } => tmux().ok()?.capture_pane(target).ok(),
        Holder::Ptyd(pane) => drawn(pane),
        Holder::Host(target) => on_host(target, |server, at| server.capture_pane(at)).ok(),
    }
}

/// Where a pane's cursor stands, as (column, row) of its screen.
pub(crate) fn cursor(target: &str) -> Option<(u16, u16)> {
    match holder(target) {
        Holder::Tmux { .. } => tmux().ok()?.cursor(target),
        Holder::Ptyd(pane) => cursor_drawn(pane),
        Holder::Host(target) => crate::host_panes::server_of(target)
            .ok()
            .and_then(|(server, at)| server.cursor(&at)),
    }
}

#[cfg(unix)]
fn cursor_drawn(pane: u32) -> Option<(u16, u16)> {
    crate::ptyd_tap::tap().cursor(pane)
}

#[cfg(not(unix))]
fn cursor_drawn(_pane: u32) -> Option<(u16, u16)> {
    None
}

/// Runs `work` on the tmux of the host `target` is on, with the target
/// tmux knows there.
fn on_host<T>(
    target: &str,
    work: impl FnOnce(&devpit_tmux::Server, &str) -> Result<T, devpit_tmux::TmuxError>,
) -> Result<T, RpcError> {
    let (server, at) = crate::host_panes::server_of(target)?;
    work(&server, &at).map_err(|err| RpcError::new(ErrorCode::Busy, err.to_string()))
}

/// What a program asked of its terminal, which says how to type into it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Modes {
    pub(crate) application_cursor: bool,
    pub(crate) bracketed_paste: bool,
}

#[cfg(unix)]
fn told_front(pane: u32) -> Option<String> {
    crate::ptyd_watch::program(pane)
}

#[cfg(not(unix))]
fn told_front(_pane: u32) -> Option<String> {
    None
}

#[cfg(unix)]
fn drawn(pane: u32) -> Option<String> {
    crate::ptyd_tap::tap().screen(pane)
}

#[cfg(not(unix))]
fn drawn(_pane: u32) -> Option<String> {
    None
}

#[cfg(unix)]
fn modes(pane: u32) -> Option<Modes> {
    crate::ptyd_tap::tap().modes(pane)
}

#[cfg(not(unix))]
fn modes(_pane: u32) -> Option<Modes> {
    None
}

#[cfg(unix)]
fn told_cwd(pane: u32) -> Option<String> {
    crate::ptyd_watch::cwd(pane)
}

#[cfg(not(unix))]
fn told_cwd(_pane: u32) -> Option<String> {
    None
}

/// Kills what the shell's line holds and clears the screen: `C-e C-u C-l`,
/// as tmux's submit sends them.
const CLEAR: &[u8] = b"\x05\x15\x0c";
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

/// The rest of a verified line and Enter go to the daemon together.
pub(crate) fn typed(line: &str) -> Vec<u8> {
    let mut bytes = line.as_bytes().to_vec();
    bytes.push(b'\r');
    bytes
}

/// The bytes [`submit`] types into a ptyd pane.
pub(crate) fn submitted(line: &str, bracketed: bool) -> Vec<u8> {
    let mut bytes = CLEAR.to_vec();
    bytes.extend(pasted(line, true, bracketed));
    bytes
}

/// Whether a paste goes bracketed: as the program asked, as tmux's
/// `paste-buffer -p` does. With no screen yet to say, when it is several
/// lines, so a shell does not run them one by one.
pub(crate) fn bracketing(modes: Option<Modes>, text: &str) -> bool {
    modes.map_or(text.contains('\n'), |modes| modes.bracketed_paste)
}

/// The bytes [`paste`] types into a ptyd pane.
pub(crate) fn pasted(text: &str, enter: bool, bracketed: bool) -> Vec<u8> {
    let mut bytes = Vec::with_capacity(text.len() + 16);
    // As tmux's paste-buffer does: a line ends in CR at a terminal.
    let lines = text.replace("\r\n", "\n").replace('\n', "\r");
    match bracketed {
        true => {
            // A pasted end marker would end the paste early and run the rest.
            bytes.extend_from_slice(PASTE_START);
            bytes.extend(lines.replace("\x1b[201~", "").bytes());
            bytes.extend_from_slice(PASTE_END);
        }
        false => bytes.extend(lines.bytes()),
    }
    if enter {
        bytes.push(b'\r');
    }
    bytes
}

/// The bytes a terminal sends for `keys`: the arrows in application mode
/// (`DECCKM`) when the program asked for it, as a full-screen one does.
pub(crate) fn pressed(keys: &[Key], application_cursor: bool) -> Vec<u8> {
    keys.iter()
        .flat_map(|key| match (key, application_cursor) {
            (Key::Up, false) => b"\x1b[A".as_slice(),
            (Key::Down, false) => b"\x1b[B",
            (Key::Up, true) => b"\x1bOA",
            (Key::Down, true) => b"\x1bOB",
            (Key::Enter, _) => b"\r",
            (Key::Escape, _) => b"\x1b",
        })
        .copied()
        .collect()
}

/// Bytes into a ptyd pane, on the tap's connection for typing.
#[cfg(unix)]
fn write(pane: u32, bytes: Vec<u8>) -> Result<(), RpcError> {
    write_at(&devpit_core::Store::root()?, pane, &bytes)
}

/// [`write`], to the daemon of `home`.
#[cfg(unix)]
pub(crate) fn write_at(home: &std::path::Path, pane: u32, bytes: &[u8]) -> Result<(), RpcError> {
    crate::ptyd_tap::tap()
        .type_into(home, pane, bytes)
        .map_err(|err| {
            RpcError::new(
                ErrorCode::Unsupported,
                format!("devpit-ptyd, which holds this terminal, did not take it: {err}"),
            )
        })
}

#[cfg(not(unix))]
fn write(_pane: u32, _bytes: Vec<u8>) -> Result<(), RpcError> {
    Err(RpcError::new(
        ErrorCode::Unsupported,
        "devpit-ptyd terminals are not on this platform",
    ))
}

fn tmux() -> Result<devpit_tmux::Server, RpcError> {
    crate::sessions::tmux_server()
}

fn internal(err: devpit_tmux::TmuxError) -> RpcError {
    RpcError::internal(err.to_string())
}

#[cfg(test)]
#[path = "pane_io_tests.rs"]
mod tests;
