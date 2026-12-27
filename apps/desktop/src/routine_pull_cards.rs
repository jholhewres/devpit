//! Where a claimed pull request lands, which the caller does not choose.
//!
//! A routine watching pull requests claims one as a card, and that is the
//! whole of what its turn may write. The destination is derived, never
//! asked for: the repository's git origin picks the project, and that
//! board's first column of waiting work that runs no step picks the lane —
//! so the same pull request is the same card however it is spelled or how
//! often it is claimed, and a project or column sent along is not read.
//! Where the asker stands bounds it: a project claims onto its own board
//! only, an orchestrator onto its own or one the person linked to it.

use devpit_core::store::PullRequest;
use devpit_rpc::Project;
use serde_json::{json, Value};
use tauri::{AppHandle, Emitter};

/// The method the agent API answers for a claim: the string the routine's
/// limits reserved as the one write a routine's turn may make, before this
/// route existed.
pub(crate) const METHOD: &str = crate::routine_limits::CLAIM_PULL_REQUEST;

/// Claims a pull request as a card, for the asker standing in `here`. Only
/// `repository`, `number`, `url` and `title` are read; anything else in
/// `params` is the caller trying to pick a destination, which is ignored.
/// Whose repositories are worth a card is not devpit's to say — the
/// routine's instruction names whose pull requests its turn claims, and the
/// claim takes any owner whose repository maps to a project within reach.
pub(crate) fn claim(
    app: Option<&AppHandle>,
    projects: &[Project],
    here: &Project,
    params: &Value,
) -> Result<Value, String> {
    let repository = text(params, "repository")
        .ok_or("which repository? pass `repository`: its URL, or owner/name")?;
    let number = params
        .get("number")
        .and_then(Value::as_i64)
        .filter(|number| *number > 0)
        .ok_or("which pull request? pass `number`, its number")?;
    let url = text(params, "url").ok_or("a claim keeps the pull request's URL: pass `url`")?;
    let title =
        text(params, "title").ok_or("a card needs a title: pass `title`, the pull request's")?;

    let (host, path) = placed(&repository)?;
    let host = host.map(real_host);
    let (project, host) = held(projects, host.as_deref(), &path, &repository)?;
    let store = crate::projects::store().map_err(said)?;
    reached(&store, here, project)?;
    let url = canonical(&url, &host, &path, number)?;

    // The first column of waiting work that runs no step: a column that runs
    // one starts work when a card enters it, and no claim starts anything.
    let board = crate::board::board_still_now(project.id.clone()).map_err(said)?;
    let column = crate::card_follows::column_with(&board, "backlog").ok_or_else(|| {
        format!(
            "`{}`'s board has no column for waiting work that runs no step: \
             the person decides where a claimed pull request lands",
            project.name
        )
    })?;

    let claim = store
        .claim_pull_request(
            &project.id,
            &column.id,
            &title,
            &PullRequest {
                host: &host,
                repository: &path,
                number,
                url: &url,
            },
        )
        .map_err(|err| err.to_string())?;
    // The card's body is where the person reads the pull request's URL; the
    // durable claim under it keeps it for every answer after this one.
    if claim.made {
        store
            .update_card(&claim.card_id, &title, &url)
            .map_err(|err| err.to_string())?;
        if let Some(app) = app {
            let _ = app.emit("board:changed", &project.id);
        }
    }
    let column_id = if claim.made {
        column.id.clone()
    } else {
        store
            .card(&claim.card_id)
            .map_err(|err| err.to_string())?
            .ok_or("the card that holds this pull request is gone")?
            .column_id
    };
    Ok(json!({
        "claimed": claim.made,
        "existing": !claim.made,
        "cardId": claim.card_id,
        "column": column_id,
    }))
}

/// Whether the asker standing in `here` may claim onto `project`'s board:
/// its own, or for an orchestrator one the person linked to it.
fn reached(store: &devpit_core::Store, here: &Project, project: &Project) -> Result<(), String> {
    if here.orchestrator.is_none() && project.id != here.id {
        return Err(format!(
            "a claim from `{}` lands on its own board only, and this pull request is `{}`'s",
            here.name, project.name
        ));
    }
    crate::orchestrator_links::reaches_in(store, here, project)
}

/// The pull request's URL as its card keeps it: the one its repository and
/// number spell, on the host the claim is keyed by. Any other is refused —
/// the URL is what the person opens from the card.
fn canonical(url: &str, host: &str, path: &str, number: i64) -> Result<String, String> {
    let expected = format!("https://{host}/{path}/pull/{number}");
    let given = url.trim_end_matches('/');
    match given.eq_ignore_ascii_case(&expected) {
        true => Ok(expected),
        false => Err(format!(
            "`{url}` is not this pull request's URL: pass `{expected}`"
        )),
    }
}

/// One of the claim's own fields, trimmed.
fn text(params: &Value, name: &str) -> Option<String> {
    params
        .get(name)
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|said| !said.is_empty())
        .map(str::to_owned)
}

/// The repository as its host and `owner/name`, from any spelling the
/// caller sends: an HTTPS or SSH URL, or `owner/name` with the host left
/// for the project's own origin to say. Lowercased, `.git` and extra
/// slashes dropped — the spelling two clones of one repository keep.
fn placed(repository: &str) -> Result<(Option<String>, String), String> {
    let normalised = devpit_core::origin::normalised(repository);
    let (host, path) = match normalised.split('/').collect::<Vec<_>>()[..] {
        [owner, name] => (None, format!("{owner}/{name}")),
        [host, owner, name] => (Some(host.to_owned()), format!("{owner}/{name}")),
        _ => {
            return Err(format!(
                "`{repository}` is not a repository devpit reads: its URL, or owner/name"
            ))
        }
    };
    if host.as_deref() == Some("") || path.split('/').any(str::is_empty) {
        return Err(format!(
            "`{repository}` is not a repository devpit reads: its URL, or owner/name"
        ));
    }
    Ok((host, path))
}

/// A host as the web has it. An SSH alias of the person's (`github-work`,
/// `github.com-work`) opens nowhere; pull requests are read from github.com.
fn real_host(host: String) -> String {
    let alias = !host.contains('.') || host.starts_with("github.com-") || host == "ssh.github.com";
    match alias {
        false => host,
        true => "github.com".to_owned(),
    }
}

/// The project whose git origin is this repository's, and the host the
/// claim is keyed by: the caller's when the repository named one, else the
/// project's own — so both spellings of one repository meet one key. No
/// project, or two, is refused: the destination is not the caller's to
/// pick, and it is not devpit's to guess either.
fn held<'a>(
    projects: &'a [Project],
    host: Option<&str>,
    path: &str,
    repository: &str,
) -> Result<(&'a Project, String), String> {
    let mut found: Vec<(&Project, String)> = Vec::new();
    for project in projects.iter().filter(|one| one.orchestrator.is_none()) {
        let (theirs, their_path) = match project.origin.as_deref().and_then(|url| placed(url).ok())
        {
            Some((theirs, their_path)) => (theirs.map(real_host), their_path),
            None => continue,
        };
        if their_path != path || (host.is_some_and(|host| theirs.as_deref() != Some(host))) {
            continue;
        }
        found.push((project, theirs.unwrap_or_default()));
    }
    match found.as_slice() {
        [] => Err(format!(
            "no devpit project has `{repository}` as its git origin"
        )),
        [(one, theirs)] => Ok((
            one,
            host.map(str::to_owned).unwrap_or_else(|| theirs.clone()),
        )),
        many => {
            let names: Vec<&str> = many.iter().map(|(one, _)| one.name.as_str()).collect();
            Err(format!(
                "{} devpit projects have `{repository}` as their git origin: {} — \
                 devpit refuses to choose between them",
                many.len(),
                names.join(", ")
            ))
        }
    }
}

fn said(err: devpit_rpc::RpcError) -> String {
    err.message
}

#[cfg(test)]
#[path = "routine_pull_cards_tests.rs"]
pub(crate) mod tests;
