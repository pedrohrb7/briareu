//! Input validation of a new orchestration (spec 5.4). Pure: nothing here touches git or the
//! store, and every problem is reported at once with the path of the field it belongs to.

use std::collections::HashMap;

use super::{FieldError, Limits, NewOrchestration};
use crate::adapter::{AgentAdapter, ConfigSource, LaunchError, LaunchRequest, Provider};

/// Every problem with `input`, in field order. Empty when the input is acceptable.
///
/// Repository checks (does the path exist, is it a git repository) are not part of this: they
/// need git and run after validation succeeded.
pub(crate) fn validate(
    input: &NewOrchestration,
    limits: &Limits,
    adapter: &dyn AgentAdapter,
) -> Vec<FieldError> {
    let mut errors = Errors::default();

    errors.check_text("goal", &input.goal, limits.goal_max);

    if input.repo_path.trim().is_empty() {
        errors.add("repo_path", "must not be empty");
    }

    if input.tasks.is_empty() {
        errors.add("tasks", "needs at least one task");
    } else if input.tasks.len() > limits.tasks_max {
        errors.add(
            "tasks",
            format!(
                "has {} tasks, at most {} are allowed",
                input.tasks.len(),
                limits.tasks_max
            ),
        );
    }
    let mut first_with_title: HashMap<&str, usize> = HashMap::new();
    for (index, task) in input.tasks.iter().enumerate() {
        let title_field = format!("tasks[{index}].title");
        errors.check_text(&title_field, &task.title, limits.title_max);
        let title = task.title.trim();
        if !title.is_empty() {
            match first_with_title.get(title) {
                Some(first) => errors.add(
                    title_field,
                    format!("is the same as the title of tasks[{first}]; titles must be unique"),
                ),
                None => {
                    first_with_title.insert(title, index);
                }
            }
        }
        errors.check_text(
            &format!("tasks[{index}].brief"),
            &task.brief,
            limits.brief_max,
        );
    }

    if let Some(concurrency) = input.concurrency {
        let range = limits.concurrency;
        if !(range.min..=range.max).contains(&concurrency) {
            errors.add(
                "concurrency",
                format!("must be between {} and {}", range.min, range.max),
            );
        }
    }

    if input
        .model
        .as_deref()
        .is_some_and(|model| model.trim().is_empty())
    {
        errors.add("model", "must not be empty when set");
    }

    errors.check_allowed_commands(&input.allowed_commands, limits);
    errors.check_source("workers_config", input.workers_config, adapter);
    errors.0
}

/// The refusal of Mine for a CLI that cannot load the user's configuration (rule 6), as a
/// field error on `field`.
pub(super) fn source_error(
    field: &str,
    source: ConfigSource,
    adapter: &dyn AgentAdapter,
) -> Option<FieldError> {
    if source != ConfigSource::Mine || adapter.supports_user_config() {
        return None;
    }
    let cli = match adapter.provider() {
        Provider::ClaudeCode => "Claude Code",
    };
    Some(FieldError {
        field: field.to_owned(),
        message: format!("{cli} cannot load your configuration yet; this role runs isolated."),
    })
}

#[derive(Default)]
struct Errors(Vec<FieldError>);

impl Errors {
    fn add(&mut self, field: impl Into<String>, message: impl Into<String>) {
        self.0.push(FieldError {
            field: field.into(),
            message: message.into(),
        });
    }

    fn check_source(&mut self, field: &str, source: ConfigSource, adapter: &dyn AgentAdapter) {
        self.0.extend(source_error(field, source, adapter));
    }

    /// Non-empty after trimming and at most `max` characters.
    fn check_text(&mut self, field: &str, text: &str, max: usize) {
        if text.trim().is_empty() {
            self.add(field, "must not be empty");
        } else if text.chars().count() > max {
            self.add(field, format!("must be at most {max} characters"));
        }
    }

    /// The count and length limits are Briareu's; what an entry may contain is the launch
    /// request's own rule (`LaunchRequest::validate`), asked one entry at a time against the
    /// entries accepted so far, so every bad entry is reported, not just the first.
    fn check_allowed_commands(&mut self, commands: &[String], limits: &Limits) {
        if commands.len() > limits.allowed_commands_max {
            self.add(
                "allowed_commands",
                format!(
                    "has {} entries, at most {} are allowed",
                    commands.len(),
                    limits.allowed_commands_max
                ),
            );
        }
        let mut accepted: Vec<String> = Vec::new();
        for (index, command) in commands.iter().enumerate() {
            let field = format!("allowed_commands[{index}]");
            if command.chars().count() > limits.allowed_command_max {
                self.add(
                    field,
                    format!("must be at most {} characters", limits.allowed_command_max),
                );
                continue;
            }
            let mut request = LaunchRequest::new("brief", ".");
            request.allowed_commands = accepted.iter().cloned().chain([command.clone()]).collect();
            match request.validate() {
                Ok(()) => accepted.push(command.clone()),
                Err(LaunchError::InvalidAllowedCommand { reason, .. }) => {
                    self.add(field, reason);
                }
                // The placeholder fields above are valid, so only the allowlist can be at fault.
                Err(other) => self.add(field, other.to_string()),
            }
        }
    }
}
