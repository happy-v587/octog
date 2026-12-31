// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Synthetic agent and settings fixtures written into a case root.
//!
//! Everything here is synthetic: an agent directory with a brain on the Claude bridge and one
//! worker on the Codex bridge, and the settings file the binary loads through
//! `OCTOG_SIGNAL_SOURCES_FILE`. Paths are absolute and inside the case root, so no fixture
//! derives a path from the developer's home directory.

use std::path::{Path, PathBuf};

use crate::e2e::E2eError;
use crate::e2e::sandbox::CaseRoot;

/// The brain declaration of the agent directory.
const ROOT_YAML: &str = "spec_version: 1\nname: root\ndescription: brain\nspawn: true\nexecutor:\n  type: acp\n  config:\n    harness: claude-sdk\nprompt: brain\nasync: true\ncancellable: true\ntimers: false\nos_env:\n  cwd: .\n";
/// The worker declaration; `harness` names the bridge the worker runs on.
const WORKER_YAML: &str = "spec_version: 1\nname: worker\ndescription: worker\nexecutor:\n  type: acp\n  config:\n    harness: codex-native\nprompt: worker\nos_env:\n  cwd: .\n";

/// Writes the agent directory below `root` and returns its path.
///
/// The directory holds no project-level bridge configuration (`.claude`, `.mcp.json`, `.codex`,
/// `.agents`), which the admission of the brain requires.
pub fn agent_dir(root: &CaseRoot) -> Result<PathBuf, E2eError> {
    let agents = root.path().join("agents");
    let worker = agents.join("agents/worker");
    std::fs::create_dir_all(&worker)
        .map_err(|error| E2eError::new("fixture", "agent directory", &error.to_string()))?;
    std::fs::write(agents.join("config.yaml"), ROOT_YAML)
        .and_then(|()| std::fs::write(worker.join("config.yaml"), WORKER_YAML))
        .map_err(|error| E2eError::new("fixture", "agent declaration", &error.to_string()))?;
    Ok(agents)
}

/// Writes a settings file at `path` that declares `agent_dir` for `octog run`.
pub fn settings_for_run(path: &Path, agent_dir: &Path) -> Result<(), E2eError> {
    let text = format!(
        "agent_defaults:\n  agent_dir: '{}'\n",
        agent_dir.display().to_string().replace('\'', "''")
    );
    write(path, &text)
}

/// Writes `text` to the settings file at `path`.
pub fn write(path: &Path, text: &str) -> Result<(), E2eError> {
    std::fs::write(path, text).map_err(|error| {
        E2eError::new(
            "fixture",
            "settings file",
            &format!("{}: {error}", path.display()),
        )
    })
}

/// The smallest settings document that declares an empty signal source list.
pub const EMPTY_LIST: &str = "signal_sources: []\n";

/// A settings document that spells out the defaults of one directory signal source.
pub fn explicit_defaults(root: &Path) -> String {
    format!(
        "signal_sources:\n  - id: inbox\n    kind: directory\n    root: '{}'\n    max_files_per_poll: 16\n    max_file_bytes: 1048576\n    max_total_bytes: 4194304\n    max_dir_entries_per_poll: 256\n    max_depth: 3\n",
        root.display().to_string().replace('\'', "''")
    )
}

/// A settings document at a size boundary: the same source as [`explicit_defaults`] preceded by
/// `padding_bytes` bytes of YAML comments, so the loader reads a file of that size.
pub fn padded(padding_bytes: usize, root: &Path) -> String {
    let line = "# padding line to reach the size boundary of the settings file; the loader must still parse the document\n";
    let mut text = String::with_capacity(padding_bytes + 1024);
    while text.len() + line.len() <= padding_bytes {
        text.push_str(line);
    }
    text.push_str(&explicit_defaults(root));
    text
}
