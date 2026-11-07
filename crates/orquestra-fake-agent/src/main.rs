//! `orquestra-fake-agent`: a stand-in for an agent CLI in tests.
//!
//! Tests point an adapter at this binary (`ClaudeCodeAdapter::with_program`) instead of the
//! real CLI. It accepts and ignores the real CLI's arguments, reads its whole stdin (where the
//! adapter writes the brief) and treats it as a JSON [`Scenario`]: which recorded stream to
//! replay and which failures to simulate. Runs cost nothing and are deterministic.
//!
//! Order of a run: invocation echo, signal setup, stderr lines, file writes and commit,
//! background child, extra stdout lines, the huge line, the fixture lines, then hang or exit.
//!
//! Exit codes: the scenario's `exit_code` (default 0); 2 when stdin is not a scenario; 3 when
//! the scenario itself fails (missing fixture, git error, closed stdout).

use std::io::{self, Read, Write};
use std::path::PathBuf;
use std::process::{Command, ExitCode, Stdio};
use std::time::Duration;
use std::{fs, thread};

use serde::Deserialize;

/// Internal argument that turns the process into the background child of
/// `spawn_background_child`: it only sleeps, holding the inherited stdout and stderr open.
const BACKGROUND_CHILD_ARG: &str = "--fake-agent-background-child";

/// What the fake agent does. Every field is optional; unknown fields are rejected so a typo
/// in a test fails loudly instead of being ignored.
#[derive(Debug, Default, Deserialize)]
#[serde(default, deny_unknown_fields)]
struct Scenario {
    /// A recorded stream (`.jsonl`) replayed line by line on stdout, byte for byte.
    fixture: Option<PathBuf>,
    /// Pause between fixture lines, in milliseconds.
    delay_ms: u64,
    /// Raw stdout lines written before the fixture. `<bytes:ff fe>` writes those exact bytes.
    stdout_before: Vec<String>,
    /// When non-zero, one stdout line of exactly this many bytes, written before the fixture.
    /// It is a JSON object of an unknown type when long enough, so parsers ignore it.
    huge_line_bytes: usize,
    /// Lines written to stderr.
    stderr: Vec<String>,
    /// Files written in the working directory, with no trace on stdout (like a shell write).
    write_files: Vec<FileToWrite>,
    /// Commit everything in the working directory after writing the files.
    commit: bool,
    /// After the fixture, sleep until killed instead of exiting.
    hang: bool,
    /// Ignore SIGTERM, so only a forced kill stops the process (Unix only).
    ignore_term: bool,
    /// Leave a child process that keeps stdout and stderr open after this process exits. Its
    /// pid is printed on stderr as `fake-agent-background-child <pid>`.
    spawn_background_child: bool,
    /// Print `fake-agent-invocation {"args":[...],"stdin_bytes":N}` on stderr first.
    echo_invocation: bool,
    /// Exit code once the scenario is done.
    exit_code: u8,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct FileToWrite {
    path: PathBuf,
    content: String,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some(BACKGROUND_CHILD_ARG) {
        sleep_forever();
    }

    let mut input = Vec::new();
    if let Err(error) = io::stdin().read_to_end(&mut input) {
        eprintln!("orquestra-fake-agent: cannot read stdin: {error}");
        return ExitCode::from(2);
    }
    let scenario: Scenario = match serde_json::from_slice(&input) {
        Ok(scenario) => scenario,
        Err(error) => {
            eprintln!("orquestra-fake-agent: the brief is not a scenario: {error}");
            return ExitCode::from(2);
        }
    };

    match run(&scenario, &args, input.len()) {
        Ok(()) => ExitCode::from(scenario.exit_code),
        Err(error) => {
            eprintln!("orquestra-fake-agent: {error}");
            ExitCode::from(3)
        }
    }
}

fn run(scenario: &Scenario, args: &[String], stdin_bytes: usize) -> io::Result<()> {
    let mut stderr = io::stderr().lock();
    if scenario.echo_invocation {
        let invocation = serde_json::json!({ "args": args, "stdin_bytes": stdin_bytes });
        writeln!(stderr, "fake-agent-invocation {invocation}")?;
    }
    if scenario.ignore_term {
        ignore_sigterm()?;
    }
    for line in &scenario.stderr {
        writeln!(stderr, "{line}")?;
    }
    for file in &scenario.write_files {
        if let Some(parent) = file.path.parent()
            && !parent.as_os_str().is_empty()
        {
            fs::create_dir_all(parent)?;
        }
        fs::write(&file.path, &file.content)?;
    }
    if scenario.commit {
        git(&["add", "-A"])?;
        git(&[
            "-c",
            "user.name=orquestra-fake-agent",
            "-c",
            "user.email=fake-agent@localhost",
            "commit",
            "--quiet",
            "--no-verify",
            "-m",
            "fake agent commit",
        ])?;
    }
    if scenario.spawn_background_child {
        // stdout and stderr are inherited, so the child keeps both pipes open.
        let child = Command::new(std::env::current_exe()?)
            .arg(BACKGROUND_CHILD_ARG)
            .stdin(Stdio::null())
            .spawn()?;
        writeln!(stderr, "fake-agent-background-child {}", child.id())?;
    }
    stderr.flush()?;
    drop(stderr);

    let mut stdout = io::stdout().lock();
    for line in &scenario.stdout_before {
        write_line(&mut stdout, &raw_line(line)?)?;
    }
    if scenario.huge_line_bytes > 0 {
        write_line(&mut stdout, &huge_line(scenario.huge_line_bytes))?;
    }
    if let Some(fixture) = &scenario.fixture {
        let content = fs::read(fixture).map_err(|error| {
            io::Error::new(
                error.kind(),
                format!("cannot read fixture {}: {error}", fixture.display()),
            )
        })?;
        let lines = content
            .split(|byte| *byte == b'\n')
            .filter(|line| !line.is_empty());
        for (index, line) in lines.enumerate() {
            if index > 0 && scenario.delay_ms > 0 {
                thread::sleep(Duration::from_millis(scenario.delay_ms));
            }
            write_line(&mut stdout, line)?;
        }
    }
    drop(stdout);

    if scenario.hang {
        sleep_forever();
    }
    Ok(())
}

fn write_line(out: &mut impl Write, line: &[u8]) -> io::Result<()> {
    out.write_all(line)?;
    out.write_all(b"\n")?;
    out.flush()
}

/// `<bytes:ff fe>` gives those bytes; anything else is written as is.
fn raw_line(line: &str) -> io::Result<Vec<u8>> {
    let Some(hex) = line
        .strip_prefix("<bytes:")
        .and_then(|rest| rest.strip_suffix('>'))
    else {
        return Ok(line.as_bytes().to_vec());
    };
    hex.split_whitespace()
        .map(|pair| {
            u8::from_str_radix(pair, 16).map_err(|_| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("`{pair}` in `{line}` is not a hex byte"),
                )
            })
        })
        .collect()
}

/// A line of exactly `len` bytes: a JSON object of an unknown type when there is room for
/// one, otherwise plain `x` characters.
fn huge_line(len: usize) -> Vec<u8> {
    const PREFIX: &[u8] = br#"{"type":"fake_padding","padding":""#;
    const SUFFIX: &[u8] = br#""}"#;
    let overhead = PREFIX.len() + SUFFIX.len();
    if len < overhead {
        return vec![b'x'; len];
    }
    let mut line = Vec::with_capacity(len);
    line.extend_from_slice(PREFIX);
    line.resize(len - SUFFIX.len(), b'x');
    line.extend_from_slice(SUFFIX);
    line
}

fn git(args: &[&str]) -> io::Result<()> {
    let status = Command::new("git").args(args).status()?;
    if status.success() {
        Ok(())
    } else {
        Err(io::Error::other(format!("git {args:?} failed: {status}")))
    }
}

#[cfg(unix)]
fn ignore_sigterm() -> io::Result<()> {
    use std::sync::Arc;
    use std::sync::atomic::AtomicBool;

    // Registering any handler replaces the default action, which is to terminate.
    signal_hook::flag::register(
        signal_hook::consts::SIGTERM,
        Arc::new(AtomicBool::new(false)),
    )?;
    Ok(())
}

#[cfg(not(unix))]
fn ignore_sigterm() -> io::Result<()> {
    Ok(())
}

fn sleep_forever() -> ! {
    loop {
        thread::sleep(Duration::from_secs(3600));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_line_decodes_byte_lists_and_keeps_text() {
        assert_eq!(raw_line("not json").unwrap(), b"not json");
        assert_eq!(raw_line("<bytes:ff fe 0a>").unwrap(), [0xff, 0xfe, 0x0a]);
        assert!(raw_line("<bytes:zz>").is_err());
    }

    #[test]
    fn huge_line_has_the_exact_length_and_is_json_when_it_fits() {
        for len in [1, 10, 36, 37, 1000, 10 * 1024 * 1024] {
            let line = huge_line(len);
            assert_eq!(line.len(), len);
            if len >= 36 {
                let value: serde_json::Value = serde_json::from_slice(&line).unwrap();
                assert_eq!(value["type"], "fake_padding");
            }
        }
    }

    #[test]
    fn scenarios_reject_unknown_fields() {
        assert!(serde_json::from_str::<Scenario>(r#"{"exit_cod": 1}"#).is_err());
        let scenario: Scenario = serde_json::from_str("{}").unwrap();
        assert_eq!(scenario.exit_code, 0);
    }
}
