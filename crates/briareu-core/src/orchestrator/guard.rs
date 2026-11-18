//! The guard registry: what the hook endpoint knows about each running worker, and the
//! observation layer built on it (spec 7.2 and 7.4).
//!
//! A worker is registered when it launches ([`Guard::register`]) with its worktree, its own
//! branch and whether its orchestration allows git remotes. From then on:
//!
//! - **`PreToolUse`** ([`HookSink::handle`] with [`HookKind::Pre`]): the command of a `Bash`,
//!   `Monitor` or `PowerShell` call is classified with the git guard (a `PowerShell` command in
//!   the text mode of a `Bash` one). A reach beyond the worktree is refused with the guard's
//!   reason and recorded (`git_command_refused`); anything else gets no answer, so the normal
//!   permission flow decides. The call's `tool_use_id` is remembered either way, with the
//!   command that was judged. A `Monitor` call without a command (a URL) has nothing to
//!   classify and is remembered as seen. A `cwd` outside the worktree is refused itself. An
//!   `Agent` call is not a command: it goes to the subagent gate (`agent_defs`), which refuses a
//!   subagent that asks for its own worktree, or that it cannot look up, and records it
//!   (`subagent_refused`).
//! - **`PostToolUse` and `PostToolUseFailure`**: the payload carries the command that ran. When it
//!   differs from the judged one (a hook of the user's rewrote it, rule 17) it is classified now;
//!   a command the guard would have refused marks the call refused and is recorded
//!   (`git_command_refused` with `rewritten: true`). A remote command that ran because the
//!   orchestration allows remotes is recorded (`git_remote_command`) with a notice.
//! - **Observation** ([`ToolObserver`]): the runner asks, for every command result that is not a
//!   denial, whether the hook had seen the call. A call the hook never saw, or had refused, means
//!   the guard was not active: the runner stops the worker (`guard_bypassed`).
//!
//! The guard writes through the store's channel only, and answers a refusal even when the store is
//! gone. Commands are classified, recorded and shown to the user; they are never logged here.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use tokio::sync::{mpsc, oneshot};

use super::agent_defs::{AgentDefs, Folders, Verdict};
use crate::event::{LoadedConfig, LoadedPlugin};
use crate::git_guard::{self, Command, GuardContext};
use crate::id::{NoticeId, OrchestrationId, WorkerId};
use crate::log::{EntryBody, GitReach, NoticeBody, OrchestratorRecord, SubagentRefusal};
use crate::mcp::auth::Caller;
use crate::mcp::hooks::{HookCall, HookDelivery, HookKind, HookSink, HookTool};
use crate::runner::{Seen, ToolObserver};
use crate::store::rows::{NoticeKind, NoticeRow};
use crate::store::unix_millis;
use crate::store::writer::WriteMsg;
use crate::store::writer::apply::{ChangeSet, NewEntry, RowChange};

/// The longest command kept in a record or a notice, in bytes.
const COMMAND_MAX: usize = 4096;

/// Who a worker is, for the guard.
#[derive(Debug, Clone)]
pub(crate) struct WorkerSpec {
    pub(crate) orchestration_id: OrchestrationId,
    pub(crate) worker_id: WorkerId,
    /// The worker's worktree (absolute): the only folder its git commands may work in.
    pub(crate) worktree: PathBuf,
    /// The orchestration's repository root, as Briareu stored it: where the untracked project
    /// agents live. Never derived from the worktree, which the worker can write.
    pub(crate) repo_root: PathBuf,
    /// The worker's own branch.
    pub(crate) branch: String,
    /// The orchestration lets agents use git remotes.
    pub(crate) allow_remotes: bool,
}

/// The agent the CLI runs when an `Agent` call names none.
const DEFAULT_AGENT: &str = "general-purpose";

/// What the hook decided for one call, with the command it judged.
#[derive(Debug, Clone)]
struct Judged {
    verdict: Seen,
    /// The command classified, when the call had one. Compared with the command a PostToolUse
    /// payload says ran.
    command: Option<String>,
}

/// The hook state of one worker.
struct WorkerGuard {
    spec: WorkerSpec,
    /// What the hook decided for each `tool_use_id` it saw.
    seen: Mutex<HashMap<String, Judged>>,
    /// The subagent definitions read so far, cached by path and modification time.
    defs: Arc<AgentDefs>,
    /// The plugins of the newest `ConfigLoaded` the session reported.
    plugins: Mutex<Vec<LoadedPlugin>>,
}

impl WorkerGuard {
    fn remember(&self, tool_use_id: &str, verdict: Seen) {
        self.remember_judged(tool_use_id, verdict, None);
    }

    fn remember_judged(&self, tool_use_id: &str, verdict: Seen, command: Option<String>) {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(tool_use_id.to_owned(), Judged { verdict, command });
    }

    fn judged(&self, tool_use_id: &str) -> Option<Judged> {
        self.seen
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(tool_use_id)
            .cloned()
    }

    fn verdict(&self, tool_use_id: &str) -> Option<Seen> {
        self.judged(tool_use_id).map(|judged| judged.verdict)
    }
}

/// What the git guard says about one command.
enum Judgement {
    Allowed,
    Refused {
        reach: GitReach,
        reason: String,
    },
    /// It could not be classified: fail closed.
    Unchecked,
}

/// The registry of running workers, shared by the hook endpoint and the dispatchers.
pub(crate) struct Guard {
    tx: mpsc::Sender<WriteMsg>,
    workers: Mutex<HashMap<WorkerId, Arc<WorkerGuard>>>,
    /// The user's Claude Code folder, whose `agents/` holds the user's subagents; `None` reads
    /// none (those agents are then unknown and refused).
    claude_config_dir: Option<PathBuf>,
}

impl Guard {
    pub(crate) fn new(tx: mpsc::Sender<WriteMsg>, claude_config_dir: Option<PathBuf>) -> Arc<Self> {
        Arc::new(Self {
            tx,
            workers: Mutex::default(),
            claude_config_dir,
        })
    }

    /// Whether `worker` has a registration (tests).
    #[cfg(test)]
    pub(crate) fn is_registered(&self, worker: WorkerId) -> bool {
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .contains_key(&worker)
    }

    /// Registers a worker for the length of its run; dropping the [`Registration`] removes it.
    pub(crate) fn register(self: &Arc<Self>, spec: WorkerSpec) -> Registration {
        let entry = Arc::new(WorkerGuard {
            spec,
            seen: Mutex::default(),
            defs: Arc::default(),
            plugins: Mutex::default(),
        });
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(entry.spec.worker_id, Arc::clone(&entry));
        Registration {
            guard: Arc::clone(self),
            entry,
        }
    }

    fn find(&self, caller: &Caller) -> Option<Arc<WorkerGuard>> {
        self.workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(&caller.worker_id())
            .filter(|entry| entry.spec.orchestration_id == caller.orchestration_id())
            .cloned()
    }

    /// Writes one change set and waits for its commit. A store that is gone is only logged: the
    /// answer to the hook does not depend on it.
    async fn write(
        &self,
        spec: &WorkerSpec,
        record: OrchestratorRecord,
        notice: Option<NoticeRow>,
    ) {
        let (ack, answer) = oneshot::channel();
        let set = ChangeSet {
            orchestration_id: spec.orchestration_id,
            entries: vec![NewEntry {
                worker_id: spec.worker_id,
                body: EntryBody::Orchestrator { record },
            }],
            changes: notice.into_iter().map(RowChange::InsertNotice).collect(),
            ack: Some(ack),
        };
        if self.tx.send(WriteMsg::Apply(set)).await.is_err() {
            tracing::warn!("the store is gone; a guard record was not written");
            return;
        }
        match answer.await {
            Ok(Ok(_)) => {}
            Ok(Err(error)) => tracing::error!(%error, "the store refused a guard record"),
            Err(_) => tracing::warn!("the store is gone; a guard record was not written"),
        }
    }

    /// Classifies `command` as the guard does before it runs: the `cwd` must be inside the
    /// worktree, then the command itself is read.
    async fn judge(
        &self,
        entry: &WorkerGuard,
        cwd: Option<&str>,
        command: &str,
        allow_remotes: bool,
    ) -> Judgement {
        let cwd_real = match cwd {
            Some(cwd) => {
                // Resolved now, not at registration: the worktree is created after that.
                let worktree = entry.spec.worktree.clone();
                let owned = cwd.to_owned();
                let found = tokio::task::spawn_blocking(move || resolve_cwd(&worktree, &owned))
                    .await
                    .ok()
                    .flatten();
                let Some(found) = found else {
                    return Judgement::Refused {
                        reach: GitReach::OtherRepository {
                            path: cwd.to_owned(),
                        },
                        reason: format!(
                            "the command runs in {cwd}, outside this agent's worktree; commands run only in the worktree"
                        ),
                    };
                };
                Some(found)
            }
            None => None,
        };
        match classify(&entry.spec, command, allow_remotes, cwd_real).await {
            Ok(None) => Judgement::Allowed,
            Ok(Some(reach)) => {
                let reason = git_guard::refusal_reason(&reach);
                Judgement::Refused { reach, reason }
            }
            Err(()) => Judgement::Unchecked,
        }
    }

    async fn pre(&self, entry: &WorkerGuard, call: HookCall) -> Option<String> {
        if call.tool == HookTool::Agent {
            return self.agent(entry, call).await;
        }
        let Some(command) = call.command.as_deref() else {
            // A `Monitor` call that watches a URL: no command to classify.
            entry.remember(&call.tool_use_id, Seen::Allowed);
            return None;
        };
        match self
            .judge(
                entry,
                call.cwd.as_deref(),
                command,
                entry.spec.allow_remotes,
            )
            .await
        {
            Judgement::Allowed => {
                entry.remember_judged(&call.tool_use_id, Seen::Allowed, Some(command.to_owned()));
                None
            }
            Judgement::Refused { reach, reason } => {
                entry.remember(&call.tool_use_id, Seen::Refused);
                self.refused(
                    &entry.spec,
                    &call.tool_use_id,
                    command,
                    reach,
                    reason.clone(),
                    false,
                )
                .await;
                Some(reason)
            }
            Judgement::Unchecked => {
                // Fail closed: a command that cannot be classified does not run.
                entry.remember(&call.tool_use_id, Seen::Refused);
                Some("Briareu could not check this command against its git rules".to_owned())
            }
        }
    }

    /// The subagent gate: refuses a call that asks for its own worktree, whose definition does, or
    /// whose definition cannot be found (fail closed).
    async fn agent(&self, entry: &WorkerGuard, call: HookCall) -> Option<String> {
        let ask = call.agent.unwrap_or_default();
        let name = ask
            .subagent_type
            .filter(|name| !name.is_empty())
            .unwrap_or_else(|| DEFAULT_AGENT.to_owned());
        let refusal = if ask.isolation.as_deref() == Some("worktree") {
            Some(SubagentRefusal::Worktree)
        } else {
            let folders = Folders {
                worktree: entry.spec.worktree.clone(),
                repo_root: entry.spec.repo_root.clone(),
                claude_config_dir: self.claude_config_dir.clone(),
                plugins: entry
                    .plugins
                    .lock()
                    .unwrap_or_else(PoisonError::into_inner)
                    .clone(),
            };
            let (defs, looked_up) = (Arc::clone(&entry.defs), name.clone());
            match tokio::task::spawn_blocking(move || defs.judge(&folders, &looked_up)).await {
                Ok(Verdict::Allowed) => None,
                Ok(Verdict::Worktree) => Some(SubagentRefusal::Worktree),
                Ok(Verdict::Unknown) => Some(SubagentRefusal::UnknownDefinition),
                Err(error) => {
                    tracing::error!(%error, "the subagent lookup task failed");
                    Some(SubagentRefusal::UnknownDefinition)
                }
            }
        };
        let Some(refusal) = refusal else {
            entry.remember(&call.tool_use_id, Seen::Allowed);
            return None;
        };
        entry.remember(&call.tool_use_id, Seen::Refused);
        tracing::info!(
            worker_id = %entry.spec.worker_id,
            orchestration_id = %entry.spec.orchestration_id,
            reason = ?refusal,
            "a subagent was refused"
        );
        let shown = clip_name(&name);
        let reason = match refusal {
            SubagentRefusal::Worktree => format!(
                "Briareu refused the subagent `{shown}`: it asks for its own worktree, which this orchestration does not allow."
            ),
            SubagentRefusal::UnknownDefinition => {
                format!("Briareu refused the subagent `{shown}`: it could not read its definition.")
            }
        };
        let record = OrchestratorRecord::SubagentRefused {
            tool_use_id: call.tool_use_id,
            agent: shown,
            reason: refusal,
        };
        self.write(&entry.spec, record, None).await;
        Some(reason)
    }

    async fn refused(
        &self,
        spec: &WorkerSpec,
        tool_use_id: &str,
        command: &str,
        reach: GitReach,
        reason: String,
        rewritten: bool,
    ) {
        tracing::info!(
            worker_id = %spec.worker_id,
            orchestration_id = %spec.orchestration_id,
            rewritten,
            "a command was refused by the git guard"
        );
        let record = OrchestratorRecord::GitCommandRefused {
            tool_use_id: tool_use_id.to_owned(),
            command: clip(command),
            reach,
            reason,
            rewritten,
        };
        self.write(spec, record, None).await;
    }

    /// After a command ran. A command that is not the one judged (a hook rewrote it) is judged
    /// now; with the opt-in on, a remote command is recorded and shown.
    async fn post(&self, entry: &WorkerGuard, call: HookCall) {
        let Some(command) = call.command.as_deref() else {
            return;
        };
        let Some(judged) = entry.judged(&call.tool_use_id) else {
            return;
        };
        if judged.verdict != Seen::Allowed {
            return;
        }
        if judged.command.as_deref() != Some(command) {
            match self
                .judge(
                    entry,
                    call.cwd.as_deref(),
                    command,
                    entry.spec.allow_remotes,
                )
                .await
            {
                Judgement::Allowed => {}
                Judgement::Refused { reach, reason } => {
                    // It ran already: the observer stops the worker when the result arrives.
                    entry.remember(&call.tool_use_id, Seen::Refused);
                    self.refused(&entry.spec, &call.tool_use_id, command, reach, reason, true)
                        .await;
                    return;
                }
                Judgement::Unchecked => {
                    entry.remember(&call.tool_use_id, Seen::Refused);
                    return;
                }
            }
        }
        if !entry.spec.allow_remotes {
            return;
        }
        // Asked again with the opt-in off: only then does the classifier say it was a remote one.
        let Ok(Some(reach @ GitReach::Remote { .. })) =
            classify(&entry.spec, command, false, None).await
        else {
            return;
        };
        let summary = remote_summary(command);
        let command = clip(command);
        let record = OrchestratorRecord::GitRemoteCommand {
            tool_use_id: call.tool_use_id,
            command: command.clone(),
            reach: reach.clone(),
            summary,
        };
        let notice = NoticeRow {
            id: NoticeId::new(),
            orchestration_id: entry.spec.orchestration_id,
            worker_id: entry.spec.worker_id,
            kind: NoticeKind::GitRemoteCommand,
            apply_id: None,
            body: NoticeBody {
                command: Some(command),
                reach: Some(reach),
                ..NoticeBody::default()
            },
            created_at: unix_millis(),
            dismissed_at: None,
            last_event_id: 0,
        };
        self.write(&entry.spec, record, Some(notice)).await;
    }
}

impl HookSink for Guard {
    fn handle(&self, caller: Caller, call: HookCall) -> HookDelivery<'_> {
        Box::pin(async move {
            let Some(entry) = self.find(&caller) else {
                // A token without a registered run: refuse what could be refused.
                return (call.kind == HookKind::Pre).then(|| {
                    "Briareu does not know this agent run, so it cannot check the command"
                        .to_owned()
                });
            };
            match call.kind {
                HookKind::Pre => self.pre(&entry, call).await,
                HookKind::Post | HookKind::PostFailure => {
                    self.post(&entry, call).await;
                    None
                }
            }
        })
    }
}

/// A worker's place in the registry, for the length of its run.
pub(crate) struct Registration {
    guard: Arc<Guard>,
    entry: Arc<WorkerGuard>,
}

impl Registration {
    /// The runner's view of this worker's hook records.
    pub(crate) fn observer(&self) -> Arc<dyn ToolObserver> {
        Arc::new(Observer(Arc::clone(&self.entry)))
    }
}

impl Drop for Registration {
    fn drop(&mut self) {
        self.guard
            .workers
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.entry.spec.worker_id);
    }
}

struct Observer(Arc<WorkerGuard>);

impl ToolObserver for Observer {
    fn bash_result(&self, call_id: &str) -> Seen {
        self.0.verdict(call_id).unwrap_or(Seen::Unseen)
    }

    fn config_loaded(&self, config: &LoadedConfig) {
        *self
            .0
            .plugins
            .lock()
            .unwrap_or_else(PoisonError::into_inner) = config.plugins.clone();
    }
}

/// Classifies Bash text on the blocking pool (it reads the repository's alias config and looks at
/// the file system). `Err` when the pool task failed.
async fn classify(
    spec: &WorkerSpec,
    command: &str,
    allow_remotes: bool,
    cwd: Option<PathBuf>,
) -> Result<Option<GitReach>, ()> {
    let (worktree, branch, command) = (
        spec.worktree.clone(),
        spec.branch.clone(),
        command.to_owned(),
    );
    tokio::task::spawn_blocking(move || {
        // The classifier compares real paths, so it starts from the real worktree.
        let worktree = std::fs::canonicalize(&worktree).unwrap_or(worktree);
        let aliases = git_guard::read_config_aliases(&worktree);
        let mut ctx = GuardContext::new(worktree, branch, allow_remotes).with_aliases(aliases);
        if let Some(cwd) = cwd {
            ctx = ctx.with_cwd(cwd);
        }
        git_guard::classify(&Command::Shell(&command), &ctx)
    })
    .await
    .map_err(|error| tracing::error!(%error, "the command classification task failed"))
}

/// The real directory of a hook's `cwd`, when it is the real worktree or below it. Symlinks are
/// followed first: a link inside the worktree that points at the user's repository does not make
/// that repository part of the worktree. `None` (refuse) when the path is not absolute, cannot be
/// resolved, or leaves the worktree, and when the worktree itself cannot be resolved. Blocking.
fn resolve_cwd(worktree: &Path, cwd: &str) -> Option<PathBuf> {
    let cwd = Path::new(cwd);
    if !cwd.is_absolute() {
        return None;
    }
    let real = std::fs::canonicalize(cwd).ok()?;
    let real_worktree = std::fs::canonicalize(worktree).ok()?;
    real.starts_with(real_worktree).then_some(real)
}

/// The command, cut to [`COMMAND_MAX`] bytes on a character boundary.
fn clip(command: &str) -> String {
    if command.len() <= COMMAND_MAX {
        return command.to_owned();
    }
    let mut end = COMMAND_MAX;
    while !command.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &command[..end])
}

/// An agent name, cut to 200 bytes on a character boundary.
fn clip_name(name: &str) -> String {
    const MAX: usize = 200;
    if name.len() <= MAX {
        return name.to_owned();
    }
    let mut end = MAX;
    while !name.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &name[..end])
}

/// "pushed `<refspec>` to `<remote>`" for a plain `git push <remote> <refspec>`, else "ran `<the
/// command>`" (rule 2d). The UI puts the subtask's name in front.
fn remote_summary(command: &str) -> String {
    let words: Vec<&str> = command.split_whitespace().collect();
    if let Some(at) = words.iter().position(|word| *word == "push") {
        let operands: Vec<&str> = words[at + 1..]
            .iter()
            .copied()
            .take_while(|word| !matches!(*word, "&&" | "||" | ";" | "|"))
            .filter(|word| !word.starts_with('-'))
            .collect();
        if let [remote, refspec] = operands.as_slice()
            && words.first().is_some_and(|first| first.ends_with("git"))
        {
            return format!("pushed `{refspec}` to `{remote}`");
        }
    }
    format!("ran `{}`", clip(command))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::writer::WriteMsg;

    struct Harness {
        guard: Arc<Guard>,
        written: Arc<Mutex<Vec<ChangeSet>>>,
        _dir: tempfile::TempDir,
        worktree: PathBuf,
        /// The user's Claude Code folder the guard reads agents from.
        config: PathBuf,
    }

    /// A guard whose store channel is answered by a task that keeps the change sets.
    fn harness() -> Harness {
        let (tx, mut rx) = mpsc::channel::<WriteMsg>(16);
        let written = Arc::new(Mutex::new(Vec::new()));
        let sink = Arc::clone(&written);
        tokio::spawn(async move {
            while let Some(message) = rx.recv().await {
                if let WriteMsg::Apply(mut set) = message {
                    if let Some(ack) = set.ack.take() {
                        let _ = ack.send(Ok(1));
                    }
                    sink.lock().unwrap().push(set);
                }
            }
        });
        let dir = tempfile::tempdir().unwrap();
        let worktree = dir.path().join("wt");
        std::fs::create_dir(&worktree).unwrap();
        Harness {
            guard: Guard::new(tx, Some(dir.path().join("claude-config"))),
            config: dir.path().join("claude-config"),
            written,
            worktree: worktree.canonicalize().unwrap(),
            _dir: dir,
        }
    }

    fn spec(h: &Harness, allow_remotes: bool) -> WorkerSpec {
        WorkerSpec {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
            worktree: h.worktree.clone(),
            repo_root: h.worktree.clone(),
            branch: "briareu/aaaaaaaa/s1-1".into(),
            allow_remotes,
        }
    }

    fn caller(spec: &WorkerSpec) -> Caller {
        Caller::Worker {
            orchestration_id: spec.orchestration_id,
            worker_id: spec.worker_id,
        }
    }

    fn call(kind: HookKind, id: &str, command: &str, cwd: Option<&Path>) -> HookCall {
        tool_call(kind, HookTool::Bash, id, Some(command), cwd)
    }

    fn tool_call(
        kind: HookKind,
        tool: HookTool,
        id: &str,
        command: Option<&str>,
        cwd: Option<&Path>,
    ) -> HookCall {
        HookCall {
            kind,
            tool,
            tool_use_id: id.into(),
            session_id: None,
            cwd: cwd.map(|path| path.display().to_string()),
            command: command.map(str::to_owned),
            agent: (tool == HookTool::Agent).then(crate::mcp::hooks::AgentCall::default),
        }
    }

    fn records(h: &Harness) -> Vec<OrchestratorRecord> {
        h.written
            .lock()
            .unwrap()
            .iter()
            .flat_map(|set| set.entries.iter())
            .filter_map(|entry| match &entry.body {
                EntryBody::Orchestrator { record } => Some(record.clone()),
                _ => None,
            })
            .collect()
    }

    #[tokio::test]
    async fn a_refused_command_is_denied_and_recorded() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        let answer = h
            .guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t1",
                    "git push origin main",
                    Some(&h.worktree),
                ),
            )
            .await;

        let reason = answer.expect("denied");
        assert!(reason.contains("git push"), "{reason}");
        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::GitCommandRefused {
                tool_use_id,
                reach: GitReach::Remote { .. },
                ..
            }] if tool_use_id == "t1"
        ));
        assert_eq!(registration.observer().bash_result("t1"), Seen::Refused);
    }

    #[tokio::test]
    async fn an_allowed_command_gets_no_answer_and_is_remembered() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        let answer = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t1", "git status", Some(&h.worktree)),
            )
            .await;

        assert_eq!(answer, None);
        assert!(records(&h).is_empty());
        let observer = registration.observer();
        assert_eq!(observer.bash_result("t1"), Seen::Allowed);
        assert_eq!(observer.bash_result("never-seen"), Seen::Unseen);
    }

    #[tokio::test]
    async fn monitor_and_powershell_commands_are_judged_like_a_bash_one() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        let observer = registration.observer();
        let wt = Some(h.worktree.as_path());

        let refused_monitor = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::Monitor,
                    "m1",
                    Some("git push origin main"),
                    wt,
                ),
            )
            .await;
        let refused_shell = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::PowerShell,
                    "p1",
                    Some("git push origin main"),
                    wt,
                ),
            )
            .await;
        let plain_monitor = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::Monitor,
                    "m2",
                    Some("tail -f build.log"),
                    wt,
                ),
            )
            .await;
        let plain_shell = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::PowerShell,
                    "p2",
                    Some("git status"),
                    wt,
                ),
            )
            .await;

        assert!(refused_monitor.is_some_and(|reason| reason.contains("git push")));
        assert!(refused_shell.is_some_and(|reason| reason.contains("git push")));
        assert_eq!((plain_monitor, plain_shell), (None, None));
        assert_eq!(records(&h).len(), 2);
        assert_eq!(observer.bash_result("m1"), Seen::Refused);
        assert_eq!(observer.bash_result("p1"), Seen::Refused);
        assert_eq!(observer.bash_result("m2"), Seen::Allowed);
        assert_eq!(observer.bash_result("p2"), Seen::Allowed);
    }

    #[tokio::test]
    async fn a_powershell_text_that_names_git_and_cannot_be_read_fails_closed() {
        let h = harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());

        let answer = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::PowerShell,
                    "p1",
                    Some("git push 'origin"),
                    Some(&h.worktree),
                ),
            )
            .await;

        assert!(
            answer.is_some(),
            "an unparsable text that names git is refused"
        );
    }

    #[tokio::test]
    async fn a_monitor_call_without_a_command_is_allowed_and_remembered() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        let answer = h
            .guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Pre,
                    HookTool::Monitor,
                    "m1",
                    None,
                    Some(&h.worktree),
                ),
            )
            .await;

        assert_eq!(answer, None);
        assert!(records(&h).is_empty());
        assert_eq!(registration.observer().bash_result("m1"), Seen::Allowed);
    }

    fn agent_call(id: &str, name: Option<&str>, isolation: Option<&str>) -> HookCall {
        let mut call = tool_call(HookKind::Pre, HookTool::Agent, id, None, None);
        call.agent = Some(crate::mcp::hooks::AgentCall {
            subagent_type: name.map(str::to_owned),
            isolation: isolation.map(str::to_owned),
        });
        call
    }

    fn definition(dir: &Path, rel: &str, name: &str, isolation: bool) {
        let path = dir.join(rel);
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        let isolation = if isolation {
            "isolation: worktree\n"
        } else {
            ""
        };
        std::fs::write(path, format!("---\nname: {name}\n{isolation}---\nbody\n")).unwrap();
    }

    fn agent_harness() -> (Harness, PathBuf) {
        let h = harness();
        let config = h.config.clone();
        (h, config)
    }

    async fn ask(h: &Harness, spec: &WorkerSpec, call: HookCall) -> Option<String> {
        h.guard.handle(caller(spec), call).await
    }

    #[tokio::test]
    async fn an_agent_whose_definition_asks_for_a_worktree_is_denied_and_recorded() {
        let (h, config) = agent_harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        definition(&h.worktree, ".claude/agents/tracked.md", "tracked", true);
        definition(&config, "agents/user.md", "user", true);

        for (id, name) in [("a1", "tracked"), ("a2", "user")] {
            let reason = ask(&h, &spec, agent_call(id, Some(name), None))
                .await
                .expect("denied");
            assert_eq!(
                reason,
                format!(
                    "Briareu refused the subagent `{name}`: it asks for its own worktree, which this orchestration does not allow."
                )
            );
        }
        assert!(matches!(
            records(&h).as_slice(),
            [
                OrchestratorRecord::SubagentRefused { tool_use_id, agent, reason: SubagentRefusal::Worktree },
                OrchestratorRecord::SubagentRefused { .. },
            ] if tool_use_id == "a1" && agent == "tracked"
        ));
        assert_eq!(registration.observer().bash_result("a1"), Seen::Refused);
    }

    #[tokio::test]
    async fn a_call_that_passes_isolation_worktree_is_denied_even_for_a_plain_agent() {
        let (h, _config) = agent_harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());

        let reason = ask(
            &h,
            &spec,
            agent_call("a1", Some("Explore"), Some("worktree")),
        )
        .await;

        assert!(reason.is_some_and(|reason| reason.contains("its own worktree")));
        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::SubagentRefused {
                reason: SubagentRefusal::Worktree,
                ..
            }]
        ));
    }

    #[tokio::test]
    async fn an_unknown_name_is_denied_as_unknown_and_builtin_and_plain_agents_are_allowed() {
        let (h, config) = agent_harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        definition(&config, "agents/calm.md", "calm", false);

        let unknown = ask(&h, &spec, agent_call("a1", Some("ghost"), None)).await;
        assert!(
            unknown.is_some_and(|reason| reason.ends_with("it could not read its definition."))
        );
        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::SubagentRefused {
                reason: SubagentRefusal::UnknownDefinition,
                ..
            }]
        ));
        for (id, name) in [("a2", Some("Explore")), ("a3", Some("calm")), ("a4", None)] {
            assert_eq!(
                ask(&h, &spec, agent_call(id, name, None)).await,
                None,
                "{id}"
            );
        }
        assert_eq!(records(&h).len(), 1, "an allowed call writes nothing");
        assert_eq!(registration.observer().bash_result("a3"), Seen::Allowed);
    }

    #[tokio::test]
    async fn a_plugin_agent_is_found_through_the_config_the_observer_was_handed() {
        let (h, _config) = agent_harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        let plugin = h._dir.path().join("plugin");
        definition(&plugin, "agents/slow.md", "slow", true);
        definition(&plugin, "agents/fast.md", "fast", false);

        // Before the session reported its plugins, nothing is found.
        let before = ask(&h, &spec, agent_call("a1", Some("tools:fast"), None)).await;
        assert!(before.is_some_and(|reason| reason.ends_with("it could not read its definition.")));

        registration.observer().config_loaded(&LoadedConfig {
            plugins: vec![LoadedPlugin {
                name: "tools".into(),
                builtin: false,
                path: Some(plugin.display().to_string()),
            }],
            ..LoadedConfig::default()
        });
        assert_eq!(
            ask(&h, &spec, agent_call("a2", Some("tools:fast"), None)).await,
            None
        );
        let slow = ask(&h, &spec, agent_call("a3", Some("tools:slow"), None)).await;
        assert!(slow.is_some_and(|reason| reason.contains("its own worktree")));
    }

    #[tokio::test]
    async fn the_leaders_agent_hook_is_answered_through_the_leaders_token() {
        let (h, config) = agent_harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());
        definition(&config, "agents/slow.md", "slow", true);
        let leader = Caller::Leader {
            orchestration_id: spec.orchestration_id,
            worker_id: spec.worker_id,
            run: 1,
        };

        let denied = h
            .guard
            .handle(leader, agent_call("a1", Some("slow"), None))
            .await;

        assert!(denied.is_some_and(|reason| reason.contains("its own worktree")));
        assert_eq!(records(&h).len(), 1);
    }

    #[tokio::test]
    async fn a_subagents_own_command_call_is_judged_as_before() {
        let h = harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());
        // The payload of a subagent's Bash carries `agent_id` and `agent_type`; they are not parsed.
        let refused = ask(
            &h,
            &spec,
            call(
                HookKind::Pre,
                "t1",
                "git push origin main",
                Some(&h.worktree),
            ),
        )
        .await;
        assert!(refused.is_some_and(|reason| reason.contains("git push")));
    }

    /// A pre-judged `git status` call `t1`, then the post event of `executed`.
    async fn run_rewritten(h: &Harness, spec: &WorkerSpec, executed: &str) {
        let pre = call(HookKind::Pre, "t1", "git status", Some(&h.worktree));
        assert_eq!(h.guard.handle(caller(spec), pre).await, None);
        let post = call(HookKind::Post, "t1", executed, Some(&h.worktree));
        assert_eq!(h.guard.handle(caller(spec), post).await, None);
    }

    #[tokio::test]
    async fn a_rewritten_command_the_guard_would_refuse_marks_the_call_refused_and_is_recorded() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        run_rewritten(&h, &spec, "git push origin main").await;

        assert_eq!(registration.observer().bash_result("t1"), Seen::Refused);
        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::GitCommandRefused {
                tool_use_id,
                command,
                reach: GitReach::Remote { .. },
                rewritten: true,
                ..
            }] if tool_use_id == "t1" && command == "git push origin main"
        ));
    }

    #[tokio::test]
    async fn a_failed_rewritten_command_is_judged_too() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        let pre = call(HookKind::Pre, "t1", "git status", Some(&h.worktree));
        h.guard.handle(caller(&spec), pre).await;

        let post = call(
            HookKind::PostFailure,
            "t1",
            "git -C .. checkout other",
            Some(&h.worktree),
        );
        h.guard.handle(caller(&spec), post).await;

        assert_eq!(registration.observer().bash_result("t1"), Seen::Refused);
        assert_eq!(records(&h).len(), 1);
    }

    #[tokio::test]
    async fn a_rewritten_command_the_guard_allows_does_not_stop_anything() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        run_rewritten(&h, &spec, "git log --oneline").await;

        assert_eq!(registration.observer().bash_result("t1"), Seen::Allowed);
        assert!(records(&h).is_empty());
    }

    #[tokio::test]
    async fn an_identical_command_after_the_call_changes_nothing() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());

        run_rewritten(&h, &spec, "git status").await;

        assert_eq!(registration.observer().bash_result("t1"), Seen::Allowed);
        assert!(records(&h).is_empty());
    }

    #[tokio::test]
    async fn a_command_that_appears_after_a_monitor_without_one_is_judged() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        let wt = Some(h.worktree.as_path());
        h.guard
            .handle(
                caller(&spec),
                tool_call(HookKind::Pre, HookTool::Monitor, "m1", None, wt),
            )
            .await;

        h.guard
            .handle(
                caller(&spec),
                tool_call(
                    HookKind::Post,
                    HookTool::Monitor,
                    "m1",
                    Some("git push origin x"),
                    wt,
                ),
            )
            .await;

        assert_eq!(registration.observer().bash_result("m1"), Seen::Refused);
        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::GitCommandRefused {
                rewritten: true,
                ..
            }]
        ));
    }

    #[tokio::test]
    async fn a_command_refused_before_it_ran_is_not_marked_rewritten() {
        let h = harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());

        h.guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t1",
                    "git push origin main",
                    Some(&h.worktree),
                ),
            )
            .await;

        assert!(matches!(
            records(&h).as_slice(),
            [OrchestratorRecord::GitCommandRefused {
                rewritten: false,
                ..
            }]
        ));
    }

    #[tokio::test]
    async fn a_cwd_outside_the_worktree_is_refused() {
        let h = harness();
        let spec = spec(&h, true);
        let _registration = h.guard.register(spec.clone());
        let outside = h._dir.path();

        let answer = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t1", "ls", Some(outside)),
            )
            .await;

        assert!(answer.unwrap().contains("outside this agent's worktree"));
        let below = h.worktree.join("src");
        std::fs::create_dir(&below).unwrap();
        let allowed = h
            .guard
            .handle(caller(&spec), call(HookKind::Pre, "t2", "ls", Some(&below)))
            .await;
        assert_eq!(allowed, None);
        let dotdot = h.worktree.join("..");
        let refused = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t3", "ls", Some(&dotdot)),
            )
            .await;
        assert!(refused.is_some());
    }

    /// A folder outside the worktree with a symlink to it inside the worktree.
    #[cfg(unix)]
    fn linked_outside(h: &Harness) -> (PathBuf, PathBuf) {
        let outside = h._dir.path().join("users-repo");
        std::fs::create_dir(&outside).unwrap();
        let link = h.worktree.join("link");
        std::os::unix::fs::symlink(&outside, &link).unwrap();
        (outside.canonicalize().unwrap(), link)
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn a_symlink_in_the_worktree_that_points_outside_is_not_the_worktree() {
        let h = harness();
        let spec = spec(&h, true);
        let _registration = h.guard.register(spec.clone());
        let (_outside, link) = linked_outside(&h);

        // As the call's own cwd.
        let as_cwd = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t1", "git checkout other", Some(&link)),
            )
            .await;
        // As a `cd` target, and as a `-C` target, from the worktree itself.
        let cd = h
            .guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t2",
                    "cd link && git checkout other",
                    Some(&h.worktree),
                ),
            )
            .await;
        let dash_c = h
            .guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t3",
                    "git -C link checkout other",
                    Some(&h.worktree),
                ),
            )
            .await;
        // A `..` after the link leaves the link's target, not the worktree.
        let dotdot = h
            .guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t4",
                    "git -C link/.. checkout other",
                    Some(&h.worktree),
                ),
            )
            .await;

        assert!(as_cwd.is_some(), "cwd through the link");
        assert!(cd.is_some(), "cd through the link");
        assert!(dash_c.is_some(), "-C through the link");
        assert!(dotdot.is_some(), "a .. after the link");
        assert_eq!(records(&h).len(), 4);
    }

    #[cfg(unix)]
    #[tokio::test]
    async fn the_commands_start_directory_is_the_real_cwd() {
        let h = harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());
        let inside = h.worktree.join("src");
        std::fs::create_dir(&inside).unwrap();
        std::os::unix::fs::symlink(&h.worktree, h.worktree.join("src/back")).unwrap();

        // `..` from a cwd below the worktree stays inside it; a link back into it is fine too.
        let up = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t1", "git -C .. status", Some(&inside)),
            )
            .await;
        let back = h
            .guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Pre,
                    "t2",
                    "git -C src/back status",
                    Some(&h.worktree),
                ),
            )
            .await;
        let out = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t3", "git -C ../.. status", Some(&inside)),
            )
            .await;

        assert_eq!((up, back), (None, None));
        assert!(out.is_some());
    }

    #[tokio::test]
    async fn a_relative_or_missing_cwd_is_refused() {
        let h = harness();
        let spec = spec(&h, false);
        let _registration = h.guard.register(spec.clone());
        for (id, cwd) in [("t1", "relative/dir"), ("t2", "/no/such/dir/anywhere")] {
            let mut pre = call(HookKind::Pre, id, "ls", None);
            pre.cwd = Some(cwd.to_owned());
            assert!(h.guard.handle(caller(&spec), pre).await.is_some(), "{cwd}");
        }
    }

    #[tokio::test]
    async fn an_unknown_run_is_refused_before_a_command_and_ignored_after() {
        let h = harness();
        let stranger = Caller::ManualWorker {
            orchestration_id: OrchestrationId::new(),
            worker_id: WorkerId::new(),
        };

        let pre = h
            .guard
            .handle(stranger, call(HookKind::Pre, "t", "ls", None))
            .await;
        let post = h
            .guard
            .handle(stranger, call(HookKind::Post, "t", "ls", None))
            .await;

        assert!(pre.is_some());
        assert_eq!(post, None);
    }

    #[tokio::test]
    async fn a_remote_command_that_ran_with_the_opt_in_is_recorded_with_a_notice() {
        let h = harness();
        let spec = spec(&h, true);
        let _registration = h.guard.register(spec.clone());
        let command = "git push origin briareu/aec2d48a/scaffold";

        let pre = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Pre, "t1", command, Some(&h.worktree)),
            )
            .await;
        let post = h
            .guard
            .handle(
                caller(&spec),
                call(HookKind::Post, "t1", command, Some(&h.worktree)),
            )
            .await;

        assert_eq!((pre, post), (None, None));
        let sets = h.written.lock().unwrap();
        assert_eq!(sets.len(), 1);
        let [RowChange::InsertNotice(notice)] = sets[0].changes.as_slice() else {
            panic!("one notice expected");
        };
        assert_eq!(notice.kind, NoticeKind::GitRemoteCommand);
        assert_eq!(notice.body.command.as_deref(), Some(command));
        let EntryBody::Orchestrator {
            record: OrchestratorRecord::GitRemoteCommand { summary, .. },
        } = &sets[0].entries[0].body
        else {
            panic!("a git_remote_command record expected");
        };
        assert_eq!(summary, "pushed `briareu/aec2d48a/scaffold` to `origin`");
    }

    #[tokio::test]
    async fn a_failed_remote_command_is_recorded_too_and_a_local_one_is_not() {
        let h = harness();
        let spec = spec(&h, true);
        let _registration = h.guard.register(spec.clone());
        for (id, command, kind) in [
            ("t1", "git fetch --all", HookKind::PostFailure),
            ("t2", "git status", HookKind::Post),
        ] {
            let pre = call(HookKind::Pre, id, command, Some(&h.worktree));
            h.guard.handle(caller(&spec), pre).await;
            h.guard
                .handle(caller(&spec), call(kind, id, command, Some(&h.worktree)))
                .await;
        }

        let found = records(&h);

        assert_eq!(found.len(), 1);
        assert!(matches!(
            &found[0],
            OrchestratorRecord::GitRemoteCommand { summary, .. } if summary == "ran `git fetch --all`"
        ));
    }

    #[tokio::test]
    async fn a_remote_command_is_not_recorded_when_the_hook_never_allowed_it() {
        let h = harness();
        let spec = spec(&h, true);
        let _registration = h.guard.register(spec.clone());

        h.guard
            .handle(
                caller(&spec),
                call(
                    HookKind::Post,
                    "unseen",
                    "git push origin x",
                    Some(&h.worktree),
                ),
            )
            .await;

        assert!(records(&h).is_empty());
    }

    #[tokio::test]
    async fn dropping_the_registration_forgets_the_worker() {
        let h = harness();
        let spec = spec(&h, false);
        let registration = h.guard.register(spec.clone());
        drop(registration);

        let answer = h
            .guard
            .handle(caller(&spec), call(HookKind::Pre, "t", "ls", None))
            .await;

        assert!(answer.is_some());
    }

    #[test]
    fn long_commands_are_cut_on_a_character_boundary() {
        let long = "é".repeat(COMMAND_MAX);
        let clipped = clip(&long);
        assert!(clipped.ends_with("..."));
        assert!(clipped.len() <= COMMAND_MAX + 3);
        assert_eq!(clip("git status"), "git status");
    }

    #[test]
    fn the_remote_summary_reads_a_plain_push_and_falls_back_to_the_command() {
        assert_eq!(
            remote_summary("git push -u origin feature"),
            "pushed `feature` to `origin`"
        );
        assert_eq!(remote_summary("git push"), "ran `git push`");
        assert_eq!(
            remote_summary("git pull --rebase"),
            "ran `git pull --rebase`"
        );
    }
}
