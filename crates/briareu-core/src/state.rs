//! Worker state machine (spec 4.4): the states, why a worker ended up in one, the only allowed
//! transitions, and [`classify_exit`], which turns how a process ended into a final state.

use serde::{Deserialize, Serialize};

use crate::event::RunResult;
use crate::log::WorkerHint;

text_enum! {
    /// Where a worker is in its life (rule 10).
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum WorkerState {
        Queued => "queued",
        Starting => "starting",
        Running => "running",
        /// A worker blocked in `ask_leader` (phase 2a).
        Waiting => "waiting",
        /// The leader process is alive between turns (phase 2a).
        Idle => "idle",
        /// The leader process is not running and nothing is lost (phase 2a, spec 5.6).
        Dormant => "dormant",
        Succeeded => "succeeded",
        Failed => "failed",
        Cancelled => "cancelled",
        Interrupted => "interrupted",
    }
}

text_enum! {
    /// Why a worker ended as `failed`.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum WorkerFailureReason {
        CliNotFound => "cli_not_found",
        SpawnFailed => "spawn_failed",
        WorktreeExists => "worktree_exists",
        BranchExists => "branch_exists",
        WorktreeFailed => "worktree_failed",
        RepoMissing => "repo_missing",
        KilledBySignal => "killed_by_signal",
        ExitNonzero => "exit_nonzero",
        NoResult => "no_result",
        ResultError => "result_error",
        Internal => "internal",
        /// Committing the worker's leftover changes failed (rule 17).
        CommitFailed => "commit_failed",
        /// The leader process ended without Briareu closing its stdin.
        SessionEnded => "session_ended",
        /// A tool ran that the git guard never saw (spec 7.4).
        GuardBypassed => "guard_bypassed",
        /// Bypass permissions were asked and the sandbox is not available.
        SandboxUnavailable => "sandbox_unavailable",
        /// The agent CLI is older than the version the guard needs.
        CliTooOld => "cli_too_old",
        /// The user's configuration reaches an MCP server that is not Briareu's under the name
        /// Briareu's own server uses (agent configuration rule 2).
        ConfigConflict => "config_conflict",
        /// The settings the agent loads hide Briareu's MCP tools from it (a deny rule), so it
        /// could not do its job (agent configuration rule 2).
        BriareuToolsHidden => "briareu_tools_hidden",
    }
}

text_enum! {
    /// Whether a worker row is a subtask worker or the orchestration's leader. The two have
    /// different life cycles (spec 2, `state.rs`).
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum WorkerRole {
        Worker => "worker",
        Leader => "leader",
    }
}

text_enum! {
    /// Who cancelled a worker, kept on the row next to the leader's reason (rule 22).
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum CancelledBy {
        User => "user",
        Leader => "leader",
        Replan => "replan",
        Orchestration => "orchestration",
    }
}

text_enum! {
    /// Why a worker ended as `interrupted`.
    #[derive(ts_rs::TS)]
    #[ts(export)]
    pub enum InterruptReason {
        AppClosed => "app_closed",
    }
}

/// The reason attached to a state change: a failure reason, an interrupt reason or who cancelled.
///
/// Serialized as the bare snake_case string; the sets of names do not overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(untagged)]
#[ts(export)]
pub enum StateReason {
    Failure(WorkerFailureReason),
    Interrupt(InterruptReason),
    Cancel(CancelledBy),
}

impl std::fmt::Display for StateReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure(reason) => reason.fmt(f),
            Self::Interrupt(reason) => reason.fmt(f),
            Self::Cancel(by) => by.fmt(f),
        }
    }
}

/// Why the orchestrator stopped a worker that was still active. Set once per worker.
///
/// The three reasons end in three different states, which `classify_exit` decides.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum StopReason {
    /// The user cancelled the worker: `cancelled`.
    Cancel,
    /// The repository watcher found the repository gone: `failed(repo_missing)`.
    RepoMissing,
    /// The application is shutting down: `interrupted(app_closed)`.
    Shutdown,
    /// Like `Shutdown`, but an idle leader ends `dormant`; a leader that is mid-turn (and any
    /// worker) still ends `interrupted(app_closed)`.
    Suspend,
}

/// What the runner knows about a leader process when it ends (spec 5.6).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct LeaderExit {
    /// Briareu closed the leader's stdin before the process ended (the result was approved).
    pub(crate) stdin_closed: bool,
    /// The leader was between turns when the stop arrived.
    pub(crate) idle: bool,
}

/// How the worker process ended, as the operating system reported it.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct ExitInfo {
    /// The exit code, when the process exited by itself.
    pub(crate) code: Option<i32>,
    /// The signal that killed it (Unix only).
    pub(crate) signal: Option<i32>,
}

/// The final state of a worker and everything the final transition records about why.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ExitClassification {
    pub(crate) state: WorkerState,
    pub(crate) reason: Option<StateReason>,
    /// Shown next to the reason (for `result_error`, the provider's own text).
    pub(crate) message: Option<String>,
    pub(crate) hints: Vec<WorkerHint>,
}

/// Decides how a worker ended (spec 4.4), first match wins:
///
/// 1. stopped by the orchestrator: `Cancel` gives `cancelled`, `RepoMissing` gives
///    `failed(repo_missing)`, `Shutdown` and `Suspend` give `interrupted(app_closed)`. `stop` is
///    only `Some` when the stop was requested before the process exited;
/// 2. killed by a signal Briareu did not send: `failed(killed_by_signal)`;
/// 3. exit code other than 0: `failed(exit_nonzero)`;
/// 4. no `Completed` event: `failed(no_result)`;
/// 5. `Completed.is_error`: `failed(result_error)` with the result text as message;
/// 6. otherwise `succeeded`.
///
/// `session_usable` says whether the agent got a working session (a `SessionStarted` event and
/// no authentication error); a failure of reason 3, 4 or 5 without one gets the `log_in` hint.
pub(crate) fn classify_exit(
    stop: Option<StopReason>,
    exit: ExitInfo,
    result: Option<&RunResult>,
    session_usable: bool,
) -> ExitClassification {
    classify(stop, exit, result, session_usable, None)
}

/// [`classify_exit`] for the leader process (spec 2, `state.rs`). It differs in three places:
/// `Suspend` ends an idle leader as `dormant` (a leader mid-turn is `interrupted`); a clean exit
/// is `succeeded` only when Briareu closed stdin first, else `failed(session_ended)`; and the
/// result of a single turn does not decide the outcome, because the session spans many turns.
pub(crate) fn classify_leader_exit(
    stop: Option<StopReason>,
    exit: ExitInfo,
    result: Option<&RunResult>,
    session_usable: bool,
    leader: LeaderExit,
) -> ExitClassification {
    classify(stop, exit, result, session_usable, Some(leader))
}

fn classify(
    stop: Option<StopReason>,
    exit: ExitInfo,
    result: Option<&RunResult>,
    session_usable: bool,
    leader: Option<LeaderExit>,
) -> ExitClassification {
    let ended = |state, reason: Option<StateReason>, message: Option<String>| {
        let hints = match reason {
            Some(StateReason::Failure(failure)) => failure_hints(failure, session_usable),
            _ => Vec::new(),
        };
        ExitClassification {
            state,
            reason,
            message,
            hints,
        }
    };
    let failed = |reason, message| {
        ended(
            WorkerState::Failed,
            Some(StateReason::Failure(reason)),
            Some(message),
        )
    };
    let interrupted = || {
        ended(
            WorkerState::Interrupted,
            Some(StateReason::Interrupt(InterruptReason::AppClosed)),
            None,
        )
    };

    match stop {
        Some(StopReason::Cancel) => return ended(WorkerState::Cancelled, None, None),
        Some(StopReason::RepoMissing) => {
            return failed(
                WorkerFailureReason::RepoMissing,
                "the repository is no longer available".to_owned(),
            );
        }
        Some(StopReason::Shutdown) => return interrupted(),
        Some(StopReason::Suspend) => {
            return if leader.is_some_and(|leader| leader.idle) {
                ended(WorkerState::Dormant, None, None)
            } else {
                interrupted()
            };
        }
        None => {}
    }
    if let Some(signal) = exit.signal {
        return failed(
            WorkerFailureReason::KilledBySignal,
            format!("the agent was killed by signal {signal}"),
        );
    }
    if exit.code != Some(0) {
        // The agent's own error (an unknown model, an API error) says more than the exit code,
        // which the log keeps anyway.
        let reported = result
            .filter(|result| result.is_error)
            .and_then(|result| result.text.clone())
            .filter(|text| !text.trim().is_empty());
        let message = reported.unwrap_or_else(|| {
            exit.code.map_or_else(
                || "the agent did not exit normally".to_owned(),
                |code| format!("the agent exited with code {code}"),
            )
        });
        return failed(WorkerFailureReason::ExitNonzero, message);
    }
    if let Some(leader) = leader {
        return if leader.stdin_closed {
            ended(WorkerState::Succeeded, None, None)
        } else {
            failed(
                WorkerFailureReason::SessionEnded,
                "the leader process ended without Briareu closing its input".to_owned(),
            )
        };
    }
    match result {
        None => failed(
            WorkerFailureReason::NoResult,
            "the agent ended without reporting a result".to_owned(),
        ),
        Some(result) if result.is_error => failed(
            WorkerFailureReason::ResultError,
            result
                .text
                .clone()
                .unwrap_or_else(|| "the agent reported an error".to_owned()),
        ),
        Some(_) => ended(WorkerState::Succeeded, None, None),
    }
}

/// The advice that goes with a failure: `install_cli` for `cli_not_found`; `log_in` for
/// `exit_nonzero`, `no_result` and `result_error` when the agent never got a usable session:
/// no `SessionStarted`, or an authentication error. Claude Code does start a session when it is
/// not logged in, then reports `authentication_failed` (recorded in `not_logged_in.jsonl`).
pub(crate) fn failure_hints(reason: WorkerFailureReason, session_usable: bool) -> Vec<WorkerHint> {
    match reason {
        WorkerFailureReason::CliNotFound => vec![WorkerHint::InstallCli],
        WorkerFailureReason::ExitNonzero
        | WorkerFailureReason::NoResult
        | WorkerFailureReason::ResultError
            if !session_usable =>
        {
            vec![WorkerHint::LogIn]
        }
        _ => Vec::new(),
    }
}

#[cfg(test)]
impl WorkerState {
    pub(crate) const ALL: &'static [Self] = &[
        Self::Queued,
        Self::Starting,
        Self::Running,
        Self::Waiting,
        Self::Idle,
        Self::Dormant,
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
        Self::Interrupted,
    ];
}

impl WorkerState {
    /// The process runs, or is about to: queued, starting, running, waiting or idle. A `dormant`
    /// leader has no process.
    pub(crate) const fn is_active(self) -> bool {
        matches!(
            self,
            Self::Queued | Self::Starting | Self::Running | Self::Waiting | Self::Idle
        )
    }

    /// No transition leaves a final state. For a worker that is `succeeded`, `failed`,
    /// `cancelled` and `interrupted`; a leader can be started again from `failed`,
    /// `interrupted` and `dormant`, so only `succeeded` and `cancelled` are final for it.
    pub const fn is_final(self, role: WorkerRole) -> bool {
        match role {
            WorkerRole::Worker => matches!(
                self,
                Self::Succeeded | Self::Failed | Self::Cancelled | Self::Interrupted
            ),
            WorkerRole::Leader => matches!(self, Self::Succeeded | Self::Cancelled),
        }
    }

    /// The state a new row of this role starts in: a worker is `queued`, a leader `starting`
    /// (the "(new)" row of the table).
    pub(crate) const fn initial(role: WorkerRole) -> Self {
        match role {
            WorkerRole::Worker => Self::Queued,
            WorkerRole::Leader => Self::Starting,
        }
    }

    /// Whether the transition tables of spec 4.4 and spec 2 (phase 2a) allow `self -> to`.
    pub(crate) const fn can_transition_to(self, role: WorkerRole, to: Self) -> bool {
        use WorkerState::{
            Cancelled, Dormant, Failed, Idle, Interrupted, Queued, Running, Starting, Succeeded,
            Waiting,
        };
        match role {
            WorkerRole::Worker => matches!(
                (self, to),
                (Queued, Starting | Cancelled | Failed | Interrupted)
                    | (Starting, Running | Failed | Cancelled | Interrupted)
                    | (
                        Running,
                        Succeeded | Failed | Cancelled | Interrupted | Waiting
                    )
                    | (Waiting, Running | Failed | Cancelled | Interrupted)
            ),
            WorkerRole::Leader => matches!(
                (self, to),
                (Starting, Running | Failed | Cancelled | Interrupted)
                    | (Running, Idle | Succeeded | Failed | Cancelled | Interrupted)
                    | (
                        Idle,
                        Running | Succeeded | Failed | Cancelled | Interrupted | Dormant
                    )
                    | (Failed | Interrupted | Dormant, Starting)
            ),
        }
    }
}

/// A transition the tables of spec 4.4 and spec 2 do not allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("{} transition {} -> {} is not allowed", .role.as_str(), .from.as_str(), .to.as_str())]
pub(crate) struct InvalidTransition {
    pub(crate) role: WorkerRole,
    pub(crate) from: WorkerState,
    pub(crate) to: WorkerState,
}

/// Checks `from -> to` against the transition table of `role`.
pub(crate) fn check_transition(
    role: WorkerRole,
    from: WorkerState,
    to: WorkerState,
) -> Result<(), InvalidTransition> {
    if from.can_transition_to(role, to) {
        Ok(())
    } else {
        Err(InvalidTransition { role, from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WorkerState::{
        Cancelled, Dormant, Failed, Idle, Interrupted, Queued, Running, Starting, Succeeded,
        Waiting,
    };

    const WORKER_ALLOWED: &[(WorkerState, WorkerState)] = &[
        (Queued, Starting),
        (Queued, Cancelled),
        (Queued, Failed),
        (Queued, Interrupted),
        (Starting, Running),
        (Starting, Failed),
        (Starting, Cancelled),
        (Starting, Interrupted),
        (Running, Succeeded),
        (Running, Failed),
        (Running, Cancelled),
        (Running, Interrupted),
        (Running, Waiting),
        (Waiting, Running),
        (Waiting, Failed),
        (Waiting, Cancelled),
        (Waiting, Interrupted),
    ];

    const LEADER_ALLOWED: &[(WorkerState, WorkerState)] = &[
        (Starting, Running),
        (Starting, Failed),
        (Starting, Cancelled),
        (Starting, Interrupted),
        (Running, Idle),
        (Running, Succeeded),
        (Running, Failed),
        (Running, Cancelled),
        (Running, Interrupted),
        (Idle, Running),
        (Idle, Succeeded),
        (Idle, Failed),
        (Idle, Cancelled),
        (Idle, Interrupted),
        (Idle, Dormant),
        (Failed, Starting),
        (Interrupted, Starting),
        (Dormant, Starting),
    ];

    #[test]
    fn exactly_the_documented_transitions_are_allowed_for_both_roles() {
        for (role, allowed) in [
            (WorkerRole::Worker, WORKER_ALLOWED),
            (WorkerRole::Leader, LEADER_ALLOWED),
        ] {
            for &from in WorkerState::ALL {
                for &to in WorkerState::ALL {
                    assert_eq!(
                        from.can_transition_to(role, to),
                        allowed.contains(&(from, to)),
                        "{role} {from:?} -> {to:?}"
                    );
                    assert_eq!(
                        check_transition(role, from, to).is_ok(),
                        allowed.contains(&(from, to))
                    );
                }
            }
        }
    }

    #[test]
    fn final_worker_states_have_no_way_out() {
        for &from in WorkerState::ALL
            .iter()
            .filter(|s| s.is_final(WorkerRole::Worker))
        {
            for &to in WorkerState::ALL {
                assert!(
                    check_transition(WorkerRole::Worker, from, to).is_err(),
                    "{from:?} -> {to:?}"
                );
            }
        }
    }

    #[test]
    fn final_leader_states_have_no_way_out_and_the_others_do() {
        for &from in WorkerState::ALL {
            let has_way_out = WorkerState::ALL
                .iter()
                .any(|&to| from.can_transition_to(WorkerRole::Leader, to));
            // `queued` and `waiting` are not leader states: nothing leads into them and nothing
            // leaves them.
            let expected = !from.is_final(WorkerRole::Leader) && !matches!(from, Queued | Waiting);
            assert_eq!(has_way_out, expected, "{from:?}");
        }
    }

    #[test]
    fn is_final_depends_on_the_role() {
        let worker: Vec<_> = WorkerState::ALL
            .iter()
            .filter(|s| s.is_final(WorkerRole::Worker))
            .collect();
        let leader: Vec<_> = WorkerState::ALL
            .iter()
            .filter(|s| s.is_final(WorkerRole::Leader))
            .collect();

        assert_eq!(worker, [&Succeeded, &Failed, &Cancelled, &Interrupted]);
        assert_eq!(leader, [&Succeeded, &Cancelled]);
    }

    #[test]
    fn a_new_row_starts_queued_for_a_worker_and_starting_for_the_leader() {
        assert_eq!(WorkerState::initial(WorkerRole::Worker), Queued);
        assert_eq!(WorkerState::initial(WorkerRole::Leader), Starting);
    }

    #[test]
    fn queued_cannot_skip_to_running_or_succeeded() {
        assert_eq!(
            check_transition(WorkerRole::Worker, Queued, Running),
            Err(InvalidTransition {
                role: WorkerRole::Worker,
                from: Queued,
                to: Running
            })
        );
        assert!(check_transition(WorkerRole::Worker, Queued, Succeeded).is_err());
        assert!(check_transition(WorkerRole::Worker, Starting, Succeeded).is_err());
    }

    #[test]
    fn a_worker_never_goes_idle_or_dormant_and_the_leader_never_waits() {
        for &state in WorkerState::ALL {
            assert!(!state.can_transition_to(WorkerRole::Worker, Idle));
            assert!(!state.can_transition_to(WorkerRole::Worker, Dormant));
            assert!(!state.can_transition_to(WorkerRole::Leader, Waiting));
            assert!(!state.can_transition_to(WorkerRole::Leader, Queued));
        }
    }

    #[test]
    fn active_states_are_the_ones_with_a_process_or_about_to_have_one() {
        let active: Vec<_> = WorkerState::ALL.iter().filter(|s| s.is_active()).collect();

        assert_eq!(active, [&Queued, &Starting, &Running, &Waiting, &Idle]);
    }

    #[test]
    fn display_is_the_wire_text() {
        for &state in WorkerState::ALL {
            let wire = serde_json::to_value(state).unwrap();
            assert_eq!(wire, state.to_string());
            assert_eq!(
                state.is_final(WorkerRole::Worker),
                !state.is_active() && state != Dormant
            );
        }
        let failure = StateReason::Failure(WorkerFailureReason::ExitNonzero);
        let interrupt = StateReason::Interrupt(InterruptReason::AppClosed);
        assert_eq!(failure.to_string(), "exit_nonzero");
        assert_eq!(interrupt.to_string(), "app_closed");
        assert_eq!(serde_json::to_value(interrupt).unwrap(), "app_closed");
    }

    #[test]
    fn text_round_trips_for_every_state_and_reason() {
        for &state in WorkerState::ALL {
            assert_eq!(WorkerState::parse(state.as_str()), Some(state));
        }
        for reason in [
            WorkerFailureReason::CliNotFound,
            WorkerFailureReason::Internal,
        ] {
            assert_eq!(WorkerFailureReason::parse(reason.as_str()), Some(reason));
        }
        assert_eq!(WorkerState::parse("paused"), None);
    }

    #[test]
    fn state_reason_serializes_as_a_bare_string() {
        let failure = StateReason::Failure(WorkerFailureReason::NoResult);
        let interrupt = StateReason::Interrupt(InterruptReason::AppClosed);

        assert_eq!(serde_json::to_string(&failure).unwrap(), "\"no_result\"");
        assert_eq!(serde_json::to_string(&interrupt).unwrap(), "\"app_closed\"");
        assert_eq!(
            serde_json::from_str::<StateReason>("\"app_closed\"").unwrap(),
            interrupt
        );
        assert_eq!(
            serde_json::from_str::<StateReason>("\"exit_nonzero\"").unwrap(),
            { StateReason::Failure(WorkerFailureReason::ExitNonzero) }
        );
    }

    fn result(is_error: bool, text: Option<&str>) -> RunResult {
        RunResult {
            is_error,
            text: text.map(str::to_owned),
            session_id: None,
            cost_usd: None,
            usage: crate::event::TokenUsage::default(),
            num_turns: None,
            duration_ms: None,
            permission_denials: Vec::new(),
            session_usage: None,
        }
    }

    const CLEAN: ExitInfo = ExitInfo {
        code: Some(0),
        signal: None,
    };

    fn reason(failure: WorkerFailureReason) -> Option<StateReason> {
        Some(StateReason::Failure(failure))
    }

    #[test]
    fn a_stop_wins_over_everything_else() {
        let killed = ExitInfo {
            code: None,
            signal: Some(15),
        };
        let error = result(true, Some("boom"));

        let cancel = classify_exit(Some(StopReason::Cancel), killed, Some(&error), false);
        let missing = classify_exit(Some(StopReason::RepoMissing), killed, None, true);
        let shutdown = classify_exit(Some(StopReason::Shutdown), killed, None, false);

        assert_eq!((cancel.state, cancel.reason), (Cancelled, None));
        assert_eq!(missing.state, Failed);
        assert_eq!(missing.reason, reason(WorkerFailureReason::RepoMissing));
        assert_eq!(shutdown.state, Interrupted);
        assert_eq!(
            shutdown.reason,
            Some(StateReason::Interrupt(InterruptReason::AppClosed))
        );
        // A stop never carries the log-in advice, even before a session started.
        assert!(cancel.hints.is_empty() && shutdown.hints.is_empty());
        assert!(missing.hints.is_empty());
    }

    #[test]
    fn a_signal_nobody_sent_is_killed_by_signal() {
        let exit = ExitInfo {
            code: None,
            signal: Some(9),
        };

        let got = classify_exit(None, exit, Some(&result(false, None)), true);

        assert_eq!(got.state, Failed);
        assert_eq!(got.reason, reason(WorkerFailureReason::KilledBySignal));
        assert!(got.hints.is_empty());
    }

    #[test]
    fn a_nonzero_exit_beats_a_missing_or_failed_result() {
        let exit = ExitInfo {
            code: Some(3),
            signal: None,
        };

        let without = classify_exit(None, exit, None, true);
        let with_error = classify_exit(None, exit, Some(&result(true, Some("x"))), true);

        assert_eq!(without.reason, reason(WorkerFailureReason::ExitNonzero));
        assert_eq!(with_error.reason, reason(WorkerFailureReason::ExitNonzero));
        assert_eq!(
            without.message.as_deref(),
            Some("the agent exited with code 3")
        );
        // The agent's own error explains the failure better than the code.
        assert_eq!(with_error.message.as_deref(), Some("x"));
    }

    #[test]
    fn a_nonzero_exit_keeps_the_code_without_a_usable_error_text() {
        let exit = ExitInfo {
            code: Some(1),
            signal: None,
        };
        for result in [
            result(true, None),
            result(true, Some("  ")),
            result(false, Some("all done")),
        ] {
            let got = classify_exit(None, exit, Some(&result), true);

            assert_eq!(got.message.as_deref(), Some("the agent exited with code 1"));
        }
    }

    #[test]
    fn exit_without_a_code_or_signal_counts_as_nonzero() {
        let got = classify_exit(None, ExitInfo::default(), None, true);

        assert_eq!(got.reason, reason(WorkerFailureReason::ExitNonzero));
    }

    #[test]
    fn a_clean_exit_without_a_result_is_no_result() {
        let got = classify_exit(None, CLEAN, None, true);

        assert_eq!(got.state, Failed);
        assert_eq!(got.reason, reason(WorkerFailureReason::NoResult));
    }

    #[test]
    fn an_error_result_carries_the_providers_text() {
        let got = classify_exit(
            None,
            CLEAN,
            Some(&result(true, Some("budget exceeded"))),
            true,
        );

        assert_eq!(got.state, Failed);
        assert_eq!(got.reason, reason(WorkerFailureReason::ResultError));
        assert_eq!(got.message.as_deref(), Some("budget exceeded"));
        let blank = classify_exit(None, CLEAN, Some(&result(true, None)), true);
        assert_eq!(
            blank.message.as_deref(),
            Some("the agent reported an error")
        );
    }

    #[test]
    fn a_clean_exit_with_a_good_result_succeeds() {
        let got = classify_exit(None, CLEAN, Some(&result(false, Some("done"))), false);

        assert_eq!(
            got,
            ExitClassification {
                state: Succeeded,
                reason: None,
                message: None,
                hints: Vec::new(),
            }
        );
    }

    #[test]
    fn log_in_is_suggested_only_without_a_usable_session() {
        let nonzero = ExitInfo {
            code: Some(1),
            signal: None,
        };
        let error = result(true, Some("x"));

        for (exit, result) in [(nonzero, None), (CLEAN, None), (CLEAN, Some(&error))] {
            let before = classify_exit(None, exit, result, false);
            let after = classify_exit(None, exit, result, true);
            assert_eq!(before.hints, [WorkerHint::LogIn], "{exit:?}");
            assert!(after.hints.is_empty(), "{exit:?}");
        }
        let killed = ExitInfo {
            code: None,
            signal: Some(9),
        };
        assert!(classify_exit(None, killed, None, false).hints.is_empty());
    }

    #[test]
    fn failure_hints_cover_every_reason() {
        for failure in [
            WorkerFailureReason::SpawnFailed,
            WorkerFailureReason::WorktreeExists,
            WorkerFailureReason::BranchExists,
            WorkerFailureReason::WorktreeFailed,
            WorkerFailureReason::RepoMissing,
            WorkerFailureReason::KilledBySignal,
            WorkerFailureReason::Internal,
        ] {
            assert!(failure_hints(failure, false).is_empty(), "{failure:?}");
        }
        assert_eq!(
            failure_hints(WorkerFailureReason::CliNotFound, true),
            [WorkerHint::InstallCli]
        );
    }

    #[test]
    fn a_cancel_reason_serializes_as_the_bare_name_of_who_cancelled() {
        for by in [
            CancelledBy::User,
            CancelledBy::Leader,
            CancelledBy::Replan,
            CancelledBy::Orchestration,
        ] {
            let reason = StateReason::Cancel(by);
            let text = serde_json::to_string(&reason).unwrap();

            assert_eq!(text, format!("\"{}\"", by.as_str()));
            assert_eq!(serde_json::from_str::<StateReason>(&text).unwrap(), reason);
            assert_eq!(reason.to_string(), by.as_str());
        }
    }

    #[test]
    fn the_new_failure_reasons_round_trip() {
        for reason in [
            WorkerFailureReason::CommitFailed,
            WorkerFailureReason::SessionEnded,
        ] {
            assert_eq!(WorkerFailureReason::parse(reason.as_str()), Some(reason));
            assert!(failure_hints(reason, false).is_empty());
        }
    }

    #[test]
    fn briareu_tools_hidden_is_a_failure_reason_with_its_wire_name() {
        let reason = WorkerFailureReason::BriareuToolsHidden;
        assert_eq!(reason.as_str(), "briareu_tools_hidden");
        assert_eq!(
            WorkerFailureReason::parse("briareu_tools_hidden"),
            Some(reason)
        );
        assert_eq!(
            serde_json::to_value(reason).unwrap(),
            "briareu_tools_hidden"
        );
        assert_eq!(
            serde_json::from_str::<StateReason>("\"briareu_tools_hidden\"").unwrap(),
            StateReason::Failure(reason)
        );
    }

    #[test]
    fn config_conflict_is_a_failure_reason_with_its_wire_name_and_no_hint() {
        let reason = WorkerFailureReason::ConfigConflict;

        assert_eq!(reason.as_str(), "config_conflict");
        assert_eq!(WorkerFailureReason::parse("config_conflict"), Some(reason));
        assert_eq!(serde_json::to_value(reason).unwrap(), "config_conflict");
        assert_eq!(
            serde_json::from_str::<StateReason>("\"config_conflict\"").unwrap(),
            StateReason::Failure(reason)
        );
        assert!(failure_hints(reason, false).is_empty());
    }

    #[test]
    fn the_last_result_of_a_run_with_several_decides_how_it_ended() {
        // The caller hands over the last `Completed` (`LiveState` replaces the earlier ones).
        let ok = classify_exit(None, CLEAN, Some(&result(false, Some("done"))), true);
        let failed = classify_exit(None, CLEAN, Some(&result(true, Some("late failure"))), true);

        assert_eq!((ok.state, ok.reason), (Succeeded, None));
        assert_eq!(failed.state, Failed);
        assert_eq!(failed.reason, reason(WorkerFailureReason::ResultError));
        assert_eq!(failed.message.as_deref(), Some("late failure"));
    }

    #[test]
    fn suspend_ends_a_worker_as_interrupted() {
        let got = classify_exit(Some(StopReason::Suspend), ExitInfo::default(), None, true);

        assert_eq!(got.state, Interrupted);
        assert_eq!(
            got.reason,
            Some(StateReason::Interrupt(InterruptReason::AppClosed))
        );
    }

    fn leader(stdin_closed: bool, idle: bool) -> LeaderExit {
        LeaderExit { stdin_closed, idle }
    }

    #[test]
    fn a_leader_whose_stdin_was_closed_and_exited_cleanly_succeeded() {
        let got = classify_leader_exit(None, CLEAN, None, true, leader(true, false));

        assert_eq!(got.state, Succeeded);
        assert_eq!(got.reason, None);
    }

    #[test]
    fn a_leader_that_exited_cleanly_on_its_own_failed_with_session_ended() {
        let got = classify_leader_exit(
            None,
            CLEAN,
            Some(&result(false, Some("done"))),
            true,
            leader(false, true),
        );

        assert_eq!(got.state, Failed);
        assert_eq!(got.reason, reason(WorkerFailureReason::SessionEnded));
        assert!(got.message.is_some());
    }

    #[test]
    fn suspend_ends_an_idle_leader_dormant_and_a_busy_one_interrupted() {
        let idle = classify_leader_exit(
            Some(StopReason::Suspend),
            ExitInfo::default(),
            None,
            true,
            leader(false, true),
        );
        let busy = classify_leader_exit(
            Some(StopReason::Suspend),
            ExitInfo::default(),
            None,
            true,
            leader(false, false),
        );
        let shutdown = classify_leader_exit(
            Some(StopReason::Shutdown),
            ExitInfo::default(),
            None,
            true,
            leader(false, true),
        );

        assert_eq!((idle.state, idle.reason), (Dormant, None));
        assert_eq!(busy.state, Interrupted);
        assert_eq!(
            busy.reason,
            Some(StateReason::Interrupt(InterruptReason::AppClosed))
        );
        assert_eq!(shutdown.state, Interrupted);
    }

    #[test]
    fn a_leader_crash_is_classified_like_a_worker_crash() {
        let nonzero = ExitInfo {
            code: Some(2),
            signal: None,
        };
        let killed = ExitInfo {
            code: None,
            signal: Some(9),
        };

        let exit = classify_leader_exit(None, nonzero, None, true, leader(true, false));
        let signal = classify_leader_exit(None, killed, None, true, leader(false, false));
        let cancel = classify_leader_exit(
            Some(StopReason::Cancel),
            killed,
            None,
            true,
            leader(false, false),
        );

        assert_eq!(exit.reason, reason(WorkerFailureReason::ExitNonzero));
        assert_eq!(signal.reason, reason(WorkerFailureReason::KilledBySignal));
        assert_eq!(cancel.state, Cancelled);
    }
}
