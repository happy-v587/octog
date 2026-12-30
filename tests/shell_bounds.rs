// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Real, owned Unix fixtures for the shell bounds prototype (octog/octog#65).

#![cfg(unix)]
#![forbid(unsafe_code)]

#[path = "shell_bounds/prototype.rs"]
mod prototype;

use std::fs;
use std::io;
use std::path::Path;
use std::time::Duration;

use prototype::{
    Budgets, CAP, Faults, Outcome, Report, Step, Trigger, fixture_command, run, run_until,
};
use rustix::io::Errno;
use rustix::process::{Pid, getpgid, getpgrp, test_kill_process_group};
use tempfile::TempDir;
use tokio::process::Command;
use tokio::signal::unix::{SignalKind, signal};
use tokio::sync::Notify;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

const DEFAULT: Budgets = Budgets {
    execution: Duration::from_secs(10),
    grace: Duration::from_millis(150),
    confirmation: Duration::from_millis(500),
    drain: Some(Duration::from_millis(80)),
};
const EXECUTION: Duration = Duration::from_millis(500);
const WATCHDOG: Duration = Duration::from_secs(4);

fn shell(root: &TempDir, script: &str) -> Command {
    let mut cmd = fixture_command(Path::new("/bin/sh"), root.path());
    cmd.args(["-c", script, "fixture"]);
    cmd
}

fn owned_fixture_command(root: &Path, mode: &str) -> Command {
    let mut cmd = fixture_command(&std::env::current_exe().expect("test executable"), root);
    cmd.args(["--ignored", "--exact", "owned_fixture", "--nocapture"])
        .env("OCTOG_SHELL_FIXTURE", mode);
    cmd
}

fn published_pid(path: &Path) -> Option<Pid> {
    fs::read_to_string(path)
        .ok()?
        .parse()
        .ok()
        .and_then(Pid::from_raw)
}

async fn read_pid(path: &Path) -> Pid {
    timeout(Duration::from_secs(2), async {
        loop {
            if let Some(pid) = published_pid(path) {
                return pid;
            }
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("owned fixture publishes PID")
}

#[tokio::test]
#[ignore = "helper run as an owned subprocess in a temporary directory"]
async fn owned_fixture() {
    let mode = std::env::var("OCTOG_SHELL_FIXTURE").expect("explicit fixture mode");
    assert!(matches!(
        mode.as_str(),
        "tree" | "leaf" | "grace" | "resist"
    ));
    let mut term = signal(SignalKind::terminate()).expect("install TERM handler");
    let mut leaf = if mode == "tree" {
        let leaf = owned_fixture_command(Path::new("."), "leaf")
            .kill_on_drop(true)
            .spawn()
            .expect("spawn owned descendant");
        let ready = read_pid(Path::new("leaf.pid")).await;
        assert_eq!(Some(ready.as_raw_pid() as u32), leaf.id());
        assert_eq!(getpgid(Some(ready)), Ok(getpgrp()));
        Some(leaf)
    } else {
        None
    };

    let ready = if mode == "leaf" {
        "leaf.pid"
    } else {
        "leader.pid"
    };
    let staged = Path::new(ready).with_extension("pending");
    fs::write(&staged, std::process::id().to_string()).expect("write fixture readiness");
    fs::rename(staged, ready).expect("publish fixture readiness");
    if mode == "grace" {
        let _ = timeout(WATCHDOG, term.recv()).await;
    } else {
        // Keep the installed TERM handler and stay alive through the grace budget.
        // Even with force delivery withheld, this fixture has its own exit deadline.
        sleep(WATCHDOG).await;
    }
    if let Some(leaf) = leaf.as_mut() {
        leaf.kill()
            .await
            .expect("reap owned descendant on fallback");
    }
}

async fn run_shell(root: &TempDir, script: &str, budget: Budgets) -> Report {
    run(
        shell(root, script),
        budget,
        &CancellationToken::new(),
        Faults::default(),
    )
    .await
}

#[tokio::test]
async fn normal_and_empty_streams() {
    let root = tempfile::tempdir().unwrap();
    for (script, stdout, stderr) in [
        ("printf out; printf err >&2", "out", "err"),
        ("printf err >&2", "", "err"),
        ("printf out", "out", ""),
        (":", "", ""),
    ] {
        let report = run_shell(&root, script, DEFAULT).await;
        assert!(report.outcome.ok(), "{:?}", report.outcome);
        assert!(report.stdout.tail().eq(stdout.bytes()));
        assert!(report.stderr.tail().eq(stderr.bytes()));
        assert_eq!(
            report.steps,
            [
                Step::Running,
                Step::ConfirmStop,
                Step::StopConfirmed,
                Step::Drain
            ]
        );
    }
}

#[tokio::test]
async fn cap_minus_one_exact_and_plus_one_preserve_tail() {
    let root = tempfile::tempdir().unwrap();
    for len in [CAP - 1, CAP, CAP + 1] {
        let input = format!("ab{}yz", "x".repeat(len - 4));
        let mut cmd = shell(&root, r#"printf '%s' "$1"; printf '%s' "$1" >&2"#);
        cmd.arg(&input);
        let report = run(cmd, DEFAULT, &CancellationToken::new(), Faults::default()).await;
        assert!(report.outcome.ok());
        for stream in [&report.stdout, &report.stderr] {
            let first = len.saturating_sub(CAP);
            assert_eq!(stream.seen, len as u64);
            assert_eq!(stream.peak_retained, len.min(CAP));
            assert!(stream.tail().eq(input.bytes().skip(first)));
        }
    }
}

#[tokio::test(start_paused = true)]
async fn execution_deadline_minus_one_exact_and_plus_one() {
    let deadline = Duration::from_millis(100);
    let cancel = CancellationToken::new();
    for (exit_at, exits) in [(99, true), (100, false), (101, false)] {
        let start = Instant::now();
        let exit = sleep_until(start + Duration::from_millis(exit_at));
        let result = run_until(exit, start + deadline, &cancel).await;
        assert_eq!(
            exits,
            matches!(result, Trigger::Exited(())),
            "exit at {exit_at} ms"
        );
    }
}

#[tokio::test]
async fn zero_timeout_and_cancel_before_launch_have_no_child() {
    let root = tempfile::tempdir().unwrap();
    let budget = Budgets {
        execution: Duration::ZERO,
        ..DEFAULT
    };
    let cancel = CancellationToken::new();
    let report = run(
        shell(&root, ": > started"),
        budget,
        &cancel,
        Faults::default(),
    )
    .await;
    assert_eq!(report.outcome, Outcome::TimedOut);
    assert_eq!(report.steps, [Step::Timeout]);
    assert!(!root.path().join("started").exists());

    cancel.cancel();
    let report = run(
        shell(&root, ": > started"),
        budget,
        &cancel,
        Faults::default(),
    )
    .await;
    assert_eq!(report.outcome, Outcome::Cancelled);
    assert_eq!(report.steps, [Step::Cancellation]);
    assert!(!root.path().join("started").exists());
}

#[tokio::test]
async fn disabled_drain_skips_post_stop_wait() {
    let root = tempfile::tempdir().unwrap();
    let report = run(
        shell(&root, "printf out; printf err >&2"),
        Budgets {
            drain: None,
            ..DEFAULT
        },
        &CancellationToken::new(),
        Faults {
            hold_stdout_eof: true,
            ..Faults::default()
        },
    )
    .await;
    assert!(report.outcome.ok());
    assert_eq!(
        report.steps,
        [Step::Running, Step::ConfirmStop, Step::StopConfirmed]
    );
}

#[tokio::test]
async fn spawn_failure_and_nonzero_exit_are_distinct_non_success_results() {
    let root = tempfile::tempdir().unwrap();
    let command = fixture_command(&root.path().join("absent"), root.path());
    let failed = run(
        command,
        DEFAULT,
        &CancellationToken::new(),
        Faults::default(),
    )
    .await;
    assert_eq!(
        failed.outcome,
        Outcome::SpawnFailed(io::ErrorKind::NotFound)
    );
    assert!(!failed.outcome.ok());
    assert!(failed.steps.is_empty());

    let report = run_shell(&root, "printf problem >&2; exit 7", DEFAULT).await;
    assert!(matches!(report.outcome, Outcome::Exited(status) if status.code() == Some(7)));
    assert!(!report.outcome.ok());
    assert!(report.stderr.tail().eq(b"problem".iter().copied()));
}

#[tokio::test]
async fn flood_drains_both_pipes_and_keeps_only_their_tails() {
    let root = tempfile::tempdir().unwrap();
    let mut cmd = shell(
        &root,
        r#"
        i=0
        while [ "$i" -lt 8192 ]; do
            printf '%s' "$1"
            printf '%s' "$2" >&2
            i=$((i + 1))
        done
        printf 'stdout-tail'
        printf 'stderr-tail' >&2
    "#,
    );
    cmd.args(["a".repeat(CAP), "b".repeat(CAP)]);
    let start = Instant::now();
    let report = run(cmd, DEFAULT, &CancellationToken::new(), Faults::default()).await;
    let bytes = CAP as u64 * 8192;
    for (stream, data, marker) in [
        (&report.stdout, b'a', "stdout-tail"),
        (&report.stderr, b'b', "stderr-tail"),
    ] {
        assert_eq!(
            stream.peak_retained, CAP,
            "retained high-water must be capped per pipe"
        );
        assert_eq!(stream.seen, bytes + marker.len() as u64, "read through EOF");
        assert!(
            stream
                .tail()
                .eq(std::iter::repeat_n(data, CAP - marker.len()).chain(marker.bytes()))
        );
    }
    assert!(report.outcome.ok(), "{:?}", report.outcome);
    eprintln!(
        "flood: {} bytes across both pipes, {} bytes peak retained per pipe, elapsed {:?}",
        report.stdout.seen + report.stderr.seen,
        CAP,
        start.elapsed()
    );
}

#[tokio::test]
async fn hanging_child_times_out_and_exits_in_termination_grace() {
    let root = tempfile::tempdir().unwrap();
    let budget = Budgets {
        execution: EXECUTION,
        ..DEFAULT
    };
    let start = Instant::now();
    let report = run(
        owned_fixture_command(root.path(), "grace"),
        budget,
        &CancellationToken::new(),
        Faults::default(),
    )
    .await;
    let elapsed = start.elapsed();
    assert_eq!(
        report.outcome,
        Outcome::TimedOut,
        "missing execution timeout after {elapsed:?}"
    );
    assert!(
        elapsed >= budget.execution && elapsed < Duration::from_secs(2),
        "{elapsed:?}"
    );
    let leader = read_pid(&root.path().join("leader.pid")).await;
    assert_eq!(test_kill_process_group(leader), Err(Errno::SRCH));
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::Timeout,
            Step::Terminate,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain,
        ]
    );
    eprintln!("graceful timeout: elapsed {elapsed:?}");
}

#[tokio::test]
async fn grace_expiry_forces_the_owned_tree_to_stop_before_drain() {
    let root = tempfile::tempdir().unwrap();
    let budget = Budgets {
        execution: EXECUTION,
        ..DEFAULT
    };
    let start = Instant::now();
    let report = run(
        owned_fixture_command(root.path(), "tree"),
        budget,
        &CancellationToken::new(),
        Faults::default(),
    )
    .await;
    let elapsed = start.elapsed();
    let leader = read_pid(&root.path().join("leader.pid")).await;
    let leaf = read_pid(&root.path().join("leaf.pid")).await;
    assert_ne!(leader, leaf);
    assert_eq!(test_kill_process_group(leader), Err(Errno::SRCH));
    assert_eq!(report.outcome, Outcome::TimedOut, "{:?}", report.steps);
    assert!(
        elapsed >= budget.execution + budget.grace && elapsed < Duration::from_secs(2),
        "{elapsed:?}"
    );
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::Timeout,
            Step::Terminate,
            Step::GraceExpired,
            Step::ForceKill,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain,
        ]
    );
    eprintln!("forced tree timeout: elapsed {elapsed:?}");
}

#[tokio::test(start_paused = true)]
async fn zero_termination_grace_forces_stop_before_drain() {
    let root = tempfile::tempdir().unwrap();
    let budget = Budgets {
        execution: EXECUTION,
        grace: Duration::ZERO,
        ..DEFAULT
    };
    let cancel = CancellationToken::new();
    let exercise = run(
        owned_fixture_command(root.path(), "resist"),
        budget,
        &cancel,
        Faults::default(),
    );
    let ready = root.path().join("leader.pid");
    // Blocking I/O holds the paused clock until the owned fixture has installed its TERM
    // handler and published its PID. Resume before waiting on the real process lifecycle.
    let (report, leader) = tokio::join!(exercise, async {
        let leader = tokio::task::spawn_blocking(move || {
            let deadline = std::time::Instant::now() + Duration::from_secs(2);
            loop {
                if let Some(pid) = published_pid(&ready) {
                    return pid;
                }
                assert!(
                    std::time::Instant::now() < deadline,
                    "owned fixture publishes PID"
                );
                std::thread::sleep(Duration::from_millis(5));
            }
        })
        .await
        .expect("fixture readiness task");
        assert_eq!(getpgid(Some(leader)), Ok(leader));
        tokio::time::resume();
        leader
    });

    assert_eq!(report.outcome, Outcome::TimedOut);
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::Timeout,
            Step::Terminate,
            Step::GraceExpired,
            Step::ForceKill,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain,
        ]
    );
    assert_eq!(test_kill_process_group(leader), Err(Errno::SRCH));
}

#[tokio::test]
async fn missing_stop_evidence_takes_precedence_over_a_stalled_drain() {
    let root = tempfile::tempdir().unwrap();
    let budget = Budgets {
        execution: EXECUTION,
        confirmation: Duration::from_millis(100),
        ..DEFAULT
    };
    let start = Instant::now();
    let report = run(
        owned_fixture_command(root.path(), "resist"),
        budget,
        &CancellationToken::new(),
        Faults {
            withhold_force_signal: true,
            hold_stdout_eof: true,
            ..Faults::default()
        },
    )
    .await;
    let elapsed = start.elapsed();
    let leader = read_pid(&root.path().join("leader.pid")).await;
    timeout(Duration::from_secs(2), async {
        while test_kill_process_group(leader) != Err(Errno::SRCH) {
            sleep(Duration::from_millis(5)).await;
        }
    })
    .await
    .expect("out-of-band guard cleans up owned fixture");

    assert_eq!(report.outcome, Outcome::StopUnconfirmed);
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::Timeout,
            Step::Terminate,
            Step::GraceExpired,
            Step::ForceKill,
            Step::ConfirmStop,
        ]
    );
    assert!(elapsed >= budget.execution + budget.grace + budget.confirmation);
    assert!(elapsed < Duration::from_secs(2), "{elapsed:?}");
    eprintln!("unconfirmed stop before emergency fixture cleanup: elapsed {elapsed:?}");
}

#[tokio::test]
async fn drain_timeout_is_distinct_after_confirmed_stop() {
    let root = tempfile::tempdir().unwrap();
    let start = Instant::now();
    let report = run(
        shell(&root, "printf retained"),
        DEFAULT,
        &CancellationToken::new(),
        Faults {
            hold_stdout_eof: true,
            ..Faults::default()
        },
    )
    .await;
    let elapsed = start.elapsed();
    assert_eq!(report.outcome, Outcome::DrainTimedOut);
    assert!(report.stdout.tail().eq(b"retained".iter().copied()));
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain
        ]
    );
    assert!(
        elapsed >= DEFAULT.drain.unwrap() && elapsed < Duration::from_secs(1),
        "{elapsed:?}"
    );
    eprintln!("bounded drain: elapsed {elapsed:?}");
}

#[tokio::test]
async fn cancellation_in_drain_preserves_the_stop_evidence_and_buffers() {
    let root = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let draining = Notify::new();
    let exercise = run(
        shell(&root, "printf retained"),
        DEFAULT,
        &cancel,
        Faults {
            hold_stdout_eof: true,
            drain_started: Some(&draining),
            ..Faults::default()
        },
    );
    let (report, ()) = tokio::join!(exercise, async {
        timeout(Duration::from_secs(2), draining.notified())
            .await
            .expect("enter drain");
        cancel.cancel();
    });
    assert_eq!(report.outcome, Outcome::Cancelled);
    assert!(report.stdout.tail().eq(b"retained".iter().copied()));
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain
        ]
    );
}

#[tokio::test]
async fn cancellation_while_running_requires_a_confirmed_stop() {
    let root = tempfile::tempdir().unwrap();
    let cancel = CancellationToken::new();
    let exercise = run(
        owned_fixture_command(root.path(), "grace"),
        DEFAULT,
        &cancel,
        Faults::default(),
    );
    let (report, leader) = tokio::join!(exercise, async {
        let leader = read_pid(&root.path().join("leader.pid")).await;
        cancel.cancel();
        leader
    });
    assert_eq!(report.outcome, Outcome::Cancelled);
    assert_eq!(test_kill_process_group(leader), Err(Errno::SRCH));
    assert_eq!(
        report.steps,
        [
            Step::Running,
            Step::Cancellation,
            Step::Terminate,
            Step::ConfirmStop,
            Step::StopConfirmed,
            Step::Drain,
        ]
    );
}
