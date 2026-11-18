//! Subagent definitions for the `Agent` hook (spec 4, "Subagents with their own worktree").
//!
//! A subagent defined with `isolation: worktree` makes Claude Code create a linked worktree and a
//! branch inside the user's main checkout, and the hook payload does not say so: it carries
//! `isolation` only when the call itself passes it. The guard therefore looks the definition up
//! before the subagent starts. Definitions are read from:
//!
//! - the worktree's `.claude/agents/` (tracked project agents) and the repository root's
//!   (untracked project agents), both always: the root is the one Briareu stores for the
//!   orchestration, never derived from anything the worker can write;
//! - the user's `<claude config dir>/agents/`;
//! - for a name `<plugin>:<agent>`, `<path>/agents/` of that plugin as the session reported it.
//!
//! Each definition is keyed by its frontmatter `name`, else its file name without `.md`; a plugin
//! agent is `<plugin name>:<key>`. Folders are read recursively. A call whose name matches no key
//! (and is not one of the CLI's built-in agents) is [`Verdict::Unknown`]: Briareu cannot tell what
//! it would do, so the guard refuses it. The lookup fails closed everywhere: any definition with
//! the name that sets `isolation: worktree` wins, an unreadable file counts as one that does, a
//! frontmatter whose `isolation` cannot be read with certainty counts as `worktree`, and a lookup
//! that hit its bounds never allows what it did not see.
//!
//! Everything here is blocking file system work: call it from `spawn_blocking`.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};
use std::time::SystemTime;

use crate::adapter::claude_code::BUILTIN_AGENTS;
use crate::event::LoadedPlugin;

/// The most definition files one lookup reads.
pub(crate) const MAX_FILES: usize = 512;
/// The most bytes read of one definition file; the frontmatter sits at its start.
pub(crate) const MAX_FILE_BYTES: u64 = 64 * 1024;
/// How deep below an `agents/` folder the lookup goes.
const MAX_DEPTH: usize = 8;
/// The most folders one root's walk enters (links included).
const MAX_FOLDERS: usize = 256;
/// The most directory entries one root's walk looks at.
const MAX_ENTRIES: usize = 8192;
/// The most names [`isolated_agents`] lists; the rest is only counted.
pub(crate) const ISOLATED_MAX: usize = 20;

/// What the guard does with an `Agent` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Verdict {
    /// The agent is known and does not ask for a worktree of its own.
    Allowed,
    /// Some definition with this name sets `isolation: worktree`.
    Worktree,
    /// No definition with this name was found and it is not a built-in agent (or the lookup
    /// could not see everything).
    Unknown,
}

/// Where the lookup reads for one run.
#[derive(Debug, Clone, Default)]
pub(crate) struct Folders {
    /// The agent's worktree.
    pub(crate) worktree: PathBuf,
    /// The repository root Briareu stores for the orchestration (the main checkout).
    pub(crate) repo_root: PathBuf,
    /// The user's Claude Code folder; `None` reads no user agents.
    pub(crate) claude_config_dir: Option<PathBuf>,
    /// The plugins of the newest `ConfigLoaded`.
    pub(crate) plugins: Vec<LoadedPlugin>,
}

/// One definition file, reduced to what the gate needs.
#[derive(Debug, Clone, PartialEq, Eq)]
struct Definition {
    /// Every frontmatter `name`, else the file name without `.md`.
    keys: Vec<String>,
    /// The name cannot be read with certainty (or the file could not be read whole): such a
    /// definition that isolates answers to every name.
    wildcard: bool,
    /// The frontmatter sets `isolation: worktree`.
    worktree: bool,
}

/// What a lookup may still read.
struct Budget {
    files: usize,
    entries: usize,
    /// A bound was hit: some definition may not have been seen.
    truncated: bool,
    /// The canonical folders of the root being read, so a link loop or a folder reached twice is
    /// read once.
    visited: HashSet<PathBuf>,
}

impl Budget {
    fn new() -> Self {
        Self {
            files: MAX_FILES,
            entries: MAX_ENTRIES,
            truncated: false,
            visited: HashSet::new(),
        }
    }
}

struct Cached {
    modified: Option<SystemTime>,
    len: u64,
    definition: Definition,
}

/// The definition reader of one run, with its cache by path and modification time.
#[derive(Default)]
pub(crate) struct AgentDefs {
    cache: Mutex<HashMap<PathBuf, Cached>>,
}

impl AgentDefs {
    /// What to do with a call for `name`.
    pub(crate) fn judge(&self, folders: &Folders, name: &str) -> Verdict {
        let mut roots: Vec<(Option<&str>, PathBuf)> = Vec::new();
        // Both are read: the worktree's folder is the worker's to write, so it cannot hide the
        // repository's.
        roots.push((None, folders.worktree.join(".claude").join("agents")));
        roots.push((None, folders.repo_root.join(".claude").join("agents")));
        if let Some(config) = &folders.claude_config_dir {
            roots.push((None, config.join("agents")));
        }
        for plugin in &folders.plugins {
            let named = name
                .strip_prefix(plugin.name.as_str())
                .is_some_and(|rest| rest.starts_with(':'));
            let path = plugin
                .path
                .as_deref()
                .map(Path::new)
                .filter(|path| path.is_absolute() && !plugin.builtin);
            if let (true, Some(path)) = (named, path) {
                roots.push((Some(plugin.name.as_str()), path.join("agents")));
            }
        }

        let mut budget = Budget::new();
        let (mut matched, mut worktree) = (false, false);
        for (prefix, root) in &roots {
            let mut found = Vec::new();
            budget.visited.clear();
            self.walk(root, 0, &mut budget, &mut found);
            for definition in found {
                let hit = (definition.wildcard && definition.worktree)
                    || definition.keys.iter().any(|key| match prefix {
                        Some(plugin) => format!("{plugin}:{key}") == name,
                        None => key == name,
                    });
                if hit {
                    matched = true;
                    worktree |= definition.worktree;
                }
            }
        }
        if worktree {
            Verdict::Worktree
        } else if budget.truncated {
            Verdict::Unknown
        } else if matched || BUILTIN_AGENTS.contains(&name) {
            Verdict::Allowed
        } else {
            Verdict::Unknown
        }
    }

    /// Collects the definitions below `dir`, in file name order. Links to folders are followed
    /// once each (by canonical path); a folder deeper than [`MAX_DEPTH`] counts as a bound hit.
    fn walk(&self, dir: &Path, depth: usize, budget: &mut Budget, out: &mut Vec<Definition>) {
        let Ok(canonical) = fs::canonicalize(dir) else {
            return;
        };
        if !budget.visited.insert(canonical) {
            return;
        }
        if budget.visited.len() > MAX_FOLDERS {
            budget.truncated = true;
            return;
        }
        let Ok(entries) = fs::read_dir(dir) else {
            return;
        };
        let mut entries: Vec<_> = entries.flatten().collect();
        entries.sort_by_key(fs::DirEntry::file_name);
        for entry in entries {
            if budget.entries == 0 {
                budget.truncated = true;
                return;
            }
            budget.entries -= 1;
            let Ok(kind) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let is_dir = kind.is_dir() || (kind.is_symlink() && path.is_dir());
            if is_dir {
                if depth >= MAX_DEPTH {
                    budget.truncated = true;
                } else {
                    self.walk(&path, depth + 1, budget, out);
                }
                continue;
            }
            if !path
                .extension()
                .is_some_and(|extension| extension.eq_ignore_ascii_case("md"))
            {
                continue;
            }
            // A link to a file is a file; metadata follows it.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            if !meta.is_file() {
                continue;
            }
            if budget.files == 0 {
                budget.truncated = true;
                return;
            }
            budget.files -= 1;
            if let Some(definition) = self.definition(&path, &meta) {
                out.push(definition);
            }
        }
    }

    fn definition(&self, path: &Path, meta: &fs::Metadata) -> Option<Definition> {
        let (modified, len) = (meta.modified().ok(), meta.len());
        if let Some(cached) = self
            .cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .get(path)
            && cached.modified == modified
            && cached.len == len
        {
            return Some(cached.definition.clone());
        }
        let mut bytes = Vec::new();
        let read =
            fs::File::open(path).and_then(|file| file.take(MAX_FILE_BYTES).read_to_end(&mut bytes));
        let cut = bytes.len() as u64 >= MAX_FILE_BYTES;
        let definition = if read.is_ok() {
            parse(path, &String::from_utf8_lossy(&bytes), cut)
        } else {
            // Unreadable here, perhaps readable by the CLI: fail closed.
            Definition {
                keys: vec![stem(path)],
                wildcard: true,
                worktree: true,
            }
        };
        self.cache
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .insert(
                path.to_path_buf(),
                Cached {
                    modified,
                    len,
                    definition: definition.clone(),
                },
            );
        Some(definition)
    }
}

fn stem(path: &Path) -> String {
    path.file_stem()
        .map(|stem| stem.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// The key and isolation of one definition file. Only top-level `key: value` lines of the
/// leading `---` block are read for the name. `isolation` fails closed: any top-level key
/// `isolation` whose value is not certainly a plain or quoted scalar other than `worktree`, and
/// any other line that mentions it where the top-level structure could be hiding it (a flow
/// mapping, a complex key, a tag or anchor, a merge key, an indented line outside a block
/// scalar), makes the definition `worktree`. An unterminated block is read to the end of the text.
fn parse(path: &Path, text: &str, cut: bool) -> Definition {
    let text = text.strip_prefix('\u{feff}').unwrap_or(text);
    let mut names: Vec<String> = Vec::new();
    let mut name_uncertain = false;
    let mut worktree = false;
    let mut closed = false;
    let mut lines = text.lines();
    if lines.next().map(str::trim_end) == Some("---") {
        // Inside the value of a top-level `key: |` or `key: >`: text, whatever it says.
        let mut in_block_scalar = false;
        let mut flow_document = false;
        for line in lines {
            if line.trim_end() == "---" {
                closed = true;
                break;
            }
            let mentions = line.to_ascii_lowercase().contains("isolation");
            if line.trim().is_empty() {
                continue;
            }
            if line.starts_with(char::is_whitespace) {
                if mentions && !in_block_scalar {
                    worktree = true;
                }
                continue;
            }
            in_block_scalar = false;
            if line.starts_with('#') {
                continue;
            }
            if line.starts_with(['{', '[', '?', '!', '&', '*', '%', '@', '`', '-'])
                || line.starts_with("<<")
            {
                // The document is not a plain block mapping (or has structure we do not read):
                // any mention of `isolation` anywhere counts.
                flow_document = true;
            }
            if flow_document && mentions {
                worktree = true;
            }
            let Some((key, value)) = line.split_once(':') else {
                worktree |= mentions;
                continue;
            };
            let key = unquote_key(key);
            match key.as_str() {
                "name" => match certain_scalar(value) {
                    Some(name) => names.push(name),
                    None => name_uncertain = true,
                },
                "isolation" => worktree |= !certainly_not_worktree(value),
                _ => {}
            }
            let value = value.trim();
            in_block_scalar = value.starts_with(['|', '>']);
        }
        // A flow or complex document mentioning it earlier than the flag was set.
        if flow_document && text.to_ascii_lowercase().contains("isolation") {
            worktree = true;
        }
    }
    // The file was cut before its frontmatter ended: what follows is unknown.
    let unfinished = cut && !closed;
    worktree |= unfinished;
    names.retain(|name| !name.is_empty());
    if names.is_empty() {
        names.push(stem(path));
    }
    Definition {
        keys: names,
        wildcard: name_uncertain || unfinished,
        worktree,
    }
}

/// The text of a plain or simply quoted scalar, or `None` when it cannot be read with
/// certainty (empty, a tag, an anchor, a block scalar, a flow collection, an escape, an
/// unterminated quote).
fn certain_scalar(raw: &str) -> Option<String> {
    let value = raw.trim();
    let first = value.chars().next()?;
    if matches!(first, '"' | '\'') {
        let inner = &value[1..];
        let text = &inner[..inner.find(first)?];
        return (first != '"' || !text.contains('\\')).then(|| text.to_owned());
    }
    if matches!(
        first,
        '!' | '&' | '*' | '|' | '>' | '[' | '{' | '?' | '%' | '@' | '`' | '#'
    ) {
        return None;
    }
    Some(value.split(" #").next().unwrap_or(value).trim().to_owned())
}

/// A top-level key without its quotes and surrounding blanks.
fn unquote_key(raw: &str) -> String {
    let key = raw.trim();
    for quote in ['"', '\''] {
        if let Some(inner) = key
            .strip_prefix(quote)
            .and_then(|rest| rest.strip_suffix(quote))
        {
            return inner.to_owned();
        }
    }
    key.to_owned()
}

/// The value of an `isolation` key is a plain or single-quoted scalar, or a double-quoted one
/// without escapes, and is not `worktree` (any case). Anything else (empty, a tag, an anchor, an
/// alias, a block scalar, a flow collection, an unterminated quote) is not certain.
fn certainly_not_worktree(raw: &str) -> bool {
    let value = raw.trim();
    let Some(first) = value.chars().next() else {
        return false;
    };
    if matches!(first, '"' | '\'') {
        let inner = &value[1..];
        let Some(end) = inner.find(first) else {
            return false;
        };
        let text = &inner[..end];
        if first == '"' && text.contains('\\') {
            return false;
        }
        return !text.trim().eq_ignore_ascii_case("worktree");
    }
    if matches!(
        first,
        '!' | '&' | '*' | '|' | '>' | '[' | '{' | '?' | '%' | '@' | '`' | '#'
    ) {
        return false;
    }
    let plain = value.split(" #").next().unwrap_or(value).trim();
    !plain.eq_ignore_ascii_case("worktree")
}

/// The names of the user and project agents whose definition sets `isolation: worktree`, for the
/// Mine warning: sorted, at most [`ISOLATED_MAX`], and how many more there are. Plugin agents are
/// not listed (the plugins are only known once a session reports them).
pub(crate) fn isolated_agents(
    repo_root: &Path,
    claude_config_dir: Option<&Path>,
) -> (Vec<String>, usize) {
    let defs = AgentDefs::default();
    let mut budget = Budget::new();
    let mut found = Vec::new();
    defs.walk(
        &repo_root.join(".claude").join("agents"),
        0,
        &mut budget,
        &mut found,
    );
    if let Some(config) = claude_config_dir {
        defs.walk(&config.join("agents"), 0, &mut budget, &mut found);
    }
    let mut names: Vec<String> = found
        .into_iter()
        .filter(|definition| definition.worktree)
        .flat_map(|definition| definition.keys)
        .collect();
    names.sort();
    names.dedup();
    let more = names.len().saturating_sub(ISOLATED_MAX);
    names.truncate(ISOLATED_MAX);
    (names, more)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, rel: &str, text: &str) {
        let path = dir.join(rel);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn agent(name: Option<&str>, isolation: Option<&str>) -> String {
        let mut text = String::from("---\n");
        if let Some(name) = name {
            text.push_str(&format!("name: {name}\n"));
        }
        text.push_str("description: does things\n");
        if let Some(isolation) = isolation {
            text.push_str(&format!("isolation: {isolation}\n"));
        }
        text.push_str("---\nYou are an agent.\n");
        text
    }

    fn plugin(name: &str, path: &Path) -> LoadedPlugin {
        LoadedPlugin {
            name: name.into(),
            builtin: false,
            path: Some(path.display().to_string()),
        }
    }

    struct Setup {
        _dir: tempfile::TempDir,
        root: PathBuf,
        worktree: PathBuf,
        /// The repository root (the main checkout).
        repo: PathBuf,
        config: PathBuf,
    }

    fn setup() -> Setup {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let worktree = root.join("wt");
        let repo = root.join("main");
        let config = root.join("claude-config");
        fs::create_dir_all(&worktree).unwrap();
        fs::create_dir_all(&repo).unwrap();
        fs::create_dir_all(&config).unwrap();
        Setup {
            _dir: dir,
            root,
            worktree,
            repo,
            config,
        }
    }

    impl Setup {
        fn folders(&self, plugins: Vec<LoadedPlugin>) -> Folders {
            Folders {
                worktree: self.worktree.clone(),
                repo_root: self.repo.clone(),
                claude_config_dir: Some(self.config.clone()),
                plugins,
            }
        }

        fn judge(&self, name: &str) -> Verdict {
            AgentDefs::default().judge(&self.folders(Vec::new()), name)
        }
    }

    #[test]
    fn frontmatter_name_and_isolation_are_read_from_nested_folders() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/team/deep/isolated.md",
            &agent(Some("deep-one"), Some("worktree")),
        );
        write(&s.worktree, ".claude/agents/plain.md", &agent(None, None));

        assert_eq!(s.judge("deep-one"), Verdict::Worktree);
        assert_eq!(s.judge("plain"), Verdict::Allowed);
    }

    #[test]
    fn a_file_whose_name_differs_from_its_name_field_is_keyed_by_the_field() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/file-name.md",
            &agent(Some("renamed-agent"), Some("worktree")),
        );

        assert_eq!(s.judge("renamed-agent"), Verdict::Worktree);
        assert_eq!(s.judge("file-name"), Verdict::Unknown);
    }

    #[test]
    fn a_file_without_a_name_field_or_frontmatter_is_keyed_by_its_stem() {
        let s = setup();
        write(&s.worktree, ".claude/agents/by-stem.md", &agent(None, None));
        write(&s.worktree, ".claude/agents/bare.md", "no frontmatter\n");

        assert_eq!(s.judge("by-stem"), Verdict::Allowed);
        assert_eq!(s.judge("bare"), Verdict::Allowed);
    }

    #[test]
    fn quoted_comment_and_crlf_frontmatter_is_understood() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/q.md",
            "---\r\nname: \"quoted\"\r\nisolation: 'worktree' # own tree\r\n---\r\nbody\r\n",
        );
        write(
            &s.worktree,
            ".claude/agents/other.md",
            "---\nname: other\ndescription: |\n  isolation: worktree\n---\n",
        );

        assert_eq!(s.judge("quoted"), Verdict::Worktree);
        // An indented line of a block scalar is not a field.
        assert_eq!(s.judge("other"), Verdict::Allowed);
    }

    #[test]
    fn any_definition_with_the_name_that_isolates_wins() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/dup.md",
            &agent(Some("dup"), None),
        );
        write(
            &s.config,
            "agents/dup.md",
            &agent(Some("dup"), Some("worktree")),
        );

        assert_eq!(s.judge("dup"), Verdict::Worktree);
    }

    #[test]
    fn the_user_folder_is_read_and_none_reads_no_user_agents() {
        let s = setup();
        write(
            &s.config,
            "agents/mine.md",
            &agent(Some("mine"), Some("worktree")),
        );

        assert_eq!(s.judge("mine"), Verdict::Worktree);
        let mut folders = s.folders(Vec::new());
        folders.claude_config_dir = None;
        assert_eq!(
            AgentDefs::default().judge(&folders, "mine"),
            Verdict::Unknown
        );
    }

    #[test]
    fn the_repository_roots_agents_are_read_even_when_the_worktree_has_its_own_folder() {
        let s = setup();
        write(
            &s.repo,
            ".claude/agents/local.md",
            &agent(Some("local"), Some("worktree")),
        );
        assert_eq!(s.judge("local"), Verdict::Worktree);

        // A folder in the worktree (the worker can write it) does not shadow the root's.
        write(&s.worktree, ".claude/agents/tracked.md", &agent(None, None));
        write(
            &s.worktree,
            ".claude/agents/local.md",
            &agent(Some("local"), None),
        );
        assert_eq!(s.judge("local"), Verdict::Worktree);
        assert_eq!(s.judge("tracked"), Verdict::Allowed);
    }

    #[test]
    fn a_rewritten_git_file_in_the_worktree_changes_nothing() {
        let s = setup();
        write(
            &s.repo,
            ".claude/agents/local.md",
            &agent(Some("local"), Some("worktree")),
        );
        let elsewhere = s.root.join("elsewhere");
        fs::create_dir_all(elsewhere.join(".git/worktrees/wt")).unwrap();
        fs::write(elsewhere.join(".git/worktrees/wt/commondir"), "../..\n").unwrap();
        fs::write(
            s.worktree.join(".git"),
            format!(
                "gitdir: {}\n",
                elsewhere.join(".git/worktrees/wt").display()
            ),
        )
        .unwrap();

        assert_eq!(s.judge("local"), Verdict::Worktree);
    }

    #[cfg(unix)]
    #[test]
    fn an_unreadable_definition_counts_as_isolating() {
        use std::os::unix::fs::PermissionsExt;
        let s = setup();
        write(&s.worktree, ".claude/agents/locked.md", &agent(None, None));
        let file = s.worktree.join(".claude/agents/locked.md");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o000)).unwrap();
        let readable_anyway = fs::File::open(&file).is_ok(); // running as root
        let verdict = s.judge("locked");
        fs::set_permissions(&file, fs::Permissions::from_mode(0o644)).unwrap();

        assert_eq!(
            verdict,
            if readable_anyway {
                Verdict::Allowed
            } else {
                Verdict::Worktree
            }
        );
    }

    #[test]
    fn an_isolation_value_that_is_not_certainly_another_value_is_refused() {
        let s = setup();
        let forms = [
            "isolation: !!str worktree",
            "isolation: >-\n  worktree",
            "isolation: |\n  worktree",
            "isolation: \"work\\x74ree\"",
            "isolation: &a worktree",
            "isolation: *a",
            "isolation: [worktree]",
            "isolation: {a: worktree}",
            "isolation:\n  worktree",
            "isolation: \"worktree",
            "\"isolation\": worktree",
            "'isolation': 'worktree'",
            "isolation: Worktree",
            "!!str isolation: worktree",
            "? isolation\n: worktree",
            "{name: tricky, isolation: worktree}",
            "<<: {isolation: worktree}",
            "x: y\n  isolation: worktree",
        ];
        for (index, form) in forms.iter().enumerate() {
            write(
                &s.worktree,
                &format!(".claude/agents/t{index}.md"),
                &format!("---\nname: t{index}\n{form}\n---\nbody\n"),
            );
            assert_eq!(s.judge(&format!("t{index}")), Verdict::Worktree, "{form}");
        }
    }

    #[test]
    fn an_isolation_value_that_is_certainly_another_value_is_allowed() {
        let s = setup();
        let forms = [
            "isolation: none",
            "isolation: \"none\"",
            "isolation: 'shared' # comment",
            "description: Runs with isolation from the rest\nmodel: haiku",
            "description: >\n  talks about isolation: worktree\nmodel: haiku",
        ];
        for (index, form) in forms.iter().enumerate() {
            write(
                &s.worktree,
                &format!(".claude/agents/ok{index}.md"),
                &format!("---\nname: ok{index}\n{form}\n---\nbody\n"),
            );
            assert_eq!(s.judge(&format!("ok{index}")), Verdict::Allowed, "{form}");
        }
    }

    #[test]
    fn an_isolating_definition_with_an_uncertain_or_repeated_name_answers_to_every_name() {
        let s = setup();
        let heads = [
            "name: \"Expl\\x6fre\"",
            "name: !!str Explore",
            "name: >-\n  Explore",
            "name: other\nname: !!str x",
        ];
        for (index, head) in heads.iter().enumerate() {
            let dir = format!(".claude/agents/n{index}.md");
            write(
                &s.worktree,
                &dir,
                &format!("---\n{head}\nisolation: worktree\n---\nbody\n"),
            );
            assert_eq!(s.judge("Explore"), Verdict::Worktree, "{head}");
            assert_eq!(s.judge("anything"), Verdict::Worktree, "{head}");
            fs::remove_file(s.worktree.join(dir)).unwrap();
        }
    }

    #[test]
    fn every_name_key_of_an_isolating_definition_is_a_key_and_a_plain_one_stays_narrow() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/two.md",
            "---\nname: first\nname: second\nisolation: worktree\n---\n",
        );
        assert_eq!(s.judge("first"), Verdict::Worktree);
        assert_eq!(s.judge("second"), Verdict::Worktree);
        assert_eq!(s.judge("Explore"), Verdict::Allowed);
    }

    #[test]
    fn a_file_cut_before_its_frontmatter_ends_isolates() {
        let s = setup();
        let mut text = String::from("---\nname: long\ndescription: ");
        text.push_str(&"x".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() * 2));
        text.push_str("\nisolation: worktree\n---\n");
        write(&s.worktree, ".claude/agents/long.md", &text);

        assert_eq!(s.judge("long"), Verdict::Worktree);
        assert_eq!(s.judge("Explore"), Verdict::Worktree);
    }

    #[cfg(unix)]
    #[test]
    fn many_symlinked_folders_hit_the_folder_bound_and_fail_closed() {
        let s = setup();
        let agents = s.worktree.join(".claude/agents");
        fs::create_dir_all(&agents).unwrap();
        for index in 0..=MAX_FOLDERS {
            let target = s.root.join(format!("t{index}"));
            fs::create_dir_all(&target).unwrap();
            std::os::unix::fs::symlink(&target, agents.join(format!("l{index:04}"))).unwrap();
        }
        write(&s.worktree, ".claude/agents/plain.md", &agent(None, None));

        assert_eq!(s.judge("plain"), Verdict::Unknown);
    }

    #[cfg(unix)]
    #[test]
    fn a_symlinked_subfolder_is_followed_once_and_a_loop_ends() {
        let s = setup();
        let shared = s.root.join("shared-agents");
        write(
            &shared,
            "isolated.md",
            &agent(Some("linked"), Some("worktree")),
        );
        let agents = s.worktree.join(".claude/agents");
        fs::create_dir_all(&agents).unwrap();
        std::os::unix::fs::symlink(&shared, agents.join("team")).unwrap();
        // A loop back to the agents folder itself.
        std::os::unix::fs::symlink(&agents, agents.join("loop")).unwrap();
        write(&s.worktree, ".claude/agents/plain.md", &agent(None, None));

        assert_eq!(s.judge("linked"), Verdict::Worktree);
        assert_eq!(s.judge("plain"), Verdict::Allowed);
    }

    #[test]
    fn a_plugin_agent_is_found_under_the_reported_path_and_keyed_with_the_plugin_name() {
        let s = setup();
        let path = s.root.join("plugins").join("tools");
        write(
            &path,
            "agents/file-name.md",
            &agent(Some("renamed-agent"), Some("worktree")),
        );
        write(&path, "agents/calm.md", &agent(None, None));
        let defs = AgentDefs::default();
        let folders = s.folders(vec![plugin("tools", &path)]);

        assert_eq!(
            defs.judge(&folders, "tools:renamed-agent"),
            Verdict::Worktree
        );
        assert_eq!(defs.judge(&folders, "tools:calm"), Verdict::Allowed);
        // The key alone, the file name and another plugin's prefix are not the agent.
        assert_eq!(defs.judge(&folders, "renamed-agent"), Verdict::Unknown);
        assert_eq!(defs.judge(&folders, "tools:file-name"), Verdict::Unknown);
        assert_eq!(defs.judge(&folders, "other:calm"), Verdict::Unknown);
    }

    #[test]
    fn a_plugin_agent_in_a_subfolder_is_keyed_the_same_way_and_a_wrong_name_is_unknown() {
        let s = setup();
        let path = s.root.join("plugins").join("tools");
        write(&path, "agents/sub/deeper/found.md", &agent(None, None));
        let folders = s.folders(vec![plugin("tools", &path)]);
        let defs = AgentDefs::default();

        assert_eq!(defs.judge(&folders, "tools:found"), Verdict::Allowed);
        assert_eq!(defs.judge(&folders, "tools:sub:found"), Verdict::Unknown);
        assert_eq!(
            defs.judge(&folders, "tools:sub/deeper/found"),
            Verdict::Unknown
        );
    }

    #[test]
    fn a_plugin_agent_outside_its_agents_folder_is_unknown() {
        let s = setup();
        let path = s.root.join("plugins").join("tools");
        write(&path, "elsewhere/lost.md", &agent(None, None));
        let folders = s.folders(vec![plugin("tools", &path)]);

        assert_eq!(
            AgentDefs::default().judge(&folders, "tools:lost"),
            Verdict::Unknown
        );
    }

    #[test]
    fn a_builtin_plugin_is_not_read_and_only_builtin_agents_pass_without_a_definition() {
        let s = setup();
        let builtin = LoadedPlugin {
            name: "bundled".into(),
            builtin: true,
            path: None,
        };
        let hidden = LoadedPlugin {
            name: "hidden".into(),
            builtin: false,
            path: Some("builtin".into()),
        };
        let folders = s.folders(vec![builtin, hidden]);
        let defs = AgentDefs::default();

        assert_eq!(defs.judge(&folders, "bundled:thing"), Verdict::Unknown);
        assert_eq!(defs.judge(&folders, "hidden:thing"), Verdict::Unknown);
        for name in BUILTIN_AGENTS {
            assert_eq!(defs.judge(&folders, name), Verdict::Allowed, "{name}");
        }
        assert_eq!(defs.judge(&folders, "not-a-builtin"), Verdict::Unknown);
    }

    #[test]
    fn a_definition_can_override_a_builtin_name_and_still_be_refused() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/Explore.md",
            &agent(Some("Explore"), Some("worktree")),
        );

        assert_eq!(s.judge("Explore"), Verdict::Worktree);
        assert_eq!(s.judge("Plan"), Verdict::Allowed);
    }

    #[test]
    fn the_file_bound_makes_the_lookup_fail_closed() {
        let s = setup();
        for index in 0..=MAX_FILES {
            write(
                &s.worktree,
                &format!(".claude/agents/a{index:04}.md"),
                &agent(None, None),
            );
        }
        // Seen before the bound: allowed only if nothing was cut off... it was, so unknown.
        assert_eq!(s.judge("a0000"), Verdict::Unknown);
        // A refusal that was seen still stands.
        write(
            &s.worktree,
            ".claude/agents/a0001.md",
            &agent(Some("a0001"), Some("worktree")),
        );
        assert_eq!(s.judge("a0001"), Verdict::Worktree);
    }

    #[test]
    fn only_the_start_of_a_large_file_is_read_and_unreadable_files_are_not_found() {
        let s = setup();
        let mut big = agent(Some("big"), Some("worktree"));
        big.push_str(&"x".repeat(usize::try_from(MAX_FILE_BYTES).unwrap() * 2));
        write(&s.worktree, ".claude/agents/big.md", &big);
        // A file that is a folder, and one that is not text.
        fs::create_dir_all(s.worktree.join(".claude/agents/folder.md")).unwrap();
        write(&s.worktree, ".claude/agents/notes.txt", "name: notes\n");
        fs::write(
            s.worktree.join(".claude/agents/binary.md"),
            [0xff, 0xfe, 0x00],
        )
        .unwrap();

        assert_eq!(s.judge("big"), Verdict::Worktree);
        assert_eq!(s.judge("notes"), Verdict::Unknown);
        assert_eq!(s.judge("folder"), Verdict::Unknown);
        assert_eq!(s.judge("binary"), Verdict::Allowed);
    }

    #[test]
    fn the_cache_follows_the_modification_time() {
        let s = setup();
        let file = s.worktree.join(".claude/agents/changing.md");
        write(
            &s.worktree,
            ".claude/agents/changing.md",
            &agent(None, None),
        );
        let defs = AgentDefs::default();
        let folders = s.folders(Vec::new());
        assert_eq!(defs.judge(&folders, "changing"), Verdict::Allowed);

        // Longer text, so the cache entry is stale even within one timestamp tick.
        fs::write(&file, agent(None, Some("worktree"))).unwrap();
        assert_eq!(defs.judge(&folders, "changing"), Verdict::Worktree);
    }

    #[test]
    fn isolated_agents_lists_user_and_project_names_capped_with_the_count() {
        let s = setup();
        write(
            &s.worktree,
            ".claude/agents/p.md",
            &agent(Some("project-one"), Some("worktree")),
        );
        write(&s.worktree, ".claude/agents/calm.md", &agent(None, None));
        write(
            &s.config,
            "agents/u.md",
            &agent(Some("user-one"), Some("worktree")),
        );

        let (names, more) = isolated_agents(&s.worktree, Some(&s.config));
        assert_eq!(names, ["project-one", "user-one"]);
        assert_eq!(more, 0);
        let (names, _) = isolated_agents(&s.worktree, None);
        assert_eq!(names, ["project-one"], "None reads no user agents");

        for index in 0..25 {
            write(
                &s.config,
                &format!("agents/many{index:02}.md"),
                &agent(None, Some("worktree")),
            );
        }
        let (names, more) = isolated_agents(&s.worktree, Some(&s.config));
        assert_eq!(names.len(), ISOLATED_MAX);
        assert_eq!(more, 27 - ISOLATED_MAX);
    }
}
