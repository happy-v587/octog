// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! P23-D T3: the `octog run` success path through the production composition (Issue #107).
//!
//! The brain is a scripted model-provider endpoint on the Chat track, which is the only
//! engine whose tool loop reaches the governed `sys_*` executor today. Every state change
//! is asserted on the SQLite ledger. These rows prove the state machine, reservation,
//! parking / wake and refusal behaviour; they do not prove that a real ACP bridge drives
//! the same tools (R-10 / R-11 are `#[ignore]` and remain BLOCKED, see the PR body).

#[path = "../common/mod.rs"]
mod provider;

use std::sync::Arc;
use std::time::Duration;

use octog::adapters::storage::sqlite::ledger::SqliteTaskLedger;
use octog::bootstrap::composition_root::{RunOutcome, build_persistent_for_run, run_root};
use octog::bootstrap::config::{Config, LlmSettings};
use octog::contracts::models::TaskStatus;
use octog::contracts::orchestration::{LaunchCommand, LaunchedWorker, WorkerLauncher};
use octog::contracts::ports::{PermissionMode, SessionOptions, SessionRole, TaskRepository};
use octog::runtime::orchestration::{Harnesses, tool_names};
use provider::{FakeProvider, Reply};
use tokio_util::sync::CancellationToken;

/// Stands in for the worker launcher: reports a worker identity without starting a process,
/// so the scripted rows exercise the launch path without a real bridge.
struct ScriptedLauncher;

#[async_trait::async_trait]
impl WorkerLauncher for ScriptedLauncher {
    fn command_of(&self, harness_id: &str) -> Option<LaunchCommand> {
        (harness_id == "codex-native").then(|| LaunchCommand {
            executable: "scripted-worker".to_string(),
            arguments: Vec::new(),
            env_allowlist: Vec::new(),
            vendor: None,
        })
    }

    async fn launch(
        &self,
        _command: &LaunchCommand,
        _workdir: &str,
    ) -> Result<LaunchedWorker, octog::contracts::errors::StorageError> {
        Ok(LaunchedWorker {
            pid: 4242,
            process_start: "scripted".to_string(),
        })
    }

    async fn terminate(
        &self,
        _worker: &LaunchedWorker,
    ) -> Result<(), octog::contracts::errors::StorageError> {
        Ok(())
    }
}

fn local_exiting_launcher(
    command: &'static str,
) -> Arc<octog::adapters::engines::acp::worker::LocalWorkerLauncher> {
    Arc::new(
        octog::adapters::engines::acp::worker::LocalWorkerLauncher::new([(
            "codex-native".to_string(),
            LaunchCommand {
                executable: if cfg!(windows) {
                    "cmd.exe".to_string()
                } else {
                    "sh".to_string()
                },
                arguments: if cfg!(windows) {
                    vec!["/C".to_string(), command.to_string()]
                } else {
                    vec!["-c".to_string(), command.to_string()]
                },
                env_allowlist: Vec::new(),
                vendor: None,
            },
        )]),
    )
}

const ROOT_YAML: &str = "spec_version: 1\nname: root\ndescription: brain\nspawn: true\nexecutor:\n  type: acp\n  config:\n    harness: claude-sdk\nprompt: brain\nasync: true\ncancellable: true\ntimers: false\nos_env:\n  cwd: .\n";
const ROOT_SHORT_TIMEOUT_YAML: &str = "spec_version: 1\nname: root\ndescription: brain\nspawn: true\nguardrails:\n  ask_timeout: 1\nexecutor:\n  type: acp\n  config:\n    harness: claude-sdk\nprompt: brain\nasync: true\ncancellable: true\ntimers: false\nos_env:\n  cwd: .\n";
const WORKER_YAML: &str = "spec_version: 1\nname: worker\ndescription: worker\nexecutor:\n  type: acp\n  config:\n    harness: codex-native\nprompt: worker\nos_env:\n  cwd: .\n";

fn tool_call(id: &str, name: &str, arguments: &str) -> String {
    serde_json::json!({
        "choices": [{
            "delta": { "tool_calls": [{
                "index": 0, "id": id,
                "function": { "name": name, "arguments": arguments }
            }] },
            "finish_reason": "tool_calls"
        }]
    })
    .to_string()
}

fn text(content: &str) -> String {
    serde_json::json!({
        "choices": [{ "delta": { "content": content }, "finish_reason": "stop" }]
    })
    .to_string()
}

struct Fixture {
    _agents: tempfile::TempDir,
    _data: tempfile::TempDir,
    config: Config,
    pool: sqlx::SqlitePool,
    tasks: Arc<SqliteTaskLedger>,
}

async fn fixture(replies: Vec<Reply>) -> Fixture {
    fixture_with_root(replies, ROOT_YAML).await
}

async fn fixture_with_root(replies: Vec<Reply>, root_yaml: &str) -> Fixture {
    let agents = tempfile::TempDir::new().expect("agent dir");
    let peers = agents.path().join("agents");
    std::fs::create_dir_all(peers.join("worker")).expect("mkdir");
    std::fs::write(agents.path().join("config.yaml"), root_yaml).expect("root yaml");
    std::fs::write(peers.join("worker/config.yaml"), WORKER_YAML).expect("worker yaml");
    let agent_dir = agents.path().display().to_string().replace('\\', "/");
    let yaml = format!(
        concat!(
            "agent_defaults:\n",
            "  agent_dir: '{dir}'\n",
            "  standing_authorization_purpose: implement\n",
            "  standing_authorization_tools:\n",
            "    - sys_session_send\n",
            "  standing_authorization_ttl_secs: 3600\n"
        ),
        dir = agent_dir
    );
    let data = tempfile::TempDir::new().expect("data dir");
    let provider = FakeProvider::start(replies).await;
    let config = Config::new(data.path())
        .with_signal_sources_yaml(&yaml)
        .expect("config")
        .with_llm(LlmSettings {
            base_url: provider.base_url(),
            model: "scripted".to_string(),
            api_key_env: None,
            provider: "openai".to_string(),
        });
    let pool = octog::adapters::storage::sqlite::open(&config.database_path())
        .await
        .expect("open database");
    let tasks = Arc::new(SqliteTaskLedger::new(pool.clone()));
    Fixture {
        _agents: agents,
        _data: data,
        config,
        pool,
        tasks,
    }
}

fn brain_options() -> SessionOptions {
    SessionOptions {
        role: SessionRole::Brain,
        permission_mode: PermissionMode::Default,
        track: octog::contracts::models::Track::Chat,
        workdir: ".".to_string(),
        ..SessionOptions::default()
    }
}

async fn compose(
    fx: &Fixture,
    admitted: bool,
) -> (
    octog::bootstrap::Composition,
    Arc<
        octog::runtime::orchestration::SubTaskOrchestrator<
            octog::adapters::storage::sqlite::orchestration::SqliteSubTaskRepository,
            octog::adapters::storage::sqlite::orchestration::SqliteAgentInbox,
            octog::adapters::storage::sqlite::orchestration::SqliteParentWaitRepository,
            SqliteTaskLedger,
        >,
    >,
) {
    let harnesses = Harnesses::Run(if admitted {
        std::collections::BTreeMap::from([
            (
                "claude-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
            (
                "codex-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
        ])
    } else {
        std::collections::BTreeMap::new()
    });
    let (composition, _publisher) =
        build_persistent_for_run(&fx.config, harnesses, Some(Arc::new(ScriptedLauncher)))
            .await
            .expect("composition");
    let orchestration = composition
        .subtask_orchestrator()
        .expect("orchestrator")
        .clone();
    (composition, orchestration)
}

async fn compose_exiting(fx: &Fixture, command: &'static str) -> octog::bootstrap::Composition {
    let harnesses =
        octog::runtime::orchestration::Harnesses::Run(std::collections::BTreeMap::from([
            (
                "claude-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
            (
                "codex-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
        ]));
    let (composition, _publisher) =
        build_persistent_for_run(&fx.config, harnesses, Some(local_exiting_launcher(command)))
            .await
            .expect("composition");
    composition
}

async fn status(fx: &Fixture, id: &str) -> TaskStatus {
    fx.tasks
        .get(&octog::contracts::models::TaskId::new(id))
        .await
        .expect("task")
        .status
}

async fn scalar(fx: &Fixture, sql: &'static str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .fetch_one(&fx.pool)
        .await
        .expect("scalar")
}

async fn scalar_of(fx: &Fixture, sql: &'static str, id: &str) -> i64 {
    sqlx::query_scalar::<_, i64>(sql)
        .bind(id)
        .fetch_one(&fx.pool)
        .await
        .expect("scalar")
}

/// R-01: the root Task is bound through the orchestrator (`Created -> Queued -> Running`),
/// one Attempt is opened, and the goal is submitted exactly once.
#[tokio::test]
async fn r01_root_binding_opens_task_attempt_and_submits_the_goal_once() {
    let fx = fixture(vec![Reply::Sse(vec![text("done")])]).await;
    let (composition, _orchestration) = compose(&fx, true).await;
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Completed { task_id, summary } = outcome else {
        panic!("a text-only brain completes the root");
    };
    assert_eq!(summary, "done");
    assert_eq!(status(&fx, task_id.as_str()).await, TaskStatus::Completed);
    let events: Vec<String> = sqlx::query_scalar::<_, String>(
        "SELECT kind FROM task_events WHERE task_id = ? ORDER BY rowid",
    )
    .bind(task_id.as_str())
    .fetch_all(&fx.pool)
    .await
    .expect("events");
    assert_eq!(
        events,
        ["run.queued", "run.started", "run.completed"],
        "only legal FSM edges, in order"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM attempts WHERE task_id = ? AND reason = 'run' AND ended_at IS NOT NULL",
            task_id.as_str()
        )
        .await,
        1,
        "exactly one Attempt, closed at completion"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations WHERE task_id = ? AND tool_name = 'sys_session_send'",
            task_id.as_str()
        )
        .await,
        0,
        "a text-only brain never dispatches"
    );
}

/// R-02 / R-04: a `purpose: explore` dispatch under an `implement` grant is narrowed to
/// read-only, reserves before launch, and the root parks in `WaitingChildren`.
#[tokio::test]
async fn r02_explore_dispatch_is_narrowed_and_parks_the_root() {
    let fx = fixture(vec![
        Reply::Sse(vec![tool_call(
            "c1",
            tool_names::SESSION_SEND,
            r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"explore"}"#,
        )]),
        Reply::Sse(vec![text("dispatched")]),
        Reply::Sse(vec![text("sample_total is at src/lib.rs:7")]),
    ])
    .await;
    let (composition, orchestration) = compose(&fx, true).await;
    // Drive the run and the scripted child completion concurrently on one thread: the
    // composition is not `Sync`, so a multi-thread spawn is not available here.
    let completion = async {
        let root = wait_for_root(&fx).await;
        wait_status(&fx, &root, TaskStatus::WaitingChildren).await;
        let children: Vec<String> = sqlx::query_scalar::<_, String>(
            "SELECT task_id FROM subtasks WHERE parent_task_id = ?",
        )
        .bind(&root)
        .fetch_all(&fx.pool)
        .await
        .expect("children");
        assert_eq!(children.len(), 1, "one child per dispatch");
        let purpose: String = sqlx::query_scalar("SELECT purpose FROM subtasks WHERE task_id = ?")
            .bind(&children[0])
            .fetch_one(&fx.pool)
            .await
            .expect("purpose");
        assert_eq!(
            purpose, "explore",
            "the child runs under the requested purpose"
        );
        assert_eq!(
            status(&fx, &children[0]).await,
            TaskStatus::Running,
            "run_root launches every reserved child through spawn_worker before parking"
        );
        assert_eq!(
            scalar(
                &fx,
                "SELECT COUNT(*) FROM operations WHERE tool_name = 'sys_session_send' AND status = 'Succeeded'"
            )
            .await,
            1,
            "the dispatch itself is ledgered"
        );
        assert_eq!(
            scalar_of(
                &fx,
                "SELECT COUNT(*) FROM resource_locks WHERE owner_task_id = ?",
                &root
            )
            .await,
            0,
            "parking releases the root's locks"
        );
        // R-06: complete the child; the root wakes once and the summary turn runs.
        assert!(
            orchestration
                .complete_child(
                    &octog::contracts::models::TaskId::new(&children[0]),
                    Some("found"),
                    false,
                )
                .await
                .expect("complete"),
            "the child completion wakes the parked root"
        );
        root
    };
    let (outcome, root) = tokio::join!(
        run_root(
            &composition,
            brain_options(),
            "locate sample_total",
            CancellationToken::new()
        ),
        completion
    );
    let outcome = outcome.expect("run");
    let RunOutcome::Completed { summary, .. } = outcome else {
        panic!("the woken root completes");
    };
    assert_eq!(summary, "sample_total is at src/lib.rs:7");
    assert_eq!(status(&fx, &root).await, TaskStatus::Completed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM parent_wakes WHERE parent_task_id = ?",
            &root
        )
        .await,
        1,
        "one wake per parent Attempt"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM attempts WHERE task_id = ?",
            &root
        )
        .await,
        2,
        "the summary turn opens a second Attempt"
    );
}

async fn wait_for_root(fx: &Fixture) -> String {
    for _ in 0..200 {
        let row: Option<String> =
            sqlx::query_scalar("SELECT id FROM tasks WHERE id LIKE 'run.%' LIMIT 1")
                .fetch_optional(&fx.pool)
                .await
                .expect("root");
        if let Some(root) = row {
            return root;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("no root task was bound");
}

async fn wait_status(fx: &Fixture, id: &str, expected: TaskStatus) {
    for _ in 0..500 {
        if status(fx, id).await == expected {
            return;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    panic!("task {id} never reached {expected:?}");
}

/// R-06 / R-08: the run path enforces the persisted wait deadline without a separately
/// started watchdog. A child that never completes parks the root, then times it out to
/// `NeedsHumanCheck` and leaves it there for restart reconciliation.
#[tokio::test]
async fn r06_root_wait_deadline_times_out_without_a_watchdog() {
    let fx = fixture_with_root(
        vec![
            Reply::Sse(vec![tool_call(
                "c1",
                tool_names::SESSION_SEND,
                r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"explore"}"#,
            )]),
            Reply::Sse(vec![text("dispatched")]),
        ],
        ROOT_SHORT_TIMEOUT_YAML,
    )
    .await;
    let (composition, _orchestration) = compose(&fx, true).await;
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Blocked { task_id, reason } = outcome else {
        panic!("an uncompleted child is reported as blocked");
    };
    assert_eq!(reason, "root wait timed out");
    assert_eq!(
        status(&fx, task_id.as_str()).await,
        TaskStatus::NeedsHumanCheck
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM parent_wakes WHERE parent_task_id = ?",
            task_id.as_str()
        )
        .await,
        1,
        "the timeout records one terminal wake for the parked attempt"
    );
}

/// R-02: a purpose denial is audited as governed PEP evidence before the refusal returns.
#[tokio::test]
async fn r02_purpose_denial_is_audited_as_denied_by_pep() {
    let fx = fixture(vec![Reply::Sse(vec![tool_call(
        "c1",
        tool_names::SESSION_SEND,
        r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"unknown"}"#,
    )])])
    .await;
    let (composition, _orchestration) = compose(&fx, true).await;
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Failed { task_id, .. } = outcome else {
        panic!("a failed dispatch aborts the brain turn");
    };
    assert!(task_id.is_some(), "the failed root is reported by id");
    assert_eq!(
        scalar(&fx, "SELECT COUNT(*) FROM permission_denials WHERE source = 'governed' AND exit_class = 'DENIED_BY_PEP'").await,
        1,
        "the purpose refusal is persisted as PEP evidence"
    );
    assert_eq!(
        scalar(&fx, "SELECT COUNT(*) FROM operations WHERE tool_name = 'sys_session_send' AND status = 'Failed'").await,
        1,
        "the governed operation terminal row remains"
    );
}

/// F-03: a reserved-but-never-launched child is fenced to a terminal failure and its
/// parent receives the failed inbox entry, instead of being stranded by an unconfirmed
/// stop.
#[tokio::test]
async fn f03_launch_failure_fails_the_child_and_wakes_the_parent() {
    struct MissingLauncher;
    #[async_trait::async_trait]
    impl WorkerLauncher for MissingLauncher {
        fn command_of(&self, _harness_id: &str) -> Option<LaunchCommand> {
            Some(LaunchCommand {
                executable: "missing-reserved-worker".to_string(),
                arguments: Vec::new(),
                env_allowlist: Vec::new(),
                vendor: None,
            })
        }
        async fn launch(
            &self,
            _command: &LaunchCommand,
            _workdir: &str,
        ) -> Result<LaunchedWorker, octog::contracts::errors::StorageError> {
            Err(octog::contracts::errors::StorageError::Unavailable {
                reason: "reserved worker launch failed".to_string(),
            })
        }
        async fn terminate(
            &self,
            _worker: &LaunchedWorker,
        ) -> Result<(), octog::contracts::errors::StorageError> {
            Ok(())
        }
    }
    let root_yaml = "spec_version: 1\nname: root\ndescription: brain\nspawn: true\nguardrails:\n  ask_timeout: 1\nexecutor:\n  type: acp\n  config:\n    harness: claude-sdk\nprompt: brain\nasync: true\ncancellable: true\ntimers: false\nos_env:\n  cwd: .\n";
    let fx = fixture_with_root(
        vec![
            Reply::Sse(vec![tool_call(
                "c1",
                tool_names::SESSION_SEND,
                r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"explore"}"#,
            )]),
            Reply::Sse(vec![text("dispatched")]),
            Reply::Sse(vec![text("launch failed but summarized")]),
        ],
        root_yaml,
    )
    .await;
    let harnesses =
        octog::runtime::orchestration::Harnesses::Run(std::collections::BTreeMap::from([
            (
                "claude-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
            (
                "codex-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
        ]));
    let (composition, _publisher) =
        build_persistent_for_run(&fx.config, harnesses, Some(Arc::new(MissingLauncher)))
            .await
            .expect("composition");
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Completed { task_id, summary } = outcome else {
        panic!("the failed child wakes the root for its summary turn: {outcome:?}");
    };
    assert_eq!(summary, "launch failed but summarized");
    let root = task_id.as_str().to_string();
    let child: String = sqlx::query_scalar("SELECT task_id FROM subtasks WHERE parent_task_id = ?")
        .bind(task_id.as_str())
        .fetch_one(&fx.pool)
        .await
        .expect("child");
    assert_eq!(status(&fx, &child).await, TaskStatus::Failed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Failed'",
            &child
        )
        .await,
        1,
        "the reserved dispatch is fenced to Failed"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            &root
        )
        .await,
        1,
        "the parent receives a failed inbox entry"
    );
}

/// F-04: a real local worker that exits is observed and converted into a fenced child
/// completion that wakes the parked root.
#[tokio::test]
async fn f04_real_worker_exit_completes_the_child_and_wakes_the_parent() {
    let fx = fixture(vec![
        Reply::Sse(vec![tool_call(
            "c1",
            tool_names::SESSION_SEND,
            r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"explore"}"#,
        )]),
        Reply::Sse(vec![text("dispatched")]),
        Reply::Sse(vec![text("worker exited")]),
    ])
    .await;
    let composition = compose_exiting(&fx, if cfg!(windows) { "exit" } else { "exit 0" }).await;
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Completed { summary, task_id } = outcome else {
        panic!("the real worker exit wakes the root");
    };
    assert_eq!(summary, "worker exited");
    assert_eq!(status(&fx, task_id.as_str()).await, TaskStatus::Completed);
    let child: String = sqlx::query_scalar("SELECT task_id FROM subtasks WHERE parent_task_id = ?")
        .bind(task_id.as_str())
        .fetch_one(&fx.pool)
        .await
        .expect("child");
    assert_eq!(status(&fx, &child).await, TaskStatus::Completed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Succeeded'",
            &child
        )
        .await,
        1,
        "the dispatch is fenced to Succeeded"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'completed'",
            task_id.as_str()
        )
        .await,
        1,
        "the parent receives a completed inbox entry"
    );
}

/// F-06: a real worker's non-zero exit is fenced to a failed child and failed inbox.
#[tokio::test]
async fn f06_nonzero_worker_exit_fails_the_child_and_wakes_the_parent() {
    let fx = fixture(vec![
        Reply::Sse(vec![tool_call(
            "c1",
            tool_names::SESSION_SEND,
            r#"{"agent":"worker","title":"explore-ci-flake","message":"look","purpose":"explore"}"#,
        )]),
        Reply::Sse(vec![text("dispatched")]),
        Reply::Sse(vec![text("worker failed")]),
    ])
    .await;
    struct FirstHangsLauncher;
    static LAUNCH_INDEX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[async_trait::async_trait]
    impl WorkerLauncher for FirstHangsLauncher {
        fn command_of(&self, _harness_id: &str) -> Option<LaunchCommand> {
            Some(LaunchCommand {
                executable: if cfg!(windows) {
                    "cmd.exe".to_string()
                } else {
                    "sh".to_string()
                },
                arguments: if cfg!(windows) {
                    vec!["/C".to_string(), "exit 7".to_string()]
                } else {
                    vec!["-c".to_string(), "exit 7".to_string()]
                },
                env_allowlist: Vec::new(),
                vendor: None,
            })
        }
        async fn launch(
            &self,
            _command: &LaunchCommand,
            _workdir: &str,
        ) -> Result<LaunchedWorker, octog::contracts::errors::StorageError> {
            let index = LAUNCH_INDEX.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if index == 0 {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
            let local = octog::adapters::engines::acp::worker::LocalWorkerLauncher::new([(
                "codex-native".to_string(),
                self.command_of("codex-native").expect("command"),
            )]);
            WorkerLauncher::launch(&local, _command, _workdir).await
        }
        async fn terminate(
            &self,
            _worker: &LaunchedWorker,
        ) -> Result<(), octog::contracts::errors::StorageError> {
            Ok(())
        }
    }
    let harnesses =
        octog::runtime::orchestration::Harnesses::Run(std::collections::BTreeMap::from([
            (
                "claude-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
            (
                "codex-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
        ]));
    let (composition, _publisher) =
        build_persistent_for_run(&fx.config, harnesses, Some(Arc::new(FirstHangsLauncher)))
            .await
            .expect("composition");
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Completed { summary, task_id } = outcome else {
        panic!("the failed worker exit wakes the root");
    };
    assert_eq!(summary, "worker failed");
    assert_eq!(status(&fx, task_id.as_str()).await, TaskStatus::Completed);
    let child: String = sqlx::query_scalar("SELECT task_id FROM subtasks WHERE parent_task_id = ?")
        .bind(task_id.as_str())
        .fetch_one(&fx.pool)
        .await
        .expect("child");
    assert_eq!(status(&fx, &child).await, TaskStatus::Failed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Failed'",
            &child
        )
        .await,
        1,
        "the dispatch is fenced to Failed"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            task_id.as_str()
        )
        .await,
        1,
        "the parent receives a failed inbox entry"
    );
}

/// F-07: one hanging worker must not stop another exited worker from being fenced.
#[tokio::test]
async fn f07_exited_worker_completes_while_another_worker_hangs() {
    let fx = fixture(vec![
        Reply::RawSse(
            format!(
                "data: {}\n\ndata: [DONE]\n\n",
                serde_json::json!({
                    "choices": [{
                        "delta": { "tool_calls": [
                            {"index":0,"id":"c1","function":{"name":tool_names::SESSION_SEND,"arguments":r#"{"agent":"worker","title":"hanging-worker","message":"look","purpose":"explore"}"#}},
                            {"index":1,"id":"c2","function":{"name":tool_names::SESSION_SEND,"arguments":r#"{"agent":"worker","title":"exiting-worker","message":"look","purpose":"explore"}"#}},
                        ]},
                        "finish_reason": "tool_calls"
                    }]
                })
            ),
        ),
        Reply::Sse(vec![text("dispatched")]),
        Reply::Sse(vec![text("exiting worker summarized")]),
    ])
    .await;
    struct FirstHangsLauncher;
    static LAUNCH_INDEX: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
    #[async_trait::async_trait]
    impl WorkerLauncher for FirstHangsLauncher {
        fn command_of(&self, _harness_id: &str) -> Option<LaunchCommand> {
            Some(LaunchCommand {
                executable: if cfg!(windows) {
                    "cmd.exe".to_string()
                } else {
                    "sh".to_string()
                },
                arguments: if cfg!(windows) {
                    vec!["/C".to_string(), "exit 7".to_string()]
                } else {
                    vec!["-c".to_string(), "exit 7".to_string()]
                },
                env_allowlist: Vec::new(),
                vendor: None,
            })
        }
        async fn launch(
            &self,
            _command: &LaunchCommand,
            _workdir: &str,
        ) -> Result<LaunchedWorker, octog::contracts::errors::StorageError> {
            let index = LAUNCH_INDEX.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            if index == 0 {
                std::thread::sleep(std::time::Duration::from_secs(30));
            }
            let local = octog::adapters::engines::acp::worker::LocalWorkerLauncher::new([(
                "codex-native".to_string(),
                self.command_of("codex-native").expect("command"),
            )]);
            WorkerLauncher::launch(&local, _command, _workdir).await
        }
        async fn terminate(
            &self,
            _worker: &LaunchedWorker,
        ) -> Result<(), octog::contracts::errors::StorageError> {
            Ok(())
        }
    }
    let harnesses =
        octog::runtime::orchestration::Harnesses::Run(std::collections::BTreeMap::from([
            (
                "claude-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
            (
                "codex-native".to_string(),
                octog::contracts::harness::ReadinessStatus::Ready,
            ),
        ]));
    let (composition, _publisher) =
        build_persistent_for_run(&fx.config, harnesses, Some(Arc::new(FirstHangsLauncher)))
            .await
            .expect("composition");
    let outcome = tokio::time::timeout(
        std::time::Duration::from_secs(3),
        run_root(
            &composition,
            brain_options(),
            "locate sample_total",
            CancellationToken::new(),
        ),
    )
    .await
    .expect("the exited worker wakes the root before the hanging worker exits")
    .expect("run");
    let RunOutcome::Completed { summary, task_id } = outcome else {
        panic!("the exited worker wakes the root: {outcome:?}");
    };
    assert_eq!(summary, "exiting worker summarized");
    let children: Vec<String> = sqlx::query_scalar(
        "SELECT task_id FROM subtasks WHERE parent_task_id = ? ORDER BY task_id",
    )
    .bind(task_id.as_str())
    .fetch_all(&fx.pool)
    .await
    .expect("children");
    assert_eq!(children.len(), 2, "one dispatch per tool call");
    let exited: String = sqlx::query_scalar(
        "SELECT task_id FROM subtasks WHERE parent_task_id = ? AND title = 'exiting-worker'",
    )
    .bind(task_id.as_str())
    .fetch_one(&fx.pool)
    .await
    .expect("exiting child");
    assert_eq!(status(&fx, &exited).await, TaskStatus::Failed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Failed'",
            &exited
        )
        .await,
        1,
        "the exited worker is fenced before the hanging worker completes"
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            task_id.as_str()
        )
        .await,
        1,
        "only the exited worker notified the parent"
    );
}
