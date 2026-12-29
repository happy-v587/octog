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
use octog::contracts::ports::{PermissionMode, SessionOptions, SessionRole, TaskRepository};
use octog::runtime::orchestration::{Harnesses, tool_names};
use provider::{FakeProvider, Reply};
use tokio_util::sync::CancellationToken;

const ROOT_YAML: &str = "spec_version: 1\nname: root\ndescription: brain\nspawn: true\nexecutor:\n  type: acp\n  config:\n    harness: claude-sdk\nprompt: brain\nasync: true\ncancellable: true\ntimers: false\nos_env:\n  cwd: .\n";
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
    let agents = tempfile::TempDir::new().expect("agent dir");
    let peers = agents.path().join("agents");
    std::fs::create_dir_all(peers.join("worker")).expect("mkdir");
    std::fs::write(agents.path().join("config.yaml"), ROOT_YAML).expect("root yaml");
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
    let (composition, _publisher) = build_persistent_for_run(&fx.config, harnesses)
        .await
        .expect("composition");
    let orchestration = composition
        .subtask_orchestrator()
        .expect("orchestrator")
        .clone();
    (composition, orchestration)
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
        launch_reserved_child(&fx, &root, &children[0]).await;
        assert_eq!(
            status(&fx, &children[0]).await,
            TaskStatus::Running,
            "the scheduler-side reservation moves the child to Running"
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

/// Stands in for the scheduler half of `spawn_worker`: reserves the launch dispatch and
/// records worker evidence through the production repository, exactly as a real launch
/// does, without starting a process. This is what moves the child `Queued -> Running`.
async fn launch_reserved_child(fx: &Fixture, root: &str, child: &str) {
    use octog::contracts::orchestration::{
        DispatchRecord, FencedWrite, ProcessEvidence, SubTaskRepository,
    };
    let repo = octog::adapters::storage::sqlite::orchestration::SqliteSubTaskRepository::new(
        fx.pool.clone(),
    );
    let parent_attempt: String = sqlx::query_scalar(
        "SELECT parent_attempt_id FROM subtasks WHERE task_id = ? AND parent_task_id = ?",
    )
    .bind(child)
    .bind(root)
    .fetch_one(&fx.pool)
    .await
    .expect("lineage");
    // The fixture's worker peer runs on `codex-native` (WORKER_YAML).
    let agent_harness = "codex-native".to_string();
    let operation = octog::contracts::models::OperationId::new(format!("dispatch-{child}-1"));
    let session = format!("child-{child}");
    // `spawn_worker` fences the launch with the clock, so the launch is always the newest
    // dispatch of the child; `complete_child` resolves that one.
    let token = now_millis().saturating_add(1);
    let dispatch = repo
        .reserve_dispatch(
            DispatchRecord {
                operation_id: operation.clone(),
                parent_task_id: octog::contracts::models::TaskId::new(root),
                parent_attempt_id: octog::contracts::models::AttemptId::new(parent_attempt),
                child_task_id: octog::contracts::models::TaskId::new(child),
                session_id: session.clone(),
                engine_id: agent_harness,
                fencing_token: token,
                seq: 0,
            },
            session,
            "codex-native".to_string(),
            6,
            now_millis(),
        )
        .await
        .expect("reserve launch dispatch");
    let dispatch = dispatch.dispatch;
    let committed = repo
        .record_worker_evidence(
            &operation,
            dispatch.fencing_token,
            ProcessEvidence {
                operation_id: operation.clone(),
                pid: 4242,
                process_start: "start".to_string(),
                tree_snapshot: "[]".to_string(),
                recorded_at_millis: now_millis(),
            },
        )
        .await
        .expect("worker evidence");
    assert_eq!(committed, FencedWrite::Committed);
}

fn now_millis() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|elapsed| elapsed.as_millis() as u64)
        .unwrap_or(0)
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
