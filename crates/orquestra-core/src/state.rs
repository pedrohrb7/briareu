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

/// The reason attached to a state change: a failure reason or an interrupt reason.
///
/// Serialized as the bare snake_case string; the two sets of names do not overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, ts_rs::TS)]
#[serde(untagged)]
#[ts(export)]
pub enum StateReason {
    Failure(WorkerFailureReason),
    Interrupt(InterruptReason),
}

impl std::fmt::Display for StateReason {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Failure(reason) => reason.fmt(f),
            Self::Interrupt(reason) => reason.fmt(f),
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
///    `failed(repo_missing)`, `Shutdown` gives `interrupted(app_closed)`. `stop` is only `Some`
///    when the stop was requested before the process exited;
/// 2. killed by a signal Orquestra did not send: `failed(killed_by_signal)`;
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

    match stop {
        Some(StopReason::Cancel) => return ended(WorkerState::Cancelled, None, None),
        Some(StopReason::RepoMissing) => {
            return failed(
                WorkerFailureReason::RepoMissing,
                "the repository is no longer available".to_owned(),
            );
        }
        Some(StopReason::Shutdown) => {
            return ended(
                WorkerState::Interrupted,
                Some(StateReason::Interrupt(InterruptReason::AppClosed)),
                None,
            );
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
        Self::Succeeded,
        Self::Failed,
        Self::Cancelled,
        Self::Interrupted,
    ];
}

impl WorkerState {
    /// Queued, starting or running: the worker still has something to do.
    pub(crate) const fn is_active(self) -> bool {
        matches!(self, Self::Queued | Self::Starting | Self::Running)
    }

    /// No transition leaves a final state in phase 1.
    pub const fn is_final(self) -> bool {
        !self.is_active()
    }

    /// Whether the table of spec 4.4 allows `self -> to`.
    pub(crate) const fn can_transition_to(self, to: Self) -> bool {
        use WorkerState::{Cancelled, Failed, Interrupted, Queued, Running, Starting, Succeeded};
        matches!(
            (self, to),
            (Queued, Starting | Cancelled | Failed | Interrupted)
                | (Starting, Running | Failed | Cancelled | Interrupted)
                | (Running, Succeeded | Failed | Cancelled | Interrupted)
        )
    }
}

/// A transition the table of spec 4.4 does not allow.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
#[error("worker transition {} -> {} is not allowed", .from.as_str(), .to.as_str())]
pub(crate) struct InvalidTransition {
    pub(crate) from: WorkerState,
    pub(crate) to: WorkerState,
}

/// Checks `from -> to` against the transition table.
pub(crate) fn check_transition(
    from: WorkerState,
    to: WorkerState,
) -> Result<(), InvalidTransition> {
    if from.can_transition_to(to) {
        Ok(())
    } else {
        Err(InvalidTransition { from, to })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use WorkerState::{Cancelled, Failed, Interrupted, Queued, Running, Starting, Succeeded};

    const ALLOWED: &[(WorkerState, WorkerState)] = &[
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
    ];

    #[test]
    fn exactly_the_documented_transitions_are_allowed() {
        for &from in WorkerState::ALL {
            for &to in WorkerState::ALL {
                assert_eq!(
                    from.can_transition_to(to),
                    ALLOWED.contains(&(from, to)),
                    "{from:?} -> {to:?}"
                );
            }
        }
    }

    #[test]
    fn final_states_have_no_way_out() {
        for &from in WorkerState::ALL.iter().filter(|s| s.is_final()) {
            for &to in WorkerState::ALL {
                assert!(check_transition(from, to).is_err(), "{from:?} -> {to:?}");
            }
        }
    }

    #[test]
    fn queued_cannot_skip_to_running_or_succeeded() {
        assert_eq!(
            check_transition(Queued, Running),
            Err(InvalidTransition {
                from: Queued,
                to: Running
            })
        );
        assert!(check_transition(Queued, Succeeded).is_err());
        assert!(check_transition(Starting, Succeeded).is_err());
    }

    #[test]
    fn active_and_final_partition_the_states() {
        let active: Vec<_> = WorkerState::ALL.iter().filter(|s| s.is_active()).collect();

        assert_eq!(active, [&Queued, &Starting, &Running]);
    }

    #[test]
    fn display_is_the_wire_text() {
        for &state in WorkerState::ALL {
            let wire = serde_json::to_value(state).unwrap();
            assert_eq!(wire, state.to_string());
            assert_eq!(state.is_final(), !state.is_active());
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
}
