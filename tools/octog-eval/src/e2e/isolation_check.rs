// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Isolation self-check of the end-to-end target.
//!
//! `octog-test-isolation` scans `tests/` and `crates/*/tests/` only (spec §3.3 TI-1 / TI-2),
//! so the sources of this target under `tools/octog-eval/src/` are outside that gate. The
//! self-check copies every `.rs` file below `src/e2e/` and `src/bin/` of the tool crate,
//! enumerated at run time so that a new file is covered without a list to update, into a
//! disposable root below `tests/` and runs the existing checker on it: the copy must pass. A
//! second copy adds one deliberately violating file, and the checker must report that file,
//! which proves the scan really covered the copy.

use std::path::{Path, PathBuf};
use std::process::Command;

use tempfile::TempDir;

use crate::e2e::E2eError;

/// The directories that hold the sources of the target, relative to the tool crate directory.
/// Every `.rs` file below them is copied, so a new file is scanned without a list to keep in
/// step with the tree.
const SOURCE_DIRS: [&str; 2] = ["src/e2e", "src/bin"];

/// Files that must be among the enumerated sources; one missing means the enumeration ran
/// against the wrong directory and must fail instead of reporting an empty copy.
const ANCHORS: [&str; 2] = ["src/bin/octog-e2e.rs", "src/e2e/isolation_check.rs"];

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
    let sources = sources(crate_dir)?;
    let clean = root.path().join("clean");
    let violating = root.path().join("violating");
    copy_sources(crate_dir, &sources, &clean)?;
    copy_sources(crate_dir, &sources, &violating)?;
    std::fs::write(violating.join("tests/e2e/violation.rs"), VIOLATION)
        .map_err(|error| E2eError::new("isolation", "violation sample", &error.to_string()))?;

    let clean_scan = scan(workspace, &clean)?;
    let violating_scan = scan(workspace, &violating)?;
    let passed = clean_scan.status == Some(0)
        && violating_scan.status == Some(1)
        && violating_scan.stderr.contains("tests/e2e/violation.rs")
        && violating_scan.stderr.contains("TI-1");
    let names: Vec<String> = sources
        .iter()
        .map(|path| path.display().to_string())
        .collect();
    Ok(Report {
        evidence: vec![
            format!(
                "{} source file(s) enumerated below {} and copied below tests/e2e: {}",
                sources.len(),
                SOURCE_DIRS.join(", "),
                names.join(", ")
            ),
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

/// Every `.rs` file below the source directories of the target, relative to `crate_dir` and
/// sorted, so the copy and the report follow the tree instead of a hand-kept list.
fn sources(crate_dir: &Path) -> Result<Vec<PathBuf>, E2eError> {
    let mut files = Vec::new();
    for dir in SOURCE_DIRS {
        collect_rust_files(&crate_dir.join(dir), crate_dir, &mut files)?;
    }
    files.sort();
    for anchor in ANCHORS {
        if !files.iter().any(|path| path == Path::new(anchor)) {
            return Err(E2eError::new(
                "isolation",
                "source enumeration",
                &format!("`{anchor}` was not found below {}", crate_dir.display()),
            ));
        }
    }
    Ok(files)
}

/// Appends every `.rs` file below `dir` to `files`, each relative to `base`.
fn collect_rust_files(dir: &Path, base: &Path, files: &mut Vec<PathBuf>) -> Result<(), E2eError> {
    let entries = std::fs::read_dir(dir).map_err(|error| {
        E2eError::new(
            "isolation",
            "source enumeration",
            &format!("{}: {error}", dir.display()),
        )
    })?;
    for entry in entries {
        let entry = entry.map_err(|error| {
            E2eError::new(
                "isolation",
                "source enumeration",
                &format!("{}: {error}", dir.display()),
            )
        })?;
        let path = entry.path();
        let kind = entry.file_type().map_err(|error| {
            E2eError::new(
                "isolation",
                "source enumeration",
                &format!("{}: {error}", path.display()),
            )
        })?;
        if kind.is_dir() {
            collect_rust_files(&path, base, files)?;
        } else if path.extension().is_some_and(|extension| extension == "rs") {
            match path.strip_prefix(base) {
                Ok(relative) => files.push(relative.to_path_buf()),
                Err(error) => {
                    return Err(E2eError::new(
                        "isolation",
                        "source enumeration",
                        &format!("{}: {error}", path.display()),
                    ));
                }
            }
        }
    }
    Ok(())
}

/// Copies every source file of the target below `<dest>/tests/e2e/`, keeping its relative path.
fn copy_sources(crate_dir: &Path, sources: &[PathBuf], dest: &Path) -> Result<(), E2eError> {
    for source in sources {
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
