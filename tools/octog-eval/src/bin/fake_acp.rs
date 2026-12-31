// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Independently built fake ACP executable for the real-binary end-to-end target (Issue #66).
//!
//! The octog binary launches its pinned harnesses through `npx` (and, for the admission probe,
//! `node <entry>`). The end-to-end runner puts two shell shims named `npx` and `node` first on
//! the isolated `PATH`; each shim `exec`s this executable with the same arguments plus
//! `--control <dir>`. This executable then speaks just enough of ACP over newline-delimited
//! JSON-RPC to drive one text-only turn, and behaves according to the scenario file in the
//! control directory:
//!
//! - `complete`: answers the handshake and every prompt, exits on stdin EOF;
//! - `exit-on-start`: exits with status 7 before answering anything;
//! - `hang`: never answers the handshake, exits on stdin EOF;
//! - `hang-prompt`: answers the handshake, never answers a prompt, exits on stdin EOF;
//! - `hold-pipes`: answers the handshake, spawns a grandchild that inherits the pipes and
//!   ignores stdin EOF, so only a signal to the whole process tree reclaims it.
//!
//! Every process writes its pid below `<control>/pids/`, so the runner can prove that no
//! process of the fake survives the octog binary. Every line received is appended to
//! `<control>/wire.log` as evidence; it contains no credentials (the fake never reads any).

#![forbid(unsafe_code)]

use std::io::{BufRead, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Duration;

use octog_eval::e2e::admission::FAKE_BRIDGE_TOOL;
use serde_json::{Value, json};

const EXIT_ON_START: i32 = 7;

/// Parsed command line.
struct Options {
    control: PathBuf,
    /// Set when this process is the pipe-holding grandchild of a fake agent.
    hold_pipes: bool,
}

fn parse_args(args: impl Iterator<Item = String>) -> Option<Options> {
    let mut control = None;
    let mut hold_pipes = false;
    let mut rest = args.peekable();
    while let Some(arg) = rest.next() {
        match arg.as_str() {
            "--control" => control = Some(PathBuf::from(rest.next()?)),
            "--hold-pipes" => hold_pipes = true,
            other if other.starts_with("--") => return None,
            // Positional arguments belong to the harness octog asked for; the fake ignores them.
            _ => {}
        }
    }
    Some(Options {
        control: control?,
        hold_pipes,
    })
}

fn main() -> ExitCode {
    let Some(options) = parse_args(std::env::args().skip(1)) else {
        eprintln!("usage: octog-e2e-fake-acp --control <dir> [harness arguments...]");
        return ExitCode::from(2);
    };
    let control = options.control;
    let _ = std::fs::create_dir_all(control.join("pids"));
    if options.hold_pipes {
        // The grandchild: it exists only to hold the inherited pipes until a signal ends it.
        record_pid(&control, std::process::id());
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    let scenario = std::fs::read_to_string(control.join(scenario_file(&control)))
        .unwrap_or_default()
        .trim()
        .to_string();
    if scenario.is_empty() {
        eprintln!("fake ACP: the control directory names no scenario");
        return ExitCode::from(2);
    }
    record_pid(&control, std::process::id());
    if scenario == "exit-on-start" {
        return ExitCode::from(EXIT_ON_START as u8);
    }
    if scenario == "hold-pipes" {
        spawn_pipe_holder(&control);
    }
    let hold = scenario == "hold-pipes";
    serve(&control, &scenario, hold)
}

/// Names the scenario file of the harness octog asked for: `codex-acp` for the Codex bridge,
/// `claude-agent-acp` for the Claude bridge (its launch names the package, or the entry point
/// below that package). The default is the Claude bridge, the brain.
fn scenario_file(control: &std::path::Path) -> PathBuf {
    let codex = std::env::args()
        .skip(1)
        .any(|arg| arg.contains("codex-acp"));
    control.join(if codex {
        "scenario-codex"
    } else {
        "scenario-claude"
    })
}

/// Appends `pid` to the pid ledger the runner inspects after the octog binary exits.
fn record_pid(control: &std::path::Path, pid: u32) {
    let _ = std::fs::write(control.join("pids").join(pid.to_string()), b"");
}

/// Starts a grandchild that inherits stdin, stdout and stderr and sleeps for a long time.
///
/// A grandchild that holds the pipes is what `npx -> node` produces on a real host: killing
/// only the direct child leaves it running, the pipes never reach EOF and the octog transport
/// never finishes. Reclaiming the whole tree is the behaviour under test.
fn spawn_pipe_holder(control: &std::path::Path) {
    let holder = std::env::current_exe().map(|exe| {
        std::process::Command::new(exe)
            .arg("--control")
            .arg(control)
            .arg("--hold-pipes")
            .stdin(std::process::Stdio::inherit())
            .stdout(std::process::Stdio::inherit())
            .stderr(std::process::Stdio::inherit())
            .spawn()
    });
    match holder {
        Ok(Ok(mut child)) => {
            record_pid(control, child.id());
            // Never wait on the grandchild in the protocol loop: it exists to be reclaimed.
            std::thread::spawn(move || {
                let _ = child.wait();
            });
        }
        _ => eprintln!("fake ACP: the pipe-holding grandchild could not be started"),
    }
}

/// Serves the ACP subset until stdin EOF or a signal.
fn serve(control: &std::path::Path, scenario: &str, hold: bool) -> ExitCode {
    let artifact_digest = std::fs::read_to_string(control.join("artifact_digest"))
        .map(|value| value.trim().to_string())
        .ok();
    let mut log = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(control.join("wire.log"))
        .ok();
    let mut stdout = std::io::stdout().lock();
    let stdin = std::io::stdin();
    let hanging = scenario == "hang";
    let hang_prompt = scenario == "hang-prompt";
    let mut sessions = 0u32;
    // The launch digest octog binds the manifest to. It arrives on `session/new`; the
    // `session/set_mode` request of this SDK version carries no `_meta`, so the echo on the
    // mode answer reuses the digest of the session it belongs to.
    let mut launch_digest = String::new();
    for line in stdin.lock().lines() {
        let Ok(line) = line else {
            break;
        };
        if let Some(log) = log.as_mut() {
            let _ = writeln!(log, "{line}");
        }
        if hanging {
            continue;
        }
        let Ok(message) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if hang_prompt && message.get("method").and_then(Value::as_str) == Some("session/prompt") {
            // The turn never ends: the binary's own budget or the runner's deadline must.
            continue;
        }
        if let Some(digest) = message
            .pointer("/params/_meta/octog/launchDigest")
            .and_then(Value::as_str)
        {
            launch_digest = digest.to_string();
        }
        for message in answer(
            &message,
            artifact_digest.as_deref(),
            &launch_digest,
            &mut sessions,
        )
        .into_iter()
        .flatten()
        {
            let mut wire = message.to_string();
            wire.push('\n');
            if stdout.write_all(wire.as_bytes()).is_err() || stdout.flush().is_err() {
                return ExitCode::FAILURE;
            }
        }
    }
    if hold {
        // The scenario exists to be reclaimed by a signal: stdin EOF must not end it.
        loop {
            std::thread::sleep(Duration::from_secs(60));
        }
    }
    ExitCode::SUCCESS
}

/// The responses to one client message: nothing for notifications, one response for a
/// request, or a text chunk followed by the terminal response for a prompt.
fn answer(
    message: &Value,
    artifact_digest: Option<&str>,
    launch_digest: &str,
    sessions: &mut u32,
) -> Option<Vec<Value>> {
    let id = message.get("id")?.clone();
    let method = message.get("method")?.as_str()?;
    let params = message.get("params").cloned().unwrap_or(Value::Null);
    let request = |result: Value| json!({"jsonrpc": "2.0", "id": id, "result": result});
    let responses = match method {
        "initialize" => vec![request(json!({
            "protocolVersion": 1,
            "agentCapabilities": {
                "loadSession": false,
                "promptCapabilities": {},
                "mcpCapabilities": {},
                "sessionCapabilities": {},
                "auth": {"status": {}}
            },
            "authMethods": [{
                "id": "api-key",
                "name": "Synthetic test key",
                "description": "Accepts any value; the end-to-end target passes a synthetic one."
            }]
        }))],
        "authenticate" => vec![request(json!({}))],
        "auth/status" => vec![request(json!({"state": "authenticated"}))],
        "session/new" => {
            *sessions += 1;
            vec![request(
                json!({"sessionId": format!("fake-session-{sessions}")}),
            )]
        }
        "session/set_mode" => {
            vec![request(
                json!({"_meta": {"octog": manifest(launch_digest, artifact_digest)}}),
            )]
        }
        "session/prompt" => vec![
            json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": {
                    "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null),
                    "update": {
                        "sessionUpdate": "agent_message_chunk",
                        "content": {"type": "text", "text": "done"}
                    }
                }
            }),
            request(json!({"stopReason": "end_turn"})),
        ],
        other => vec![json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": {"code": -32601, "message": format!("method not found: {other}")}
        })],
    };
    Some(responses)
}

/// The capability manifest octog admits for the brain (octog/octog#115): every bridge
/// source enumerated, the native source declaring the one synthetic tool the readiness
/// record confines and the others empty, bound to the launch digest octog sent and to the
/// artifact digest octog resolved. The record and manifest types carry no camel-case rename,
/// so the wire uses the Rust field names. Without an artifact digest (the worker probes) the
/// field is empty and octog does not verify the manifest.
fn manifest(launch_digest: &str, artifact_digest: Option<&str>) -> Value {
    let empty = json!({"complete": []});
    json!({
        "version": "1",
        "bridge_id": "acp:claude-code",
        "bridge_version": "0.117.1",
        "artifact_digest": artifact_digest.unwrap_or(""),
        "launch_digest": launch_digest,
        "sources": {
            "native": {"complete": [{"name": FAKE_BRIDGE_TOOL, "effect": "process"}]},
            "lazy": empty,
            "mcp": empty,
            "plugin": empty,
            "delegation": empty
        }
    })
}
