// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! The isolated root of one case and the process control around the real binary.
//!
//! Every case owns one temporary root with `data/`, `home/`, `profile/`, `reports/` and `tmp/`.
//! The binary is started with a cleared environment and an explicit allowlist: the data
//! directory, the home directory (set, never read, so TI-1 holds), a loopback bind address, the
//! settings file and, for the run path, the fake bridge fixtures. Nothing is derived from the
//! developer's home directory. After the binary exits, the case asserts that no process of the
//! fake ACP executable survived and that the home directory holds no octog data directory.

use std::collections::BTreeMap;
use std::io::{Read, Write};
use std::net::TcpStream;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

use tempfile::TempDir;

use crate::e2e::E2eError;

/// How long a residual-process check waits for the kernel to reap a dead pid.
const REAP_GRACE: Duration = Duration::from_secs(5);
/// How long [`Launched::finish`] waits for the output pipes to reach EOF after the process
/// ended. A descendant that still holds a pipe open cannot block the runner longer than this.
const DRAIN_LIMIT: Duration = Duration::from_secs(5);
/// Interval between two polls of a running process.
const POLL: Duration = Duration::from_millis(50);
/// Directories below the home directory that would mean the binary fell back to the
/// developer's default data location instead of the isolated one.
const FORBIDDEN_HOME_ENTRIES: [&str; 4] = [".octog", ".claude", ".codex", ".npm"];

/// One case root: the temporary directory and its fixed layout.
#[derive(Debug)]
pub struct CaseRoot {
    _dir: TempDir,
    /// `data/`: the binary's `OCTOG_DATA_DIR`.
    pub data: PathBuf,
    /// `home/`: the binary's `HOME` / `USERPROFILE`, set but never read by the runner.
    pub home: PathBuf,
    /// `profile/`: reserved for agent profiles the runner itself may stage.
    pub profile: PathBuf,
    /// `reports/`: captured outputs of the case, deleted with the root.
    pub reports: PathBuf,
    /// `tmp/`: the binary's temporary directory (`TMPDIR`), so isolated profiles never leave
    /// the root.
    pub tmp: PathBuf,
}

impl CaseRoot {
    /// Creates a fresh root for the case named `case_id`.
    pub fn new(case_id: &str) -> Result<Self, E2eError> {
        let dir = tempfile::Builder::new()
            .prefix(&format!("octog-e2e-{case_id}-"))
            .tempdir()
            .map_err(|error| {
                E2eError::new(
                    case_id,
                    "temporary root could not be created",
                    &error.to_string(),
                )
            })?;
        let child = |name: &str| dir.path().join(name);
        for name in ["data", "home", "profile", "reports", "tmp"] {
            std::fs::create_dir_all(child(name)).map_err(|error| {
                E2eError::new(
                    case_id,
                    "root layout could not be created",
                    &error.to_string(),
                )
            })?;
        }
        Ok(Self {
            data: child("data"),
            home: child("home"),
            profile: child("profile"),
            reports: child("reports"),
            tmp: child("tmp"),
            _dir: dir,
        })
    }

    /// The root directory itself.
    pub fn path(&self) -> &Path {
        self._dir.path()
    }

    /// The cleared-and-allowlisted environment of the binary for this root.
    ///
    /// `settings` names the settings file the binary loads, if the case has one; `extra` adds
    /// or overrides variables for one case. Only the variables listed here reach the binary.
    pub fn environment(
        &self,
        settings: Option<&Path>,
        extra: &[(&str, &str)],
    ) -> BTreeMap<String, String> {
        let path = self.path();
        let mut env = BTreeMap::new();
        let mut set = |name: &str, value: &str| {
            env.insert(name.to_string(), value.to_string());
        };
        // The shims of the fake bridge come first; the platform tools stay reachable.
        let mut search_path = vec![path.join("bin")];
        search_path.extend(std::env::split_paths("/usr/bin:/bin"));
        set(
            "PATH",
            &std::env::join_paths(search_path)
                .map(|value| value.to_string_lossy().into_owned())
                .unwrap_or_default(),
        );
        // TI-1: the home directory is set for the binary and never read by the runner.
        set("HOME", &self.home.display().to_string());
        set("USERPROFILE", &self.home.display().to_string());
        set(
            "APPDATA",
            &self.home.join("AppData/Roaming").display().to_string(),
        );
        set(
            "LOCALAPPDATA",
            &self.home.join("AppData/Local").display().to_string(),
        );
        set("TEMP", &self.tmp.display().to_string());
        set("TMP", &self.tmp.display().to_string());
        set("TMPDIR", &self.tmp.display().to_string());
        set("OCTOG_DATA_DIR", &self.data.display().to_string());
        if let Some(settings) = settings {
            set("OCTOG_SIGNAL_SOURCES_FILE", &settings.display().to_string());
        }
        for (name, value) in extra {
            set(name, value);
        }
        env
    }

    /// Asserts that the home directory holds no octog or agent data directory: an abnormal
    /// exit must not fall back to the developer's default locations.
    pub fn assert_home_clean(&self) -> Result<(), E2eError> {
        for name in FORBIDDEN_HOME_ENTRIES {
            if self.home.join(name).exists() {
                return Err(E2eError::new(
                    "home",
                    "data directory under the home directory",
                    &format!("`{name}` exists below the isolated home directory"),
                ));
            }
        }
        Ok(())
    }
}

/// The output of one process, shared with its drain threads.
///
/// A drain thread writes its text once, when it reached EOF, and marks the pipe as done. Until
/// then the captured text is empty, as before.
#[derive(Debug, Default)]
struct Output {
    /// Drained text of standard output and standard error.
    text: [String; 2],
    /// Whether the drain thread of each pipe reached EOF.
    done: [bool; 2],
}

/// Index of the standard output pipe in [`Output`].
const STDOUT: usize = 0;
/// Index of the standard error pipe in [`Output`].
const STDERR: usize = 1;

/// A running process of the real binary (or of the fake ACP executable) started by a case.
///
/// Standard output and error are drained from the moment the process starts, so a process that
/// writes more than one pipe buffer never blocks on a reader that waits for its exit.
#[derive(Debug)]
pub struct Launched {
    child: Child,
    /// Process id.
    pub pid: u32,
    output: Arc<(Mutex<Output>, Condvar)>,
    /// The drain threads, standard output first.
    threads: [Option<JoinHandle<()>>; 2],
}

impl Launched {
    /// Starts `executable` with `args`, the cleared environment `env` and the working
    /// directory `cwd`, in its own process group so a whole tree can be reclaimed.
    pub fn start(
        executable: &Path,
        args: &[&str],
        env: &BTreeMap<String, String>,
        cwd: &Path,
    ) -> Result<Self, E2eError> {
        let mut command = Command::new(executable);
        command
            .args(args)
            .env_clear()
            .envs(env)
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            command.process_group(0);
        }
        let mut child = command.spawn().map_err(|error| {
            E2eError::new(
                "launch",
                "the executable could not be started",
                &format!("{}: {error}", executable.display()),
            )
        })?;
        let output = Arc::new((Mutex::new(Output::default()), Condvar::new()));
        let threads = [
            drain(child.stdout.take(), &output, STDOUT),
            drain(child.stderr.take(), &output, STDERR),
        ];
        Ok(Self {
            pid: child.id(),
            child,
            output,
            threads,
        })
    }

    /// The output captured so far: the drained text of a pipe, empty until it reached EOF.
    pub fn captured(&self) -> (String, String) {
        let (lock, _) = &*self.output;
        let output = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        (output.text[STDOUT].clone(), output.text[STDERR].clone())
    }

    /// The exit status if the process already ended, otherwise `None`.
    pub fn try_exit(&mut self) -> Option<ExitStatus> {
        self.child.try_wait().ok().flatten()
    }

    /// Waits up to `limit` for the process to end and returns its status, or `None` when it
    /// is still running when the limit passes.
    pub fn wait_timeout(&mut self, limit: Duration) -> Option<ExitStatus> {
        let started = Instant::now();
        loop {
            if let Some(status) = self.try_exit() {
                return Some(status);
            }
            if started.elapsed() >= limit {
                return None;
            }
            std::thread::sleep(POLL);
        }
    }

    /// Sends one signal to the process (`INT`, `TERM` or `KILL`) through the platform `kill`.
    pub fn signal(&self, signal: &str) -> Result<(), E2eError> {
        let status = Command::new("kill")
            .args([format!("-{signal}"), self.pid.to_string()])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map_err(|error| {
                E2eError::new(
                    "signal",
                    "the platform `kill` could not be run",
                    &error.to_string(),
                )
            })?;
        if status.success() {
            Ok(())
        } else {
            Err(E2eError::new(
                "signal",
                "the signal was not delivered",
                &format!("kill -{signal} {} failed", self.pid),
            ))
        }
    }

    /// Waits for the process to end (up to `REAP_GRACE`), reaps it and returns its status and
    /// captured output. A process that is still running then is killed first.
    ///
    /// The output is read only after both drain threads reached EOF, so a pipe that is still
    /// being read when the process exits cannot truncate the captured text. That wait is
    /// bounded by `DRAIN_LIMIT`: a descendant that keeps a pipe open holds no claim on the
    /// runner, and the output read then is what was drained up to that moment.
    pub fn finish(mut self) -> Result<Captured, E2eError> {
        let status = self
            .wait_timeout(REAP_GRACE)
            .or_else(|| {
                let _ = self.child.kill();
                self.wait_timeout(REAP_GRACE)
            })
            .ok_or_else(|| {
                E2eError::new(
                    "reap",
                    "the process could not be reaped",
                    &format!("pid {} stayed alive after SIGKILL", self.pid),
                )
            })?;
        self.wait_drained(DRAIN_LIMIT);
        let (stdout, stderr) = self.captured();
        Ok(Captured {
            status,
            stdout,
            stderr,
        })
    }

    /// Waits up to `limit` for both drain threads to reach EOF and joins them when they did.
    ///
    /// A thread is joined only after it marked its pipe done, which is its last step before it
    /// ends, so the join itself cannot block. Threads still reading when the limit passes are
    /// left detached: they end as soon as the pipe closes, and nothing waits on them.
    fn wait_drained(&mut self, limit: Duration) {
        let deadline = Instant::now() + limit;
        let (lock, drained) = &*self.output;
        let mut output = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        while !(output.done[STDOUT] && output.done[STDERR]) {
            let remaining = deadline.saturating_duration_since(Instant::now());
            if remaining.is_zero() {
                return;
            }
            output = drained
                .wait_timeout(output, remaining)
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .0;
        }
        for thread in std::mem::take(&mut self.threads).into_iter().flatten() {
            let _ = thread.join();
        }
    }
}

/// Drains one pipe into the shared output until EOF, then marks the pipe done and wakes
/// [`Launched::wait_drained`]. Returns the thread, or `None` when there was no pipe.
fn drain<R: Read + Send + 'static>(
    pipe: Option<R>,
    output: &Arc<(Mutex<Output>, Condvar)>,
    pipe_index: usize,
) -> Option<JoinHandle<()>> {
    let output = Arc::clone(output);
    let mut pipe = pipe?;
    Some(std::thread::spawn(move || {
        let mut buffer = String::new();
        let _ = pipe.read_to_string(&mut buffer);
        let (lock, drained) = &*output;
        {
            let mut output = lock.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
            output.text[pipe_index] = buffer;
            output.done[pipe_index] = true;
        }
        drained.notify_all();
    }))
}

impl Drop for Launched {
    fn drop(&mut self) {
        // A failed assertion must not leave the binary running.
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// The exit status and the captured output of one process.
#[derive(Debug)]
pub struct Captured {
    /// How the process ended.
    pub status: ExitStatus,
    /// Standard output.
    pub stdout: String,
    /// Standard error.
    pub stderr: String,
}

impl Captured {
    /// The code described the way a report shows it: a code, or the signal that ended it.
    pub fn outcome(&self) -> String {
        match signal_number(&self.status) {
            Some(signal) => format!("signal {signal}"),
            None => format!("exit {}", self.status.code().unwrap_or(i32::MAX)),
        }
    }

    /// The signal that ended the process, or `None` when it exited normally.
    pub fn signal(&self) -> Option<i32> {
        signal_number(&self.status)
    }
}

/// The signal that ended `status`, or `None` when it exited normally.
#[cfg(unix)]
fn signal_number(status: &ExitStatus) -> Option<i32> {
    use std::os::unix::process::ExitStatusExt;
    status.signal()
}

/// The signal that ended `status`; there is none on this platform.
#[cfg(not(unix))]
fn signal_number(_status: &ExitStatus) -> Option<i32> {
    None
}

/// Whether `pid` still names a live process (the platform `kill -0` probe).
pub fn pid_alive(pid: u32) -> bool {
    Command::new("kill")
        .args(["-0", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .map(|status| status.success())
        .unwrap_or(false)
}

/// Kills `pid` with SIGKILL, best effort, so a failed assertion leaves nothing behind.
pub fn kill_pid(pid: u32) {
    let _ = Command::new("kill")
        .args(["-KILL", &pid.to_string()])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Waits for every pid in `pids` to be gone and returns the ones still alive.
pub fn residual_pids(pids: &[u32]) -> Vec<u32> {
    let started = Instant::now();
    loop {
        let alive: Vec<u32> = pids.iter().copied().filter(|pid| pid_alive(*pid)).collect();
        if alive.is_empty() || started.elapsed() >= REAP_GRACE {
            return alive;
        }
        std::thread::sleep(POLL);
    }
}

/// A loopback port that was free a moment ago.
pub fn free_port() -> Result<u16, E2eError> {
    let listener = std::net::TcpListener::bind("127.0.0.1:0")
        .map_err(|error| E2eError::new("port", "no loopback port", &error.to_string()))?;
    let port = listener
        .local_addr()
        .map_err(|error| E2eError::new("port", "no loopback address", &error.to_string()))?
        .port();
    // Keep the listener until the function returns so the port is not handed out twice.
    drop(listener);
    Ok(port)
}

/// One HTTP/1.1 `GET` on the loopback interface without a proxy: the status code and body.
pub fn http_get(port: u16, path: &str) -> Option<(u16, String)> {
    let mut stream = TcpStream::connect(("127.0.0.1", port)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(5))).ok()?;
    write!(
        stream,
        "GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    )
    .ok()?;
    let mut response = Vec::new();
    stream.read_to_end(&mut response).ok()?;
    let text = String::from_utf8_lossy(&response);
    let mut parts = text.splitn(3, "\r\n\r\n");
    let head = parts.next()?;
    let code = head
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .parse::<u16>()
        .ok()?;
    let body = parts.next().unwrap_or("").to_string();
    Some((code, body))
}

/// Polls `/healthz` until it answers `200` and returns its body, or `None` when the process
/// exits first or `limit` passes.
pub fn wait_healthy(port: u16, process: &mut Launched, limit: Duration) -> Option<String> {
    let started = Instant::now();
    loop {
        if process.try_exit().is_some() {
            return None;
        }
        if let Some((200, body)) = http_get(port, "/healthz") {
            return Some(body);
        }
        if started.elapsed() >= limit {
            return None;
        }
        std::thread::sleep(POLL);
    }
}
