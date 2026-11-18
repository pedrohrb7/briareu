//! End to end: the agent configuration in the headless CLI. The input fields and options,
//! `show` with `Config:` and `loaded:`, the live log lines and `--json`, with the real binary
//! and fake agents. Nothing here reads a real Claude Code configuration.
#![cfg(unix)]

#[path = "../../briareu-core/tests/support/mod.rs"]
mod support;

mod cli_support;

use briareu_core::adapter::ConfigSource;
use cli_support::{
    Env, assert_exit, assert_success, claude_config_dir, fixture_task, output, task, text,
};
use serde_json::{Value, json};

fn plain() -> Value {
    task(
        "plain",
        &json!({ "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }] }),
    )
}

/// Runs one worker to the end and returns the short id.
fn finished(env: &Env, extra: Value, tasks: &[Value], args: &[&str]) -> String {
    let file = env.orchestration_with(extra, tasks);
    let run = env.run(&file, args);
    assert!(
        run.status.code().is_some_and(|code| code <= 1),
        "{}",
        text(&run.stderr)
    );
    env.only_orchestration().summary.short_id
}

fn show(env: &Env, id: &str) -> String {
    let shown = output(env.briareu(&["show", id]));
    assert_success(&shown);
    text(&shown.stdout)
}

#[test]
fn workers_config_defaults_to_isolated_and_the_option_beats_the_file_either_way() {
    let env = Env::new();
    finished(&env, json!({}), &[plain()], &[]);
    let summary = env.only_orchestration().summary;
    assert_eq!(summary.config.workers, ConfigSource::Isolated);
    assert_eq!(summary.config.leader, None);

    let env = Env::new();
    finished(&env, json!({ "workers_config": "mine" }), &[plain()], &[]);
    assert_eq!(
        env.only_orchestration().summary.config.workers,
        ConfigSource::Mine,
        "the file's value"
    );

    let env = Env::new();
    finished(
        &env,
        json!({ "workers_config": "isolated" }),
        &[plain()],
        &["--workers-config", "mine"],
    );
    assert_eq!(
        env.only_orchestration().summary.config.workers,
        ConfigSource::Mine,
        "the option turns it on"
    );

    let env = Env::new();
    finished(
        &env,
        json!({ "workers_config": "mine" }),
        &[plain()],
        &["--workers-config", "isolated"],
    );
    assert_eq!(
        env.only_orchestration().summary.config.workers,
        ConfigSource::Isolated,
        "the option turns it off"
    );
}

#[test]
fn a_value_that_is_not_a_source_is_refused() {
    let env = Env::new();
    let file = env.orchestration_with(json!({ "workers_config": "everything" }), &[plain()]);
    let by_file = env.run(&file, &[]);
    assert_exit(&by_file, 2);

    let file = env.orchestration(&[plain()]);
    let by_option = env.run(&file, &["--workers-config", "everything"]);
    assert_exit(&by_option, 2);
    assert!(
        text(&by_option.stderr).contains("--workers-config"),
        "{}",
        text(&by_option.stderr)
    );
}

#[test]
fn show_prints_the_config_line_and_what_an_isolated_worker_loaded() {
    let env = Env::new();
    let id = finished(&env, json!({}), &[plain()], &[]);

    let shown = show(&env, &id);

    assert!(
        shown.contains("Config:      Workers: isolated\n"),
        "{shown}"
    );
    assert!(
        shown.contains("  loaded:    nothing from your configuration\n"),
        "{shown}"
    );
}

#[test]
fn show_lists_what_a_mine_worker_loaded_with_the_names_escaped() {
    let env = Env::new();
    let scenario = json!({
        "steps": [{ "say": { "text": "done" } }, { "end_turn": {} }],
        "init_override": {
            "skills": ["good-skill", "evil\u{1b}[2Jskill"],
            "agents": ["reviewer"],
            "plugins": [
                { "name": "my-plugin", "path": "/p/my-plugin" },
                { "name": "cc-plugin-x", "path": "builtin" }
            ],
            "mcp_servers": [
                { "name": "docs", "status": "connected", "source": "user" },
                { "name": "db\u{7}", "status": "failed", "source": "project" }
            ],
        },
    });
    let id = finished(
        &env,
        json!({ "workers_config": "mine" }),
        &[task("mine", &scenario)],
        &[],
    );

    let shown = show(&env, &id);

    assert!(
        shown.contains("Config:      Workers: your configuration\n"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "  loaded:    2 skills, 1 agent, 2 plugins, 2 MCP servers; not connected: db\\u{7} (failed)\n"
        ),
        "{shown}"
    );
    assert!(
        shown.contains("             skills: good-skill, evil\\u{1b}[2Jskill\n"),
        "{shown}"
    );
    assert!(shown.contains("             agents: reviewer\n"), "{shown}");
    assert!(
        shown.contains("             plugins: my-plugin, cc-plugin-x (built in)\n"),
        "{shown}"
    );
    assert!(
        shown.contains(
            "             MCP servers: docs (user, connected), db\\u{7} (project, failed)\n"
        ),
        "{shown}"
    );
    assert!(
        !shown.contains('\u{1b}') && !shown.contains('\u{7}'),
        "{shown:?}"
    );
}

#[test]
fn a_mine_worker_that_reported_nothing_says_so() {
    let env = Env::new();
    let dead = task("dead", &json!({ "steps": [{ "exit": { "code": 1 } }] }));
    let id = finished(&env, json!({ "workers_config": "mine" }), &[dead], &[]);

    let shown = show(&env, &id);

    assert!(shown.contains("  loaded:    not reported\n"), "{shown}");
    assert!(
        shown.contains("this agent loaded your configuration; a new orchestration with --workers-config isolated"),
        "{shown}"
    );
}

#[test]
fn json_carries_the_source_and_the_report_as_they_are() {
    let env = Env::new();
    finished(
        &env,
        json!({ "workers_config": "mine" }),
        &[fixture_task("mine", "mine_worker_init.jsonl", json!({}))],
        &[],
    );

    let detail = env.only_orchestration();

    assert_eq!(detail.summary.config.workers, ConfigSource::Mine);
    assert_eq!(detail.workers[0].config_source, ConfigSource::Mine);
    assert!(detail.workers[0].loaded.is_some());
    let shown = output(env.briareu(&["show", &detail.summary.short_id, "--json"]));
    let value: Value = serde_json::from_slice(&shown.stdout).expect("JSON");
    assert_eq!(value["summary"]["config"]["workers"], "mine");
    assert_eq!(value["workers"][0]["config_source"], "mine");
    assert!(value["workers"][0]["loaded"]["skills"].is_array());
}

#[test]
fn the_log_tells_the_report_and_the_subagent_and_marks_its_events() {
    let env = Env::new();
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "general-purpose", "description": "Run checks", "prompt": "p" } },
        { "say": { "text": "done" } },
        { "end_turn": {} },
    ] });
    finished(
        &env,
        json!({ "workers_config": "mine" }),
        &[task("sub", &scenario)],
        &[],
    );
    let worker = env.only_orchestration().workers[0].id;

    let log = output(env.briareu(&["log", &worker.to_string()]));

    assert_success(&log);
    let log = text(&log.stdout);
    assert!(log.contains("agent/config_loaded  "), "{log}");
    assert!(log.contains("MCP server"), "{log}");
    assert!(
        log.contains("agent/subagent  general-purpose started"),
        "{log}"
    );
    assert!(
        log.contains("agent/subagent  general-purpose finished"),
        "{log}"
    );
}

#[test]
fn an_isolated_agents_log_has_no_config_loaded_line_but_its_json_keeps_the_entry() {
    let env = Env::new();
    finished(
        &env,
        json!({}),
        &[fixture_task("iso", "mine_worker_init.jsonl", json!({}))],
        &[],
    );
    let worker = env.only_orchestration().workers[0].id.to_string();

    let log = output(env.briareu(&["log", &worker]));
    let json_log = output(env.briareu(&["log", &worker, "--json"]));

    assert_success(&log);
    assert!(
        !text(&log.stdout).contains("config_loaded"),
        "{}",
        text(&log.stdout)
    );
    assert!(text(&json_log.stdout).contains("config_loaded"));
}

#[test]
fn a_refused_subagent_is_in_the_log_and_in_show() {
    let agents = claude_config_dir().join("agents");
    std::fs::create_dir_all(&agents).expect("agents folder");
    std::fs::write(
        agents.join("cli-own-worktree.md"),
        "---\nname: cli-own-worktree\nisolation: worktree\n---\nbody\n",
    )
    .expect("a definition");
    let env = Env::new();
    let scenario = json!({ "steps": [
        { "agent": { "subagent_type": "cli-own-worktree", "description": "d", "prompt": "p" } },
        { "agent": { "subagent_type": "cli-no-such-agent", "description": "d", "prompt": "p" } },
        { "say": { "text": "done" } },
        { "end_turn": {} },
    ] });
    let id = finished(
        &env,
        json!({ "workers_config": "mine" }),
        &[task("sub", &scenario)],
        &[],
    );
    let worker = env.only_orchestration().workers[0].id;

    let log = text(&output(env.briareu(&["log", &worker.to_string()])).stdout);
    let shown = show(&env, &id);

    for text in [
        "refused subagent cli-own-worktree: it asks for its own worktree",
        "refused subagent cli-no-such-agent: its definition could not be read",
    ] {
        assert!(log.contains(text), "{log}");
        assert!(shown.contains(&format!("  {text}\n")), "{shown}");
    }
}
