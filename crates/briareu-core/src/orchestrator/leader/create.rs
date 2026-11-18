//! Creating an orchestration with a leader (spec 5.1, rules 2, 3, 14).

use std::path::Path;

use super::{LeaderError, Model, Res, Start, entry, spawn_conductor};
use crate::id::{OrchestrationId, WorkerId};
use crate::log::OrchestratorRecord;
use crate::orchestrator::{
    NewOrchestration, NewTask, Orchestrator, OrchestratorError, PROVIDER, validate,
};
use crate::slug;
use crate::state::WorkerRole;
use crate::store::rows::{
    LeaderSetup, OrchestrationInsert, OrchestrationRow, PermissionMode, WorkerInsert, WorkerRow,
};
use crate::store::unix_millis;
use crate::store::writer::apply::RowChange;

/// Everything the user enters to start an orchestration with a leader (rule 2). Fields with a
/// default may be left out of the JSON.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
pub(crate) struct NewLeaderOrchestration {
    pub(crate) goal: String,
    pub(crate) repo_path: String,
    /// The leader's agent CLI; Claude Code when absent.
    #[serde(default)]
    pub(crate) leader_provider: Option<String>,
    /// The leader's model; the CLI's default when absent.
    #[serde(default)]
    pub(crate) leader_model: Option<String>,
    /// The workers' model; the CLI's default when absent.
    #[serde(default)]
    pub(crate) model: Option<String>,
    #[serde(default)]
    pub(crate) concurrency: Option<u8>,
    #[serde(default)]
    pub(crate) allowed_commands: Vec<String>,
    #[serde(default)]
    pub(crate) bypass_permissions: bool,
    #[serde(default)]
    pub(crate) confirm_dirty: bool,
    /// Agents may use git remotes (rule 2c); off by default.
    #[serde(default)]
    pub(crate) allow_git_remotes: bool,
    /// Whether the leader loads the user's configuration (rule 19: Isolated when left out).
    #[serde(default)]
    pub(crate) leader_config: crate::adapter::ConfigSource,
    /// Whether the workers do (rule 19: Isolated when left out).
    #[serde(default)]
    pub(crate) workers_config: crate::adapter::ConfigSource,
}

/// An orchestration as [`Orchestrator::create_leader_orchestration`] left it: re-read before the
/// leader was launched.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct CreatedLeaderOrchestration {
    pub(crate) orchestration: OrchestrationRow,
    pub(crate) leader: WorkerRow,
}

impl Orchestrator {
    /// Creates an orchestration with a leader and starts its conductor, which launches the
    /// leader (spec 5.1). No task rows exist yet (rule 2): they come with the approved plan.
    ///
    /// Errors: the phase 1 input and repository errors, [`LeaderError::Unavailable`] when the
    /// leader's CLI cannot lead or is not installed (rule 3), and
    /// [`LeaderError::BranchExists`] / [`LeaderError::PathExists`] for a name already taken.
    pub(crate) async fn create_leader_orchestration(
        &self,
        input: NewLeaderOrchestration,
    ) -> Res<CreatedLeaderOrchestration> {
        let inner = &self.inner;
        inner.ensure_running()?;
        let limits = inner.config.limits;

        // The phase 1 rules for the shared fields, with a placeholder subtask for the list
        // that does not exist yet.
        let shared = NewOrchestration {
            goal: input.goal.clone(),
            repo_path: input.repo_path.clone(),
            tasks: vec![NewTask {
                title: "placeholder".to_owned(),
                brief: "placeholder".to_owned(),
            }],
            concurrency: input.concurrency,
            model: input.model.clone(),
            allowed_commands: input.allowed_commands.clone(),
            bypass_permissions: input.bypass_permissions,
            confirm_dirty: input.confirm_dirty,
            allow_git_remotes: input.allow_git_remotes,
            workers_config: input.workers_config,
        };
        let mut errors = validate::validate(&shared, &limits, inner.adapter.as_ref());
        errors.extend(validate::source_error(
            "leader_config",
            input.leader_config,
            inner.adapter.as_ref(),
        ));
        if input
            .leader_model
            .as_deref()
            .is_some_and(|model| model.trim().is_empty())
        {
            errors.push(crate::orchestrator::FieldError {
                field: "leader_model".to_owned(),
                message: "must not be empty when set".to_owned(),
            });
        }
        if !errors.is_empty() {
            return Err(OrchestratorError::InvalidInput(errors));
        }
        inner.check_bypass(input.bypass_permissions)?;

        let leader_provider = input
            .leader_provider
            .as_deref()
            .map_or(PROVIDER, str::trim)
            .to_owned();
        if leader_provider != PROVIDER || !inner.adapter.supports_leader() {
            return Err(LeaderError::Unavailable(format!(
                "`{leader_provider}` cannot lead an orchestration"
            ))
            .into());
        }
        if !program_found(&inner.config.agent_program) {
            return Err(LeaderError::Unavailable(format!(
                "`{}` was not found on this machine",
                inner.config.agent_program
            ))
            .into());
        }

        let preflight = self
            .preflight_repository(Path::new(input.repo_path.trim()))
            .await?;
        if preflight.dirty_count > 0 && !input.confirm_dirty {
            return Err(OrchestratorError::DirtyTreeUnconfirmed {
                dirty_count: preflight.dirty_count,
                dirty_paths: preflight.dirty_paths,
            });
        }

        let id = OrchestrationId::new();
        let goal = input.goal.trim().to_owned();
        let branch = slug::orchestration_branch(&goal, &id);
        let worktree = slug::orchestration_worktree(&inner.config.data_dir, &id);
        let repo_root = preflight.repo_root.clone();
        let created_at = unix_millis();
        let model = input.model.as_deref().map(|m| m.trim().to_owned());
        let leader_model = input.leader_model.as_deref().map(|m| m.trim().to_owned());

        let orchestration = OrchestrationInsert {
            id,
            short_id: id.short(),
            goal,
            repo_path: repo_root.to_string_lossy().into_owned(),
            base_commit: preflight.head_commit.clone(),
            base_ref: preflight.head_ref,
            dirty_at_start: preflight.dirty_count > 0,
            provider: PROVIDER.to_owned(),
            model,
            concurrency: input.concurrency.unwrap_or(limits.concurrency.default),
            permission_mode: if input.bypass_permissions {
                PermissionMode::BypassPermissions
            } else {
                PermissionMode::AcceptEdits
            },
            allowed_commands: input.allowed_commands,
            workers_config: input.workers_config,
            leader_config: Some(input.leader_config),
            allow_git_remotes: input.allow_git_remotes,
            created_at,
            leader: Some(LeaderSetup {
                leader_provider: leader_provider.clone(),
                leader_model: leader_model.clone(),
                orchestration_branch: branch.clone(),
                orchestration_worktree: worktree.to_string_lossy().into_owned(),
                orchestration_tip: preflight.head_commit.clone(),
            }),
        };
        let leader_id = WorkerId::new();
        let leader = WorkerInsert {
            id: leader_id,
            orchestration_id: id,
            task_id: None,
            role: WorkerRole::Leader,
            provider: leader_provider,
            model: leader_model,
            branch: branch.clone(),
            worktree_path: worktree.to_string_lossy().into_owned(),
            created_at,
            attempt: 1,
            base_commit: Some(preflight.head_commit.clone()),
        };

        let repo_lock = inner.registry().repo_lock(&repo_root);
        let timeout = inner.config.timing.git_timeout;
        let git_result = {
            let _guard = repo_lock.lock().await;
            tokio::time::timeout(
                timeout,
                create_branch_and_worktree(
                    &inner.git,
                    &repo_root,
                    &branch,
                    &worktree,
                    &preflight.head_commit,
                ),
            )
            .await
        };
        let git_result = match git_result {
            Ok(result) => result,
            Err(_) => Err(OrchestratorError::GitTimeout(timeout)),
        };
        if let Err(error) = git_result {
            inner.registry().prune_repo_lock(&repo_root);
            return Err(error);
        }

        let claim = inner
            .first_commit_to_claim(&repo_root, &preflight.head_commit)
            .await;
        let written = write_creation(self, id, orchestration, leader, leader_id, claim).await;
        if let Err(error) = written {
            inner.registry().prune_repo_lock(&repo_root);
            let _guard = repo_lock.lock().await;
            let _ = inner.git.remove_worktree(&repo_root, &worktree).await;
            let _ = inner.git.delete_branch(&repo_root, &branch).await;
            return Err(error);
        }

        let model = Model::load(inner, id).await?;
        let created = CreatedLeaderOrchestration {
            orchestration: model.orchestration.clone(),
            leader: model.leader.clone(),
        };
        spawn_conductor(inner, model, Start::LaunchLeader)?;
        Ok(created)
    }
}

/// One change set: the orchestration, the leader row (`starting`) and a `stage_changed` entry.
async fn write_creation(
    orchestrator: &Orchestrator,
    id: OrchestrationId,
    orchestration: OrchestrationInsert,
    leader: WorkerInsert,
    leader_id: WorkerId,
    claim: Option<crate::id::FirstCommitId>,
) -> Res<()> {
    let (ack, answer) = tokio::sync::oneshot::channel();
    orchestrator
        .inner
        .send(crate::store::writer::WriteMsg::Apply(
            crate::store::writer::apply::ChangeSet {
                orchestration_id: id,
                entries: vec![entry(
                    leader_id,
                    OrchestratorRecord::StageChanged {
                        phase: "planning".to_owned(),
                    },
                )],
                changes: [RowChange::InsertOrchestration(orchestration)]
                    .into_iter()
                    .chain(claim.map(RowChange::ClaimFirstCommit))
                    .chain([RowChange::InsertWorker(leader)])
                    .collect(),
                ack: Some(ack),
            },
        ))
        .await?;
    answer.await.map_err(|_| OrchestratorError::ShutDown)??;
    Ok(())
}

/// `git branch <branch> <base>` and `git worktree add <path> <branch>`, refusing a name or a
/// path that exists.
async fn create_branch_and_worktree(
    git: &crate::git::Git,
    repo_root: &Path,
    branch: &str,
    worktree: &Path,
    base: &str,
) -> Res<()> {
    if git.branch_exists(repo_root, branch).await? {
        return Err(LeaderError::BranchExists(branch.to_owned()).into());
    }
    if tokio::fs::try_exists(worktree).await.unwrap_or(false) {
        return Err(LeaderError::PathExists(worktree.to_path_buf()).into());
    }
    if let Some(parent) = worktree.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(|error| {
            OrchestratorError::Task(format!("cannot create {}: {error}", parent.display()))
        })?;
    }
    git.create_branch(repo_root, branch, base).await?;
    if let Err(error) = git
        .add_worktree_on_branch(repo_root, worktree, branch)
        .await
    {
        let _ = git.delete_branch(repo_root, branch).await;
        return Err(error.into());
    }
    Ok(())
}

/// Whether `program` is a file or a name found in `PATH`.
fn program_found(program: &str) -> bool {
    let path = Path::new(program);
    if path.components().count() > 1 {
        return path.is_file();
    }
    std::env::var_os("PATH")
        .is_some_and(|paths| std::env::split_paths(&paths).any(|dir| dir.join(program).is_file()))
}
