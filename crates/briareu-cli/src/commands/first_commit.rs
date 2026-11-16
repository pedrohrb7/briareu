//! `briareu first-commit`: make the first commit of a folder that is not a git repository or has
//! no commits (spec 17.9, rules 77 and 78). It is the only commit Briareu makes on a user's
//! branch, and only on `--yes`: without it nothing is written. The commit holds exactly what the
//! same run printed, because `--yes` sends the token of that preview.

use std::path::{Path, PathBuf};

use briareu_core::api::{
    Briareu, FirstCommitEntry, FirstCommitOutcome, FirstCommitPreview, MakeFirstCommitParams,
};
use serde::Serialize;

use super::{print_json, print_lines};
use crate::error::CliError;
use crate::first_commit_text as text;
use crate::session;

pub struct FirstCommitArgs {
    pub folder: PathBuf,
    /// List every file instead of the top-level summary.
    pub all: bool,
    pub json: bool,
    /// Make the commit; without it the command only previews.
    pub yes: bool,
    /// Replaces the name git would use for this commit.
    pub name: Option<String>,
    /// Replaces the email git would use for this commit.
    pub email: Option<String>,
    /// The user checked the files under "Check these first". Never implied by anything else.
    pub files_checked: bool,
    pub data_dir: PathBuf,
}

/// What `--json` prints: the preview, the file list with `--all`, and the outcome with `--yes`.
#[derive(Serialize)]
struct Json<'a> {
    preview: &'a FirstCommitPreview,
    #[serde(skip_serializing_if = "Option::is_none")]
    entries: Option<&'a [FirstCommitEntry]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    outcome: Option<&'a FirstCommitOutcome>,
}

pub async fn execute(args: FirstCommitArgs) -> Result<(), CliError> {
    let folder = folder_argument(&args.folder)?;
    let core = session::open(&args.data_dir, None).await?;
    let result = run(&core, &folder, &args).await;
    core.shutdown().await;
    result
}

/// The folder as the core takes it: absolute and valid UTF-8.
fn folder_argument(folder: &Path) -> Result<String, CliError> {
    let absolute = std::path::absolute(folder)
        .map_err(|error| CliError::Input(format!("cannot resolve the folder: {error}")))?;
    absolute
        .to_str()
        .map(str::to_owned)
        .ok_or_else(|| CliError::Input("the folder's path is not valid UTF-8".to_owned()))
}

/// A flag's value, or the default when the flag was not given (an empty flag is given).
fn pick(flag: Option<&String>, default: Option<&String>) -> Option<String> {
    flag.or(default).map(|value| value.trim().to_owned())
}

/// The name and the email as the text helpers take them.
fn who<'a>(
    name: &'a Option<String>,
    email: &'a Option<String>,
) -> (Option<&'a str>, Option<&'a str>) {
    (name.as_deref(), email.as_deref())
}

async fn run(core: &Briareu, folder: &str, args: &FirstCommitArgs) -> Result<(), CliError> {
    let preview = core.preview_first_commit(folder).await?;
    let entries = if args.all {
        Some(
            core.get_first_commit_entries(folder, &preview.token, "", true)
                .await?
                .entries,
        )
    } else {
        None
    };
    let name = pick(args.name.as_ref(), preview.identity.name.as_ref());
    let email = pick(args.email.as_ref(), preview.identity.email.as_ref());
    let text_preview = text::preview_lines(&preview, who(&name, &email), entries.as_deref());

    if !args.yes {
        if args.json {
            print_json(&Json {
                preview: &preview,
                entries: entries.as_deref(),
                outcome: None,
            })?;
        } else {
            let mut lines = text_preview;
            lines.push("Nothing was written. Add --yes to make this commit.".to_owned());
            print_lines(&lines)?;
        }
        return Ok(());
    }

    // The preview of this run comes first, so the user sees what the token covers. In JSON the
    // one object is printed at the end.
    if !args.json {
        print_lines(&text_preview)?;
    }
    // Nothing is sent to the core until what the user must give is there.
    if let Some(message) = missing_input(args, &preview, &name, &email) {
        if args.json {
            print_json(&Json {
                preview: &preview,
                entries: entries.as_deref(),
                outcome: None,
            })?;
        }
        return Err(CliError::Input(message));
    }
    let (Some(name), Some(email)) = (name, email) else {
        return Err(CliError::Internal(
            "the identity was checked before the commit".to_owned(),
        ));
    };
    let outcome = core
        .make_first_commit(MakeFirstCommitParams {
            folder: folder.to_owned(),
            token: preview.token.clone(),
            name: name.clone(),
            email: email.clone(),
            files_checked: args.files_checked,
        })
        .await?;
    if args.json {
        print_json(&Json {
            preview: &preview,
            entries: entries.as_deref(),
            outcome: Some(&outcome),
        })?;
    }
    match outcome {
        FirstCommitOutcome::Committed { first_commit } => {
            if !args.json {
                print_lines(&[text::committed_line(&first_commit)])?;
            }
            Ok(())
        }
        FirstCommitOutcome::Changed { preview: current } => {
            if !args.json {
                let mut lines =
                    vec!["The folder changed since the preview; nothing was written.".to_owned()];
                lines.extend(text::preview_lines(
                    &current,
                    (Some(&name), Some(&email)),
                    None,
                ));
                print_lines(&lines)?;
            }
            Err(CliError::Input(
                "nothing was written: the folder changed since the preview; run the command again to commit what is shown above"
                    .to_owned(),
            ))
        }
        FirstCommitOutcome::AlreadyHasCommit { .. } => Err(CliError::Input(
            "This folder already has a commit.".to_owned(),
        )),
    }
}

/// The refusal for what `--yes` still lacks, in the order the user fixes it: the identity, then
/// the tick of the flagged files.
fn missing_input(
    args: &FirstCommitArgs,
    preview: &FirstCommitPreview,
    name: &Option<String>,
    email: &Option<String>,
) -> Option<String> {
    let empty = |value: &Option<String>| value.as_deref().is_none_or(str::is_empty);
    let mut add = Vec::new();
    if empty(name) {
        add.push("--name <name>");
    }
    if empty(email) {
        add.push("--email <email>");
    }
    if !add.is_empty() {
        return Some(format!("Nothing was written: add {}", add.join(" and ")));
    }
    let flagged = !preview.flagged.is_empty() || preview.flagged_omitted > 0;
    if flagged && !args.files_checked {
        return Some(
            "Nothing was written: check the files under Check these first, then add --files-checked."
                .to_owned(),
        );
    }
    None
}
