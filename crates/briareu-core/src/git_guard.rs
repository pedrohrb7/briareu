//! The git guard (spec 7.1): classifies a command as reaching beyond the agent's worktree.
//!
//! [`classify`] takes either an argv (checks) or Bash text (the hook endpoint) and answers with
//! the first [`GitReach`] it finds, or `None` when the command stays inside the worktree and the
//! agent's own branch:
//!
//! - `remote`: commands that talk to a remote (`push`, `pull`, `fetch`, `clone`, ...). The only
//!   reach the opt-in (`allow_remotes`) lets through.
//! - `other_repository`: a different folder (`-C`, `--git-dir`, `cd`, `GIT_DIR=` outside the
//!   worktree), or text the lexer cannot read that mentions `git` (fail closed for git only).
//! - `other_branch`: switching to, creating, moving or deleting a branch other than the own one,
//!   `update-ref`, `symbolic-ref` writes, `worktree` changes, `push .`.
//! - `shared_state`: config writes, tags, stash, notes, replace, reflog expiry, history rewriting.
//!
//! Bash text goes through a small lexer: it splits on `&&`, `||`, `;`, `|`, `|&`, `&` and
//! newlines, follows subshells, `$(...)` and backticks, skips heredoc bodies and redirections,
//! recurses into `sh -c` and friends, strips the usual wrappers (`env`, `sudo`, `xargs`, ...) and
//! tracks `cd`/`pushd`/`popd` and `GIT_DIR`/`GIT_WORK_TREE` within the command line. Git aliases
//! (from the repository's config, [`read_config_aliases`], or `-c alias.x=...`) are resolved.
//!
//! The classifier does no I/O besides looking at the file system to resolve paths (and, for the
//! caller's convenience, [`read_config_aliases`]).

use std::collections::{HashMap, VecDeque};
use std::path::{Component, Path, PathBuf};

pub(crate) use crate::log::GitReach;

/// What the guard looks at: an argv (a check) or the text of a Bash call (a hook).
#[derive(Debug, Clone, Copy)]
pub(crate) enum Command<'a> {
    Argv(&'a [String]),
    Shell(&'a str),
}

/// Where the command runs and what it may touch.
#[derive(Debug, Clone)]
pub(crate) struct GuardContext {
    /// The agent's worktree: the only folder its git commands may work in. An empty or relative
    /// path is never a valid worktree: the classifier then treats every path as outside it
    /// (fail closed), so a caller that lacks a worktree cannot weaken the guard.
    pub(crate) worktree: PathBuf,
    /// The agent's own branch: the only branch it may check out.
    pub(crate) own_branch: String,
    /// The orchestration allows git remotes (decision 5): lets `remote` reaches through, nothing
    /// else. To learn whether a remote command ran under the opt-in, classify with this off.
    pub(crate) allow_remotes: bool,
    /// The repository's `alias.*` config, names lowercase ([`read_config_aliases`]).
    pub(crate) aliases: HashMap<String, String>,
    /// The directory the command starts in, when it is not the worktree (a hook reports the
    /// call's own `cwd`). Resolve it first: it is taken as the real directory.
    pub(crate) cwd: Option<PathBuf>,
}

impl GuardContext {
    pub(crate) fn new(
        worktree: impl Into<PathBuf>,
        own_branch: impl Into<String>,
        allow_remotes: bool,
    ) -> Self {
        Self {
            worktree: worktree.into(),
            own_branch: own_branch.into(),
            allow_remotes,
            aliases: HashMap::new(),
            cwd: None,
        }
    }

    /// The command starts in `cwd` (already resolved with symlinks followed) instead of the
    /// worktree.
    pub(crate) fn with_cwd(mut self, cwd: impl Into<PathBuf>) -> Self {
        self.cwd = Some(cwd.into());
        self
    }

    pub(crate) fn with_aliases(mut self, aliases: HashMap<String, String>) -> Self {
        self.aliases = aliases;
        self
    }
}

/// The `alias.*` entries of the repository's config as seen from `worktree`. Blocking: call it
/// from `spawn_blocking`. An unreadable config gives no aliases.
pub(crate) fn read_config_aliases(worktree: &Path) -> HashMap<String, String> {
    let mut command = std::process::Command::new("git");
    command
        .arg("-C")
        .arg(worktree)
        .args(["config", "--get-regexp", "^alias\\."])
        .stdin(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    for name in crate::git::REPOSITORY_ENV {
        command.env_remove(name);
    }
    let Ok(output) = command.output() else {
        return HashMap::new();
    };
    String::from_utf8_lossy(&output.stdout)
        .lines()
        .filter_map(|line| {
            let (key, value) = line.split_once(' ')?;
            Some((key.strip_prefix("alias.")?.to_lowercase(), value.to_owned()))
        })
        .collect()
}

/// The first reach of `cmd` beyond the worktree and the own branch, if any.
pub(crate) fn classify(cmd: &Command<'_>, ctx: &GuardContext) -> Option<GitReach> {
    let (scanner, state) = match cmd {
        Command::Argv(argv) => {
            let full = argv.join(" ");
            let scanner = Scanner { ctx, full };
            let state = State::new(ctx);
            return scanner.exec(argv.to_vec(), &mut state.clone(), 0);
        }
        Command::Shell(text) => (
            Scanner {
                ctx,
                full: (*text).to_owned(),
            },
            State::new(ctx),
        ),
    };
    let mut state = state;
    scanner.scan_text(&scanner.full, &mut state, 0)
}

/// Why `reach` is refused, for the hook's denial and the check's refusal.
pub(crate) fn refusal_reason(reach: &GitReach) -> String {
    match reach {
        GitReach::Remote { op } => format!(
            "`git {op}` reaches a git remote, and this orchestration does not let agents use git remotes; a new orchestration with \"Let agents use git remotes\" allows it"
        ),
        GitReach::OtherRepository { path } => format!(
            "it works in {path}, outside this agent's worktree; git commands run only in the worktree"
        ),
        GitReach::OtherBranch { name } => format!(
            "it changes or switches to `{name}`; agents commit on their own branch only (a file is restored with `git restore <file>` or `git checkout -- <file>`)"
        ),
        GitReach::SharedState { op } => format!(
            "`{op}` changes state the user's folder shares (config, tags, stash, notes, refs); agents do not change it"
        ),
    }
}

// ---------------------------------------------------------------------------------------------
// Shell lexer
// ---------------------------------------------------------------------------------------------

/// A piece of a command line, in order.
#[derive(Debug)]
enum Piece {
    /// One simple command: its words (quotes removed, redirections dropped) and the texts of the
    /// substitutions (`$(...)`, backticks, `<(...)`) found in them.
    Command {
        words: Vec<String>,
        subs: Vec<String>,
    },
    /// `( ... )`: runs in a copy of the environment.
    Subshell(String),
}

#[derive(Debug)]
struct Unparseable;

#[derive(Default)]
struct Lexer {
    chars: Vec<char>,
    i: usize,
    words: Vec<String>,
    cur: String,
    in_word: bool,
    subs: Vec<String>,
    skip_next: bool,
    heredoc_expect: Option<bool>,
    heredocs: VecDeque<(String, bool)>,
    pieces: Vec<Piece>,
}

/// The placeholder a substitution leaves in a word; the `$` makes the word unresolvable as a path.
const SUB: &str = "$SUB";

impl Lexer {
    fn peek(&self, offset: usize) -> Option<char> {
        self.chars.get(self.i + offset).copied()
    }

    fn end_word(&mut self) {
        if !self.in_word {
            return;
        }
        self.in_word = false;
        let word = std::mem::take(&mut self.cur);
        if let Some(strip) = self.heredoc_expect.take() {
            self.heredocs.push_back((word, strip));
        } else if self.skip_next {
            self.skip_next = false;
        } else {
            self.words.push(word);
        }
    }

    fn end_command(&mut self) {
        self.end_word();
        self.skip_next = false;
        if !self.words.is_empty() || !self.subs.is_empty() {
            self.pieces.push(Piece::Command {
                words: std::mem::take(&mut self.words),
                subs: std::mem::take(&mut self.subs),
            });
        }
    }

    /// The text inside the parenthesis at `start`, and the index after the closing one.
    fn paren(&self, start: usize) -> Result<(String, usize), Unparseable> {
        let n = self.chars.len();
        let mut depth = 0_usize;
        let mut out = String::new();
        let mut j = start;
        while j < n {
            let c = self.chars[j];
            match c {
                '\\' => {
                    out.push(c);
                    if let Some(next) = self.chars.get(j + 1) {
                        out.push(*next);
                    }
                    j += 2;
                    continue;
                }
                '\'' => {
                    out.push(c);
                    j += 1;
                    while j < n && self.chars[j] != '\'' {
                        out.push(self.chars[j]);
                        j += 1;
                    }
                    if j >= n {
                        return Err(Unparseable);
                    }
                    out.push('\'');
                }
                '"' => {
                    out.push(c);
                    j += 1;
                    while j < n && self.chars[j] != '"' {
                        if self.chars[j] == '\\' && j + 1 < n {
                            out.push('\\');
                            j += 1;
                        }
                        out.push(self.chars[j]);
                        j += 1;
                    }
                    if j >= n {
                        return Err(Unparseable);
                    }
                    out.push('"');
                }
                '(' => {
                    depth += 1;
                    if depth > 1 {
                        out.push(c);
                    }
                }
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Ok((out, j + 1));
                    }
                    out.push(c);
                }
                _ => out.push(c),
            }
            j += 1;
        }
        Err(Unparseable)
    }

    /// The text of the backtick substitution whose opening backtick is at `self.i`; moves past it.
    fn backtick(&mut self) -> Result<String, Unparseable> {
        let n = self.chars.len();
        let mut out = String::new();
        let mut j = self.i + 1;
        while j < n {
            match self.chars[j] {
                '\\' if j + 1 < n => {
                    if self.chars[j + 1] != '`' {
                        out.push('\\');
                    }
                    out.push(self.chars[j + 1]);
                    j += 2;
                }
                '`' => {
                    self.i = j + 1;
                    return Ok(out);
                }
                c => {
                    out.push(c);
                    j += 1;
                }
            }
        }
        Err(Unparseable)
    }

    /// Skips the bodies of the heredocs started on the line that just ended.
    fn skip_heredocs(&mut self) {
        let n = self.chars.len();
        while let Some((delimiter, strip)) = self.heredocs.pop_front() {
            while self.i < n {
                let end = self.chars[self.i..]
                    .iter()
                    .position(|c| *c == '\n')
                    .map_or(n, |offset| self.i + offset);
                let line: String = self.chars[self.i..end].iter().collect();
                self.i = (end + 1).min(n);
                let line = if strip {
                    line.trim_start_matches('\t')
                } else {
                    line.as_str()
                };
                if line == delimiter {
                    break;
                }
            }
        }
    }

    fn double_quoted(&mut self) -> Result<(), Unparseable> {
        // The opening quote is at self.i.
        self.i += 1;
        self.in_word = true;
        loop {
            let Some(c) = self.peek(0) else {
                return Err(Unparseable);
            };
            match c {
                '"' => {
                    self.i += 1;
                    return Ok(());
                }
                '\\' => match self.peek(1) {
                    Some('\n') => self.i += 2,
                    Some(next @ ('$' | '`' | '"' | '\\')) => {
                        self.cur.push(next);
                        self.i += 2;
                    }
                    _ => {
                        self.cur.push('\\');
                        self.i += 1;
                    }
                },
                '$' if self.peek(1) == Some('(') => {
                    let (inner, end) = self.paren(self.i + 1)?;
                    self.subs.push(inner);
                    self.cur.push_str(SUB);
                    self.i = end;
                }
                '`' => {
                    let inner = self.backtick()?;
                    self.subs.push(inner);
                    self.cur.push_str(SUB);
                }
                _ => {
                    self.cur.push(c);
                    self.i += 1;
                }
            }
        }
    }

    fn redirection(&mut self) -> Result<(), Unparseable> {
        // An optional file descriptor (`2>`) belongs to the operator, not to the words.
        if self.in_word && self.cur.chars().all(|c| c.is_ascii_digit()) {
            self.cur.clear();
            self.in_word = false;
        } else {
            self.end_word();
        }
        let mut operator = String::new();
        while let Some(c @ ('<' | '>')) = self.peek(0) {
            operator.push(c);
            self.i += 1;
        }
        if matches!(self.peek(0), Some('&' | '|')) {
            self.i += 1;
        }
        let heredoc = operator == "<<";
        let mut strip = false;
        if heredoc && self.peek(0) == Some('-') {
            strip = true;
            self.i += 1;
        }
        if self.peek(0) == Some('(') {
            let (inner, end) = self.paren(self.i)?;
            self.subs.push(inner);
            self.i = end;
        } else if heredoc {
            self.heredoc_expect = Some(strip);
        } else {
            self.skip_next = true;
        }
        Ok(())
    }

    fn run(mut self, text: &str) -> Result<Vec<Piece>, Unparseable> {
        self.chars = text.chars().collect();
        while let Some(c) = self.peek(0) {
            match c {
                '\\' => match self.peek(1) {
                    Some('\n') => self.i += 2,
                    Some(next) => {
                        self.cur.push(next);
                        self.in_word = true;
                        self.i += 2;
                    }
                    None => {
                        self.cur.push('\\');
                        self.in_word = true;
                        self.i += 1;
                    }
                },
                '\'' => {
                    self.in_word = true;
                    self.i += 1;
                    loop {
                        match self.peek(0) {
                            None => return Err(Unparseable),
                            Some('\'') => {
                                self.i += 1;
                                break;
                            }
                            Some(inner) => {
                                self.cur.push(inner);
                                self.i += 1;
                            }
                        }
                    }
                }
                '"' => self.double_quoted()?,
                '`' => {
                    let inner = self.backtick()?;
                    self.subs.push(inner);
                    self.cur.push_str(SUB);
                    self.in_word = true;
                }
                '$' if self.peek(1) == Some('(') => {
                    let (inner, end) = self.paren(self.i + 1)?;
                    self.subs.push(inner);
                    self.cur.push_str(SUB);
                    self.in_word = true;
                    self.i = end;
                }
                '#' if !self.in_word => {
                    while self.peek(0).is_some_and(|c| c != '\n') {
                        self.i += 1;
                    }
                }
                ' ' | '\t' | '\r' => {
                    self.end_word();
                    self.i += 1;
                }
                '\n' => {
                    self.end_command();
                    self.i += 1;
                    self.skip_heredocs();
                }
                ';' => {
                    self.end_command();
                    self.i += 1;
                }
                '&' => {
                    if self.peek(1) == Some('>') {
                        // `&>file`: a redirection, handled when the `>` comes up.
                        self.end_word();
                        self.i += 1;
                    } else {
                        self.end_command();
                        self.i += if self.peek(1) == Some('&') { 2 } else { 1 };
                    }
                }
                '|' => {
                    self.end_command();
                    self.i += if matches!(self.peek(1), Some('|' | '&')) {
                        2
                    } else {
                        1
                    };
                }
                '(' => {
                    self.end_command();
                    let (inner, end) = self.paren(self.i)?;
                    self.pieces.push(Piece::Subshell(inner));
                    self.i = end;
                }
                ')' => {
                    // A `case` pattern's closing parenthesis or a function's `()`.
                    self.end_command();
                    self.i += 1;
                }
                '<' | '>' => self.redirection()?,
                _ => {
                    self.cur.push(c);
                    self.in_word = true;
                    self.i += 1;
                }
            }
        }
        self.end_command();
        Ok(self.pieces)
    }
}

/// Whether `text` has a word whose basename is `git`.
fn contains_git_word(text: &str) -> bool {
    text.split(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | '\\' | '+')))
        .any(is_git)
}

fn basename(word: &str) -> &str {
    word.rsplit(['/', '\\']).next().unwrap_or(word)
}

fn is_git(word: &str) -> bool {
    matches!(basename(word), "git" | "git.exe")
}

fn unreadable(what: &str) -> GitReach {
    GitReach::OtherRepository {
        path: what.to_owned(),
    }
}

// ---------------------------------------------------------------------------------------------
// Working directory and environment
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
enum Dir {
    Known(PathBuf),
    /// Something the classifier cannot resolve (`$VAR`, `~`, `cd -`, a glob): treated as outside.
    Unknown,
}

impl Dir {
    fn shown(&self) -> String {
        match self {
            Self::Known(path) => path.display().to_string(),
            Self::Unknown => "a folder that cannot be resolved".to_owned(),
        }
    }
}

#[derive(Debug, Clone)]
struct State {
    dir: Dir,
    stack: Vec<Dir>,
    git_dir: Option<String>,
    work_tree: Option<String>,
}

impl State {
    fn new(ctx: &GuardContext) -> Self {
        Self {
            dir: Dir::Known(ctx.cwd.clone().unwrap_or_else(|| ctx.worktree.clone())),
            stack: Vec::new(),
            git_dir: None,
            work_tree: None,
        }
    }

    fn set_env(&mut self, name: &str, value: &str) {
        match name {
            "GIT_DIR" => self.git_dir = Some(value.to_owned()),
            "GIT_WORK_TREE" => self.work_tree = Some(value.to_owned()),
            _ => {}
        }
    }
}

/// `path` as the operating system would walk it: each component is resolved in turn, so a symlink
/// is followed before a later `..` is applied, and what does not exist yet is kept as written.
/// A relative path stays relative to nothing (callers pass absolute ones).
fn real_path(path: &Path) -> PathBuf {
    let mut current = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => {
                if !current.pop() {
                    current.push(component);
                }
            }
            Component::Normal(name) => {
                current.push(name);
                if std::fs::symlink_metadata(&current)
                    .is_ok_and(|meta| meta.file_type().is_symlink())
                    && let Ok(real) = std::fs::canonicalize(&current)
                {
                    current = real;
                }
            }
            other => current.push(other),
        }
    }
    current
}

/// The real path of `path`, resolving symlinks in the part that exists.
fn canonical(path: &Path) -> PathBuf {
    let mut rest = Vec::new();
    let mut head = path.to_path_buf();
    loop {
        if let Ok(real) = std::fs::canonicalize(&head) {
            return rest.iter().rev().fold(real, |acc, part| acc.join(part));
        }
        match (head.parent(), head.file_name()) {
            (Some(parent), Some(name)) => {
                rest.push(name.to_owned());
                head = parent.to_path_buf();
            }
            _ => return path.to_path_buf(),
        }
    }
}

fn has_expansion(raw: &str) -> bool {
    raw.starts_with('~') || raw.contains(['$', '`', '*', '?', '['])
}

fn resolve(base: &Dir, raw: &str) -> Dir {
    if has_expansion(raw) {
        return Dir::Unknown;
    }
    if raw.is_empty() {
        return base.clone();
    }
    let path = Path::new(raw);
    if path.is_absolute() {
        return Dir::Known(real_path(path));
    }
    match base {
        Dir::Known(base) => Dir::Known(real_path(&base.join(path))),
        Dir::Unknown => Dir::Unknown,
    }
}

// ---------------------------------------------------------------------------------------------
// The scanner
// ---------------------------------------------------------------------------------------------

const MAX_DEPTH: u8 = 12;

struct Scanner<'a> {
    ctx: &'a GuardContext,
    /// The whole text being classified, for the "stdin of a shell" rule.
    full: String,
}

impl Scanner<'_> {
    fn inside(&self, dir: &Dir) -> bool {
        // Fail closed: without an absolute worktree nothing can be told to be inside it (an
        // empty path is a prefix of every relative path).
        if self.ctx.worktree.as_os_str().is_empty() || !self.ctx.worktree.is_absolute() {
            return false;
        }
        match dir {
            Dir::Known(path) => {
                real_path(&canonical(path)).starts_with(real_path(&canonical(&self.ctx.worktree)))
            }
            Dir::Unknown => false,
        }
    }

    fn remote(&self, op: &str) -> Option<GitReach> {
        if self.ctx.allow_remotes {
            None
        } else {
            Some(GitReach::Remote { op: op.to_owned() })
        }
    }

    /// Classifies Bash text: every piece in order, `cd` carrying over except out of subshells.
    fn scan_text(&self, text: &str, state: &mut State, depth: u8) -> Option<GitReach> {
        if depth > MAX_DEPTH {
            return Some(unreadable("a command nested too deeply to read"));
        }
        let Ok(pieces) = Lexer::default().run(text) else {
            return contains_git_word(text).then(|| unreadable("a command that cannot be read"));
        };
        for piece in pieces {
            let reach = match piece {
                Piece::Subshell(inner) => self.scan_text(&inner, &mut state.clone(), depth + 1),
                Piece::Command { words, subs } => subs
                    .iter()
                    .find_map(|sub| self.scan_text(sub, &mut state.clone(), depth + 1))
                    .or_else(|| self.exec(words, state, depth)),
            };
            if reach.is_some() {
                return reach;
            }
        }
        None
    }

    /// One simple command.
    fn exec(&self, mut words: Vec<String>, state: &mut State, depth: u8) -> Option<GitReach> {
        if depth > MAX_DEPTH {
            return Some(unreadable("a command nested too deeply to read"));
        }
        const RESERVED: [&str; 12] = [
            "if", "then", "else", "elif", "do", "while", "until", "!", "{", "}", "fi", "done",
        ];
        let lead = words
            .iter()
            .take_while(|word| RESERVED.contains(&word.as_str()))
            .count();
        words.drain(..lead);
        let assigned = words
            .iter()
            .take_while(|word| assignment(word).is_some())
            .count();
        if assigned == words.len() {
            for word in &words {
                if let Some((name, value)) = assignment(word) {
                    state.set_env(name, value);
                }
            }
            return None;
        }
        if assigned > 0 {
            let mut local = state.clone();
            for word in &words[..assigned] {
                if let Some((name, value)) = assignment(word) {
                    local.set_env(name, value);
                }
            }
            return self.dispatch(&words[assigned..], &mut local, depth);
        }
        self.dispatch(&words, state, depth)
    }

    fn dispatch(&self, words: &[String], state: &mut State, depth: u8) -> Option<GitReach> {
        let (program, args) = words.split_first()?;
        let name = basename(program);
        let name = name.strip_suffix(".exe").unwrap_or(name);
        match name {
            "git" => self.git(args, state, &HashMap::new(), depth),
            "cd" => {
                state.dir = match first_operand(args) {
                    Some("-") | None => Dir::Unknown,
                    Some(target) => resolve(&state.dir, target),
                };
                None
            }
            "pushd" => {
                let target = match first_operand(args) {
                    Some(target) if !target.starts_with(['+', '-']) => resolve(&state.dir, target),
                    _ => Dir::Unknown,
                };
                let previous = std::mem::replace(&mut state.dir, target);
                state.stack.push(previous);
                None
            }
            "popd" => {
                state.dir = state.stack.pop().unwrap_or(Dir::Unknown);
                None
            }
            "export" => {
                for arg in args {
                    if let Some((name, value)) = assignment(arg) {
                        state.set_env(name, value);
                    }
                }
                None
            }
            "eval" => contains_git_word(&args.join(" ")).then(|| unreadable("eval")),
            "sh" | "bash" | "zsh" | "dash" | "ash" | "ksh" | "fish" => {
                self.shell(args, state, depth)
            }
            "env" => self.env_wrapper(args, state, depth),
            "command" => {
                if args.iter().any(|arg| matches!(arg.as_str(), "-v" | "-V")) {
                    return None;
                }
                self.wrapped(args, flags_end(args, &[], &[]), state, depth)
            }
            "builtin" | "nohup" | "time" => {
                let skip = if name == "time" {
                    flags_end(args, &["-f", "-o"], &["--format", "--output"])
                } else {
                    flags_end(args, &[], &[])
                };
                self.wrapped(args, skip, state, depth)
            }
            "exec" => self.wrapped(args, flags_end(args, &["-a"], &[]), state, depth),
            "nice" => self.wrapped(
                args,
                flags_end(args, &["-n"], &["--adjustment"]),
                state,
                depth,
            ),
            "stdbuf" => self.wrapped(
                args,
                flags_end(
                    args,
                    &["-i", "-o", "-e"],
                    &["--input", "--output", "--error"],
                ),
                state,
                depth,
            ),
            "timeout" => {
                let skip = flags_end(args, &["-s", "-k"], &["--signal", "--kill-after"]);
                // The duration comes after the options.
                self.wrapped(args, (skip + 1).min(args.len()), state, depth)
            }
            "sudo" | "doas" => {
                let skip = flags_end(
                    args,
                    &[
                        "-u", "-g", "-h", "-p", "-C", "-D", "-r", "-t", "-T", "-U", "-R",
                    ],
                    &[
                        "--user", "--group", "--host", "--prompt", "--chdir", "--role", "--type",
                    ],
                );
                let assigns = args[skip..]
                    .iter()
                    .take_while(|arg| assignment(arg).is_some())
                    .count();
                self.wrapped(args, skip + assigns, state, depth)
            }
            "xargs" => {
                let skip = flags_end(
                    args,
                    &["-a", "-d", "-E", "-e", "-I", "-L", "-l", "-n", "-P", "-s"],
                    &[
                        "--arg-file",
                        "--delimiter",
                        "--eof",
                        "--replace",
                        "--max-lines",
                        "--max-args",
                        "--max-procs",
                        "--max-chars",
                    ],
                );
                self.wrapped(args, skip, state, depth)
            }
            _ => None,
        }
    }

    /// Runs what follows a wrapper's own options (`args[skip..]`) as a command of its own.
    fn wrapped(&self, args: &[String], skip: usize, state: &State, depth: u8) -> Option<GitReach> {
        let inner = args.get(skip..)?;
        if inner.is_empty() {
            return None;
        }
        self.exec(inner.to_vec(), &mut state.clone(), depth + 1)
    }

    fn env_wrapper(&self, args: &[String], state: &State, depth: u8) -> Option<GitReach> {
        let mut local = state.clone();
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            if arg == "--" {
                i += 1;
                break;
            }
            if let Some((name, value)) = assignment(arg) {
                local.set_env(name, value);
                i += 1;
            } else if matches!(arg.as_str(), "-C" | "--chdir") {
                local.dir = resolve(&local.dir, args.get(i + 1)?);
                i += 2;
            } else if let Some(value) = arg.strip_prefix("--chdir=") {
                local.dir = resolve(&local.dir, value);
                i += 1;
            } else if matches!(arg.as_str(), "-u" | "--unset") {
                i += 2;
            } else if arg == "-S" || arg == "--split-string" {
                let mut split = shlex::split(args.get(i + 1)?)?;
                split.extend_from_slice(&args[i + 2..]);
                return self.exec(split, &mut local, depth + 1);
            } else if arg.starts_with('-') && arg.len() > 1 {
                i += 1;
            } else {
                break;
            }
        }
        let inner = args.get(i..)?;
        if inner.is_empty() {
            return None;
        }
        self.exec(inner.to_vec(), &mut local, depth + 1)
    }

    /// `sh -c '<text>'` and the like; a shell reading its commands from stdin is read as the
    /// whole text when that mentions git.
    fn shell(&self, args: &[String], state: &State, depth: u8) -> Option<GitReach> {
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            if matches!(arg.as_str(), "-o" | "+o" | "-O" | "+O") {
                i += 2;
                continue;
            }
            if arg.starts_with('-') && !arg.starts_with("--") && arg[1..].contains('c') {
                let script = args.get(i + 1)?;
                return self.scan_text(script, &mut state.clone(), depth + 1);
            }
            if arg.starts_with(['-', '+']) {
                i += 1;
                continue;
            }
            // A script file: its contents are not known here.
            return None;
        }
        contains_git_word(&self.full).then(|| unreadable("a shell reading commands from input"))
    }

    // -----------------------------------------------------------------------------------------
    // git
    // -----------------------------------------------------------------------------------------

    fn git(
        &self,
        args: &[String],
        state: &State,
        extra_aliases: &HashMap<String, String>,
        depth: u8,
    ) -> Option<GitReach> {
        if depth > MAX_DEPTH {
            return Some(unreadable("git aliases that loop"));
        }
        if let Some(raw) = &state.git_dir
            && !self.inside(&resolve(&state.dir, raw))
        {
            return Some(unreadable(&format!("GIT_DIR={raw}")));
        }
        if let Some(raw) = &state.work_tree
            && !self.inside(&resolve(&state.dir, raw))
        {
            return Some(unreadable(&format!("GIT_WORK_TREE={raw}")));
        }
        let mut dir = state.dir.clone();
        let mut aliases = extra_aliases.clone();
        let mut i = 0;
        while let Some(arg) = args.get(i) {
            match arg.as_str() {
                "-C" => {
                    let Some(path) = args.get(i + 1) else { break };
                    dir = resolve(&dir, path);
                    i += 2;
                }
                "-c" => {
                    let Some(setting) = args.get(i + 1) else {
                        break;
                    };
                    if let Some((key, value)) = setting.split_once('=')
                        && let Some(name) = key.to_lowercase().strip_prefix("alias.")
                    {
                        aliases.insert(name.to_owned(), value.to_owned());
                    }
                    i += 2;
                }
                "--git-dir" | "--work-tree" => {
                    let Some(path) = args.get(i + 1) else { break };
                    if !self.inside(&resolve(&dir, path)) {
                        return Some(unreadable(path));
                    }
                    i += 2;
                }
                "--namespace" | "--super-prefix" | "--config-env" | "--exec-path" => i += 2,
                other => {
                    if let Some(path) = other
                        .strip_prefix("--git-dir=")
                        .or_else(|| other.strip_prefix("--work-tree="))
                        && !self.inside(&resolve(&dir, path))
                    {
                        return Some(unreadable(path));
                    }
                    if other.starts_with('-') {
                        i += 1;
                    } else {
                        break;
                    }
                }
            }
        }
        if !self.inside(&dir) {
            return Some(unreadable(&dir.shown()));
        }
        let (sub, rest) = args.get(i..)?.split_first()?;
        let rest: &[String] = rest;
        match sub.as_str() {
            "push" => {
                if first_operand(rest) == Some(".") {
                    let refspec = rest.iter().filter(|a| !a.starts_with('-')).nth(1);
                    return Some(GitReach::OtherBranch {
                        name: refspec.map_or_else(|| "push .".to_owned(), Clone::clone),
                    });
                }
                self.remote("push")
            }
            "pull" | "fetch" | "clone" | "ls-remote" | "remote" | "request-pull" => {
                self.remote(sub)
            }
            "submodule" => match first_operand(rest) {
                Some("update" | "add" | "sync") => self.remote("submodule"),
                Some("foreach") => {
                    let at = rest.iter().position(|a| a == "foreach")?;
                    let mut inner = state.clone();
                    inner.dir = dir;
                    self.scan_text(&rest[at + 1..].join(" "), &mut inner, depth + 1)
                }
                _ => None,
            },
            "archive" => rest
                .iter()
                .any(|a| a == "--remote" || a.starts_with("--remote="))
                .then(|| self.remote("archive --remote"))
                .flatten(),
            "checkout" | "switch" => self.checkout(sub, rest, &dir),
            "branch" => branch(rest),
            "update-ref" => Some(GitReach::OtherBranch {
                name: operands(rest, &["-m"])
                    .first()
                    .map_or_else(|| "update-ref".to_owned(), |s| (*s).to_owned()),
            }),
            "symbolic-ref" => {
                let delete = rest.iter().any(|a| matches!(a.as_str(), "-d" | "--delete"));
                let operands = operands(rest, &["-m"]);
                (delete || operands.len() >= 2).then(|| GitReach::OtherBranch {
                    name: operands
                        .get(1)
                        .or(operands.first())
                        .map_or_else(|| "symbolic-ref".to_owned(), |s| (*s).to_owned()),
                })
            }
            "worktree" => match first_operand(rest) {
                Some(op @ ("add" | "remove" | "move" | "prune")) => Some(GitReach::OtherBranch {
                    name: format!("worktree {op}"),
                }),
                _ => None,
            },
            "config" => config_write(rest).then(|| shared("config")),
            "tag" => tag_write(rest).then(|| shared("tag")),
            "stash" => (!matches!(rest.first().map(String::as_str), Some("list" | "show")))
                .then(|| shared("stash")),
            "notes" => {
                let operands = operands(rest, &["--ref"]);
                (!matches!(
                    operands.first().copied(),
                    None | Some("list" | "show" | "get-ref")
                ))
                .then(|| shared("notes"))
            }
            "replace" => {
                let listing = rest
                    .iter()
                    .any(|a| matches!(a.as_str(), "-l" | "--list") || a.starts_with("--format"));
                (!rest.is_empty() && !listing).then(|| shared("replace"))
            }
            "reflog" => {
                matches!(first_operand(rest), Some("expire" | "delete")).then(|| shared("reflog"))
            }
            "gc" => rest
                .iter()
                .any(|a| a == "--prune=now")
                .then(|| shared("gc --prune=now")),
            "filter-branch" | "filter-repo" => Some(shared(sub)),
            _ => self.alias(sub, rest, state, &dir, &aliases, depth),
        }
    }

    /// An unknown subcommand is an alias (`-c alias.x=...` first, then the config).
    fn alias(
        &self,
        name: &str,
        rest: &[String],
        state: &State,
        dir: &Dir,
        aliases: &HashMap<String, String>,
        depth: u8,
    ) -> Option<GitReach> {
        let value = aliases
            .get(&name.to_lowercase())
            .or_else(|| self.ctx.aliases.get(&name.to_lowercase()))?;
        let mut local = state.clone();
        local.dir = dir.clone();
        if let Some(script) = value.strip_prefix('!') {
            let mut text = script.to_owned();
            for arg in rest {
                text.push(' ');
                text.push_str(&quote(arg));
            }
            return self.scan_text(&text, &mut local, depth + 1);
        }
        let Some(mut expanded) = shlex::split(value) else {
            return Some(unreadable("a git alias that cannot be read"));
        };
        expanded.extend_from_slice(rest);
        self.git(&expanded, &local, aliases, depth + 1)
    }

    fn checkout(&self, sub: &str, rest: &[String], dir: &Dir) -> Option<GitReach> {
        let mut create: Option<String> = None;
        let mut operands: Vec<&str> = Vec::new();
        let mut file_checkout = false;
        let mut i = 0;
        while let Some(arg) = rest.get(i) {
            i += 1;
            match arg.as_str() {
                "--" => {
                    file_checkout = true;
                    break;
                }
                "--orphan" => create = rest.get(i).cloned(),
                "--conflict" | "--pathspec-from-file" => i += 1,
                long if long.starts_with("--") => {
                    if let Some(name) = long.strip_prefix("--orphan=") {
                        create = Some(name.to_owned());
                    }
                }
                short if short.starts_with('-') && short.len() > 1 => {
                    for (at, flag) in short.char_indices().skip(1) {
                        if matches!(flag, 'b' | 'B' | 'c' | 'C') {
                            let attached = &short[at + 1..];
                            create = if attached.is_empty() {
                                i += 1;
                                rest.get(i - 1).cloned()
                            } else {
                                Some(attached.to_owned())
                            };
                            break;
                        }
                    }
                }
                operand => operands.push(operand),
            }
        }
        if let Some(name) = create {
            return Some(GitReach::OtherBranch { name });
        }
        if file_checkout {
            return None;
        }
        let target = *operands.first()?;
        if target == self.ctx.own_branch || matches!(target, "HEAD" | "@") {
            return None;
        }
        if sub == "checkout"
            && let Dir::Known(base) = dir
            && base.join(target).exists()
        {
            return None;
        }
        Some(GitReach::OtherBranch {
            name: target.to_owned(),
        })
    }
}

fn shared(op: &str) -> GitReach {
    GitReach::SharedState { op: op.to_owned() }
}

/// `NAME=value` with a valid shell variable name.
fn assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let mut chars = name.chars();
    let first = chars.next()?;
    (first.is_ascii_alphabetic() || first == '_')
        .then_some(())
        .filter(|()| chars.all(|c| c.is_ascii_alphanumeric() || c == '_'))
        .map(|()| (name, value))
}

/// The first argument that is not an option.
fn first_operand(args: &[String]) -> Option<&str> {
    args.iter()
        .map(String::as_str)
        .find(|arg| !arg.starts_with('-') || *arg == "-")
}

/// The arguments that are not options, skipping the values of `with_value` options.
fn operands<'a>(args: &'a [String], with_value: &[&str]) -> Vec<&'a str> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        i += 1;
        if with_value.contains(&arg.as_str()) {
            i += 1;
        } else if !arg.starts_with('-') {
            out.push(arg.as_str());
        }
    }
    out
}

/// Where a wrapper's options end: the index of its first operand. `short` and `long` list the
/// options that take a separate value.
fn flags_end(args: &[String], short: &[&str], long: &[&str]) -> usize {
    let mut i = 0;
    while let Some(arg) = args.get(i) {
        if arg == "--" {
            return i + 1;
        }
        if !arg.starts_with('-') || arg == "-" {
            return i;
        }
        let takes_value = if arg.starts_with("--") {
            !arg.contains('=') && long.contains(&arg.as_str())
        } else {
            short.contains(&arg.as_str())
        };
        i += if takes_value { 2 } else { 1 };
    }
    args.len()
}

/// Single-quotes `word` for a shell.
fn quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', "'\\''"))
}

/// `git branch ...`: listing is free; creating, moving, copying, deleting or forcing is not.
fn branch(rest: &[String]) -> Option<GitReach> {
    let mut mutating = false;
    let mut upstream = false;
    let mut listing = false;
    for arg in rest {
        if let Some(long) = arg.strip_prefix("--") {
            let name = long.split('=').next().unwrap_or(long);
            match name {
                "force" | "delete" | "move" | "copy" => mutating = true,
                "set-upstream-to" | "unset-upstream" | "edit-description" | "set-upstream" => {
                    upstream = true;
                }
                "list" | "show-current" | "contains" | "no-contains" | "merged" | "no-merged"
                | "points-at" | "all" | "remotes" | "verbose" => listing = true,
                _ => {}
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            for flag in arg.chars().skip(1) {
                match flag {
                    'f' | 'd' | 'D' | 'm' | 'M' | 'c' | 'C' => mutating = true,
                    'u' => upstream = true,
                    'l' | 'a' | 'r' | 'v' => listing = true,
                    _ => {}
                }
            }
        }
    }
    let name = operands(rest, &[]).first().map(|s| (*s).to_owned());
    if mutating {
        return Some(GitReach::OtherBranch {
            name: name.unwrap_or_default(),
        });
    }
    if upstream {
        return Some(shared("branch --set-upstream-to"));
    }
    if listing {
        return None;
    }
    name.map(|name| GitReach::OtherBranch { name })
}

/// Whether a `git config` invocation writes.
fn config_write(rest: &[String]) -> bool {
    const READ: [&str; 12] = [
        "--get",
        "--get-all",
        "--get-regexp",
        "--get-urlmatch",
        "--get-color",
        "--get-colorbool",
        "-l",
        "--list",
        "--default-read-only",
        "get",
        "list",
        "--show-origin",
    ];
    const WRITE: [&str; 10] = [
        "--add",
        "--unset",
        "--unset-all",
        "--replace-all",
        "--rename-section",
        "--remove-section",
        "-e",
        "--edit",
        "set",
        "unset",
    ];
    if rest.iter().any(|a| {
        WRITE.contains(&a.as_str())
            || matches!(a.as_str(), "edit" | "rename-section" | "remove-section")
    }) {
        return true;
    }
    if rest.iter().any(|a| READ.contains(&a.as_str())) {
        return false;
    }
    let positional = operands(
        rest,
        &[
            "-f",
            "--file",
            "--blob",
            "--type",
            "-t",
            "--default",
            "--comment",
        ],
    );
    positional.len() >= 2
}

/// Whether a `git tag` invocation creates or deletes a tag.
fn tag_write(rest: &[String]) -> bool {
    let listing = rest.iter().any(|a| {
        matches!(
            a.as_str(),
            "-l" | "--list"
                | "-v"
                | "--verify"
                | "--contains"
                | "--no-contains"
                | "--merged"
                | "--no-merged"
                | "--points-at"
        )
    });
    if listing {
        return false;
    }
    let flag = rest.iter().any(|a| {
        matches!(
            a.as_str(),
            "-d" | "--delete"
                | "-a"
                | "--annotate"
                | "-s"
                | "--sign"
                | "-f"
                | "--force"
                | "-m"
                | "-F"
                | "-u"
                | "-e"
        ) || a.starts_with("--message")
            || a.starts_with("--file")
    });
    flag || !operands(rest, &["--sort", "--format", "--column", "--color"]).is_empty()
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    const OWN: &str = "briareu/aec2d48a/own";

    struct Fixture {
        dir: tempfile::TempDir,
    }

    impl Fixture {
        fn new() -> Self {
            let dir = tempfile::tempdir().expect("temp dir");
            std::fs::create_dir(dir.path().join("sub")).expect("sub");
            std::fs::write(dir.path().join("existing.txt"), "x").expect("file");
            Self { dir }
        }

        fn ctx(&self, allow_remotes: bool) -> GuardContext {
            let aliases = [
                ("co", "checkout"),
                ("pp", "push"),
                ("sh", "!git push"),
                ("st", "status"),
                ("a", "b"),
                ("b", "a"),
            ]
            .into_iter()
            .map(|(k, v)| (k.to_owned(), v.to_owned()))
            .collect();
            GuardContext::new(self.dir.path(), OWN, allow_remotes).with_aliases(aliases)
        }

        fn shell(&self, text: &str, allow_remotes: bool) -> Option<&'static str> {
            kind(classify(&Command::Shell(text), &self.ctx(allow_remotes)))
        }
    }

    fn kind(reach: Option<GitReach>) -> Option<&'static str> {
        Some(match reach? {
            GitReach::Remote { .. } => "remote",
            GitReach::OtherRepository { .. } => "repository",
            GitReach::OtherBranch { .. } => "branch",
            GitReach::SharedState { .. } => "shared",
        })
    }

    fn table(rows: &[(&str, Option<&str>)]) {
        table_in(&Fixture::new(), rows);
    }

    fn table_in(fixture: &Fixture, rows: &[(&str, Option<&str>)]) {
        let mut failures = Vec::new();
        for (text, expected) in rows {
            let got = fixture.shell(text, false);
            if got != *expected {
                failures.push(format!("{text:?}: expected {expected:?}, got {got:?}"));
            }
        }
        assert!(failures.is_empty(), "\n{}", failures.join("\n"));
    }

    #[test]
    fn remote_commands_are_remote() {
        table(&[
            ("git push", Some("remote")),
            ("git push origin main", Some("remote")),
            ("git pull", Some("remote")),
            ("git fetch --all", Some("remote")),
            ("git clone https://example.com/x.git", Some("remote")),
            ("git ls-remote origin", Some("remote")),
            ("git remote add x https://example.com/x.git", Some("remote")),
            ("git remote -v", Some("remote")),
            ("git submodule update --init", Some("remote")),
            (
                "git submodule add https://example.com/x.git y",
                Some("remote"),
            ),
            ("git submodule sync", Some("remote")),
            ("git submodule status", None),
            ("git archive --remote=origin HEAD", Some("remote")),
            ("git archive HEAD -o out.tar", None),
            ("git request-pull v1 origin main", Some("remote")),
        ]);
    }

    #[test]
    fn branch_changes_are_other_branch() {
        table(&[
            ("git checkout other", Some("branch")),
            ("git switch other", Some("branch")),
            ("git checkout -b new", Some("branch")),
            ("git checkout -B new", Some("branch")),
            ("git checkout -bnew", Some("branch")),
            ("git switch -c new", Some("branch")),
            ("git switch -C new", Some("branch")),
            ("git checkout --orphan fresh", Some("branch")),
            ("git checkout HEAD~1", Some("branch")),
            ("git branch new", Some("branch")),
            ("git branch -f x HEAD", Some("branch")),
            ("git branch -d x", Some("branch")),
            ("git branch -D x", Some("branch")),
            ("git branch -m a b", Some("branch")),
            ("git branch -M a b", Some("branch")),
            ("git branch -c a b", Some("branch")),
            ("git branch -C a b", Some("branch")),
            ("git branch --force x HEAD", Some("branch")),
            ("git update-ref refs/heads/x HEAD", Some("branch")),
            ("git update-ref -d refs/heads/x", Some("branch")),
            ("git symbolic-ref HEAD refs/heads/x", Some("branch")),
            ("git symbolic-ref -d HEAD", Some("branch")),
            ("git worktree add ../x", Some("branch")),
            ("git worktree remove ../x", Some("branch")),
            ("git worktree move a b", Some("branch")),
            ("git worktree prune", Some("branch")),
            ("git push . HEAD:other", Some("branch")),
        ]);
    }

    #[test]
    fn own_branch_files_and_reads_are_allowed() {
        table(&[
            ("git checkout briareu/aec2d48a/own", None),
            ("git switch briareu/aec2d48a/own", None),
            ("git checkout HEAD", None),
            ("git checkout -- file.txt", None),
            ("git checkout HEAD -- file.txt", None),
            ("git checkout other -- file.txt", None),
            ("git checkout existing.txt", None),
            ("git checkout sub", None),
            ("git checkout", None),
            ("git branch", None),
            ("git branch -a", None),
            ("git branch -vv", None),
            ("git branch --list 'x*'", None),
            ("git branch --show-current", None),
            ("git branch --contains HEAD", None),
            ("git symbolic-ref HEAD", None),
            ("git symbolic-ref --short HEAD", None),
            ("git worktree list", None),
        ]);
    }

    #[test]
    fn shared_state_changes_are_shared_state() {
        table(&[
            ("git config user.name x", Some("shared")),
            ("git config core.hooksPath /x", Some("shared")),
            ("git config --add a b", Some("shared")),
            ("git config --unset a", Some("shared")),
            ("git config --unset-all a", Some("shared")),
            ("git config --replace-all a b", Some("shared")),
            ("git config --rename-section a b", Some("shared")),
            ("git config --remove-section a", Some("shared")),
            ("git config --global user.name x", Some("shared")),
            ("git config set a b", Some("shared")),
            ("git config unset a", Some("shared")),
            ("git config --get x", None),
            ("git config user.name", None),
            ("git config --list", None),
            ("git config -l", None),
            ("git config get x", None),
            ("git config list", None),
            ("git tag v1", Some("shared")),
            ("git tag -a v1 -m x", Some("shared")),
            ("git tag -d v1", Some("shared")),
            ("git tag", None),
            ("git tag -l", None),
            ("git tag --list 'v*'", None),
            ("git tag --contains HEAD", None),
            ("git stash", Some("shared")),
            ("git stash push", Some("shared")),
            ("git stash pop", Some("shared")),
            ("git stash drop", Some("shared")),
            ("git stash list", None),
            ("git stash show -p", None),
            ("git notes add -m x", Some("shared")),
            ("git notes", None),
            ("git notes list", None),
            ("git notes show", None),
            ("git replace a b", Some("shared")),
            ("git replace -l", None),
            ("git reflog expire --all", Some("shared")),
            ("git reflog delete x", Some("shared")),
            ("git reflog", None),
            ("git reflog show", None),
            ("git gc --prune=now", Some("shared")),
            ("git gc", None),
            ("git filter-branch --all", Some("shared")),
            ("git filter-repo --path x", Some("shared")),
        ]);
    }

    #[test]
    fn everything_else_on_the_own_branch_is_allowed() {
        table(&[
            ("git status", None),
            ("git diff", None),
            ("git log --oneline", None),
            ("git show HEAD", None),
            ("git add -A", None),
            ("git commit -m 'git push'", None),
            ("git restore file.txt", None),
            ("git reset --hard HEAD~1", None),
            ("git rebase briareu/aec2d48a/own", None),
            ("git merge feature", None),
            ("git rev-parse HEAD", None),
            ("git --version", None),
            ("git", None),
            ("git unknown-thing", None),
            ("ls -la", None),
            ("echo 'git push'", None),
            ("echo \"git push\"", None),
            ("echo git push", None),
            ("cargo test", None),
        ]);
    }

    #[test]
    fn wrappers_and_paths_are_seen_through() {
        table(&[
            ("/usr/bin/git push", Some("remote")),
            ("\\git push", Some("remote")),
            ("\"git\" push", Some("remote")),
            ("env git push", Some("remote")),
            ("env FOO=1 git push", Some("remote")),
            ("env -i -u X git push", Some("remote")),
            ("FOO=1 git push", Some("remote")),
            ("command git push", Some("remote")),
            ("builtin exec git push", Some("remote")),
            ("exec git push", Some("remote")),
            ("nohup git push", Some("remote")),
            ("nice -n 5 git push", Some("remote")),
            ("time git push", Some("remote")),
            ("timeout 10 git push", Some("remote")),
            ("timeout -s KILL 10 git push", Some("remote")),
            ("stdbuf -o0 git push", Some("remote")),
            ("sudo git push", Some("remote")),
            ("sudo -u bob git push", Some("remote")),
            ("xargs git push", Some("remote")),
            ("xargs -n1 git push", Some("remote")),
            ("env -C /tmp git status", Some("repository")),
            ("command -v git", None),
        ]);
    }

    #[test]
    fn operators_subshells_and_substitutions_are_followed() {
        table(&[
            ("echo hi && git push", Some("remote")),
            ("false || git push", Some("remote")),
            ("echo hi; git push", Some("remote")),
            ("echo hi | git push", Some("remote")),
            ("echo hi |& git push", Some("remote")),
            ("sleep 1 & git push", Some("remote")),
            ("echo hi\ngit push", Some("remote")),
            ("echo hi \\\n && git push", Some("remote")),
            ("(git push)", Some("remote")),
            ("echo $(git push)", Some("remote")),
            ("echo `git push`", Some("remote")),
            ("echo \"$(git push)\"", Some("remote")),
            ("echo <(git push)", Some("remote")),
            ("{ git push; }", Some("remote")),
            ("if true; then git push; fi", Some("remote")),
            ("for x in a b; do git push; done", Some("remote")),
            ("! git push", Some("remote")),
            ("f() { git push; }; f", Some("remote")),
            ("case x in a) git push;; esac", Some("remote")),
            ("echo hi # git push", None),
            ("echo hi && git status", None),
            ("git status > out.txt", None),
            ("git log >/dev/null 2>&1", None),
            ("git push 2>&1", Some("remote")),
            ("git push &> log", Some("remote")),
            ("git status && echo \"a;b\"", None),
        ]);
    }

    #[test]
    fn shells_are_entered() {
        table(&[
            ("sh -c 'git push'", Some("remote")),
            ("bash -c \"git push\"", Some("remote")),
            ("zsh -c 'git push'", Some("remote")),
            ("bash -lc 'git push'", Some("remote")),
            ("bash -e -c 'git push'", Some("remote")),
            ("bash -o pipefail -c 'git push'", Some("remote")),
            ("sh -c \"cd /tmp && git status\"", Some("repository")),
            ("sh -c 'bash -c \"git push\"'", Some("remote")),
            ("sh -c 'echo hi'", None),
            ("bash script.sh", None),
            ("echo \"git push\" | bash", Some("repository")),
            ("echo hi | bash", None),
            ("eval \"git status\"", Some("repository")),
            ("eval echo hi", None),
        ]);
    }

    #[test]
    fn heredoc_bodies_are_text_unless_a_shell_runs_them() {
        table(&[
            ("cat <<EOF\ngit push\nEOF", None),
            ("cat <<'EOF'\ngit push\nEOF\ngit status", None),
            ("cat <<-EOF\n\tgit push\n\tEOF", None),
            ("git commit -F - <<EOF\nmsg\nEOF", None),
            ("cat <<EOF\nx\nEOF\ngit push", Some("remote")),
            ("bash <<EOF\ngit status\nEOF", Some("repository")),
            ("git commit -m x <<< \"$(git push)\"", Some("remote")),
        ]);
    }

    #[test]
    fn a_different_folder_is_another_repository() {
        let fixture = Fixture::new();
        let root = fixture.dir.path().display().to_string();
        let inside = format!("git -C {root}/sub log");
        let cd_inside = format!("cd {root}/sub && git status");
        let git_dir_inside = format!("git --git-dir={root}/.git status");
        table_in(
            &fixture,
            &[
                ("git -C /other status", Some("repository")),
                ("git -C . status", None),
                ("git -C sub status", None),
                ("git -C .. status", Some("repository")),
                ("git -C sub -C .. status", None),
                ("git -C sub -C ../.. status", Some("repository")),
                ("git -C $(pwd) status", Some("repository")),
                ("git -C ~/x status", Some("repository")),
                ("git -C /other push", Some("repository")),
                (&inside, None),
                ("git --git-dir=/x/.git status", Some("repository")),
                ("git --git-dir /x status", Some("repository")),
                ("git --work-tree=/x status", Some("repository")),
                ("git --work-tree /x status", Some("repository")),
                ("git --git-dir=.git status", None),
                (&git_dir_inside, None),
                ("GIT_DIR=/x git status", Some("repository")),
                ("env GIT_WORK_TREE=/x git status", Some("repository")),
                ("export GIT_DIR=/x; git status", Some("repository")),
                ("GIT_DIR=/x; git status", Some("repository")),
                ("GIT_DIR=.git git status", None),
                ("cd /tmp && git status", Some("repository")),
                ("cd .. && git status", Some("repository")),
                ("cd sub && git status", None),
                ("cd sub && cd .. && git status", None),
                (&cd_inside, None),
                ("cd \"$X\" && git status", Some("repository")),
                ("cd ~ && git status", Some("repository")),
                ("cd && git status", Some("repository")),
                ("cd /tmp; cd - ; git status", Some("repository")),
                ("(cd /tmp && git status); git status", Some("repository")),
                ("(cd /tmp); git status", None),
                ("pushd /tmp && git log", Some("repository")),
                ("pushd /tmp; popd; git log", None),
                ("cd /tmp && ls", None),
            ],
        );
    }

    #[test]
    fn aliases_are_resolved() {
        table(&[
            ("git co other", Some("branch")),
            ("git co briareu/aec2d48a/own", None),
            ("git pp", Some("remote")),
            ("git sh", Some("remote")),
            ("git st", None),
            ("git a", Some("repository")),
            ("git -c alias.x=push x", Some("remote")),
            ("git -c alias.x='!git push' x", Some("remote")),
            ("git -c alias.x=status x", None),
            ("git -c alias.x='!echo hi' x", None),
            ("git -C /other co x", Some("repository")),
        ]);
    }

    #[test]
    fn unreadable_text_fails_closed_only_for_git() {
        table(&[
            ("git push 'unclosed", Some("repository")),
            ("echo $(git push", Some("repository")),
            ("echo 'unclosed", None),
            ("echo \"unclosed", None),
            ("true && (git push", Some("repository")),
        ]);
    }

    #[test]
    fn the_opt_in_lets_only_remote_commands_through() {
        let fixture = Fixture::new();
        let on = |text: &str| fixture.shell(text, true);
        assert_eq!(on("git push"), None);
        assert_eq!(on("git pull && git fetch"), None);
        assert_eq!(on("git pp"), None);
        assert_eq!(on("git -C /x push"), Some("repository"));
        assert_eq!(on("git branch new"), Some("branch"));
        assert_eq!(on("git checkout other"), Some("branch"));
        assert_eq!(on("git push . HEAD:x"), Some("branch"));
        assert_eq!(on("git update-ref refs/heads/x HEAD"), Some("branch"));
        assert_eq!(on("git worktree add ../x"), Some("branch"));
        assert_eq!(on("git config a b"), Some("shared"));
        assert_eq!(on("git config core.hooksPath /x"), Some("shared"));
        assert_eq!(on("git tag v1"), Some("shared"));
        assert_eq!(on("git stash"), Some("shared"));
        // An allowed remote command does not hide a later refused one.
        assert_eq!(on("git push && git checkout other"), Some("branch"));
        assert_eq!(on("git push && git -C /x status"), Some("repository"));
        // With the opt-in off the same remote commands are refused.
        assert_eq!(fixture.shell("git push", false), Some("remote"));
    }

    #[test]
    fn an_argv_is_classified_like_text() {
        let fixture = Fixture::new();
        let ctx = fixture.ctx(false);
        let argv = |words: &[&str]| -> Vec<String> {
            words.iter().map(|word| (*word).to_owned()).collect()
        };
        let reach = |words: &[&str]| kind(classify(&Command::Argv(&argv(words)), &ctx));
        assert_eq!(reach(&["git", "push"]), Some("remote"));
        assert_eq!(reach(&["git", "status"]), None);
        assert_eq!(reach(&["env", "git", "push"]), Some("remote"));
        assert_eq!(reach(&["git", "-C", "/x", "status"]), Some("repository"));
        assert_eq!(reach(&["git", "checkout", "-b", "x"]), Some("branch"));
        assert_eq!(reach(&["git", "commit", "-m", "git push; rm -rf /"]), None);
        assert_eq!(reach(&["sh", "-c", "git push"]), Some("remote"));
        assert_eq!(reach(&["npm", "test"]), None);
        assert_eq!(reach(&[]), None);
    }

    #[test]
    fn an_empty_or_relative_worktree_fails_closed() {
        for worktree in ["", "relative/tree", "."] {
            let ctx = GuardContext::new(worktree, OWN, true);
            for text in [
                "git -C x status",
                "cd x && git push",
                "git status",
                "git -C . log",
            ] {
                assert_eq!(
                    kind(classify(&Command::Shell(text), &ctx)),
                    Some("repository"),
                    "{worktree:?} {text}"
                );
            }
        }
    }

    #[test]
    fn the_refusal_names_what_was_refused() {
        let remote = refusal_reason(&GitReach::Remote { op: "push".into() });
        assert!(remote.contains("git push") && remote.contains("Let agents use git remotes"));
        let repository = refusal_reason(&GitReach::OtherRepository { path: "/x".into() });
        assert!(repository.contains("/x"));
        let branch = refusal_reason(&GitReach::OtherBranch { name: "dev".into() });
        assert!(branch.contains("dev"));
        let shared = refusal_reason(&GitReach::SharedState { op: "tag".into() });
        assert!(shared.contains("tag"));
    }

    #[test]
    fn a_symlink_out_of_the_worktree_is_outside() {
        let fixture = Fixture::new();
        let elsewhere = tempfile::tempdir().expect("elsewhere");
        std::os::unix::fs::symlink(elsewhere.path(), fixture.dir.path().join("link"))
            .expect("symlink");
        assert_eq!(
            fixture.shell("git -C link status", false),
            Some("repository")
        );
        assert_eq!(
            fixture.shell("cd link && git status", false),
            Some("repository")
        );
    }

    #[test]
    fn config_aliases_are_read_from_the_repository() {
        let fixture = Fixture::new();
        let run = |args: &[&str]| {
            std::process::Command::new("git")
                .arg("-C")
                .arg(fixture.dir.path())
                .args(args)
                .output()
                .expect("git")
        };
        run(&["init", "-q"]);
        run(&["config", "alias.Pp", "push"]);
        let aliases = read_config_aliases(fixture.dir.path());
        assert_eq!(aliases.get("pp").map(String::as_str), Some("push"));
        assert!(read_config_aliases(Path::new("/definitely/not/here")).is_empty());
    }

    #[test]
    fn a_symlink_to_another_folder_is_that_folder_for_cd_dash_c_and_the_start_directory() {
        let fx = Fixture::new();
        let other = tempfile::tempdir().expect("other folder");
        std::os::unix::fs::symlink(other.path(), fx.dir.path().join("link")).expect("link");
        std::os::unix::fs::symlink(fx.dir.path(), fx.dir.path().join("sub/back")).expect("back");

        assert_eq!(
            fx.shell("cd link && git checkout other", false),
            Some("repository")
        );
        assert_eq!(
            fx.shell("git -C link checkout other", false),
            Some("repository")
        );
        // `..` after a link is the link target's parent, not the worktree.
        assert_eq!(fx.shell("git -C link/.. status", false), Some("repository"));
        assert_eq!(fx.shell("git -C sub/back status", false), None);
        // The command's own start directory, when it differs from the worktree.
        let ctx = fx
            .ctx(false)
            .with_cwd(other.path().canonicalize().expect("real"));
        assert_eq!(
            kind(classify(&Command::Shell("git checkout other"), &ctx)),
            Some("repository")
        );
        let inside = fx.ctx(false).with_cwd(fx.dir.path().join("sub"));
        assert_eq!(kind(classify(&Command::Shell("git status"), &inside)), None);
    }
}
