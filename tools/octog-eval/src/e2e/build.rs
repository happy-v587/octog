// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Locating and building the executables the end-to-end target drives.
//!
//! The tool crate cannot reach `CARGO_BIN_EXE_octog` (that variable exists only for the package
//! that builds `octog`), so the runner asks cargo for the built artifacts. A `--message-format=json`
//! build reports every artifact with an `executable` path; the runner takes the `octog` binary
//! and the fake ACP binary from that report and never guesses a `target/` layout. The build runs
//! in `--workspace`, which the red baseline points at a disposable copy.

use std::path::{Path, PathBuf};
use std::process::Command;

use crate::e2e::E2eError;

/// One line of cargo's JSON build output that describes an executable artifact.
#[derive(serde::Deserialize)]
struct Artifact {
    executable: Option<String>,
    target: Option<Target>,
}

#[derive(serde::Deserialize)]
struct Target {
    name: Option<String>,
}

/// The executables of one workspace, as cargo reported them.
#[derive(Debug, Clone)]
pub struct Executables {
    /// The real `octog` binary.
    pub octog: PathBuf,
    /// The independently built fake ACP executable.
    pub fake_acp: PathBuf,
}

impl Executables {
    /// Builds `octog` and `octog-e2e-fake-acp` from `workspace` and returns their paths.
    ///
    /// The build inherits the runner's environment, so `CARGO_TARGET_DIR` and the toolchain of
    /// the invoking session apply, and it uses `--locked` exactly like the acceptance commands.
    pub fn build(workspace: &Path) -> Result<Self, E2eError> {
        Ok(Self {
            octog: cargo_executable(workspace, "octog", "octog")?,
            fake_acp: cargo_executable(workspace, "octog-eval", "octog-e2e-fake-acp")?,
        })
    }
}

/// Runs one `cargo build` and returns the `executable` path cargo reported for `bin`.
fn cargo_executable(workspace: &Path, package: &str, bin: &str) -> Result<PathBuf, E2eError> {
    let output = Command::new("cargo")
        .args([
            "build",
            "--locked",
            "-p",
            package,
            "--bin",
            bin,
            "--message-format=json",
        ])
        .current_dir(workspace)
        .output()
        .map_err(|error| {
            E2eError::new(
                "build",
                "cargo could not be started",
                &format!("{bin}: {error}"),
            )
        })?;
    let stderr = String::from_utf8_lossy(&output.stderr);
    if !output.status.success() {
        return Err(E2eError::new(
            "build",
            "cargo build failed",
            &format!("{bin}: {stderr}"),
        ));
    }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let mut found = None;
    for line in stdout.lines() {
        let Ok(artifact) = serde_json::from_str::<Artifact>(line) else {
            continue;
        };
        if artifact
            .target
            .as_ref()
            .and_then(|target| target.name.as_deref())
            == Some(bin)
            && let Some(executable) = artifact.executable
        {
            found = Some(PathBuf::from(executable));
        }
    }
    found.ok_or_else(|| {
        E2eError::new(
            "build",
            "cargo reported no executable",
            &format!("no `executable` field for `{bin}` in the JSON build output"),
        )
    })
}

/// Walks up from `start` to the directory whose `Cargo.toml` declares the workspace.
pub fn discover_workspace(start: &Path) -> PathBuf {
    let mut current = start.to_path_buf();
    loop {
        let manifest = current.join("Cargo.toml");
        if let Ok(text) = std::fs::read_to_string(&manifest)
            && text.contains("[workspace]")
        {
            return current;
        }
        if !current.pop() {
            return start.to_path_buf();
        }
    }
}
