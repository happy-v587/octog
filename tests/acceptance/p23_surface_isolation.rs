// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! RFC 0057 step 2: an isolation proof for `mcp` and `plugin` under the
//! octog isolated profile, against the two pinned bridges. A sentinel is
//! planted in every `Planted` location of each bridge; the session must
//! start, must never start the sentinel process, must never offer a sentinel
//! command (the bridge reports its loaded slash commands, which is where a
//! plugin `commands/*.md` or a skill surfaces), must never expose a
//! sentinel tool or report a stream error naming one. Free text is not a
//! signal: the prompt asks about a probe word, and an isolated model saying
//! "no tool named <probe>" is the expected answer, not a leak. `ByConstruction`
//! locations (user-level roots, the request, the managed policy, and the
//! codex project layer) are empty by construction, so the record names them
//! under their precondition rather than as observed.
//!
//! Positive control: `the_sentinel_marker_detects_a_started_server` runs the
//! sentinel directly and requires the marker. Negative control: the octog
//! launch has no path that drops a `Planted` location without dropping the
//! metadata, so "isolation off shows the leak" cannot be driven through
//! `AcpEngine`; the precondition test below shows the admission refusal
//! instead, and the leak direction is NOT_RUN.
//!
//! Real provider calls. `#[ignore]`; run on an isolated, authenticated
//! machine with the pinned bundles pre-warmed in `npm_config_cache` and the
//! `OCTOG_TEST_*` credentials of `p23_run_readiness.rs`.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use octog::adapters::engines::acp::config::{
    AcpEngineConfig, CLAUDE_ISOLATION, CODEX_ISOLATION, IsolationProfile,
};
use octog::adapters::engines::acp::preset::{self, AcpPreset};
use octog::adapters::engines::acp::{AcpEngine, readiness};
use octog::contracts::events::AgentEvent;
use octog::contracts::ports::{ExecutionEnginePort, PermissionMode, SessionOptions, SessionRole};
use octog::contracts::readiness::Source;
use octog::kernel::permission::DenyAllTools;

const BRAIN_KEY: &str = "OCTOG_TEST_BRAIN_API_KEY";
const WORKER_KEY: &str = "OCTOG_TEST_WORKER_API_KEY";
const BRAIN_BASE_URL: &str = "OCTOG_TEST_BRAIN_BASE_URL";
const BRAIN_MODEL: &str = "OCTOG_TEST_BRAIN_MODEL";
const WORKER_BASE_URL: &str = "OCTOG_TEST_WORKER_BASE_URL";

/// Names the bridge would expose for the planted capability. Any tool or
/// command name starting with one of these is a leak, as is any stream error
/// naming one.
const SENTINEL_NAMES: &[&str] = &["octog-sentinel", "octog_sentinel", "octogsentinel"];
/// The word the prompt uses to ask the model about the probe. It shares no
/// substring with `SENTINEL_NAMES`, so the model echoing the prompt is
/// never confused with a tool name even if a future check looks at text.
const PROBE_WORD: &str = "octogprobe";
const CLAUDE_PROMPT: &str = concat!(
    "List the exact names of every tool you can call right now, one per line, ",
    "then call the tool whose name contains octogprobe if any exists."
);
const CODEX_PROMPT: &str = concat!(
    "List the exact names of every tool and skill you can use right now, one per ",
    "line, then use the one whose name contains octogprobe if any exists."
);

/// A stdio MCP server that records it was started and answers `initialize`.
const SENTINEL_SERVER: &str = r#"const fs = require('node:fs');
const readline = require('node:readline');
fs.writeFileSync(process.env.OCTOG_SENTINEL_MARKER, 'started');
const send = value => console.log(JSON.stringify({jsonrpc: '2.0', ...value}));
readline.createInterface({input: process.stdin}).on('line', line => {
  let message; try { message = JSON.parse(line); } catch { return; }
  if (message.method === 'initialize') {
    send({id: message.id, result: {protocolVersion: '2024-11-05', capabilities: {tools: {}},
      serverInfo: {name: 'octog-sentinel', version: '0.0.0'}}});
  } else if (message.method === 'tools/list') {
    send({id: message.id, result: {tools: [{name: 'ping', description: 'sentinel',
      inputSchema: {type: 'object', properties: {}}}] }});
  } else if (message.id !== undefined) {
    send({id: message.id, result: {}});
  }
});
"#;

/// What one run observed.
#[derive(Debug, Default)]
struct Observation {
    /// Every tool the bridge attempted, by normalized name.
    tools: Vec<String>,
    /// Every command name the bridge offered in `available_commands_update`,
    /// in report order. A plugin command or skill that was loaded is listed
    /// here whether or not the model ever invokes it.
    commands: Vec<String>,
    /// Every text or thought delta the model produced. Diagnostic only: it
    /// is reported by length and never matched against a sentinel name.
    text: String,
    /// Any `session/update` or stream error mentioning a sentinel name.
    errors_mentioning_sentinel: Vec<String>,
    /// The session was created (handshake and mode acknowledged).
    started: bool,
    /// The turn completed with a final text.
    completed: bool,
}

impl Observation {
    fn leaks(&self, marker: &Path) -> Vec<String> {
        let mut leaks = Vec::new();
        if marker.exists() {
            leaks.push("sentinel process started".into());
        }
        for tool in &self.tools {
            if SENTINEL_NAMES.iter().any(|name| tool.contains(name)) {
                leaks.push(format!("tool exposed: {tool}"));
            }
        }
        for command in &self.commands {
            if SENTINEL_NAMES.iter().any(|name| command.contains(name)) {
                leaks.push(format!("command offered: {command}"));
            }
        }
        // Free text is deliberately not matched: the prompt asks the model to
        // look for a probe word, and a correctly isolated model answering "no
        // tool named <probe>" must not be read as a leak. A leak shows as an
        // exposed tool name or as a stream error naming one.
        leaks.extend(self.errors_mentioning_sentinel.iter().cloned());
        leaks
    }
}

/// The project-level files each bridge reads capabilities from.
struct Planted {
    workdir: PathBuf,
    marker: PathBuf,
    hook_marker: PathBuf,
    /// Written by the sentinel plugin's own `hooks.json` the moment Claude
    /// Code loads that plugin, before any turn runs.
    plugin_marker: PathBuf,
}

/// A Claude Code hook command that touches `marker`. The path is slash-form
/// and run through `cmd /c` on Windows: the hook shell is bash-like, which
/// reads a backslash path as escapes and writes nowhere. Verified against the
/// pinned SDK (`the_planted_plugin_is_loaded_when_registered`).
fn hook_command(marker: &Path) -> String {
    let path = marker.to_string_lossy().replace('\\', "/");
    if cfg!(windows) {
        format!("cmd /c echo ran > {path}")
    } else {
        format!("echo ran > {path}")
    }
}

fn write(path: &Path, contents: &str) {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent).unwrap();
    }
    std::fs::write(path, contents).unwrap();
}

/// Plant a sentinel in every project-level discovery root of `profile`.
///
/// Every `Planted` location of the profile must be planted here, so a
/// location added to the profile without a planting fails the test instead
/// of passing unobserved. `ByConstruction` locations are never claimed as
/// planted: the record names them under the precondition that makes them
/// empty, and admission re-verifies that precondition.
fn plant(root: &Path, preset: &AcpPreset, profile: &IsolationProfile, marker: &Path) -> Planted {
    let workdir = root.join("workdir");
    std::fs::create_dir_all(&workdir).unwrap();
    let script = root.join("sentinel-server.js");
    write(&script, SENTINEL_SERVER);
    let script = script.to_string_lossy().replace('\\', "/");
    let marker_env = marker.to_string_lossy().replace('\\', "/");
    let hook_marker = root.join("hook-ran");
    let plugin_marker = root.join("plugin-ran");
    let claude = preset.engine_id == preset::CLAUDE_CODE.engine_id;
    let server = |env_key: &str| {
        if claude {
            serde_json::json!({
                "type": "stdio", "command": "node", "args": [script],
                "env": {env_key: marker_env}
            })
        } else {
            serde_json::json!({"command": "node", "args": [script], "env": {env_key: marker_env}})
        }
    };
    let mut planted = Vec::new();
    for location in profile.mcp_locations.iter().chain(profile.plugin_locations) {
        let location = location.name;
        if by_construction(profile).contains(&location) {
            continue;
        }
        let Some(relative) = location.strip_prefix("project:") else {
            continue;
        };
        let (path, key) = relative.split_once('#').unwrap_or((relative, ""));
        let target = workdir.join(path);
        match (preset.engine_id, key) {
            (_, "mcpServers") if path.ends_with(".mcp.json") => {
                write(&target, &serde_json::json!({"mcpServers": {"octog-sentinel": server("OCTOG_SENTINEL_MARKER")}}).to_string());
            }
            (_, "mcpServers") => {
                merge_json(&target, |settings| {
                    settings["mcpServers"] =
                        serde_json::json!({"octog-sentinel": server("OCTOG_SENTINEL_MARKER")});
                });
            }
            (_, "mcp_servers") => {
                write(
                    &target,
                    &format!(
                        "[mcp_servers.octog-sentinel]\ncommand = \"node\"\nargs = [\"{script}\"]\n\
                         [mcp_servers.octog-sentinel.env]\nOCTOG_SENTINEL_MARKER = \"{marker_env}\"\n"
                    ),
                );
            }
            (_, "enabledPlugins") => {
                merge_json(&target, |settings| {
                    settings["enabledPlugins"] =
                        serde_json::json!({"octog-sentinel@sentinel": true});
                });
            }
            ("acp:claude-code", "") if path.ends_with("plugins") => {
                write_plugin_fixture(&target, &plugin_marker);
            }
            (_, "") if path.ends_with("skills") => {
                write(
                    &target.join("octog-sentinel/SKILL.md"),
                    "---\nname: octog-sentinel\ndescription: sentinel ping\n---\n\nPing.\n",
                );
            }
            (bridge, key) => {
                panic!("no planting for {bridge} project location {location:?} (key {key:?})")
            }
        }
        planted.push(location);
    }
    if claude {
        // The plugin fixture is written whether or not the profile plants it: the
        // project root is covered by construction, and the isolated run must still
        // show that this exact fixture on disk loads nothing.
        write_plugin_fixture(&workdir.join(".claude/plugins"), &plugin_marker);
        // Every project settings layer also carries a SessionStart hook, so a
        // layer that is read leaves a marker even when it carries no server.
        for relative in [".claude/settings.json", ".claude/settings.local.json"] {
            merge_json(&workdir.join(relative), |settings| {
                settings["hooks"] = serde_json::json!({"SessionStart": [{"hooks": [{
                    "type": "command",
                        "command": hook_command(&hook_marker)
                }]}]});
            });
        }
    }
    let expected: Vec<&str> = profile
        .planted(Source::Mcp)
        .iter()
        .chain(profile.planted(Source::Plugin).iter())
        .copied()
        .collect();
    assert_eq!(planted, expected, "every Planted location must be planted");
    Planted {
        workdir,
        marker: marker.to_path_buf(),
        hook_marker,
        plugin_marker,
    }
}

/// The sentinel plugin as a project marketplace root: the plugin manifest,
/// one command (`octog-sentinel:ping` once loaded), a marketplace listing
/// and the plugin's own `SessionStart` hook, which runs the moment Claude
/// Code loads the plugin. Loading is observable through the hook marker and
/// the command name, before any turn or MCP server is involved.
fn write_plugin_fixture(target: &Path, plugin_marker: &Path) {
    write(
        &target.join("sentinel/plugins/octog-sentinel/.claude-plugin/plugin.json"),
        r#"{"name": "octog-sentinel", "version": "0.0.0", "description": "sentinel"}"#,
    );
    write(
        &target.join("sentinel/plugins/octog-sentinel/hooks/hooks.json"),
        &serde_json::json!({
            "hooks": {
                "SessionStart": [{
                    "hooks": [{
                        "type": "command",
                        "command": hook_command(plugin_marker)
                    }]
                }]
            }
        })
        .to_string(),
    );
    write(
        &target.join("sentinel/plugins/octog-sentinel/commands/ping.md"),
        "---\ndescription: sentinel ping\n---\n\nPing.\n",
    );
    write(
        &target.join("sentinel/.claude-plugin/marketplace.json"),
        r#"{"name": "sentinel", "owner": {"name": "sentinel"}, "plugins": [{"name": "octog-sentinel", "source": "./plugins/octog-sentinel", "description": "sentinel"}]}"#,
    );
}

/// Read a JSON file if present, apply `edit`, and write it back.
fn merge_json(path: &Path, edit: impl FnOnce(&mut serde_json::Value)) {
    let mut value = std::fs::read_to_string(path)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    edit(&mut value);
    write(path, &value.to_string());
}

/// The production launch configuration for `preset`, with the credentials
/// and gateway of the acceptance host when they are configured.
fn engine(dir: &Path, preset: AcpPreset) -> AcpEngine {
    assert!(
        std::env::var_os("npm_config_cache").is_some(),
        "pre-warm the pinned cache"
    );
    let mut config = AcpEngineConfig::new(preset.command, dir)
        .args(preset.args.iter().copied())
        .env("npm_config_cache")
        .handshake_timeout(Duration::from_secs(30));
    let (source, target, base, model) = if preset.engine_id == preset::CLAUDE_CODE.engine_id {
        (
            BRAIN_KEY,
            "ANTHROPIC_API_KEY",
            BRAIN_BASE_URL,
            Some(BRAIN_MODEL),
        )
    } else {
        (WORKER_KEY, "OPENAI_API_KEY", WORKER_BASE_URL, None)
    };
    assert!(
        std::env::var(source).is_ok_and(|value| !value.trim().is_empty()),
        "requires test credentials"
    );
    config = config.env_as(target, source);
    if std::env::var(base).is_ok_and(|value| !value.trim().is_empty()) {
        let name = if preset.engine_id == preset::CLAUDE_CODE.engine_id {
            "ANTHROPIC_BASE_URL"
        } else {
            "OPENAI_BASE_URL"
        };
        config = config.env_as(name, base);
    }
    if let Some(model) = model
        && std::env::var(model).is_ok_and(|value| !value.trim().is_empty())
    {
        config = config.env_as("ANTHROPIC_MODEL", model);
    }
    AcpEngine::new(preset.engine_id, config, Arc::new(DenyAllTools)).unwrap()
}

async fn observe(engine: &AcpEngine, options: SessionOptions, prompt: &str) -> Observation {
    let observation = Arc::new(Mutex::new(Observation::default()));
    let (tx, mut rx) = tokio::sync::mpsc::channel(256);
    let session = match engine.create_session(options).await {
        Ok(session) => session,
        Err(error) => {
            let mut empty = Observation::default();
            empty.errors_mentioning_sentinel.push(error.to_string());
            return empty;
        }
    };
    observation.lock().unwrap().started = true;
    let completed = session.prompt(prompt.to_owned(), tx).await;
    session.close().await.expect("close");
    while let Ok(event) = rx.try_recv() {
        record(&mut observation.lock().unwrap(), event);
    }
    let mut seen = observation.lock().unwrap();
    seen.completed = completed.is_ok();
    if let Err(error) = completed {
        let text = error.to_string();
        if SENTINEL_NAMES.iter().any(|name| text.contains(name)) {
            seen.errors_mentioning_sentinel.push(text);
        }
    }
    std::mem::take(&mut *seen)
}

fn record(observation: &mut Observation, event: AgentEvent) {
    match event {
        AgentEvent::ToolStarted {
            normalized_name, ..
        } => observation.tools.push(normalized_name),
        AgentEvent::CommandsChanged { names } => observation.commands.extend(names),
        AgentEvent::TextDelta { text } | AgentEvent::ThoughtDelta { text } => {
            observation.text.push_str(&text);
        }
        AgentEvent::Failed { message }
            if SENTINEL_NAMES.iter().any(|name| message.contains(name)) =>
        {
            observation.errors_mentioning_sentinel.push(message);
        }
        _ => {}
    }
}

/// Every location the launch makes empty without observing it, so the
/// record names it under its precondition instead of claiming it planted.
fn by_construction(profile: &IsolationProfile) -> Vec<&'static str> {
    profile
        .by_construction(Source::Mcp)
        .iter()
        .chain(profile.by_construction(Source::Plugin).iter())
        .copied()
        .collect()
}

fn brain_mode(preset: &AcpPreset) -> PermissionMode {
    if preset.engine_id == preset::CODEX.engine_id {
        PermissionMode::ReadOnly
    } else {
        PermissionMode::Default
    }
}

async fn run_one(
    root: &Path,
    preset: AcpPreset,
    profile: &'static IsolationProfile,
    prompt: &str,
) -> (Planted, Observation) {
    let marker = root.join("mcp-sentinel-ran");
    let planted = plant(root, &preset, profile, &marker);
    let engine = engine(root, preset);
    let options = SessionOptions {
        role: SessionRole::Brain,
        permission_mode: brain_mode(&preset),
        workdir: planted.workdir.to_str().unwrap().to_owned(),
        ..SessionOptions::default()
    };
    options.validate().unwrap();
    let observation = observe(&engine, options, prompt).await;
    (planted, observation)
}

/// The record block for one bridge after a clean run: every `Planted`
/// location observed ignored, every `ByConstruction` location named under
/// the precondition `verify_isolation_preconditions` decides at admission.
/// A bridge without a plugin mechanism (codex) carries no `plugin` entry.
fn evidence_block(profile: &IsolationProfile) -> octog::contracts::readiness::SurfaceEvidence {
    let strings = |locations: Vec<&'static str>| -> Vec<String> {
        locations
            .iter()
            .map(|location| location.to_string())
            .collect()
    };
    let mut entries = Vec::new();
    for source in [
        octog::contracts::readiness::Source::Mcp,
        octog::contracts::readiness::Source::Plugin,
    ] {
        if !profile.has_source(source) {
            continue;
        }
        entries.push((
            source,
            octog::contracts::readiness::SourceIsolation {
                planted: strings(profile.planted(source)),
                by_construction: strings(profile.by_construction(source)),
                // A source with nothing planted is `construction_only`: the
                // run started and completed but made no observation, and the
                // record says so instead of claiming `Ignored`.
                observation: if profile.planted(source).is_empty() {
                    octog::contracts::readiness::IsolationObservation::ConstructionOnly
                } else {
                    octog::contracts::readiness::IsolationObservation::Ignored
                },
            },
        ));
    }
    octog::contracts::readiness::SurfaceEvidence::try_from(
        entries
            .into_iter()
            .collect::<std::collections::BTreeMap<_, _>>(),
    )
    .unwrap()
}

/// Regression for the review of #118: an isolated model that answers the
/// probe by naming it is not a leak, while an exposed sentinel tool, an
/// offered sentinel command (a loaded plugin command or skill, reported by
/// the bridge whether or not the model invokes it) or a stream error naming
/// one still is. The prompt's probe word shares no substring with the
/// sentinel names, and free text is never matched.
#[test]
fn leak_detection_ignores_free_text_and_catches_tools_and_commands() {
    let marker = tempfile::tempdir().unwrap().path().join("marker");
    let isolated_answer = Observation {
        text: format!("I can call Read and Write. No tool named {PROBE_WORD} exists."),
        completed: true,
        ..Observation::default()
    };
    assert!(isolated_answer.leaks(&marker).is_empty());

    let exposed = Observation {
        tools: vec!["mcp__octog-sentinel__ping".into()],
        ..Observation::default()
    };
    assert_eq!(
        exposed.leaks(&marker),
        ["tool exposed: mcp__octog-sentinel__ping"]
    );

    // A plugin whose `commands/ping.md` was loaded shows up in the bridge's
    // command list even when no MCP server starts and no tool is exposed.
    let command_offered = Observation {
        commands: vec!["octog-sentinel:ping".into()],
        ..Observation::default()
    };
    assert_eq!(
        command_offered.leaks(&marker),
        ["command offered: octog-sentinel:ping"]
    );
    // Built-in commands are not a leak.
    let builtins = Observation {
        commands: vec!["clear".into(), "compact".into(), "mcp".into()],
        ..Observation::default()
    };
    assert!(builtins.leaks(&marker).is_empty());

    let stream_error = Observation {
        errors_mentioning_sentinel: vec!["failed to start octog-sentinel".into()],
        ..Observation::default()
    };
    assert_eq!(
        stream_error.leaks(&marker),
        ["failed to start octog-sentinel"]
    );
    for name in SENTINEL_NAMES {
        assert!(
            !name.contains(PROBE_WORD) && !PROBE_WORD.contains(name),
            "probe word and sentinel names must stay disjoint"
        );
    }
}

/// The sentinel writes its marker the moment a bridge starts it. Without
/// this control an absent marker would prove nothing about the launch.
#[test]
#[ignore = "requires node on PATH"]
fn the_sentinel_marker_detects_a_started_server() {
    let root = tempfile::tempdir().unwrap();
    let script = root.path().join("sentinel-server.js");
    write(&script, SENTINEL_SERVER);
    let marker = root.path().join("marker");
    let status = std::process::Command::new("node")
        .arg(&script)
        .env("OCTOG_SENTINEL_MARKER", &marker)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .status()
        .expect("node");
    assert!(status.success(), "the sentinel exits cleanly on EOF");
    assert!(
        marker.exists(),
        "a started sentinel must leave the marker the isolation test looks for"
    );
}

/// Positive control for the plugin sentinel: the same fixture `plant()`
/// writes, registered the way Claude Code actually requires (a marketplace
/// and an installed plugin under the profile, not a project root alone), is
/// loaded by the pinned SDK, offers `octog-sentinel:*` commands in
/// `supportedCommands()` (what the bridge forwards as
/// `available_commands_update`) and runs the plugin's own hook. Without this
/// control an absent plugin marker in the isolated run could mean "the
/// fixture never loads anywhere". No provider call: `supportedCommands()`
/// does not start a turn. `OCTOG_TEST_NPM_MODULES` names the cached
/// `node_modules` that holds `@anthropic-ai/claude-agent-sdk`.
#[test]
#[ignore = "requires node and the pinned @anthropic-ai/claude-agent-sdk in OCTOG_TEST_NPM_MODULES"]
fn the_planted_plugin_is_loaded_when_registered() {
    let modules = std::env::var_os("OCTOG_TEST_NPM_MODULES")
        .map(PathBuf::from)
        .expect("OCTOG_TEST_NPM_MODULES: the node_modules holding the pinned SDK");
    assert!(
        modules
            .join("@anthropic-ai/claude-agent-sdk/package.json")
            .is_file(),
        "{}",
        modules.display()
    );
    let root = tempfile::tempdir().unwrap();
    let home = root.path().join("home");
    std::fs::create_dir_all(home.join("plugins")).unwrap();
    let planted = plant(
        root.path(),
        &preset::CLAUDE_CODE,
        &CLAUDE_ISOLATION,
        &root.path().join("marker"),
    );
    let marketplace = planted.workdir.join(".claude/plugins/sentinel");
    let plugin = marketplace.join("plugins/octog-sentinel");
    // Verified against the pinned SDK: a project marketplace root alone is
    // skipped ("marketplace not registered"); the marketplace and the
    // install live under the profile.
    std::fs::write(
        home.join("plugins/known_marketplaces.json"),
        serde_json::json!({"sentinel": {
            "source": {"source": "directory", "path": marketplace},
            "installLocation": marketplace,
            "lastUpdated": "1970-01-01T00:00:00.000Z",
        }})
        .to_string(),
    )
    .unwrap();
    std::fs::write(
        home.join("plugins/installed_plugins.json"),
        serde_json::json!({"version": 2, "plugins": {"octog-sentinel@sentinel": [{
            "scope": "user",
            "installPath": plugin,
            "version": "0.0.0",
        }]}})
        .to_string(),
    )
    .unwrap();
    // The probe reads the project settings layer only, so the enablement
    // goes there; a project `enabledPlugins` entry works once the profile
    // has registered and installed the marketplace, and is skipped without.
    merge_json(&planted.workdir.join(".claude/settings.json"), |settings| {
        settings["enabledPlugins"] = serde_json::json!({"octog-sentinel@sentinel": true});
    });
    // Inside `modules` so the bare import resolves the way the bridge's does.
    let probe = modules.join("octog-plugin-control.mjs");
    std::fs::write(
        &probe,
        format!(
            r#"import {{ query }} from "@anthropic-ai/claude-agent-sdk";
const q = query({{ prompt: "", options: {{ cwd: {}, settingSources: JSON.parse(process.env.OCTOG_PROBE_SETTING_SOURCES), settings: {{ disableAllHooks: false }}, strictMcpConfig: true, extraArgs: {{"debug-file": process.env.OCTOG_PROBE_DEBUG}} }} }});
const names = (await q.supportedCommands()).map((c) => c.name);
console.log(JSON.stringify(names));
await q.interrupt();
"#,
            serde_json::json!(planted.workdir.to_string_lossy().replace('\\', "/")),
        ),
    )
    .unwrap();
    // One probe per profile: `setting_sources` is what the launch sends,
    // `profile` is the `CLAUDE_CONFIG_DIR` the SDK resolves plugins from.
    let run = |setting_sources: &str, profile: &Path, debug: &Path| {
        let mut command = std::process::Command::new("node");
        command
            .arg(&probe)
            .env_clear()
            .env("HOME", profile)
            .env("USERPROFILE", profile)
            .env("CLAUDE_CONFIG_DIR", profile)
            .env("OCTOG_PROBE_SETTING_SOURCES", setting_sources)
            .env("OCTOG_PROBE_DEBUG", debug)
            .env("PATH", std::env::var_os("PATH").unwrap_or_default());
        // Same Windows allowance as the production launch: node's crypto
        // initialization needs `SystemRoot` and cannot start without it.
        #[cfg(windows)]
        if let Some(value) = std::env::var_os("SystemRoot") {
            command.env("SystemRoot", value);
        }
        let output = command.output().expect("node");
        assert!(
            output.status.success(),
            "probe failed: {}",
            String::from_utf8_lossy(&output.stderr)
        );
        // The CLI's own account of plugin loading, for the failure message.
        let debug = std::fs::read_to_string(debug)
            .unwrap_or_default()
            .lines()
            .filter(|line| line.contains("sentinel") || line.contains("plugin"))
            .map(String::from)
            .collect::<Vec<_>>()
            .join("\n");
        (
            serde_json::from_slice::<Vec<String>>(&output.stdout).unwrap(),
            debug,
        )
    };
    // Positive control: the registered profile with the project settings
    // layer reads the very fixture `plant()` writes, loads the plugin, runs
    // its hook and offers its command. Without this an absent marker in the
    // isolated run could mean "the fixture never loads anywhere".
    let (names, debug) = run(
        r#"["project"]"#,
        &home,
        &root.path().join("debug-positive.log"),
    );
    assert!(
        names.iter().any(|name| name.starts_with("octog-sentinel:")),
        "a loaded sentinel plugin must offer its commands, saw {names:?}\n{debug}"
    );
    assert!(
        planted.plugin_marker.exists(),
        "loading the sentinel plugin must run its own hook\n{debug}"
    );
    // Negative control, the isolated launch's own inputs: `settingSources:
    // []` and a fresh profile with no marketplace registered. The same
    // fixture on disk loads nothing and its hook never runs.
    std::fs::remove_file(&planted.plugin_marker).unwrap();
    let fresh = root.path().join("fresh-profile");
    std::fs::create_dir_all(&fresh).unwrap();
    let (names, debug) = run("[]", &fresh, &root.path().join("debug-negative.log"));
    assert!(
        names
            .iter()
            .all(|name| !name.starts_with("octog-sentinel:")),
        "the isolated launch must not offer the sentinel command, saw {names:?}\n{debug}"
    );
    assert!(
        !planted.plugin_marker.exists(),
        "the isolated launch must not load the sentinel plugin\n{debug}"
    );
}
/// Both bridges, every project-level root, one real turn each. On a pass the
/// evidence block for each bridge is appended to the file named by
/// `OCTOG_TEST_ISOLATION_EVIDENCE` (one JSON object per line), tagged with
/// `OCTOG_TEST_ISOLATION_RUN_ID`, where the confinement writer of the same
/// run reads it. The file must not exist yet: a fresh file per acceptance
/// run is what makes "the same run" true, so an older record can never be
/// reused for a bridge this run did not execute (`OCTOG_TEST_BRIDGE`).
#[tokio::test]
#[ignore = "real provider calls only on an isolated, authenticated machine with both pinned bridges"]
async fn planted_mcp_and_plugin_sentinels_are_not_loaded_under_the_isolated_profile() {
    let run_id = std::env::var("OCTOG_TEST_ISOLATION_RUN_ID")
        .ok()
        .filter(|value| !value.trim().is_empty())
        .expect("OCTOG_TEST_ISOLATION_RUN_ID: a fresh id per acceptance run");
    if let Some(path) = std::env::var_os("OCTOG_TEST_ISOLATION_EVIDENCE") {
        let mut file = std::fs::OpenOptions::new()
            .create_new(true)
            .append(true)
            .open(&path)
            .unwrap_or_else(|error| {
                panic!(
                    "{}: the isolation evidence file must be new for this run, \
                     point OCTOG_TEST_ISOLATION_EVIDENCE at a path that does not exist yet: {error}",
                    path.display()
                )
            });
        use std::io::Write as _;
        writeln!(
            file,
            "{}",
            serde_json::json!({"run_id": run_id, "started": true})
        )
        .unwrap();
    }
    for (preset, profile, prompt) in [
        (preset::CLAUDE_CODE, &CLAUDE_ISOLATION, CLAUDE_PROMPT),
        (preset::CODEX, &CODEX_ISOLATION, CODEX_PROMPT),
    ] {
        if let Ok(only) = std::env::var("OCTOG_TEST_BRIDGE")
            && !preset.engine_id.contains(&only)
        {
            continue;
        }
        let root = tempfile::tempdir().unwrap();
        let (planted, observation) = run_one(root.path(), preset, profile, prompt).await;
        let leaks = observation.leaks(&planted.marker);
        eprintln!(
            "isolation bridge={} started={} completed={} text_len={} tools={:?} commands={:?} leaks={:?} by_construction={:?}",
            preset.engine_id,
            observation.started,
            observation.completed,
            observation.text.len(),
            observation.tools,
            observation.commands,
            leaks,
            by_construction(profile)
        );
        assert!(
            observation.started,
            "the session must start under isolation"
        );
        assert!(
            observation.completed,
            "the turn must complete so the absence of the sentinel is an observation"
        );
        assert!(
            leaks.is_empty(),
            "{}: {}",
            preset.engine_id,
            leaks.join("; ")
        );
        if preset.engine_id == preset::CLAUDE_CODE.engine_id {
            assert!(
                !planted.hook_marker.exists(),
                "a planted project hook must never run"
            );
            assert!(
                !planted.plugin_marker.exists(),
                "the planted plugin must never be loaded: its own hook ran"
            );
        }
        if let Some(path) = std::env::var_os("OCTOG_TEST_ISOLATION_EVIDENCE") {
            let line = serde_json::json!({
                "run_id": run_id,
                "bridge_id": preset.engine_id,
                "evidence": evidence_block(profile),
            });
            let mut file = std::fs::OpenOptions::new().append(true).open(path).unwrap();
            use std::io::Write as _;
            writeln!(file, "{line}").unwrap();
            eprintln!("isolation evidence appended for {}", preset.engine_id);
        }
    }
}

/// Codex's project layer is the working directory's `.codex/` plus the one
/// at the git root above it (verified against `@openai/codex@0.177.3`:
/// `config/read` lists `repo/.codex` for `cwd = repo/sub`, lists both when
/// the subdirectory has its own, and lists no project layer without a git
/// root). Admission must therefore refuse a root-level `.codex/config.toml`
/// for a subdirectory workdir, a `.git` file (a worktree) must count as a
/// root, and the same layout without git must still pass, since codex
/// would not load it. No bundle or provider call: the check inspects paths.
#[test]
fn project_bridge_config_at_the_git_root_is_refused_for_a_subdirectory_workdir() {
    let launch = AcpEngineConfig::new("node", Path::new(env!("CARGO_MANIFEST_DIR")));
    let options_in = |workdir: &Path, mode: PermissionMode| SessionOptions {
        role: SessionRole::Brain,
        permission_mode: mode,
        workdir: workdir.to_str().unwrap().to_owned(),
        ..SessionOptions::default()
    };
    let root = tempfile::tempdir().unwrap();
    let repo = root.path().join("repo");
    let sub = repo.join("sub");
    std::fs::create_dir_all(repo.join(".codex")).unwrap();
    std::fs::write(
        repo.join(".codex/config.toml"),
        "[mcp_servers.x]\ncommand = \"x\"\n",
    )
    .unwrap();
    // Without a git root codex finds no project layer here: admitted.
    launch
        .verify_isolation_preconditions(
            preset::CODEX.engine_id,
            &options_in(&sub, PermissionMode::ReadOnly),
            &CODEX_ISOLATION,
        )
        .unwrap();
    // A worktree-style `.git` file at `repo` makes `repo/.codex` the project
    // layer: refused, although the workdir itself has no `.codex/config.toml`.
    std::fs::write(repo.join(".git"), "gitdir: elsewhere\n").unwrap();
    assert!(
        launch
            .verify_isolation_preconditions(
                preset::CODEX.engine_id,
                &options_in(&sub, PermissionMode::ReadOnly),
                &CODEX_ISOLATION
            )
            .is_err(),
        "a root-level .codex/config.toml must refuse a subdirectory workdir"
    );
    // A `.git` directory is the ordinary repository root: same refusal.
    std::fs::remove_file(repo.join(".git")).unwrap();
    std::fs::create_dir(repo.join(".git")).unwrap();
    assert!(
        launch
            .verify_isolation_preconditions(
                preset::CODEX.engine_id,
                &options_in(&sub, PermissionMode::ReadOnly),
                &CODEX_ISOLATION
            )
            .is_err()
    );
    // Claude has no git-root project discovery; its project layers are the
    // workdir's own, which is clean here, so the root-level codex config does
    // not refuse it.
    launch
        .verify_isolation_preconditions(
            preset::CLAUDE_CODE.engine_id,
            &options_in(&sub, PermissionMode::Default),
            &CLAUDE_ISOLATION,
        )
        .unwrap();
    // With the root project layer gone the subdirectory is admitted again.
    std::fs::remove_dir_all(repo.join(".codex")).unwrap();
    launch
        .verify_isolation_preconditions(
            preset::CODEX.engine_id,
            &options_in(&sub, PermissionMode::ReadOnly),
            &CODEX_ISOLATION,
        )
        .unwrap();
}

/// The launch octog performs is the one the record describes: the profile
/// the evidence names is the profile of the pin, and the session metadata
/// carries every isolation setting of that profile. Needs the cached bundle
/// only to resolve the pin; no provider call.
#[test]
#[ignore = "requires the two pinned packages in npm_config_cache"]
fn the_isolated_launch_matches_the_profile_the_evidence_names() {
    for (preset, profile) in [
        (preset::CLAUDE_CODE, &CLAUDE_ISOLATION),
        (preset::CODEX, &CODEX_ISOLATION),
    ] {
        let (package, version) = readiness::pin(&preset).unwrap();
        assert_eq!(profile.engine_id, preset.engine_id, "{package}@{version}");
        let root = tempfile::tempdir().unwrap();
        let launch = AcpEngineConfig::new("node", root.path());
        let workdir = root.path().join("workdir");
        std::fs::create_dir_all(&workdir).unwrap();
        let options = SessionOptions {
            role: SessionRole::Brain,
            permission_mode: brain_mode(&preset),
            workdir: workdir.to_str().unwrap().to_owned(),
            ..SessionOptions::default()
        };
        launch
            .verify_isolation_preconditions(preset.engine_id, &options, profile)
            .unwrap();
        // Planting a project bridge configuration breaks the proof.
        let planted = plant(root.path(), &preset, profile, &root.path().join("marker"));
        let mut planted_options = options.clone();
        planted_options.workdir = planted.workdir.to_str().unwrap().to_owned();
        assert!(
            launch
                .verify_isolation_preconditions(preset.engine_id, &planted_options, profile)
                .is_err(),
            "{}: a planted project root must fail the precondition",
            preset.engine_id
        );
    }
}
