//! Locating the `orquestra-fake-agent` binary from any test crate.
//!
//! A test of another package cannot depend on a binary through `CARGO_BIN_EXE_*`, so the
//! helper builds it with the same cargo and target directory as the running tests, once per
//! test process, and takes the executable path from cargo's JSON messages.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::OnceLock;

use serde_json::Value;

/// The fake agent's executable, built on first use.
pub fn fake_agent() -> &'static Path {
    static PATH: OnceLock<PathBuf> = OnceLock::new();
    PATH.get_or_init(build)
}

/// A recorded Claude Code stream, by file name.
pub fn claude_fixture(name: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../orquestra-core/tests/fixtures/claude_code")
        .join(name)
}

fn build() -> PathBuf {
    // Every crate under `crates/` sits two levels below the workspace root.
    let manifest = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../Cargo.toml");
    let cargo = std::env::var_os("CARGO").unwrap_or_else(|| "cargo".into());
    let output = Command::new(cargo)
        .args([
            "build",
            "--quiet",
            "--locked",
            "--package",
            "orquestra-fake-agent",
            "--message-format=json",
            "--manifest-path",
        ])
        .arg(&manifest)
        .output()
        .expect("cargo can be started");
    assert!(
        output.status.success(),
        "building orquestra-fake-agent failed:\n{}",
        String::from_utf8_lossy(&output.stderr)
    );

    String::from_utf8(output.stdout)
        .expect("cargo messages are UTF-8")
        .lines()
        .filter_map(|line| serde_json::from_str::<Value>(line).ok())
        .filter(|message| {
            message["reason"] == "compiler-artifact"
                && message["target"]["name"] == "orquestra-fake-agent"
        })
        .find_map(|message| message["executable"].as_str().map(PathBuf::from))
        .expect("cargo reported the orquestra-fake-agent executable")
}
