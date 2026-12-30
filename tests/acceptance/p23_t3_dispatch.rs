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

/// What one scripted worker does when asked to wait.
#[derive(Clone, Copy)]
enum ScriptedExit {
    /// Exits at once with a non-zero status.
    Fail,
    /// Stays alive until the launcher's release signal or cancellation.
    Hang,
}

/// Launches one scripted worker per entry, in launch order, and reports their exits itself,
/// so tests isolate the observer fan-out from real-process timing. Every `Hang` worker is
/// released together by [`Self::release_hanging`].
struct MixedExitLauncher {
    scripts: std::sync::Mutex<std::collections::VecDeque<ScriptedExit>>,
    /// The exit status every `Hang` worker reports once released.
    release: tokio::sync::watch::Sender<Option<bool>>,
}

impl MixedExitLauncher {
    fn new(scripts: &[ScriptedExit]) -> Arc<Self> {
        let (release, _) = tokio::sync::watch::channel(None);
        Arc::new(Self {
            scripts: std::sync::Mutex::new(scripts.iter().copied().collect()),
            release,
        })
    }

    /// Releases every hanging worker with the given exit status.
    fn release_hanging(&self, success: bool) {
        self.release.send_replace(Some(success));
    }
}

#[async_trait::async_trait]
impl WorkerLauncher for MixedExitLauncher {
    fn command_of(&self, _harness_id: &str) -> Option<LaunchCommand> {
        Some(LaunchCommand {
            executable: if cfg!(windows) {
                "ping.exe".to_string()
            } else {
                "sleep".to_string()
            },
            arguments: if cfg!(windows) {
                vec!["-n".to_string(), "31".to_string(), "127.0.0.1".to_string()]
            } else {
                vec!["30".to_string()]
            },
            env_allowlist: Vec::new(),
            vendor: None,
        })
    }

    async fn launch(
        &self,
        _command: &LaunchCommand,
        workdir: &str,
    ) -> Result<LaunchedWorker, octog::contracts::errors::StorageError> {
        let script = self
            .scripts
            .lock()
            .expect("scripts")
            .pop_front()
            .expect("one script per launched worker");
        let _ = workdir;
        Ok(LaunchedWorker {
            pid: 1,
            process_start: match script {
                ScriptedExit::Fail => "fail".to_string(),
                ScriptedExit::Hang => "hang".to_string(),
            },
        })
    }

    async fn terminate(
        &self,
        _worker: &LaunchedWorker,
    ) -> Result<(), octog::contracts::errors::StorageError> {
        Ok(())
    }

    async fn wait(
        &self,
        worker: &LaunchedWorker,
        cancellation: tokio_util::sync::CancellationToken,
    ) -> Result<
        Option<octog::contracts::orchestration::WorkerExit>,
        octog::contracts::errors::StorageError,
    > {
        match worker.process_start.as_str() {
            "fail" => Ok(Some(octog::contracts::orchestration::WorkerExit {
                success: false,
            })),
            _ => {
                let mut released = self.release.subscribe();
                tokio::select! {
                    changed = released.changed() => {
                        let success = changed.is_ok() && *released.borrow() == Some(true);
                        Ok(Some(octog::contracts::orchestration::WorkerExit { success }))
                    }
                    () = cancellation.cancelled() => Ok(None),
                }
            }
        }
    }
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

async fn root_id(fx: &Fixture) -> Option<String> {
    sqlx::query_scalar(
        "SELECT id FROM tasks WHERE id LIKE 'run.%' ORDER BY updated_at DESC LIMIT 1",
    )
    .fetch_optional(&fx.pool)
    .await
    .expect("root task")
}

/// The children of the most recent root, in launch order.
async fn children_of(fx: &Fixture) -> Vec<String> {
    sqlx::query_scalar(
        "SELECT task_id FROM subtasks WHERE parent_task_id = ?
         ORDER BY created_at_millis, title",
    )
    .bind(root_id(fx).await.expect("root task"))
    .fetch_all(&fx.pool)
    .await
    .expect("exiting child")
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

/// Deadline boundary (#128): when the root's own wait deadline expires, the parked root
/// goes to `NeedsHumanCheck`, and a worker that is still live must still be reconciled
/// when it later exits instead of being orphaned by the cancelled observer.
#[tokio::test]
async fn r06b_timed_out_root_does_not_orphan_a_live_worker() {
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
    let launcher = MixedExitLauncher::new(&[ScriptedExit::Hang]);
    let composition = compose_two_children(&fx, Arc::clone(&launcher)).await;
    let outcome = tokio::time::timeout(
        Duration::from_secs(10),
        run_root(
            &composition,
            brain_options(),
            "locate sample_total",
            CancellationToken::new(),
        ),
    )
    .await
    .expect("the deadline ends the run")
    .expect("run");
    let RunOutcome::Blocked { task_id, reason } = outcome else {
        panic!("an uncompleted child is reported as blocked: {outcome:?}");
    };
    assert_eq!(reason, "root wait timed out");
    assert_eq!(
        status(&fx, task_id.as_str()).await,
        TaskStatus::NeedsHumanCheck
    );
    let child = children_of(&fx).await.remove(0);
    launcher.release_hanging(false);
    tokio::time::timeout(Duration::from_secs(3), async {
        while status(&fx, &child).await != TaskStatus::Failed {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the live worker is still reconciled after the root timed out");
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Failed'",
            &child
        )
        .await,
        1,
        "the dispatch is fenced instead of being left Executing"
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
    let composition = compose_exiting(&fx, "exit 7").await;
    let outcome = run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    )
    .await
    .expect("run");
    let RunOutcome::Completed { summary, task_id } = outcome else {
        panic!("the failed worker exit wakes the root: {outcome:?}");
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

/// What one two-child test asserts while `run_root` is concurrently polled.
struct TwoChildState {
    root: String,
    children: Vec<String>,
    failed_inbox: i64,
    completed_inbox: i64,
    executing_dispatches: i64,
    root_status: TaskStatus,
}

async fn two_child_state(fx: &Fixture) -> Option<TwoChildState> {
    let root = root_id(fx).await?;
    let children = children_of(fx).await;
    if children.len() != 2 {
        return None;
    }
    Some(TwoChildState {
        root_status: status(fx, &root).await,
        failed_inbox: scalar_of(
            fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            &root,
        )
        .await,
        completed_inbox: scalar_of(
            fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'completed'",
            &root,
        )
        .await,
        executing_dispatches: scalar(
            fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE o.status = 'Executing'",
        )
        .await,
        root,
        children,
    })
}

/// Fixture replies for a run that dispatches two children and then summarizes.
fn two_child_replies() -> Vec<Reply> {
    vec![
        Reply::RawSse(format!(
            "data: {}\n\ndata: [DONE]\n\n",
            serde_json::json!({
                "choices": [{
                    "delta": { "tool_calls": [
                        {"index":0,"id":"c1","function":{"name":tool_names::SESSION_SEND,"arguments":r#"{"agent":"worker","title":"a-first-worker","message":"look","purpose":"explore"}"#}},
                        {"index":1,"id":"c2","function":{"name":tool_names::SESSION_SEND,"arguments":r#"{"agent":"worker","title":"b-second-worker","message":"look","purpose":"explore"}"#}},
                    ]},
                    "finish_reason": "tool_calls"
                }]
            })
        )),
        Reply::Sse(vec![text("dispatched")]),
        Reply::Sse(vec![text("two children summarized")]),
    ]
}

async fn compose_two_children(
    fx: &Fixture,
    launcher: Arc<MixedExitLauncher>,
) -> octog::bootstrap::Composition {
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
    let (composition, _publisher) = build_persistent_for_run(&fx.config, harnesses, Some(launcher))
        .await
        .expect("composition");
    composition
}

/// F-07: one hanging worker must not stop another exited worker from being fenced.
/// F-08: the failed child must not wake the root while its sibling is still executing.
#[tokio::test]
async fn f07_f08_failed_worker_is_fenced_but_does_not_wake_a_root_with_a_running_sibling() {
    let fx = fixture(two_child_replies()).await;
    let launcher = MixedExitLauncher::new(&[ScriptedExit::Hang, ScriptedExit::Fail]);
    let composition = compose_two_children(&fx, launcher).await;
    let cancellation = CancellationToken::new();
    let mut run = std::pin::pin!(run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        cancellation.clone(),
    ));
    let parked = async {
        loop {
            if let Some(state) = two_child_state(&fx).await
                && state.failed_inbox == 1
                && state.root_status == TaskStatus::WaitingChildren
            {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let deadline = tokio::time::sleep(Duration::from_secs(3));
    let state = tokio::select! {
        outcome = &mut run => panic!("the run must stay parked while a worker hangs: {outcome:?}"),
        state = parked => state,
        () = deadline => panic!("the failed worker was not recorded while the root stayed parked"),
    };
    let failed = &state.children[1];
    assert_eq!(status(&fx, failed).await, TaskStatus::Failed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM operations o JOIN dispatches d ON d.operation_id = o.id
             WHERE d.child_task_id = ? AND o.status = 'Failed'",
            failed
        )
        .await,
        1,
        "the failed worker is fenced while its sibling hangs"
    );
    assert_eq!(
        state.executing_dispatches, 1,
        "the hanging sibling keeps its executing dispatch"
    );
    assert_eq!(state.completed_inbox, 0);
    cancellation.cancel();
    let outcome = tokio::time::timeout(Duration::from_secs(3), run).await;
    assert!(
        outcome.is_ok(),
        "run_root returns after cancellation: {outcome:?}"
    );
}

/// F-08: once the last sibling settles, the root wakes, reads both results and completes.
#[tokio::test]
async fn f08_root_wakes_when_the_last_sibling_completes_after_a_failure() {
    let fx = fixture(two_child_replies()).await;
    let launcher = MixedExitLauncher::new(&[ScriptedExit::Hang, ScriptedExit::Fail]);
    let composition = compose_two_children(&fx, Arc::clone(&launcher)).await;
    let mut run = std::pin::pin!(run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    ));
    let both_terminal = async {
        loop {
            if let Some(state) = two_child_state(&fx).await
                && status(&fx, &state.children[1]).await == TaskStatus::Failed
                && state.root_status == TaskStatus::WaitingChildren
            {
                launcher.release_hanging(true);
                break state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let state = tokio::select! {
        outcome = &mut run => panic!("the root woke before the hanging sibling settled: {outcome:?}"),
        state = both_terminal => state,
        () = tokio::time::sleep(Duration::from_secs(3)) => panic!("the failed child was not recorded"),
    };
    let outcome = tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .expect("the released sibling completes and wakes the root");
    let RunOutcome::Completed { summary, task_id } = outcome.expect("run") else {
        panic!("the root completes after every child is terminal");
    };
    assert_eq!(task_id.as_str(), state.root);
    assert_eq!(summary, "two children summarized");
    assert_eq!(status(&fx, &state.children[0]).await, TaskStatus::Completed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'completed'",
            &state.root
        )
        .await,
        1
    );
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            &state.root
        )
        .await,
        1
    );
}
/// F-08: two failures are both recorded before the root wakes.
#[tokio::test]
async fn f08_root_wakes_when_every_sibling_failed() {
    let fx = fixture(two_child_replies()).await;
    let launcher = MixedExitLauncher::new(&[ScriptedExit::Hang, ScriptedExit::Fail]);
    let composition = compose_two_children(&fx, Arc::clone(&launcher)).await;
    let mut run = std::pin::pin!(run_root(
        &composition,
        brain_options(),
        "locate sample_total",
        CancellationToken::new(),
    ));
    let first_failure = async {
        loop {
            if let Some(state) = two_child_state(&fx).await
                && state.failed_inbox == 1
                && state.root_status == TaskStatus::WaitingChildren
            {
                break state;
            }
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    };
    let state = tokio::select! {
        outcome = &mut run => panic!("the root woke before the second failure: {outcome:?}"),
        state = first_failure => state,
        () = tokio::time::sleep(Duration::from_secs(3)) => panic!("the first failure was not recorded"),
    };
    assert_eq!(state.root_status, TaskStatus::WaitingChildren);
    assert_eq!(status(&fx, &state.children[1]).await, TaskStatus::Failed);
    launcher.release_hanging(false);
    let outcome = tokio::time::timeout(Duration::from_secs(3), run)
        .await
        .expect("the second failure wakes the root");
    let RunOutcome::Completed { summary, task_id } = outcome.expect("run") else {
        panic!("the root completes after every child is terminal");
    };
    assert_eq!(task_id.as_str(), state.root);
    assert_eq!(summary, "two children summarized");
    assert_eq!(status(&fx, &state.children[0]).await, TaskStatus::Failed);
    assert_eq!(
        scalar_of(
            &fx,
            "SELECT COUNT(*) FROM agent_inbox WHERE parent_task_id = ? AND kind = 'failed'",
            &state.root
        )
        .await,
        2,
        "both failures are recorded before the summary turn"
    );
}
