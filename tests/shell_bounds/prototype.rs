// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Isolated Unix process-group prototype for the owned fixtures in this test target.

use std::future::{Future, pending};
use std::io;
use std::path::Path;
use std::process::{ExitStatus, Stdio};
use std::time::Duration;

use rustix::io::Errno;
use rustix::process::{Pid, Signal, kill_process_group, test_kill_process_group};
use tokio::io::{AsyncRead, AsyncReadExt};
use tokio::process::{Child, Command};
use tokio::sync::Notify;
use tokio::time::{Instant, sleep, sleep_until, timeout};
use tokio_util::sync::CancellationToken;

pub(super) const CAP: usize = 8 * 1024;

#[derive(Debug)]
pub(super) struct Capture {
    // The ring is allocated once. Even the retained tail is read as two borrowed slices.
    ring: Box<[u8; CAP]>,
    pub(super) seen: u64,
    pub(super) peak_retained: usize,
    next: usize,
}

impl Capture {
    fn new() -> Self {
        Self {
            ring: Box::new([0; CAP]),
            seen: 0,
            peak_retained: 0,
            next: 0,
        }
    }

    fn push(&mut self, bytes: &[u8]) {
        self.seen = self.seen.saturating_add(bytes.len() as u64);
        self.peak_retained = (self.peak_retained + bytes.len()).min(CAP);
        let first = (CAP - self.next).min(bytes.len());
        self.ring[self.next..self.next + first].copy_from_slice(&bytes[..first]);
        self.ring[..bytes.len() - first].copy_from_slice(&bytes[first..]);
        self.next = (self.next + bytes.len()) % CAP;
    }

    pub(super) fn tail(&self) -> impl Iterator<Item = u8> + '_ {
        let start = (self.next + CAP - self.peak_retained) % CAP;
        self.ring
            .iter()
            .cycle()
            .skip(start)
            .take(self.peak_retained)
            .copied()
    }
}

#[derive(Clone, Copy)]
pub(super) struct Budgets {
    pub(super) execution: Duration,
    pub(super) grace: Duration,
    pub(super) confirmation: Duration,
    // None skips the post-stop drain. The live pumps still run before the stop is confirmed.
    pub(super) drain: Option<Duration>,
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Outcome {
    Exited(ExitStatus),
    SpawnFailed(io::ErrorKind),
    TimedOut,
    Cancelled,
    StopUnconfirmed,
    DrainTimedOut,
    ReadFailed(io::ErrorKind),
}

impl Outcome {
    pub(super) fn ok(&self) -> bool {
        matches!(self, Self::Exited(status) if status.success())
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Step {
    Running,
    Timeout,
    Cancellation,
    Terminate,
    GraceExpired,
    ForceKill,
    ConfirmStop,
    StopConfirmed,
    Drain,
}

#[derive(Debug)]
pub(super) struct Report {
    pub(super) outcome: Outcome,
    pub(super) stdout: Capture,
    pub(super) stderr: Capture,
    pub(super) steps: Vec<Step>,
}

#[derive(Default)]
pub(super) struct Faults<'a> {
    pub(super) withhold_force_signal: bool,
    pub(super) hold_stdout_eof: bool,
    pub(super) drain_started: Option<&'a Notify>,
}

struct OwnedGroup {
    child: Child,
    group: Pid,
}

impl OwnedGroup {
    fn signal(&self, signal: Signal) {
        // The private group was created at spawn. Signal only while its leader's unreaped
        // PID still belongs to this handle. Success here is never used as stop evidence.
        if self.child.id().is_some() {
            let _ = kill_process_group(self.group, signal);
        }
    }

    async fn stop(
        &mut self,
        deadline: Instant,
        budgets: Budgets,
        cancel: &CancellationToken,
        faults: &Faults<'_>,
        steps: &mut Vec<Step>,
    ) -> Outcome {
        let (outcome, reaped) = match run_until(self.child.wait(), deadline, cancel).await {
            Trigger::Exited(Ok(status)) => (Outcome::Exited(status), true),
            Trigger::Exited(Err(_)) => (Outcome::StopUnconfirmed, false),
            trigger => {
                let outcome = if matches!(trigger, Trigger::Timeout) {
                    steps.push(Step::Timeout);
                    Outcome::TimedOut
                } else {
                    steps.push(Step::Cancellation);
                    Outcome::Cancelled
                };
                steps.push(Step::Terminate);
                self.signal(Signal::TERM);
                let reaped = match timeout(budgets.grace, self.child.wait()).await {
                    Ok(Ok(_)) => true,
                    Ok(Err(_)) => return Outcome::StopUnconfirmed,
                    Err(_) => {
                        steps.push(Step::GraceExpired);
                        steps.push(Step::ForceKill);
                        if !faults.withhold_force_signal {
                            self.signal(Signal::KILL);
                        }
                        false
                    }
                };
                (outcome, reaped)
            }
        };
        steps.push(Step::ConfirmStop);
        let confirmation = timeout(budgets.confirmation, async {
            if !reaped && self.child.wait().await.is_err() {
                return false;
            }
            // Continue only when the group no longer exists after reaping its leader.
            // An existing group, EPERM, or EOF on the pipes is insufficient evidence.
            loop {
                match test_kill_process_group(self.group) {
                    Err(Errno::SRCH) => return true,
                    Ok(()) => sleep(Duration::from_millis(5)).await,
                    Err(_) => return false,
                }
            }
        })
        .await;
        if matches!(confirmation, Ok(true)) && outcome != Outcome::StopUnconfirmed {
            steps.push(Step::StopConfirmed);
            outcome
        } else {
            Outcome::StopUnconfirmed
        }
    }
}

impl Drop for OwnedGroup {
    fn drop(&mut self) {
        // Emergency fixture cleanup if the owning future is dropped or evidence is missing.
        // This cannot promote an outcome. Fixtures also have a finite self-exit deadline.
        self.signal(Signal::KILL);
    }
}

pub(super) enum Trigger<T> {
    Exited(T),
    Timeout,
    Cancelled,
}

pub(super) async fn run_until<T>(
    exit: impl Future<Output = T>,
    deadline: Instant,
    cancel: &CancellationToken,
) -> Trigger<T> {
    tokio::select! {
        biased;
        _ = cancel.cancelled() => Trigger::Cancelled,
        _ = sleep_until(deadline) => Trigger::Timeout,
        result = exit => Trigger::Exited(result),
    }
}

async fn pump(
    mut pipe: impl AsyncRead + Unpin,
    capture: &mut Capture,
    hold_eof: bool,
) -> io::Result<()> {
    let mut scratch = [0; CAP];
    loop {
        let read = pipe.read(&mut scratch).await?;
        if read == 0 {
            if hold_eof {
                pending::<()>().await;
            }
            return Ok(());
        }
        capture.push(&scratch[..read]);
    }
}

pub(super) fn fixture_command(executable: &Path, root: &Path) -> Command {
    let mut command = Command::new(executable);
    // The Unix fixture allowlist is empty by default. A test can explicitly supply its
    // synthetic mode via OCTOG_SHELL_FIXTURE. No shell profile or caller environment is read.
    command.env_clear().current_dir(root).stdin(Stdio::null());
    command
}

pub(super) async fn run(
    mut command: Command,
    budgets: Budgets,
    cancel: &CancellationToken,
    faults: Faults<'_>,
) -> Report {
    let mut report = Report {
        outcome: Outcome::Cancelled,
        stdout: Capture::new(),
        stderr: Capture::new(),
        steps: Vec::new(),
    };
    if cancel.is_cancelled() {
        report.steps.push(Step::Cancellation);
        return report;
    }
    if budgets.execution.is_zero() {
        report.steps.push(Step::Timeout);
        report.outcome = Outcome::TimedOut;
        return report;
    }

    let started = Instant::now();
    command
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true)
        .process_group(0);
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => {
            report.outcome = Outcome::SpawnFailed(error.kind());
            return report;
        }
    };

    let stdout = child.stdout.take().expect("piped stdout");
    let stderr = child.stderr.take().expect("piped stderr");
    let group = Pid::from_raw(i32::try_from(child.id().expect("owned leader")).expect("Unix pid"))
        .expect("positive leader pid");
    let mut owned = OwnedGroup { child, group };
    report.steps.push(Step::Running);

    // Keep the pumps alive during execution and termination. They borrow the captures so
    // abandoning a read drops its pipe and leaves the bytes collected so far available.
    report.outcome = {
        let mut pipes = std::pin::pin!(async {
            tokio::join!(
                pump(stdout, &mut report.stdout, faults.hold_stdout_eof),
                pump(stderr, &mut report.stderr, false),
            )
        });
        let (outcome, drained) = {
            let mut stop = std::pin::pin!(owned.stop(
                started + budgets.execution,
                budgets,
                cancel,
                &faults,
                &mut report.steps,
            ));
            tokio::select! {
                biased;
                outcome = &mut stop => (outcome, None),
                results = &mut pipes => (stop.await, Some(results)),
            }
        };
        if let Some(budget) = budgets.drain
            && outcome != Outcome::StopUnconfirmed
        {
            report.steps.push(Step::Drain);
            if let Some(started) = faults.drain_started {
                started.notify_one();
            }
            finish_drain(outcome, drained, pipes, budget, cancel).await
        } else {
            outcome
        }
    };
    report
}

async fn finish_drain(
    outcome: Outcome,
    drained: Option<(io::Result<()>, io::Result<()>)>,
    pipes: impl Future<Output = (io::Result<()>, io::Result<()>)>,
    budget: Duration,
    cancel: &CancellationToken,
) -> Outcome {
    let results = match drained {
        Some(result) => result,
        None => tokio::select! {
            biased;
            _ = cancel.cancelled(), if outcome != Outcome::Cancelled => return Outcome::Cancelled,
            _ = sleep(budget) => return Outcome::DrainTimedOut,
            result = pipes => result,
        },
    };
    match results.0.and(results.1) {
        Ok(()) => outcome,
        Err(error) => Outcome::ReadFailed(error.kind()),
    }
}
