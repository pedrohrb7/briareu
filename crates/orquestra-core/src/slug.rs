//! Slugs for subtask titles and the branch and worktree names built from them (spec 6.2).

use std::collections::HashSet;
use std::path::{Path, PathBuf};

use crate::id::OrchestrationId;

/// The longest slug, suffix included.
const MAX_SLUG_LEN: usize = 48;

/// The slug of an empty or all-non-ASCII title.
const FALLBACK: &str = "task";

/// Lowercase ASCII letters and digits are kept; every other run of characters becomes one `-`.
/// The result is trimmed of `-`, cut to 48 characters and trimmed again; empty gives `task`.
/// Slugs only contain `[a-z0-9-]`, so a branch name built from one is always a valid ref.
pub(crate) fn slugify(title: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for ch in title.chars() {
        let ch = ch.to_ascii_lowercase();
        if ch.is_ascii_lowercase() || ch.is_ascii_digit() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            pending_dash = false;
            slug.push(ch);
        } else {
            pending_dash = true;
        }
    }
    cut(&slug, MAX_SLUG_LEN)
}

/// Cut an ASCII slug to `max` characters, trim `-`, and fall back to `task` when empty.
fn cut(slug: &str, max: usize) -> String {
    let end = slug.len().min(max);
    let cut = slug[..end].trim_matches('-');
    if cut.is_empty() {
        FALLBACK.to_owned()
    } else {
        cut.to_owned()
    }
}

/// One unique slug per title of an orchestration, in the order given.
///
/// Every title keeps its own [`slugify`] result unless an earlier title already has it; then the
/// later one gets `-2`, `-3`, ... (the base is shortened so the slug stays within 48 characters).
/// A suffixed form never takes the natural slug of any other title: for "Fix", "Fix", "Fix 2" the
/// result is `fix`, `fix-3`, `fix-2`.
pub(crate) fn unique_slugs<S: AsRef<str>>(titles: &[S]) -> Vec<String> {
    unique_slugs_with_taken(titles, &[] as &[&str])
}

/// Like [`unique_slugs`], for titles added to an orchestration that already has subtasks (a
/// replan): none of the results equals a slug in `taken`, which lists every slug the
/// orchestration ever used, removed subtasks included, because slugs are fixed at creation and
/// never reused (spec 5.3).
pub(crate) fn unique_slugs_with_taken<S: AsRef<str>, T: AsRef<str>>(
    titles: &[S],
    taken: &[T],
) -> Vec<String> {
    let bases: Vec<String> = titles.iter().map(|t| slugify(t.as_ref())).collect();
    let mut emitted: HashSet<String> = taken.iter().map(|t| t.as_ref().to_owned()).collect();
    let mut reserved: HashSet<String> = emitted.clone();
    reserved.extend(bases.iter().cloned());
    let mut slugs = Vec::with_capacity(bases.len());
    for base in bases {
        if emitted.insert(base.clone()) {
            slugs.push(base);
            continue;
        }
        let mut n = 2_usize;
        let slug = loop {
            let suffix = format!("-{n}");
            let room = MAX_SLUG_LEN.saturating_sub(suffix.len());
            // The base is non-empty, so `cut` never returns the "task" fallback here.
            let candidate = format!("{}{suffix}", cut(&base, room));
            if !reserved.contains(&candidate) && !emitted.contains(&candidate) {
                break candidate;
            }
            n += 1;
        };
        emitted.insert(slug.clone());
        reserved.insert(slug.clone());
        slugs.push(slug);
    }
    slugs
}

/// The longest goal slug in an orchestration branch name.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "phase 2a step 4: used by orchestration_branch")
)]
const MAX_GOAL_SLUG_LEN: usize = 40;

/// The orchestration branch: `orquestra/<goal slug, at most 40>-<short id>` (rule 14).
///
/// The leaf ends in `-` and the 8 hex digits of the short id, so it is never itself a short id,
/// which is the directory name of every worker branch (`orquestra/<short id>/...`): the two can
/// never conflict as git refs, and no ref lives below the orchestration branch.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 4: the conductor (steps 9 and 10) is the first caller"
    )
)]
pub(crate) fn orchestration_branch(goal: &str, orchestration: &OrchestrationId) -> String {
    let goal_slug = cut(&slugify(goal), MAX_GOAL_SLUG_LEN);
    format!("orquestra/{goal_slug}-{}", orchestration.short())
}

/// The orchestration branch's worktree: `<data>/worktrees/<short id>/_orchestration`. `_` is
/// not a slug character, so no worker worktree can take the name.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 4: the conductor (steps 9 and 10) is the first caller"
    )
)]
pub(crate) fn orchestration_worktree(data_dir: &Path, orchestration: &OrchestrationId) -> PathBuf {
    data_dir
        .join("worktrees")
        .join(orchestration.short())
        .join("_orchestration")
}

/// The name of the `attempt`-th run of a subtask: the plain `name` for the first, `<name>.<n>`
/// after. Slugs only contain `[a-z0-9-]`, so a suffixed name is never another slug.
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "phase 2a step 4: used by the attempt helpers")
)]
fn attempt_name(slug: &str, attempt: u32) -> String {
    if attempt <= 1 {
        slug.to_owned()
    } else {
        format!("{slug}.{attempt}")
    }
}

/// The branch of one attempt of a subtask: `orquestra/<short id>/<slug>` for attempt 1 (the
/// phase 1 scheme), `orquestra/<short id>/<slug>.<n>` after.
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 4: the conductor (steps 9 and 10) is the first caller"
    )
)]
pub(crate) fn attempt_branch(orchestration: &OrchestrationId, slug: &str, attempt: u32) -> String {
    branch_name(orchestration, &attempt_name(slug, attempt))
}

/// The worktree of one attempt of a subtask, named like [`attempt_branch`].
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "phase 2a step 4: the conductor (steps 9 and 10) is the first caller"
    )
)]
pub(crate) fn attempt_worktree(
    data_dir: &Path,
    orchestration: &OrchestrationId,
    slug: &str,
    attempt: u32,
) -> PathBuf {
    worktree_path(data_dir, orchestration, &attempt_name(slug, attempt))
}

/// The branch of one worker: `orquestra/<short id>/<slug>` (rule 6).
pub(crate) fn branch_name(orchestration: &OrchestrationId, slug: &str) -> String {
    format!("orquestra/{}/{slug}", orchestration.short())
}

/// The worktree of one worker: `<data>/worktrees/<short id>/<slug>` (rule 7).
pub(crate) fn worktree_path(
    data_dir: &Path,
    orchestration: &OrchestrationId,
    slug: &str,
) -> PathBuf {
    data_dir
        .join("worktrees")
        .join(orchestration.short())
        .join(slug)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ascii_titles() {
        assert_eq!(slugify("Add login page"), "add-login-page");
    }

    #[test]
    fn punctuation_runs_collapse() {
        assert_eq!(slugify("fix: the   bug -- now!!"), "fix-the-bug-now");
    }

    #[test]
    fn leading_and_trailing_punctuation_trimmed() {
        assert_eq!(slugify("  ...Hello, world?!  "), "hello-world");
    }

    #[test]
    fn uppercase_lowered_and_digits_kept() {
        assert_eq!(slugify("API v2 Migration 10"), "api-v2-migration-10");
    }

    #[test]
    fn non_ascii_letters_act_as_separators() {
        assert_eq!(slugify("café münchen"), "caf-m-nchen");
    }

    #[test]
    fn non_ascii_only_and_empty_give_task() {
        assert_eq!(slugify("日本語のタイトル"), "task");
        assert_eq!(slugify(""), "task");
        assert_eq!(slugify("  --  "), "task");
    }

    #[test]
    fn cut_to_48_without_trailing_dash() {
        let long = "a".repeat(100);
        assert_eq!(slugify(&long), "a".repeat(48));
        // Character 48 is a separator: the cut must not leave a trailing dash.
        let title = format!("{} tail", "b".repeat(47));
        let slug = slugify(&title);
        assert_eq!(slug, "b".repeat(47));
        assert!(!slug.ends_with('-'));
        // Dash exactly at index 47 of the full slug.
        let title = format!("{} {}", "c".repeat(47), "d".repeat(10));
        assert_eq!(slugify(&title), "c".repeat(47));
    }

    #[test]
    fn collisions_get_suffixes_in_written_order() {
        assert_eq!(
            unique_slugs(&["Fix", "Fix", "Fix", "Other"]),
            ["fix", "fix-2", "fix-3", "other"]
        );
    }

    #[test]
    fn distinct_titles_with_same_slug_collide() {
        assert_eq!(unique_slugs(&["Fix it!", "fix it"]), ["fix-it", "fix-it-2"]);
    }

    #[test]
    fn suffix_stays_within_48_characters() {
        let long = "a".repeat(60);
        let slugs = unique_slugs(&[&long, &long, &long]);
        assert_eq!(slugs[0], "a".repeat(48));
        assert_eq!(slugs[1], format!("{}-2", "a".repeat(46)));
        assert_eq!(slugs[2], format!("{}-3", "a".repeat(46)));
        assert!(slugs.iter().all(|s| s.len() <= 48));
    }

    #[test]
    fn shortened_base_is_trimmed_before_the_suffix() {
        // The base cut for the suffix would end in '-': no "--" may appear.
        let title = format!("{} {}", "a".repeat(45), "b".repeat(10));
        let slugs = unique_slugs(&[&title, &title]);
        assert_eq!(slugs[0], format!("{}-{}", "a".repeat(45), "bb"));
        assert_eq!(slugs[1], format!("{}-2", "a".repeat(45)));
        assert!(!slugs[1].contains("--"));
    }

    #[test]
    fn suffixed_form_never_takes_another_titles_slug() {
        let slugs = unique_slugs(&["Fix", "Fix", "Fix 2"]);
        assert_eq!(slugs, ["fix", "fix-3", "fix-2"]);
        let unique: HashSet<_> = slugs.iter().collect();
        assert_eq!(unique.len(), 3);
    }

    #[test]
    fn many_empty_titles_stay_unique() {
        assert_eq!(
            unique_slugs(&["", "!!", "日本"]),
            ["task", "task-2", "task-3"]
        );
    }

    #[test]
    fn branch_and_worktree_names() {
        let id = OrchestrationId::new();
        let short = id.short();
        assert_eq!(branch_name(&id, "fix"), format!("orquestra/{short}/fix"));
        assert_eq!(
            worktree_path(Path::new("/data"), &id, "fix"),
            PathBuf::from(format!("/data/worktrees/{short}/fix"))
        );
    }
    #[test]
    fn taken_slugs_are_never_reused() {
        assert_eq!(
            unique_slugs_with_taken(&["Fix", "Other"], &["fix", "other-2"]),
            ["fix-2", "other"]
        );
        // The suffixed form skips taken slugs and the natural slug of a later title.
        assert_eq!(
            unique_slugs_with_taken(&["Fix", "Fix", "Fix 3"], &["fix", "fix-2"]),
            ["fix-4", "fix-5", "fix-3"]
        );
        assert_eq!(
            unique_slugs_with_taken(&["A", "A"], &[] as &[&str]),
            ["a", "a-2"]
        );
    }

    #[test]
    fn taken_slugs_keep_the_48_character_limit() {
        let long = "a".repeat(60);
        let taken = ["a".repeat(48)];
        let slugs = unique_slugs_with_taken(&[&long], &taken);
        assert_eq!(slugs, [format!("{}-2", "a".repeat(46))]);
    }

    #[test]
    fn orchestration_names() {
        let id = OrchestrationId::new();
        let short = id.short();
        assert_eq!(
            orchestration_branch("Add login & signup!", &id),
            format!("orquestra/add-login-signup-{short}")
        );
        assert_eq!(
            orchestration_branch("", &id),
            format!("orquestra/task-{short}")
        );
        let long = orchestration_branch(&"word ".repeat(30), &id);
        let leaf = long.strip_prefix("orquestra/").expect("prefix");
        let goal_part = leaf.strip_suffix(&format!("-{short}")).expect("short id");
        assert!(goal_part.len() <= 40, "{goal_part}");
        assert!(!goal_part.ends_with('-') && !goal_part.contains("--"));
        assert_eq!(
            orchestration_worktree(Path::new("/data"), &id),
            PathBuf::from(format!("/data/worktrees/{short}/_orchestration"))
        );
    }

    #[test]
    fn attempt_names() {
        let id = OrchestrationId::new();
        let short = id.short();
        assert_eq!(attempt_branch(&id, "fix", 1), branch_name(&id, "fix"));
        assert_eq!(
            attempt_branch(&id, "fix", 2),
            format!("orquestra/{short}/fix.2")
        );
        assert_eq!(
            attempt_branch(&id, "fix", 11),
            format!("orquestra/{short}/fix.11")
        );
        assert_eq!(
            attempt_worktree(Path::new("/data"), &id, "fix", 1),
            worktree_path(Path::new("/data"), &id, "fix")
        );
        assert_eq!(
            attempt_worktree(Path::new("/data"), &id, "fix", 3),
            PathBuf::from(format!("/data/worktrees/{short}/fix.3"))
        );
    }

    /// A tiny deterministic generator (xorshift64*), so the property test needs no dependency
    /// and fails the same way every time.
    struct Rng(u64);

    impl Rng {
        fn next(&mut self) -> u64 {
            self.0 ^= self.0 >> 12;
            self.0 ^= self.0 << 25;
            self.0 ^= self.0 >> 27;
            self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
        }

        fn below(&mut self, n: usize) -> usize {
            usize::try_from(self.next() % n as u64).expect("fits")
        }
    }

    fn random_goal(rng: &mut Rng) -> String {
        const PIECES: [&str; 14] = [
            "fix",
            "Add",
            "login",
            "-",
            " ",
            "/",
            ".",
            "..",
            "日本",
            "é",
            "deadbeef",
            "0",
            "_",
            "orquestra",
        ];
        let count = rng.below(12);
        (0..count)
            .map(|_| PIECES[rng.below(PIECES.len())])
            .collect()
    }

    fn short_ids() -> Vec<String> {
        // Real ones plus awkward ones: all digits, all letters, a repeated digit.
        let mut ids: Vec<String> = (0..20).map(|_| OrchestrationId::new().short()).collect();
        ids.extend(["00000000", "ffffffff", "12345678", "deadbeef"].map(str::to_owned));
        ids
    }

    /// Property: whatever the goal, the orchestration branch is a valid ref that no worker
    /// branch of any orchestration (attempts included) can conflict with, as a name or as a
    /// directory prefix.
    #[test]
    fn orchestration_branch_never_collides_with_worker_branches() {
        let mut rng = Rng(0x9E37_79B9_7F4A_7C15);
        let worker_slugs = ["fix", "task", "a", "deadbeef", "x-1", &"z".repeat(48)];
        let mut checked = 0;
        for _ in 0..200 {
            let goal = random_goal(&mut rng);
            for short in short_ids() {
                let orchestration = OrchestrationId::new();
                // The branch under test uses a real id; the "other" orchestrations use `short`.
                let branch = orchestration_branch(&goal, &orchestration);
                let leaf = branch.strip_prefix("orquestra/").expect("prefix");
                assert!(!leaf.contains('/'), "{branch}");
                assert!(
                    leaf.len() > 8 && leaf.ends_with(&orchestration.short()),
                    "{branch}"
                );
                assert_ne!(leaf, short, "{branch} equals the directory of {short}");
                // No worker branch has the orchestration branch as a ref prefix.
                for slug in worker_slugs {
                    for attempt in 1..=3 {
                        let worker =
                            format!("orquestra/{short}/{}", super::attempt_name(slug, attempt));
                        assert!(
                            !worker.starts_with(&format!("{branch}/")) && worker != branch,
                            "{worker} conflicts with {branch}"
                        );
                        assert!(!branch.starts_with(&format!("{worker}/")));
                    }
                }
                checked += 1;
            }
        }
        assert!(checked >= 4000);
    }

    #[test]
    fn generated_names_are_valid_git_refs() {
        let mut rng = Rng(42);
        let id = OrchestrationId::new();
        let mut names = Vec::new();
        for _ in 0..60 {
            names.push(orchestration_branch(&random_goal(&mut rng), &id));
        }
        names.push(attempt_branch(&id, "fix", 1));
        names.push(attempt_branch(&id, "lock", 2));
        names.push(attempt_branch(&id, &"z".repeat(48), 10));
        for name in names {
            let status = std::process::Command::new("git")
                .args(["check-ref-format", "--branch", &name])
                .output()
                .expect("git runs");
            assert!(status.status.success(), "{name} is not a valid branch name");
        }
    }
}
