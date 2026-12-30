// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Red baseline (A-07): break one lifecycle behaviour in a disposable copy and show that the
//! new assertion fails because of the behaviour, not because of a compile or import error.
//!
//! The copy is a Git worktree of the delivery commit below a temporary directory. The
//! mutation is one exact text replacement that must apply exactly once; the case then runs
//! against the copy and must fail with the behavioural assertion, and pass again after the
//! original text is restored. Assertions, cases and skip conditions never change. The worktree
//! is removed when the run ends, whether it passed or not.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::e2e::Options;

/// The mutations of the red baseline.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mutant {
    /// `signal_tree` signals only the direct child, so a pipe-holding grandchild survives.
    ReclaimTree,
    /// `main` skips `drop(lease)`, so a clean shutdown leaves the lease file behind.
    LeaseDrop,
}

impl Mutant {
    /// Every mutant, with its id.
    pub const ALL: [(&'static str, Mutant); 2] = [
        ("reclaim-tree", Mutant::ReclaimTree),
        ("lease-drop", Mutant::LeaseDrop),
    ];

    /// The mutant named `id`.
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL
            .iter()
            .find(|(name, _)| *name == id)
            .map(|(_, mutant)| *mutant)
    }

    /// The id of this mutant.
    pub fn id(self) -> &'static str {
        Self::ALL
            .iter()
            .find(|(_, mutant)| *mutant == self)
            .map(|(name, _)| *name)
            .unwrap_or("unknown")
    }

    /// The file the mutation changes.
    fn file(self) -> &'static str {
        match self {
            Mutant::ReclaimTree => "src/adapters/engines/acp/process.rs",
            Mutant::LeaseDrop => "src/main.rs",
        }
    }

    /// The exact text the mutation replaces, and its replacement.
    fn replacement(self) -> (&'static str, &'static str) {
        match self {
            Mutant::ReclaimTree => (
                "let _ = rustix::process::kill_process_group(pid, signal);",
                "let _ = rustix::process::kill_process(pid, signal);",
            ),
            Mutant::LeaseDrop => ("    drop(lease);", "    std::mem::forget(lease);"),
        }
    }

    /// The case whose assertion must fail under the mutation, and the message it must fail
    /// with: a behavioural assertion, never a build or fixture error.
    fn expectation(self) -> (&'static str, &'static str) {
        match self {
            Mutant::ReclaimTree => (
                "run-turn-hold-pipes",
                "a process of the fake ACP executable survived the binary",
            ),
            Mutant::LeaseDrop => (
                "service-start-stop",
                "the data-directory lease was not released on shutdown",
            ),
        }
    }
}

/// The outcome of one red run.
pub struct Report {
    /// Evidence lines: the mutation, the failing output before, the passing output after.
    pub evidence: Vec<String>,
    /// Whether the mutant was detected and the restore passed.
    pub passed: bool,
}

/// Runs the red baseline for `mutant`.
pub fn run(options: &Options, mutant: Mutant) -> Result<Report, String> {
    let workspace = options.workspace.clone();
    let head = git(&workspace, &["rev-parse", "HEAD"])?;
    let dirty = !git(&workspace, &["status", "--porcelain"])?
        .trim()
        .is_empty();
    let root = tempfile::TempDir::new().map_err(|error| error.to_string())?;
    let copy = root.path().join("copy");
    git(
        &workspace,
        &[
            "worktree",
            "add",
            "--detach",
            &copy.display().to_string(),
            head.trim(),
        ],
    )?;
    // Every path below ends with the worktree removed, also when a step fails.
    let result = mutate_and_run(options, mutant, &copy, &head, dirty);
    let _ = git(
        &workspace,
        &["worktree", "remove", "--force", &copy.display().to_string()],
    );
    let _ = git(&workspace, &["worktree", "prune"]);
    result
}

/// Applies the mutation, runs the case (it must fail), restores the text and runs the case
/// again (it must pass).
fn mutate_and_run(
    options: &Options,
    mutant: Mutant,
    copy: &Path,
    head: &str,
    dirty: bool,
) -> Result<Report, String> {
    let path = copy.join(mutant.file());
    let original = std::fs::read_to_string(&path).map_err(|error| error.to_string())?;
    let (from, to) = mutant.replacement();
    let occurrences = original.matches(from).count();
    if occurrences != 1 {
        return Err(format!(
            "mutation `{}` did not apply: `{from}` occurs {occurrences} time(s) in {}",
            mutant.id(),
            mutant.file()
        ));
    }
    let (case, expected) = mutant.expectation();
    let mut mutated = options.clone();
    mutated.workspace = copy.to_path_buf();
    mutated.case = Some(case.to_string());
    // The copy builds into a target directory of its own, removed with the temporary root:
    // the mutated binary never lands in the invoking session's cache.
    let target = copy.parent().unwrap_or(copy).join("target");
    mutated.target_dir = Some(target);

    std::fs::write(&path, original.replace(from, to)).map_err(|error| error.to_string())?;
    let before = run_case(&mutated);
    let failed_behaviourally = before.status == Some(1)
        && before.stdout.contains(expected)
        && !before.stdout.contains("cargo build failed")
        && !before
            .stdout
            .contains("the executable could not be started");

    std::fs::write(&path, &original).map_err(|error| error.to_string())?;
    let after = run_case(&mutated);
    let passed_after = after.status == Some(0) && after.stdout.contains("PASS");

    Ok(Report {
        evidence: vec![
            format!(
                "worktree of {head}{}; mutation `{}` in {}",
                if dirty {
                    " (the working tree has uncommitted changes, which the copy does not contain)"
                } else {
                    ""
                },
                mutant.id(),
                mutant.file()
            ),
            format!(
                "case `{case}` under the mutation: exit {:?}; {}",
                before.status,
                summarize(&before.stdout)
            ),
            format!(
                "case `{case}` after the restore: exit {:?}; {}",
                after.status,
                summarize(&after.stdout)
            ),
        ],
        passed: failed_behaviourally && passed_after,
    })
}

/// The output of one runner invocation.
struct Run {
    status: Option<i32>,
    stdout: String,
}

/// Runs this executable's `run` subcommand against `options` and captures its output.
fn run_case(options: &Options) -> Run {
    let executable = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("octog-e2e"));
    let mut command = Command::new(executable);
    command.args([
        "run",
        "--workspace",
        &options.workspace.display().to_string(),
    ]);
    if let Some(case) = &options.case {
        command.args(["--case", case]);
    }
    if let Some(timeout) = options.explicit_timeout {
        command.args(["--timeout", &timeout.as_secs().to_string()]);
    }
    if let Some(target) = &options.target_dir {
        command.env("CARGO_TARGET_DIR", target);
    }
    let output = command.output().expect("the end-to-end runner runs itself");
    Run {
        status: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
    }
}

/// The lines of a runner output that carry a result.
fn summarize(output: &str) -> String {
    let lines: Vec<&str> = output
        .lines()
        .filter(|line| line.contains("FAIL") || line.contains("PASS") || line.contains("error:"))
        .collect();
    if lines.is_empty() {
        return format!("no result line; output: {output}");
    }
    lines.join(" | ")
}

/// Runs one `git` command in `dir` and returns its standard output.
fn git(dir: &Path, args: &[&str]) -> Result<String, String> {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .output()
        .map_err(|error| format!("git {} could not be started: {error}", args.join(" ")))?;
    if !output.status.success() {
        return Err(format!(
            "git {} failed: {}",
            args.join(" "),
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    Ok(String::from_utf8_lossy(&output.stdout).to_string())
}
