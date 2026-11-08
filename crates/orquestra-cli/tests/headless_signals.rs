//! Processes and signals: a killed run is recovered by the next command, Ctrl-C stops the
//! workers, and two commands cannot own one data directory.
#![cfg(unix)]

#[path = "../../orquestra-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use std::io::{BufRead, BufReader};
use std::process::{Child, Stdio};
use std::sync::mpsc::{self, Receiver};
use std::time::{Duration, Instant};

use cli_support::{
    Env, WAIT, assert_exit, fixture_task, hanging_task, output, process_alive, spawned_pid, text,
    wait_for,
};
use nix::sys::signal::{Signal, kill};
use nix::unistd::Pid;
use orquestra_core::api::{EntryBody, OrchestrationId, StreamMessage, WorkerId, WorkerState};
use orquestra_core::event::AgentEvent;
use serde_json::json;

/// A running `orquestra run --json`, cleaned up (the run and the agents it started) on drop.
struct Run {
    child: Child,
    lines: Receiver<String>,
    messages: Vec<StreamMessage>,
    agents: Vec<u32>,
}

impl Run {
    fn start(env: &Env, tasks: &[serde_json::Value]) -> Self {
        let file = env.orchestration(tasks);
        let mut command = env.run_command(&file, &["--json"]);
        let mut child = command
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .expect("orquestra run starts");
        let stdout = child.stdout.take().expect("piped stdout");
        let (sender, lines) = mpsc::channel();
        std::thread::spawn(move || {
            for line in BufReader::new(stdout).lines().map_while(Result::ok) {
                if sender.send(line).is_err() {
                    break;
                }
            }
        });
        Self {
            child,
            lines,
            messages: Vec::new(),
            agents: Vec::new(),
        }
    }

    /// Reads the stream until `found` returns a value for the messages read so far.
    fn wait_for<T>(
        &mut self,
        what: &str,
        mut found: impl FnMut(&[StreamMessage]) -> Option<T>,
    ) -> T {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(value) = found(&self.messages) {
                return value;
            }
            let remaining = deadline.saturating_duration_since(Instant::now());
            let line = self
                .lines
                .recv_timeout(remaining)
                .unwrap_or_else(|error| panic!("waiting for {what}: {error}"));
            let message = serde_json::from_str(&line)
                .unwrap_or_else(|error| panic!("not a StreamMessage ({error}): {line}"));
            self.messages.push(message);
        }
    }

    /// Waits until the worker of the task titled `title` is running with its process, and its
    /// agent finished replaying the fixture (so earlier entries exist). Returns its ids.
    fn wait_until_hanging(&mut self, title: &str) -> (OrchestrationId, WorkerId, u32) {
        let found = self.wait_for("a running worker that replayed its fixture", |messages| {
            let mut identity = None;
            for message in messages {
                if let StreamMessage::Batch(batch) = message {
                    for row in &batch.workers {
                        if row.title == title && row.state == WorkerState::Running {
                            identity = row.pid.map(|pid| (row.orchestration_id, row.id, pid));
                        }
                    }
                }
            }
            let (_, worker, _) = identity?;
            let completed = messages.iter().any(|message| match message {
                StreamMessage::Batch(batch) => batch.entries.iter().any(|entry| {
                    entry.worker_id == worker
                        && matches!(
                            &entry.body,
                            EntryBody::Agent {
                                event: AgentEvent::Completed(_)
                            }
                        )
                }),
                StreamMessage::CaughtUp { .. } => false,
            });
            identity.filter(|_| completed)
        });
        self.agents.push(found.2);
        found
    }

    fn signal(&self, signal: Signal) {
        let pid = i32::try_from(self.child.id()).expect("pid fits");
        kill(Pid::from_raw(pid), signal).expect("the signal is sent");
    }

    fn wait_exit(&mut self) -> std::process::ExitStatus {
        let deadline = Instant::now() + WAIT;
        loop {
            if let Some(status) = self.child.try_wait().expect("wait works") {
                return status;
            }
            assert!(Instant::now() < deadline, "orquestra run did not exit");
            std::thread::sleep(Duration::from_millis(25));
        }
    }
}

impl Drop for Run {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
        for pid in &self.agents {
            if let Ok(raw) = i32::try_from(*pid) {
                // The agent leads its own process group.
                let _ = kill(Pid::from_raw(-raw), Signal::SIGKILL);
                let _ = kill(Pid::from_raw(raw), Signal::SIGKILL);
            }
        }
    }
}

#[test]
fn a_killed_run_is_recovered_by_the_next_command_and_its_orphan_agent_is_stopped() {
    let env = Env::new();
    let mut run = Run::start(
        &env,
        &[
            fixture_task("Quick", "bash_tool.jsonl", json!({})),
            hanging_task("Stuck"),
        ],
    );
    let (orchestration, worker, agent) = run.wait_until_hanging("Stuck");
    assert!(process_alive(agent));

    // SIGKILL: no shutdown, no cleanup, the agent is orphaned and still alive.
    run.child.kill().expect("kill -9");
    run.wait_exit();
    assert!(process_alive(agent), "the orphan outlives its parent");

    // Reopening the data directory recovers: the worker is interrupted, entries are intact.
    let detail = env.show(&orchestration.to_string());
    let stuck = detail
        .workers
        .iter()
        .find(|row| row.id == worker)
        .expect("the stuck worker");
    assert_eq!(stuck.state, WorkerState::Interrupted);
    let entries = env.log_entries(worker);
    assert_eq!(spawned_pid(&entries), Some(agent));
    assert!(entries.iter().any(|entry| matches!(
        &entry.body,
        EntryBody::Agent {
            event: AgentEvent::SessionStarted { .. }
        }
    )));
    assert!(entries.iter().any(|entry| matches!(
        &entry.body,
        EntryBody::Agent {
            event: AgentEvent::Completed(_)
        }
    )));
    let seqs: Vec<u64> = entries.iter().map(|entry| entry.seq).collect();
    assert_eq!(seqs, (1..=entries.len() as u64).collect::<Vec<_>>());
    // The quick worker finished before the kill (or was interrupted with it), never running.
    assert!(
        detail
            .workers
            .iter()
            .all(|row| row.state.is_final(orquestra_core::api::WorkerRole::Worker))
    );

    #[cfg(target_os = "linux")]
    wait_for("the orphaned agent to be gone", || {
        (!process_alive(agent)).then_some(())
    });
}

#[test]
fn sigint_stops_the_workers_and_exits_130() {
    let env = Env::new();
    let mut run = Run::start(&env, &[hanging_task("Stuck")]);
    let (orchestration, worker, agent) = run.wait_until_hanging("Stuck");

    run.signal(Signal::SIGINT);
    let status = run.wait_exit();

    assert_eq!(status.code(), Some(130));
    wait_for("the agent to be gone", || {
        (!process_alive(agent)).then_some(())
    });
    let detail = env.show(&orchestration.to_string());
    assert_eq!(detail.workers[0].id, worker);
    assert_eq!(detail.workers[0].state, WorkerState::Interrupted);
}

#[test]
fn sigterm_is_handled_like_ctrl_c() {
    let env = Env::new();
    let mut run = Run::start(&env, &[hanging_task("Stuck")]);
    let (orchestration, _, agent) = run.wait_until_hanging("Stuck");

    run.signal(Signal::SIGTERM);

    assert_eq!(run.wait_exit().code(), Some(130));
    wait_for("the agent to be gone", || {
        (!process_alive(agent)).then_some(())
    });
    assert_eq!(
        env.show(&orchestration.to_string()).workers[0].state,
        WorkerState::Interrupted
    );
}

#[test]
fn a_second_command_on_a_data_directory_in_use_gets_exit_3() {
    let env = Env::new();
    let mut run = Run::start(&env, &[hanging_task("Stuck")]);
    run.wait_until_hanging("Stuck");

    for args in [&["list"][..], &["show", "00000000"][..]] {
        let blocked = output(env.orquestra(args));
        assert_exit(&blocked, 3);
        let stderr = text(&blocked.stderr);
        assert!(
            stderr.contains("in use by another Orquestra process"),
            "{stderr}"
        );
        assert!(text(&blocked.stdout).is_empty());
    }
    let file = env.orchestration(&[hanging_task("Other")]);
    assert_exit(&env.run(&file, &[]), 3);

    // The holder is unaffected, and once it ends the directory is free again.
    run.signal(Signal::SIGINT);
    assert_eq!(run.wait_exit().code(), Some(130));
    assert_exit(&output(env.orquestra(&["list"])), 0);
}
