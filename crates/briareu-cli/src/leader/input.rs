//! The user's side of the loop: lines from stdin and the commands they spell.

use std::io::BufRead;

use tokio::sync::mpsc;

/// Reads stdin on its own thread and sends each line. The channel closes at end of input.
/// A plain thread, not `tokio::io::stdin`: a blocked tokio stdin read would keep the runtime
/// from shutting down.
pub fn spawn() -> mpsc::UnboundedReceiver<String> {
    let (sender, receiver) = mpsc::unbounded_channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if sender.send(line).is_err() {
                break;
            }
        }
    });
    receiver
}

/// What the user can type in human mode (spec 8).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Command {
    Help,
    Status,
    Plan,
    Approve,
    Reject(String),
    Answer {
        reference: String,
        text: String,
    },
    Tell(String),
    ApproveResult,
    Changes(String),
    /// `apply`, `apply yes`, `apply markers`.
    Apply(ApplyStep),
    /// `diff <number or path> [whole]`: one file of the last preview. An empty `target` is a
    /// usage error the loop reports without forgetting the preview.
    Diff {
        target: String,
        whole: bool,
    },
    Undo,
    /// Retired: answers that Apply replaced it.
    Merge,
    Restart,
    Cancel,
    Quit,
}

/// The three forms of `apply`: look, apply, apply with conflict markers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ApplyStep {
    Preview,
    Yes,
    Markers,
}

/// The commands in the order `help` lists them.
pub const HELP: &[&str] = &[
    "plan                      show the plan that waits for you",
    "approve                   approve that plan",
    "reject <feedback>         send it back to the leader",
    "answer <q-ref> <text>     answer a question, for example: answer q2 use sqlite",
    "tell <text>               send the leader a message",
    "approve-result            accept the final result",
    "changes <feedback>        ask for changes to the final result",
    "apply                     show what applying the finished work to your folder would do",
    "apply yes                 apply it: uncommitted changes in your folder",
    "apply markers             apply with conflict markers, after an `apply` that listed conflicts",
    "diff <n|path> [whole]     the changes of one file of the last `apply` preview",
    "undo                      undo the latest apply",
    "restart                   start a stopped or interrupted leader again (also: resume)",
    "cancel                    cancel the whole orchestration",
    "status                    show where things stand and what needs you",
    "quit                      leave; `briareu resume` continues later",
];

/// Parses one line. `Ok(None)` for an empty line; `Err` carries the usage message.
pub fn parse(line: &str) -> Result<Option<Command>, String> {
    let line = line.trim();
    if line.is_empty() {
        return Ok(None);
    }
    let (word, rest) = line
        .split_once(char::is_whitespace)
        .map_or((line, ""), |(word, rest)| (word, rest.trim()));
    let need = |usage: &str| -> Result<String, String> {
        if rest.is_empty() {
            Err(format!("usage: {usage}"))
        } else {
            Ok(rest.to_owned())
        }
    };
    let no_args = |command: Command| -> Result<Option<Command>, String> {
        if rest.is_empty() {
            Ok(Some(command))
        } else {
            Err(format!("`{word}` takes no arguments"))
        }
    };
    match word.to_ascii_lowercase().as_str() {
        "help" | "?" => no_args(Command::Help),
        "status" => no_args(Command::Status),
        "plan" => no_args(Command::Plan),
        "approve" => no_args(Command::Approve),
        "reject" => need("reject <feedback>").map(|text| Some(Command::Reject(text))),
        "answer" => {
            let usage = "answer <q-ref> <text>";
            let (reference, text) = need(usage)?
                .split_once(char::is_whitespace)
                .map(|(reference, text)| (reference.to_owned(), text.trim().to_owned()))
                .filter(|(_, text)| !text.is_empty())
                .ok_or_else(|| format!("usage: {usage}"))?;
            Ok(Some(Command::Answer { reference, text }))
        }
        "tell" => need("tell <text>").map(|text| Some(Command::Tell(text))),
        "approve-result" => no_args(Command::ApproveResult),
        "changes" => need("changes <feedback>").map(|text| Some(Command::Changes(text))),
        "apply" => match rest.to_ascii_lowercase().as_str() {
            "" => Ok(Some(Command::Apply(ApplyStep::Preview))),
            "yes" => Ok(Some(Command::Apply(ApplyStep::Yes))),
            "markers" => Ok(Some(Command::Apply(ApplyStep::Markers))),
            _ => Err("usage: apply [yes|markers]".to_owned()),
        },
        "diff" => Ok(Some(parse_diff(rest))),
        "undo" => no_args(Command::Undo),
        "merge" => no_args(Command::Merge),
        "restart" | "resume" => no_args(Command::Restart),
        "cancel" => no_args(Command::Cancel),
        "quit" | "exit" => no_args(Command::Quit),
        other => Err(format!("unknown command `{other}`; `help` lists them")),
    }
}

/// `diff <number or path> [whole]`: a trailing `whole` word asks for the whole file; a path
/// may hold spaces.
fn parse_diff(rest: &str) -> Command {
    match rest.rsplit_once(char::is_whitespace) {
        Some((target, word)) if word.eq_ignore_ascii_case("whole") => Command::Diff {
            target: target.trim().to_owned(),
            whole: true,
        },
        _ => Command::Diff {
            target: rest.to_owned(),
            whole: false,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn commands_parse_with_their_arguments() {
        assert_eq!(parse("  "), Ok(None));
        assert_eq!(parse("approve"), Ok(Some(Command::Approve)));
        assert_eq!(
            parse("reject  too big, split it "),
            Ok(Some(Command::Reject("too big, split it".into())))
        );
        assert_eq!(
            parse("answer q2 use sqlite, please"),
            Ok(Some(Command::Answer {
                reference: "q2".into(),
                text: "use sqlite, please".into()
            }))
        );
        assert_eq!(parse("resume"), Ok(Some(Command::Restart)));
        assert_eq!(parse("APPROVE-RESULT"), Ok(Some(Command::ApproveResult)));
        assert_eq!(parse("apply"), Ok(Some(Command::Apply(ApplyStep::Preview))));
        assert_eq!(
            parse(" apply  Yes "),
            Ok(Some(Command::Apply(ApplyStep::Yes)))
        );
        assert_eq!(
            parse("apply markers"),
            Ok(Some(Command::Apply(ApplyStep::Markers)))
        );
        assert_eq!(parse("undo"), Ok(Some(Command::Undo)));
    }

    #[test]
    fn diff_takes_a_number_or_a_path_and_an_optional_whole() {
        let diff = |target: &str, whole: bool| {
            Ok(Some(Command::Diff {
                target: target.into(),
                whole,
            }))
        };
        assert_eq!(parse("diff 2"), diff("2", false));
        assert_eq!(parse("diff 2 whole"), diff("2", true));
        assert_eq!(parse("DIFF src/a b.rs  WHOLE"), diff("src/a b.rs", true));
        assert_eq!(parse("diff src/a.rs"), diff("src/a.rs", false));
        assert_eq!(parse("diff whole"), diff("whole", false));
        assert_eq!(parse("diff"), diff("", false));
    }

    #[test]
    fn missing_arguments_and_unknown_words_say_what_to_type() {
        assert_eq!(parse("reject"), Err("usage: reject <feedback>".into()));
        assert_eq!(
            parse("answer q2"),
            Err("usage: answer <q-ref> <text>".into())
        );
        assert_eq!(parse("answer"), Err("usage: answer <q-ref> <text>".into()));
        assert_eq!(parse("merge now"), Err("`merge` takes no arguments".into()));
        assert_eq!(parse("apply now"), Err("usage: apply [yes|markers]".into()));
        assert_eq!(parse("undo it"), Err("`undo` takes no arguments".into()));
        assert!(
            parse("dance")
                .unwrap_err()
                .contains("unknown command `dance`")
        );
    }
}
