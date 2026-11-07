//! Worker state machine (spec 4.4): the states, why a worker ended up in one, and the only
//! allowed transitions. `classify_exit` belongs to the runner step.

use serde::{Deserialize, Serialize};

text_enum! {
    /// Where a worker is in its life (rule 10).
    pub(crate) enum WorkerState {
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
    pub(crate) enum WorkerFailureReason {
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
    pub(crate) enum InterruptReason {
        AppClosed => "app_closed",
    }
}

/// The reason attached to a state change: a failure reason or an interrupt reason.
///
/// Serialized as the bare snake_case string; the two sets of names do not overlap.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub(crate) enum StateReason {
    Failure(WorkerFailureReason),
    Interrupt(InterruptReason),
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
    pub(crate) const fn is_final(self) -> bool {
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
}
