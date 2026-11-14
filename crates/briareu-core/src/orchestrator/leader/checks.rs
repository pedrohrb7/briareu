//! Checks (spec 6.4, rule 31): the leader asks Briareu to run allowlisted commands in the
//! orchestration worktree and gets the results as a `check_finished` notice.
//!
//! - **Matching** ([`validate_commands`]): `shlex` splits the command into tokens; a token that
//!   is a shell operator or a command substitution refuses the command; the command is allowed
//!   when the tokens of an allowlist entry are a prefix of its tokens (`npm test` allows
//!   `npm test -- --grep x`, not `npm testing`). Before the allowlist, the git guard
//!   ([`git_guard::classify`], spec 7.1) refuses a command that reaches a remote (unless the
//!   orchestration allows remotes), another folder, another branch or shared git state.
//!   A refusal is all or nothing.
//! - **Running** ([`run_command`]): never through a shell. Each command is the leader of its own
//!   process group, runs with Briareu's environment minus the `GIT_*` repository selection
//!   variables, has its output kept as a bounded tail and is stopped (`SIGTERM`, grace, `SIGKILL`
//!   of the group) when it exceeds `check_timeout` or the check is cancelled.
//! - **Conduct** (the `Conductor` methods): one check at a time per orchestration; a task runs the
//!   commands in order and reports each one to the conductor, which writes the entry and the
//!   row. The last command also finishes the check and queues the notice, in one change set.

use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::process::{ExitStatus, Stdio};
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{Duration, Instant};

#[cfg(windows)]
use process_wrap::tokio::JobObject;
#[cfg(unix)]
use process_wrap::tokio::ProcessGroup;
use process_wrap::tokio::{ChildWrapper, CommandWrap, KillOnDrop};
use serde_json::{Value, json};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::task::JoinHandle;
use tokio_util::sync::CancellationToken;

use super::prompts::{CheckCommandResult, LeaderNotice};
use super::tools::ToolFailure;
use super::{Conductor, ConductorCommand, Model};
use crate::git::REPOSITORY_ENV;
use crate::git_guard::{self, GuardContext};
use crate::id::CheckId;
use crate::log::OrchestratorRecord;
use crate::mcp::tools::RunChecksArgs;
use crate::runner::Timing;
use crate::store::rows::{CheckPatch, CheckRow, CheckState};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// How much of each command's output is kept, from the end (spec 6.4).
pub(crate) const OUTPUT_TAIL_BYTES: usize = 1024 * 1024;

#[cfg(unix)]
const SIGTERM: i32 = 15;

// ---------------------------------------------------------------------------------------------
// Matching
// ---------------------------------------------------------------------------------------------

/// The tokens of `command`, or why it cannot be a check command.
fn tokens(command: &str) -> Result<Vec<String>, String> {
    if command.chars().any(|c| c == '\n' || c == '\r' || c == '\0') {
        return Err("a command must be a single line".to_owned());
    }
    let Some(tokens) = shlex::split(command) else {
        return Err("it has unbalanced quotes or a dangling escape".to_owned());
    };
    if tokens.is_empty() {
        return Err("it is empty".to_owned());
    }
    if let Some(token) = tokens.iter().find(|token| is_shell_syntax(token)) {
        return Err(format!(
            "`{token}` is shell syntax; commands run without a shell, so operators, redirections and substitutions are not available"
        ));
    }
    Ok(tokens)
}

/// A token a shell would treat as an operator, a redirection or a substitution.
fn is_shell_syntax(token: &str) -> bool {
    const OPERATORS: [&str; 6] = [";", "&&", "||", "|", "&", "|&"];
    if OPERATORS.contains(&token) || token.contains('`') || token.contains("$(") {
        return true;
    }
    // `>out`, `<in`, `2>`, `2>>`, `&>`: an optional file descriptor, then a redirection.
    let rest = token.trim_start_matches(|c: char| c.is_ascii_digit() || c == '&');
    if rest.starts_with('>') || rest.starts_with('<') {
        return true;
    }
    // `foo;`, `foo&&`, `foo||` glued to a word.
    token.ends_with(';') || token.ends_with("&&") || token.ends_with("||")
}

/// Every command of a request checked against the allowlist. On success the tokens of each
/// command, in order; otherwise one reason per refused command (nothing runs then).
pub(crate) fn validate_commands(
    commands: &[String],
    allowlist: &[String],
    guard: &GuardContext,
) -> Result<Vec<Vec<String>>, Vec<String>> {
    let allowed: Vec<Vec<String>> = allowlist
        .iter()
        .filter_map(|entry| shlex::split(entry))
        .filter(|entry| !entry.is_empty())
        .collect();
    let mut accepted = Vec::new();
    let mut reasons = Vec::new();
    for command in commands {
        let outcome = tokens(command).and_then(|tokens| {
            if let Some(reach) = git_guard::classify(&git_guard::Command::Argv(&tokens), guard) {
                return Err(format!(
                    "refused by the git guard: {}",
                    git_guard::refusal_reason(&reach)
                ));
            }
            if allowed.iter().any(|entry| tokens.starts_with(entry)) {
                Ok(tokens)
            } else {
                Err("it is not in the allowlist".to_owned())
            }
        });
        match outcome {
            Ok(tokens) => accepted.push(tokens),
            Err(reason) => reasons.push(format!("`{command}`: {reason}")),
        }
    }
    if reasons.is_empty() {
        Ok(accepted)
    } else {
        Err(reasons)
    }
}

// ---------------------------------------------------------------------------------------------
// Running one command
// ---------------------------------------------------------------------------------------------

/// The end of a command's output, bounded.
struct Tail {
    bytes: VecDeque<u8>,
    max: usize,
    cut: bool,
}

impl Tail {
    fn new(max: usize) -> Self {
        Self {
            bytes: VecDeque::new(),
            max,
            cut: false,
        }
    }

    fn push(&mut self, chunk: &[u8]) {
        self.bytes.extend(chunk);
        if self.bytes.len() > self.max {
            let excess = self.bytes.len() - self.max;
            self.bytes.drain(..excess);
            self.cut = true;
        }
    }

    /// The kept text. A cut can fall inside a character, which becomes U+FFFD.
    fn text(&self) -> String {
        let bytes: Vec<u8> = self.bytes.iter().copied().collect();
        String::from_utf8_lossy(&bytes).into_owned()
    }
}

/// Copies a pipe into the shared tail until it closes.
async fn pump(mut reader: impl AsyncRead + Unpin, tail: Arc<Mutex<Tail>>) {
    let mut chunk = [0_u8; 8192];
    loop {
        match reader.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(read) => tail
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(&chunk[..read]),
        }
    }
}

/// How one command ended.
#[derive(Debug)]
pub(crate) struct CommandRun {
    pub(crate) result: CheckCommandResult,
    /// The check was cancelled while it ran: the result is partial and must not be recorded.
    pub(crate) cancelled: bool,
}

/// The process of a command: a group leader, killed when dropped, output piped, no input.
fn spawn(argv: &[String], cwd: &Path) -> std::io::Result<Box<dyn ChildWrapper>> {
    let (program, args) = argv
        .split_first()
        .ok_or_else(|| std::io::Error::new(std::io::ErrorKind::InvalidInput, "an empty command"))?;
    let mut command = CommandWrap::with_new(program, |command| {
        command
            .args(args)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        for name in REPOSITORY_ENV {
            command.env_remove(name);
        }
    });
    #[cfg(unix)]
    command.wrap(ProcessGroup::leader());
    #[cfg(windows)]
    command.wrap(JobObject);
    command.wrap(KillOnDrop);
    command.spawn()
}

/// `SIGKILL` to the whole group; an empty group is not an error worth reporting.
fn kill_group(child: &mut Box<dyn ChildWrapper>) {
    if let Err(error) = child.start_kill() {
        tracing::debug!(%error, "killing the check's process group failed (already gone?)");
    }
}

enum End {
    Exited(std::io::Result<ExitStatus>),
    TimedOut,
    Cancelled,
}

/// Runs `argv` in `cwd` without a shell. `timeout` bounds the whole command; `cancel` stops it.
/// Output (stdout and stderr, interleaved as they arrive) is kept as a tail of `tail_max` bytes.
pub(crate) async fn run_command(
    command: &str,
    argv: &[String],
    cwd: &Path,
    timing: &Timing,
    tail_max: usize,
    cancel: &CancellationToken,
) -> CommandRun {
    let started = Instant::now();
    let finished = |exit_code, signal, timed_out, output: String, cut| CommandRun {
        result: CheckCommandResult {
            command: command.to_owned(),
            exit_code,
            signal,
            duration_ms: u64::try_from(started.elapsed().as_millis()).unwrap_or(u64::MAX),
            timed_out,
            output,
            output_truncated: cut,
        },
        cancelled: false,
    };
    let mut child = match spawn(argv, cwd) {
        Ok(child) => child,
        Err(error) => {
            let program = argv.first().map_or("", String::as_str);
            return finished(
                None,
                None,
                false,
                format!("could not start `{program}`: {error}\n"),
                false,
            );
        }
    };
    let tail = Arc::new(Mutex::new(Tail::new(tail_max)));
    let mut pumps: Vec<JoinHandle<()>> = Vec::new();
    if let Some(stdout) = child.stdout().take() {
        pumps.push(tokio::spawn(pump(stdout, Arc::clone(&tail))));
    }
    if let Some(stderr) = child.stderr().take() {
        pumps.push(tokio::spawn(pump(stderr, Arc::clone(&tail))));
    }

    let end = tokio::select! {
        status = child.wait() => End::Exited(status),
        () = tokio::time::sleep(timing.check_timeout) => End::TimedOut,
        () = cancel.cancelled() => End::Cancelled,
    };
    let (status, timed_out, cancelled) = match end {
        End::Exited(status) => (status, false, false),
        End::TimedOut => (stop(&mut child, timing.kill_grace).await, true, false),
        End::Cancelled => (stop(&mut child, timing.kill_grace).await, false, true),
    };

    // The pipes close with the process; a background process may keep them open, so the group
    // is killed after the drain either way.
    let drain = async {
        for pump in &mut pumps {
            let _ = pump.await;
        }
    };
    if tokio::time::timeout(timing.pipe_drain, drain)
        .await
        .is_err()
    {
        tracing::warn!("a process outside the check's process group still holds its pipes");
    }
    kill_group(&mut child);
    for pump in &pumps {
        pump.abort();
    }

    let (output, cut) = {
        let tail = tail.lock().unwrap_or_else(PoisonError::into_inner);
        (tail.text(), tail.cut)
    };
    let (code, signal) = match status {
        Ok(status) => (status.code(), signal_of(status)),
        Err(error) => {
            tracing::warn!(%error, "waiting for a check command failed");
            (None, None)
        }
    };
    let mut run = finished(code, signal, timed_out, output, cut);
    run.cancelled = cancelled;
    run
}

/// Polite stop, grace period, forced kill of the group. Returns the exit status.
async fn stop(child: &mut Box<dyn ChildWrapper>, grace: Duration) -> std::io::Result<ExitStatus> {
    #[cfg(unix)]
    if let Err(error) = child.signal(SIGTERM) {
        tracing::debug!(%error, "SIGTERM to the check's process group failed (already gone?)");
    }
    // A job object cannot be asked to terminate: the whole job dies at once.
    #[cfg(not(unix))]
    kill_group(child);
    match tokio::time::timeout(grace, child.wait()).await {
        Ok(status) => status,
        Err(_) => {
            kill_group(child);
            child.wait().await
        }
    }
}

#[cfg(unix)]
fn signal_of(status: ExitStatus) -> Option<i32> {
    std::os::unix::process::ExitStatusExt::signal(&status)
}

#[cfg(not(unix))]
fn signal_of(_status: ExitStatus) -> Option<i32> {
    None
}

// ---------------------------------------------------------------------------------------------
// The conductor's side
// ---------------------------------------------------------------------------------------------

/// The folder the checks run in: the orchestration worktree, which must be recorded and an
/// absolute path. The git guard is built from it, so a missing one refuses the checks (fail
/// closed) instead of weakening the guard.
fn checks_worktree(recorded: Option<&str>) -> Result<PathBuf, String> {
    match recorded.map(PathBuf::from) {
        Some(path) if path.is_absolute() => Ok(path),
        Some(path) if !path.as_os_str().is_empty() => Err(format!(
            "the orchestration worktree {} is not an absolute path",
            path.display()
        )),
        _ => Err("the orchestration has no worktree".to_owned()),
    }
}

/// The check the conductor is running.
pub(super) struct RunningCheck {
    pub(super) check_id: CheckId,
    cancel: CancellationToken,
    task: JoinHandle<()>,
}

impl Conductor {
    /// `run_checks` (rule 31): refuses everything or starts the check and returns at once.
    pub(super) async fn run_checks(&mut self, args: RunChecksArgs) -> Result<Value, ToolFailure> {
        let refuse = |message: String| Err(ToolFailure::Refused(message));
        if self.model.is_terminal() {
            return refuse(format!(
                "the orchestration is {}; nothing can be checked",
                self.model.phase().as_str()
            ));
        }
        if let Some(running) = self
            .model
            .checks
            .iter()
            .find(|check| check.state == CheckState::Running)
        {
            return refuse(format!(
                "check {} is still running; wait for its results before asking for another",
                running.reference
            ));
        }
        let allowlist = self.model.orchestration.allowed_commands.clone();
        let guard_worktree =
            match checks_worktree(self.model.orchestration.orchestration_worktree.as_deref()) {
                Ok(worktree) => worktree,
                Err(message) => return refuse(message),
            };
        let aliases = {
            let worktree = guard_worktree.clone();
            tokio::task::spawn_blocking(move || git_guard::read_config_aliases(&worktree))
                .await
                .unwrap_or_default()
        };
        let guard = GuardContext::new(
            guard_worktree.clone(),
            self.model
                .orchestration
                .orchestration_branch
                .clone()
                .unwrap_or_default(),
            self.model.orchestration.allow_git_remotes,
        )
        .with_aliases(aliases);
        let argvs = match validate_commands(&args.commands, &allowlist, &guard) {
            Ok(argvs) => argvs,
            Err(reasons) => {
                let listed = if allowlist.is_empty() {
                    "none".to_owned()
                } else {
                    allowlist
                        .iter()
                        .map(|entry| format!("`{entry}`"))
                        .collect::<Vec<_>>()
                        .join(", ")
                };
                let message = format!(
                    "No command was run. Refused: {}. Allowed commands (a command may extend one with more arguments): {listed}",
                    reasons.join("; ")
                );
                let entry = self.leader_entry(OrchestratorRecord::CheckRefused {
                    commands: args.commands,
                    reasons,
                });
                self.apply(vec![entry], Vec::new()).await?;
                return Err(ToolFailure::Logged(message));
            }
        };
        let worktree = guard_worktree;
        if !tokio::fs::try_exists(&worktree).await.unwrap_or(false) {
            return refuse(format!(
                "the orchestration worktree {} is missing",
                worktree.display()
            ));
        }

        let highest = Model::highest_ref(
            'c',
            self.model
                .checks
                .iter()
                .map(|check| check.reference.as_str()),
        );
        let reference = format!("c{}", highest + 1);
        let check_id = CheckId::new();
        let row = CheckRow {
            id: check_id,
            orchestration_id: self.id,
            reference: reference.clone(),
            commands: args.commands.clone(),
            state: CheckState::Running,
            results: json!([]),
            requested_at: unix_millis(),
            ended_at: None,
            last_event_id: 0,
        };
        let entry = self.leader_entry(OrchestratorRecord::CheckRequested {
            check_id,
            commands: args.commands.clone(),
        });
        self.apply(vec![entry], vec![RowChange::InsertCheck(row)])
            .await?;

        let cancel = CancellationToken::new();
        let task = self.inner.runtime.spawn(run_check(
            self.mailbox.clone(),
            check_id,
            args.commands.into_iter().zip(argvs).collect(),
            worktree,
            self.inner.config.timing,
            cancel.clone(),
        ));
        self.check = Some(RunningCheck {
            check_id,
            cancel,
            task,
        });
        Ok(json!({
            "check": reference,
            "status": "started; results will arrive as a message",
        }))
    }

    /// One command of the running check ended (rule 31, spec 6.4): its entry and result are
    /// written; after the last one the check is finished and the leader is told.
    pub(super) async fn on_check_command(
        &mut self,
        check_id: CheckId,
        index: u32,
        result: CheckCommandResult,
    ) {
        if let Err(error) = self.refresh().await {
            tracing::warn!(%error, "could not re-read the orchestration after a check command");
        }
        let Some(check) = self
            .model
            .checks
            .iter()
            .find(|check| check.id == check_id && check.state == CheckState::Running)
            .cloned()
        else {
            return;
        };
        let mut results: Vec<CheckCommandResult> = check
            .results
            .as_array()
            .map(|items| {
                items
                    .iter()
                    .filter_map(|item| serde_json::from_value(item.clone()).ok())
                    .collect()
            })
            .unwrap_or_default();
        if results.len() != index as usize {
            return;
        }
        let entry = self.leader_entry(OrchestratorRecord::CheckCommandFinished {
            check_id,
            index,
            command: result.command.clone(),
            exit_code: result.exit_code,
            signal: result.signal,
            duration_ms: result.duration_ms,
            timed_out: result.timed_out,
            output: result.output.clone(),
            output_truncated: result.output_truncated,
        });
        results.push(result);
        let last = results.len() == check.commands.len();
        let mut patch = CheckPatch {
            results: Some(serde_json::to_value(&results).unwrap_or_else(|_| json!([]))),
            ..CheckPatch::default()
        };
        let mut changes = Vec::new();
        if last {
            patch.state = Some(CheckState::Finished);
            patch.ended_at = Some(unix_millis());
            changes.extend(self.notice_changes(&[LeaderNotice::CheckFinished {
                check_ref: check.reference.clone(),
                results,
            }]));
        }
        changes.push(RowChange::PatchCheck(check_id, patch));
        if let Err(error) = self.apply(vec![entry], changes).await {
            tracing::error!(%error, "could not record a check command");
            return;
        }
        if last {
            self.check = None;
            self.after_change().await;
        }
    }

    /// Stops the running check, if any, and records why: `Cancelled` (the orchestration was
    /// cancelled or approved) or `Interrupted` (the app is closing).
    pub(super) async fn stop_check(&mut self, state: CheckState) {
        let Some(running) = self.check.take() else {
            return;
        };
        running.cancel.cancel();
        let timing = self.inner.config.timing;
        let bound = timing.kill_grace + timing.pipe_drain * 2 + Duration::from_secs(5);
        if tokio::time::timeout(bound, running.task).await.is_err() {
            tracing::warn!("a check did not stop in time");
        }
        let record = match state {
            CheckState::Interrupted => OrchestratorRecord::CheckInterrupted {
                check_id: running.check_id,
            },
            _ => OrchestratorRecord::CheckCancelled {
                check_id: running.check_id,
            },
        };
        let entry = self.leader_entry(record);
        let change = RowChange::PatchCheck(
            running.check_id,
            CheckPatch {
                state: Some(state),
                ended_at: Some(unix_millis()),
                ..CheckPatch::default()
            },
        );
        if let Err(error) = self.apply(vec![entry], vec![change]).await {
            tracing::error!(%error, "could not record that a check was stopped");
        }
    }

    /// Whether a check is running (the conductor's own view and the row's).
    pub(super) fn check_running(&self) -> bool {
        self.check.is_some()
            || self
                .model
                .checks
                .iter()
                .any(|check| check.state == CheckState::Running)
    }
}

/// The task of one check: runs the commands in order and reports each to the conductor.
async fn run_check(
    mailbox: tokio::sync::mpsc::Sender<ConductorCommand>,
    check_id: CheckId,
    commands: Vec<(String, Vec<String>)>,
    cwd: PathBuf,
    timing: Timing,
    cancel: CancellationToken,
) {
    for (index, (command, argv)) in commands.into_iter().enumerate() {
        if cancel.is_cancelled() {
            return;
        }
        let run = run_command(&command, &argv, &cwd, &timing, OUTPUT_TAIL_BYTES, &cancel).await;
        if run.cancelled {
            return;
        }
        let done = ConductorCommand::CheckCommandDone {
            check_id,
            index: u32::try_from(index).unwrap_or(u32::MAX),
            result: run.result,
        };
        if mailbox.send(done).await.is_err() {
            return;
        }
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    fn list(entries: &[&str]) -> Vec<String> {
        entries.iter().map(|entry| (*entry).to_owned()).collect()
    }

    fn check(commands: &[&str], allowlist: &[&str]) -> Result<Vec<Vec<String>>, Vec<String>> {
        validate_commands(&list(commands), &list(allowlist), &guard(false))
    }

    fn guard(allow_remotes: bool) -> GuardContext {
        GuardContext::new("/work/tree", "briareu/aec2d48a/own", allow_remotes)
    }

    #[test]
    fn checks_without_a_usable_worktree_are_refused() {
        assert!(
            checks_worktree(None)
                .expect_err("none")
                .contains("no worktree")
        );
        assert!(checks_worktree(Some("")).is_err());
        assert!(checks_worktree(Some("relative/tree")).is_err());
        assert_eq!(
            checks_worktree(Some("/work/tree")),
            Ok(PathBuf::from("/work/tree"))
        );
    }

    #[test]
    fn the_git_guard_refuses_before_the_allowlist_matches() {
        let reasons = check(&["git push origin main"], &["git"]).expect_err("refused");
        assert!(reasons[0].contains("git guard") && reasons[0].contains("git remotes"));
        for command in [
            "git -C /other status",
            "git checkout other",
            "git config user.name x",
            "git tag v1",
            "git update-ref refs/heads/x HEAD",
            "env git push",
        ] {
            assert!(check(&[command], &["git", "env"]).is_err(), "{command}");
        }
        assert!(check(&["git status"], &["git"]).is_ok());
        assert!(check(&["git checkout briareu/aec2d48a/own"], &["git"]).is_ok());
    }

    #[test]
    fn a_remote_command_passes_the_guard_only_with_the_opt_in_and_the_allowlist() {
        let commands = list(&["git push origin main"]);
        let allowed = validate_commands(&commands, &list(&["git push"]), &guard(true));
        assert!(allowed.is_ok());
        let not_listed = validate_commands(&commands, &list(&["npm"]), &guard(true));
        assert!(not_listed.expect_err("refused")[0].contains("allowlist"));
        // Other reaches stay refused with the opt-in.
        let other = list(&["git checkout other"]);
        assert!(validate_commands(&other, &list(&["git"]), &guard(true)).is_err());
    }

    #[test]
    fn an_allowlist_entry_allows_its_extensions_by_whole_tokens() {
        let tokens = check(&["npm test -- --grep x"], &["npm test"]).expect("allowed");
        assert_eq!(tokens, vec![list(&["npm", "test", "--", "--grep", "x"])]);
        assert!(check(&["npm test"], &["npm test"]).is_ok());
        assert!(check(&["npm testing"], &["npm test"]).is_err());
        assert!(check(&["npm"], &["npm test"]).is_err());
        assert!(check(&["cargo test"], &["npm test"]).is_err());
        assert!(check(&["npm test"], &[]).is_err());
        // Quoting in the entry and in the command is token-wise.
        assert!(check(&["cargo   test"], &["cargo 'test'"]).is_ok());
    }

    #[test]
    fn shell_operators_redirections_and_substitutions_are_refused() {
        for command in [
            "npm test ; rm -rf /",
            "npm test && echo hi",
            "npm test || true",
            "npm test | tee out",
            "npm test &",
            "npm test > out.txt",
            "npm test >> out.txt",
            "npm test >out.txt",
            "npm test < in.txt",
            "npm test 2> err.txt",
            "npm test 2>&1",
            "npm test &> all.txt",
            "npm test `whoami`",
            "npm test $(whoami)",
            "npm test;",
            "npm test --x=\"$(id)\"",
        ] {
            assert!(check(&[command], &["npm"]).is_err(), "{command}");
        }
        // Operators inside a quoted argument are plain text for a program run without a shell.
        assert!(check(&["npm test -- \"a && b\""], &["npm"]).is_ok());
    }

    #[test]
    fn unparsable_quoting_and_multiline_commands_are_refused() {
        assert!(check(&["npm test 'unclosed"], &["npm"]).is_err());
        assert!(check(&["npm test\nrm -rf /"], &["npm"]).is_err());
        assert!(check(&["   "], &["npm"]).is_err());
    }

    #[test]
    fn one_bad_command_refuses_the_whole_request_and_every_reason_is_listed() {
        let reasons =
            check(&["npm test", "rm -rf /", "npm test; x"], &["npm test"]).expect_err("refused");
        assert_eq!(reasons.len(), 2, "{reasons:?}");
        assert!(reasons[0].contains("rm -rf /") && reasons[0].contains("allowlist"));
        assert!(reasons[1].contains("shell syntax"));
    }

    fn timing(check_timeout: Duration) -> Timing {
        Timing {
            kill_grace: Duration::from_secs(5),
            pipe_drain: Duration::from_secs(2),
            check_timeout,
            ..Timing::default()
        }
    }

    async fn run(argv: &[&str], timeout: Duration, tail: usize) -> CommandRun {
        let dir = tempfile::tempdir().expect("dir");
        run_command(
            &argv.join(" "),
            &list(argv),
            dir.path(),
            &timing(timeout),
            tail,
            &CancellationToken::new(),
        )
        .await
    }

    #[tokio::test]
    async fn a_command_runs_without_a_shell_and_reports_its_exit_and_output() {
        let ok = run(&["echo", "$HOME;", "a|b"], Duration::from_secs(30), 1024).await;
        // No shell: the text is printed as it is.
        assert_eq!(ok.result.output, "$HOME; a|b\n");
        assert_eq!(ok.result.exit_code, Some(0));
        assert!(!ok.result.timed_out && !ok.cancelled);

        let failed = run(&["false"], Duration::from_secs(30), 1024).await;
        assert_eq!(failed.result.exit_code, Some(1));

        let missing = run(&["definitely-not-a-program"], Duration::from_secs(30), 1024).await;
        assert_eq!(missing.result.exit_code, None);
        assert!(missing.result.output.contains("could not start"));
    }

    #[tokio::test]
    async fn the_output_keeps_its_end_and_says_it_was_cut() {
        let run = run(&["seq", "1", "2000"], Duration::from_secs(30), 100).await;
        assert!(run.result.output_truncated);
        assert!(run.result.output.len() <= 100);
        assert!(
            run.result.output.ends_with("2000\n"),
            "{}",
            run.result.output
        );
    }

    #[tokio::test]
    async fn exceeding_the_timeout_stops_the_command_and_marks_it() {
        let started = Instant::now();
        let run = run(&["sleep", "60"], Duration::from_millis(200), 1024).await;
        assert!(run.result.timed_out);
        assert_eq!(run.result.exit_code, None);
        assert_eq!(run.result.signal, Some(SIGTERM));
        assert!(started.elapsed() < Duration::from_secs(30));
    }

    #[tokio::test]
    async fn cancelling_stops_the_command_and_flags_the_run() {
        let dir = tempfile::tempdir().expect("dir");
        let cancel = CancellationToken::new();
        let stopper = cancel.clone();
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_millis(200)).await;
            stopper.cancel();
        });
        let run = run_command(
            "sleep 60",
            &list(&["sleep", "60"]),
            dir.path(),
            &timing(Duration::from_secs(60)),
            1024,
            &cancel,
        )
        .await;
        assert!(run.cancelled && !run.result.timed_out);
    }
}
