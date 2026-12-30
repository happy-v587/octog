// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Isolation self-check of the end-to-end target.
//!
//! `octog-test-isolation` scans `tests/` and `crates/*/tests/` only (spec §3.3 TI-1 / TI-2),
//! so the sources of this target under `tools/octog-eval/src/` are outside that gate. The
//! self-check copies them into a disposable root below `tests/` and runs the existing checker
//! on it: the copy must pass. A second copy adds one deliberately violating file, and the
//! checker must report that file, which proves the scan really covered the copy.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::e2e::E2eError;

/// The source files of the target, relative to the tool crate directory.
const SOURCES: &[&str] = &[
    "src/e2e/mod.rs",
    "src/e2e/build.rs",
    "src/e2e/sandbox.rs",
    "src/e2e/admission.rs",
    "src/e2e/fixtures.rs",
    "src/e2e/isolation_check.rs",
    "src/e2e/red.rs",
    "src/e2e/cases/mod.rs",
    "src/e2e/cases/service.rs",
    "src/e2e/cases/run_path.rs",
    "src/bin/octog-e2e.rs",
    "src/bin/fake_acp.rs",
];

/// A file that violates TI-1: it reads the developer's home directory from the environment.
const VIOLATION: &str = "fn violation() -> std::path::PathBuf {\n    let home = std::env::var(\"HOME\").unwrap();\n    std::path::PathBuf::from(home)\n}\n";

/// Outcome of the self-check.
pub struct Report {
    /// Evidence lines.
    pub evidence: Vec<String>,
    /// Whether both scans behaved as required.
    pub passed: bool,
}

/// Runs the self-check for the tool crate at `crate_dir`, building the checker from
/// `workspace`.
pub fn run(workspace: &Path, crate_dir: &Path) -> Result<Report, E2eError> {
    let root = TempDir::new()
        .map_err(|error| E2eError::new("isolation", "temporary root", &error.to_string()))?;
    let clean = root.path().join("clean");
    let violating = root.path().join("violating");
    copy_sources(crate_dir, &clean)?;
    copy_sources(crate_dir, &violating)?;
    std::fs::write(violating.join("tests/e2e/violation.rs"), VIOLATION)
        .map_err(|error| E2eError::new("isolation", "violation sample", &error.to_string()))?;

    let clean_scan = scan(workspace, &clean)?;
    let violating_scan = scan(workspace, &violating)?;
    let passed = clean_scan.status == Some(0)
        && violating_scan.status == Some(1)
        && violating_scan.stderr.contains("tests/e2e/violation.rs")
        && violating_scan.stderr.contains("TI-1");
    Ok(Report {
        evidence: vec![
            format!("{} source file(s) copied below tests/e2e", SOURCES.len()),
            format!("clean copy: {}", clean_scan.describe),
            format!("violating copy: {}", violating_scan.describe),
        ],
        passed,
    })
}

/// The outcome of one checker run.
struct Scan {
    status: Option<i32>,
    stderr: String,
    describe: String,
}

/// Runs `octog-test-isolation --root <dir>` built from `workspace`.
fn scan(workspace: &Path, dir: &Path) -> Result<Scan, E2eError> {
    let output = Command::new("cargo")
        .args([
            "run",
            "--locked",
            "--quiet",
            "-p",
            "octog-archcheck",
            "--bin",
            "octog-test-isolation",
            "--",
            "--root",
        ])
        .arg(dir)
        .current_dir(workspace)
        .output()
        .map_err(|error| {
            E2eError::new(
                "isolation",
                "cargo could not be started",
                &error.to_string(),
            )
        })?;
    let stdout = String::from_utf8_lossy(&output.stdout).trim().to_string();
    let stderr = String::from_utf8_lossy(&output.stderr).trim().to_string();
    Ok(Scan {
        status: output.status.code(),
        stderr: stderr.clone(),
        describe: format!(
            "exit {}; {} {}",
            output.status.code().unwrap_or(-1),
            truncate(&stdout),
            truncate(&stderr)
        ),
    })
}

/// Copies every source file of the target below `<dest>/tests/e2e/`, keeping its relative path.
fn copy_sources(crate_dir: &Path, dest: &Path) -> Result<(), E2eError> {
    for source in SOURCES {
        let from = crate_dir.join(source);
        let to = dest.join("tests/e2e").join(source);
        if let Some(parent) = to.parent() {
            std::fs::create_dir_all(parent)
                .map_err(|error| E2eError::new("isolation", "copy", &error.to_string()))?;
        }
        std::fs::copy(&from, &to).map_err(|error| {
            E2eError::new("isolation", "copy", &format!("{}: {error}", from.display()))
        })?;
    }
    Ok(())
}

/// Bounds a captured output for an evidence line.
fn truncate(text: &str) -> String {
    const LIMIT: usize = 400;
    let text = text.trim();
    if text.len() <= LIMIT {
        return text.to_string();
    }
    let mut end = LIMIT;
    while !text.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}...", &text[..end])
}

/// Path of the tool crate below a workspace.
pub fn crate_dir(workspace: &Path) -> PathBuf {
    workspace.join("tools/octog-eval")
}
