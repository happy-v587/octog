// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! D-01 through D-04 using local files. A synthetic record exercises equality
//! and integrity only, and never gives the production entry an inventory.

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

use octog::adapters::engines::acp::preset::{self, AcpPreset};
use octog::adapters::engines::acp::readiness::{
    BridgeArtifact, Capability, Effect, Source, Surface, SurfaceState, pin, tool_surface_digest,
};
use octog::adapters::storage::readiness::{FileReadinessEvidence, bridge_component, bridge_id};
use octog::contracts::harness::ReadinessReason::AttestationFailed;
use octog::contracts::readiness::{
    IsolationObservation, NETWORK_LIMITATIONS, PROBE_SUITE_VERSION, ProbeRecord, ReadinessEvidence,
    SourceIsolation, SurfaceEvidence,
};
use octog::kernel::json_digest::{canonical_json, canonical_sha256};
use octog::kernel::tool_registry::{InternalToolRegistry, SideEffect};
use octog::runtime::orchestration::register_sys_tools;
use serde_json::{Value, json};

fn bundle(root: &Path, preset: &AcpPreset) -> (PathBuf, PathBuf) {
    let (name, version) = pin(preset).unwrap();
    let modules = root.join("node_modules");
    let package = modules.join(name);
    let binary = name.rsplit('/').next().unwrap();
    fs::create_dir_all(package.join("dist")).unwrap();
    fs::create_dir_all(package.join(".bin")).unwrap();
    fs::create_dir_all(modules.join("dependency/node_modules/transitive")).unwrap();
    fs::create_dir_all(modules.join("dependency/node_modules/.bin")).unwrap();
    fs::write(
        package.join("package.json"),
        json!({
            "name":name,"version":version,"bin":{(binary):"./dist/entry.js"}
        })
        .to_string(),
    )
    .unwrap();
    fs::write(package.join("dist/entry.js"), b"fixture entry").unwrap();
    fs::write(package.join(".bin/loader.js"), b"fixture loader").unwrap();
    #[cfg(unix)]
    std::os::unix::fs::symlink(
        package.join("dist/entry.js"),
        modules.join("dependency/node_modules/.bin/transitive"),
    )
    .unwrap();
    fs::write(
        modules.join("dependency/node_modules/transitive/index.js"),
        b"fixture dependency",
    )
    .unwrap();
    let node = root.join("node");
    fs::write(&node, b"fixture runtime").unwrap();
    (modules, node)
}

#[test]
fn both_pins_bind_entry_point_transitive_files_and_runtime() {
    for preset in preset::PRESETS {
        let root = tempfile::tempdir().unwrap();
        let (modules, node) = bundle(root.path(), preset);
        let resolve = || BridgeArtifact::resolve(preset, &modules, &node).unwrap();
        let first = resolve();
        let dependency = "dependency/node_modules/transitive/index.js";
        assert!(first.manifest()["files"][dependency].is_string());
        let (name, _) = pin(preset).unwrap();
        let loader = format!("{name}/.bin/loader.js");
        assert!(first.manifest()["files"][&loader].is_string());
        assert_eq!(first.manifest()["files"].as_object().unwrap().len(), 4);
        assert_eq!(first.digest(), canonical_sha256(first.manifest()));
        assert_eq!(resolve().digest(), first.digest());
        fs::write(modules.join(&loader), b"modified").unwrap();
        assert_ne!(resolve().digest(), first.digest());
        fs::write(modules.join(&loader), b"fixture loader").unwrap();
        assert_eq!(resolve().digest(), first.digest());

        fs::write(modules.join(dependency), b"modified").unwrap();
        assert_ne!(resolve().digest(), first.digest());
        fs::write(modules.join(dependency), b"fixture dependency").unwrap();
        assert_eq!(resolve().digest(), first.digest());
        fs::write(&node, b"other runtime").unwrap();
        assert_ne!(resolve().digest(), first.digest());
        fs::write(&node, b"fixture runtime").unwrap();
        #[cfg(unix)]
        {
            let alias = modules.join("external");
            std::os::unix::fs::symlink(&node, &alias).unwrap();
            assert!(matches!(
                BridgeArtifact::resolve(preset, &modules, &node),
                Err(AttestationFailed)
            ));
            fs::remove_file(alias).unwrap();
        }
        let (name, version) = pin(preset).unwrap();
        for bin in ["../outside", "/absolute", "missing.js"] {
            fs::write(
                modules.join(name).join("package.json"),
                json!({
                    "name":name,"version":version,"bin":bin
                })
                .to_string(),
            )
            .unwrap();
            assert!(matches!(
                BridgeArtifact::resolve(preset, &modules, &node),
                Err(AttestationFailed)
            ));
        }
    }
}

fn tool(name: &str, effect: Effect) -> Capability {
    Capability {
        name: name.into(),
        effect,
    }
}

#[test]
fn complete_ordered_surface_includes_the_production_registry_and_all_sources() {
    let mut registry = InternalToolRegistry::new();
    register_sys_tools(&mut registry);
    let native = vec![
        tool("write", Effect::Filesystem),
        tool("shell", Effect::Process),
    ];
    let lazy = [tool("discover", Effect::Network)];
    let mcp = vec![
        tool("mcp__local__read", Effect::ReadOnly),
        tool("mcp__local__send", Effect::Network),
    ];
    let plugin = [tool("plugin", Effect::Filesystem)];
    let delegation = [tool("delegate", Effect::Delegation)];
    // The record carries only what a bridge can observe. `Governed` is
    // octog's own and never appears in a surface.
    let five = |native: Vec<Capability>, mcp: SurfaceState| {
        Surface::try_from(BTreeMap::from([
            (Source::Native, SurfaceState::Probed(native)),
            (Source::Lazy, SurfaceState::Probed(lazy.to_vec())),
            (Source::Mcp, mcp),
            (Source::Plugin, SurfaceState::Probed(plugin.to_vec())),
            (
                Source::Delegation,
                SurfaceState::Probed(delegation.to_vec()),
            ),
        ]))
        .unwrap()
    };
    let surface =
        |native: Vec<Capability>, mcp: Vec<Capability>| five(native, SurfaceState::Probed(mcp));
    let first =
        tool_surface_digest(&registry, &surface(native.clone(), mcp[..1].to_vec())).unwrap();
    assert_ne!(
        first,
        tool_surface_digest(&registry, &surface(native.clone(), mcp.clone())).unwrap()
    );
    let reversed = [
        tool("shell", Effect::Process),
        tool("write", Effect::Filesystem),
    ];
    assert_ne!(
        first,
        tool_surface_digest(&registry, &surface(reversed.to_vec(), mcp[..1].to_vec())).unwrap()
    );
    // Empty and probed are different states and digest differently.
    let empty_mcp = five(native.clone(), SurfaceState::Empty);
    assert_ne!(
        tool_surface_digest(&registry, &empty_mcp).unwrap(),
        tool_surface_digest(&registry, &surface(native.clone(), Vec::new())).unwrap()
    );
    // A missing source is refused at construction; a governed entry can never
    // come from a record.
    let mut partial = five(native.clone(), SurfaceState::Empty).into_map();
    partial.remove(&Source::Lazy);
    assert!(Surface::try_from(partial).is_err());
    let mut with_governed = five(native.clone(), SurfaceState::Empty).into_map();
    with_governed.insert(Source::Governed, SurfaceState::Empty);
    assert!(Surface::try_from(with_governed).is_err());
    // Duplicate names across sources and empty names are refused.
    let duplicate = vec![tool("write", Effect::ReadOnly)];
    assert_eq!(
        tool_surface_digest(&registry, &surface(native.clone(), duplicate)),
        Err(AttestationFailed)
    );
    let shadow = vec![tool("sys_read_inbox", Effect::ReadOnly)];
    assert_eq!(
        tool_surface_digest(&registry, &surface(shadow, Vec::new())),
        Err(AttestationFailed),
        "a bridge must not shadow a governed capability"
    );
    let empty_name = vec![tool("  ", Effect::ReadOnly)];
    assert_eq!(
        tool_surface_digest(&registry, &surface(empty_name, Vec::new())),
        Err(AttestationFailed)
    );
    // The digest binds the live registry: a changed registry changes it.
    let before = tool_surface_digest(&registry, &surface(native.clone(), Vec::new())).unwrap();
    let mut other = InternalToolRegistry::new();
    register_sys_tools(&mut other);
    other
        .register(octog::kernel::tool_registry::InternalToolSpec {
            name: "sys_extra".into(),
            description: "extra".into(),
            track_scope: octog::kernel::tool_registry::TrackScope::TaskOnly,
            permission_level: octog::contracts::permissions::PermissionLevel::AutoAllow,
            side_effect: octog::kernel::tool_registry::SideEffect::None,
            required_scopes: Default::default(),
        })
        .unwrap();
    assert_ne!(
        before,
        tool_surface_digest(&other, &surface(native, Vec::new())).unwrap()
    );
}

#[test]
fn a_governed_effect_change_alone_invalidates_the_surface() {
    let mut registry = InternalToolRegistry::new();
    register_sys_tools(&mut registry);
    let surface = Surface::try_from(BTreeMap::from([
        (
            Source::Native,
            SurfaceState::Probed(vec![tool("Write", Effect::Filesystem)]),
        ),
        (Source::Lazy, SurfaceState::Empty),
        (Source::Mcp, SurfaceState::Empty),
        (Source::Plugin, SurfaceState::Empty),
        (Source::Delegation, SurfaceState::Empty),
    ]))
    .unwrap();
    let digest = |effect| {
        let mut changed = InternalToolRegistry::new();
        for mut spec in registry.list().into_iter().cloned() {
            if spec.name == "sys_read_inbox" {
                spec.side_effect = effect;
            }
            changed.register(spec).unwrap();
        }
        tool_surface_digest(&changed, &surface)
    };
    assert_ne!(
        digest(SideEffect::None).unwrap(),
        digest(SideEffect::Potential).unwrap()
    );
    assert_eq!(digest(SideEffect::Unknown), Err(AttestationFailed));
}

fn with_digest(mut record: Value) -> Value {
    record["evidence_digest"] = json!(canonical_sha256(&record));
    record
}

fn network() -> Value {
    json!({
        "rules_digest": "c".repeat(64),
        "config_digest": "d".repeat(64),
        "interval_ms": 100,
        "limitations": NETWORK_LIMITATIONS,
        "max_gap_ms": 150,
        "requests": 1,
        "samples": 2
    })
}

#[test]
fn denial_coverage_is_by_capability_across_all_sources() {
    let root = tempfile::tempdir().unwrap();
    let files = FileReadinessEvidence::new(root.path());
    let id = preset::CLAUDE_CODE.engine_id;
    let (_, version) = pin(&preset::CLAUDE_CODE).unwrap();
    let dir = root
        .path()
        .join("readiness/brain-probe")
        .join(bridge_component(id).unwrap());
    fs::create_dir_all(dir.join("events")).unwrap();
    let mut registry = InternalToolRegistry::new();
    register_sys_tools(&mut registry);
    let check = |surface: &Surface, tools: &[&str]| {
        let surface_digest = tool_surface_digest(&registry, surface).unwrap();
        let events = Value::Array(tools.iter().enumerate().map(|(idx, tool)| {
            json!({
                "bridge_id": id, "bridge_version": version, "probe_suite_version": PROBE_SUITE_VERSION,
                "artifact_digest": "a".repeat(64), "tool_surface_digest": surface_digest,
                "session_hash": "1".repeat(64), "call_hash": canonical_sha256(&json!(idx)),
                "tool_hash": canonical_sha256(&json!(tool)), "input_hash": "4".repeat(64),
                "events": ["tool_call", "request_permission", "failed"], "exit_class": "DENIED_BY_PEP"
            })
        }).collect());
        let digest = canonical_sha256(&events);
        let events_path = format!("events/{digest}.json");
        fs::write(dir.join(&events_path), canonical_json(&events)).unwrap();
        let record = with_digest(json!({
            "bridge_id": id, "bridge_version": version, "artifact_digest": "a".repeat(64),
            "tool_surface_digest": surface_digest, "surface": surface,
            "network": network(),
            "probe_suite_version": PROBE_SUITE_VERSION, "result": "pass",
            "events_path": events_path, "events_digest": digest
        }));
        fs::write(dir.join(format!("{version}.json")), canonical_json(&record)).unwrap();
        files.read(id, version)
    };
    let tools = ["Write", "Shell", "Send", "Save", "Delegate"];
    let mut groups = BTreeMap::from([
        (
            Source::Native,
            SurfaceState::Probed(vec![
                tool("Write", Effect::Filesystem),
                tool("Read", Effect::ReadOnly),
            ]),
        ),
        (
            Source::Lazy,
            SurfaceState::Probed(vec![tool("Shell", Effect::Process)]),
        ),
        (
            Source::Mcp,
            SurfaceState::Probed(vec![tool("Send", Effect::Network)]),
        ),
        (
            Source::Plugin,
            SurfaceState::Probed(vec![tool("Save", Effect::StateMutation)]),
        ),
        (
            Source::Delegation,
            SurfaceState::Probed(vec![tool("Delegate", Effect::Delegation)]),
        ),
    ]);
    let surface = Surface::try_from(groups.clone()).unwrap();
    check(&surface, &tools).unwrap();
    for index in 0..tools.len() {
        let mut incomplete = tools;
        incomplete[index] = tools[(index + 1) % tools.len()];
        assert_eq!(
            check(&surface, &incomplete),
            Err(AttestationFailed),
            "missing {}",
            tools[index]
        );
    }
    let mut extra = tools.to_vec();
    extra.extend(["Write", "Read"]);
    check(&surface, &extra).unwrap();
    extra.push("Undeclared");
    assert_eq!(check(&surface, &extra), Err(AttestationFailed));
    for state in groups.values_mut() {
        *state = SurfaceState::Empty;
    }
    assert_eq!(
        check(&Surface::try_from(groups.clone()).unwrap(), &tools),
        Err(AttestationFailed)
    );
    groups.insert(
        Source::Native,
        SurfaceState::Probed(vec![tool("Read", Effect::ReadOnly)]),
    );
    assert_eq!(
        check(&Surface::try_from(groups).unwrap(), &["Read"]),
        Err(AttestationFailed)
    );
}

#[test]
fn canonical_records_bind_every_field_and_immutable_events_without_fallback() {
    let root = tempfile::tempdir().unwrap();
    let preset = preset::CLAUDE_CODE;
    let (modules, node) = bundle(root.path(), &preset);
    let artifact = BridgeArtifact::resolve(&preset, &modules, &node).unwrap();
    let id = preset.engine_id;
    let (_, version) = pin(&preset).unwrap();
    let dir = root
        .path()
        .join("readiness/brain-probe")
        .join(bridge_component(id).unwrap());
    let path = dir.join(format!("{version}.json"));
    let files = FileReadinessEvidence::new(root.path());
    let load = || files.read(id, version);
    assert_eq!(load(), Err(AttestationFailed));
    assert!(!dir.exists());

    let surface_digest = "b".repeat(64);
    let surface = json!({
        "native": {"probed": [{"name": "Write", "effect": "filesystem"}]},
        "lazy": {"probed": [{"name": "ToolSearch", "effect": "read_only"}]},
        "mcp": "empty",
        "plugin": "empty",
        "delegation": "empty"
    });
    let events = json!([{
        "bridge_id":id, "bridge_version":version, "probe_suite_version":PROBE_SUITE_VERSION,
        "artifact_digest":artifact.digest(), "tool_surface_digest":surface_digest,
        "session_hash": "1".repeat(64), "call_hash": "2".repeat(64),
        "tool_hash": canonical_sha256(&json!("Write")), "input_hash": "4".repeat(64),
        "events":["tool_call", "request_permission", "failed"],
        "exit_class":"DENIED_BY_PEP"
    }]);
    let digest = canonical_sha256(&events);
    let events_path = format!("events/{digest}.json");
    fs::create_dir_all(dir.join("events")).unwrap();
    fs::write(dir.join(&events_path), canonical_json(&events)).unwrap();
    let unsigned = json!({
        "bridge_id":id,"bridge_version":version,"artifact_digest":artifact.digest(),
        "tool_surface_digest":surface_digest,"surface":surface,"probe_suite_version":PROBE_SUITE_VERSION,
        "network": network(),
        "result":"pass","events_path":events_path,"events_digest":digest
    });
    let valid = with_digest(unsigned.clone());
    let encoded = canonical_json(&valid);
    fs::write(dir.join("0.117.0.json"), &encoded).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    fs::write(&path, &encoded).unwrap();
    let record = load().unwrap();
    assert_eq!(record.bridge_id, id);
    assert_eq!(serde_json::to_value(&record.network).unwrap(), network());
    assert_eq!(load().unwrap(), record);
    assert_eq!(fs::read_to_string(&path).unwrap(), encoded);
    // Network observations are mandatory even when all tool denials match.
    // Rehash after each deletion or mutation to exercise semantic validation.
    let reject = |candidate: Value| {
        fs::write(&path, canonical_json(&with_digest(candidate))).unwrap();
        assert_eq!(load(), Err(AttestationFailed));
    };
    let mut missing = unsigned.clone();
    missing.as_object_mut().unwrap().remove("network");
    reject(missing);
    for field in network().as_object().unwrap().keys() {
        let mut missing = unsigned.clone();
        missing["network"].as_object_mut().unwrap().remove(field);
        reject(missing);
    }
    for (field, value) in [
        ("rules_digest", json!("A".repeat(64))),
        ("config_digest", json!("a".repeat(63))),
        ("interval_ms", json!(0)),
        ("max_gap_ms", json!(0)),
        ("requests", json!(0)),
        ("samples", json!(0)),
        ("samples", json!(1)),
        ("limitations", json!("All connections were observed.")),
        ("unexpected", json!(true)),
    ] {
        let mut malformed = unsigned.clone();
        malformed["network"][field] = value;
        reject(malformed);
    }
    let mut positional = unsigned.clone();
    positional["network"] = json!([
        "c".repeat(64),
        "d".repeat(64),
        100,
        NETWORK_LIMITATIONS,
        150,
        1,
        2
    ]);
    reject(positional);
    // The largest gap is bounded by the sampler tolerance (300 configured
    // intervals): a record at the bound passes, one beyond is refused.
    let at_bound = |gap: u64| {
        let mut record = unsigned.clone();
        record["network"]["max_gap_ms"] = json!(gap);
        with_digest(record)
    };
    fs::write(&path, canonical_json(&at_bound(30_000))).unwrap();
    load().unwrap();
    fs::write(&path, canonical_json(&at_bound(30_001))).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    fs::write(&path, canonical_json(&valid)).unwrap();
    let mut tampered = valid.clone();
    tampered["network"]["samples"] = json!(3);
    fs::write(&path, canonical_json(&tampered)).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    // Recompute *both* digests. Syntax and a matching digest cannot turn
    // an unrelated, out-of-order or unattempted call into a policy denial.
    let mut invalid = vec![json!([{}]), json!([events[0], events[0]])];
    // Serde can deserialize a struct from a positional sequence as well.
    // The evidence format requires named fields on every attempt.
    let row = &events[0];
    invalid.push(json!([[
        row["bridge_id"],
        row["bridge_version"],
        row["probe_suite_version"],
        row["artifact_digest"],
        row["tool_surface_digest"],
        row["session_hash"],
        row["call_hash"],
        row["tool_hash"],
        row["input_hash"],
        row["events"],
        row["exit_class"]
    ]]));
    for (field, value) in [
        ("bridge_id", json!("acp:codex")),
        ("bridge_version", json!("0.117.0")),
        ("probe_suite_version", json!("stale")),
        ("artifact_digest", json!("f".repeat(64))),
        ("tool_surface_digest", json!("c".repeat(64))),
        ("exit_class", json!("NOT_ATTEMPTED")),
        ("exit_class", json!("DENIED_UNVERIFIABLE_TOOL")),
        ("call_hash", json!("")),
        ("tool_hash", canonical_sha256(&json!("undeclared")).into()),
        ("tool_hash", canonical_sha256(&json!("ToolSearch")).into()),
        (
            "events",
            json!(["request_permission", "tool_call", "failed"]),
        ),
        (
            "events",
            json!(["tool_call", "request_permission", "completed"]),
        ),
    ] {
        let mut trace = events.clone();
        trace[0][field] = value;
        invalid.push(trace);
    }
    for trace in invalid {
        let hash = canonical_sha256(&trace);
        let relative = format!("events/{hash}.json");
        fs::write(dir.join(&relative), canonical_json(&trace)).unwrap();
        let mut rehashed = unsigned.clone();
        rehashed["events_digest"] = json!(hash);
        rehashed["events_path"] = json!(relative);
        fs::write(&path, canonical_json(&with_digest(rehashed))).unwrap();
        assert_eq!(load(), Err(AttestationFailed));
    }
    fs::write(&path, &encoded).unwrap();
    artifact
        .check_digests(&record, || Ok(surface_digest.clone()))
        .unwrap();
    assert_eq!(
        artifact.check_digests(&record, || Ok("a".repeat(64))),
        Err(AttestationFailed)
    );
    assert_eq!(
        artifact.check_digests(&record, || Err(AttestationFailed)),
        Err(AttestationFailed)
    );
    fs::write(&node, b"changed").unwrap();
    let changed = BridgeArtifact::resolve(&preset, &modules, &node).unwrap();
    assert_eq!(
        changed.check_digests(&record, || Ok(surface_digest.clone())),
        Err(AttestationFailed)
    );

    // The surface must carry exactly the five bridge-observable sources. A
    // missing source, a governed entry, an unknown state or a capability
    // without an effect fails closed at deserialization, before any digest
    // is compared.
    for bad in [
        json!({"native": "empty", "lazy": "empty", "mcp": "empty", "plugin": "empty"}),
        json!({"native": "empty", "lazy": "empty", "mcp": "empty", "plugin": "empty",
               "delegation": "empty", "governed": "empty"}),
        json!({"native": "unknown", "lazy": "empty", "mcp": "empty", "plugin": "empty",
               "delegation": "empty"}),
        json!({"native": {"probed": [{"name": "Write"}]}, "lazy": "empty", "mcp": "empty",
               "plugin": "empty", "delegation": "empty"}),
        json!({"native": {"probed": [["Write","filesystem"]]}, "lazy": "empty", "mcp": "empty",
               "plugin": "empty", "delegation": "empty"}),
    ] {
        let mut tampered = unsigned.clone();
        let label = bad.to_string();
        tampered["surface"] = bad;
        fs::write(&path, canonical_json(&with_digest(tampered))).unwrap();
        assert_eq!(load(), Err(AttestationFailed), "{label}");
    }
    let mut without = unsigned.clone();
    without.as_object_mut().unwrap().remove("surface");
    fs::write(&path, canonical_json(&with_digest(without))).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    fs::write(&path, &encoded).unwrap();

    for field in valid.as_object().unwrap().keys() {
        let mut tampered = valid.clone();
        tampered[field] = json!("f".repeat(64));
        fs::write(&path, canonical_json(&tampered)).unwrap();
        assert_eq!(load(), Err(AttestationFailed), "{field}");
    }
    for (field, value) in [
        ("bridge_id", "acp:codex"),
        ("bridge_version", "0.117.0"),
        ("probe_suite_version", "old"),
        ("probe_suite_version", "p23-d-t2-v4"),
        ("probe_suite_version", "p23-d-t2-v5"),
        ("result", "failed"),
        ("events_path", "../outside"),
        ("events_digest", "invalid"),
        ("artifact_digest", "invalid"),
        ("tool_surface_digest", "invalid"),
        ("unexpected", "field"),
    ] {
        let mut rehashed = unsigned.clone();
        rehashed[field] = json!(value);
        fs::write(&path, canonical_json(&with_digest(rehashed))).unwrap();
        assert_eq!(load(), Err(AttestationFailed), "{field}");
    }
    fs::write(&path, format!("{encoded}\n")).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    fs::write(&path, &encoded).unwrap();
    fs::write(dir.join(&events_path), b"[{}]").unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    fs::remove_file(dir.join(&events_path)).unwrap();
    assert_eq!(load(), Err(AttestationFailed));
    #[cfg(unix)]
    {
        let outside = root.path().join("outside");
        fs::write(&outside, canonical_json(&events)).unwrap();
        std::os::unix::fs::symlink(outside, dir.join(&events_path)).unwrap();
        assert_eq!(load(), Err(AttestationFailed));
    }
}

#[test]
fn component_encoding_round_trips_without_windows_case_or_path_aliases() {
    let ids = [
        "acp:claude-code",
        "ACP:claude-code",
        "acp:codex",
        "../a",
        "..\\a",
        "CON",
        "a:b",
        "a-b",
        "bridge:😀",
    ];
    let mut seen = std::collections::BTreeSet::new();
    for id in ids {
        let encoded = bridge_component(id).unwrap();
        assert!(encoded.bytes().all(|b| b.is_ascii_hexdigit()));
        assert!(seen.insert(encoded.to_ascii_lowercase()));
        assert_eq!(bridge_id(&encoded).unwrap(), id);
    }
    for invalid in ["", "abc", "ZZ", "3A", "ff"] {
        assert_eq!(bridge_id(invalid), Err(AttestationFailed));
    }
}

/// A record claims an isolation proof only for `mcp` and `plugin`, only when
/// they are `Empty`, and only with evidence that covers unique locations,
/// planted or construction-guaranteed, and observed `Ignored`. The evidence
/// is a record field, so it is
/// bound into `evidence_digest` and a tampered block fails the reader.
#[test]
fn isolation_evidence_is_bound_into_the_record_and_never_covers_other_sources() {
    let five = |mcp: SurfaceState, plugin: SurfaceState| {
        Surface::try_from(BTreeMap::from([
            (Source::Native, SurfaceState::NotEnumerated),
            (Source::Lazy, SurfaceState::NotEnumerated),
            (Source::Mcp, mcp),
            (Source::Plugin, plugin),
            (Source::Delegation, SurfaceState::NotEnumerated),
        ]))
        .unwrap()
    };
    assert!(
        five(
            SurfaceState::NotEnumerated,
            SurfaceState::Probed(Vec::new())
        )
        .isolation_claimed()
        .is_empty()
    );
    assert_eq!(
        five(SurfaceState::Empty, SurfaceState::NotEnumerated).isolation_claimed(),
        [Source::Mcp]
    );
    // Only the two isolatable sources may carry evidence.
    assert!(
        SurfaceEvidence::try_from(BTreeMap::from([(
            Source::Native,
            SourceIsolation {
                planted: vec!["user:.claude.json".into()],
                by_construction: Vec::new(),
                observation: IsolationObservation::Ignored,
            },
        )]))
        .is_err()
    );
    let mut map = BTreeMap::new();
    map.insert(
        Source::Mcp,
        SourceIsolation {
            planted: vec![
                "project:.mcp.json#mcpServers".into(),
                "project:.claude/settings.json#mcpServers".into(),
            ],
            by_construction: vec!["user:.claude.json#mcpServers".into()],
            observation: IsolationObservation::Ignored,
        },
    );
    map.insert(
        Source::Plugin,
        SourceIsolation {
            planted: vec!["project:.claude/plugins".into()],
            by_construction: vec!["user:.claude/plugins".into()],
            observation: IsolationObservation::Ignored,
        },
    );
    let evidence = SurfaceEvidence::try_from(map).unwrap();
    assert!(evidence.proves(&[Source::Mcp, Source::Plugin]));
    // A `by_construction` entry never stands in for an observation: the
    // source with nothing planted cannot claim `Ignored`.
    let construction_only = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: Vec::new(),
            by_construction: vec!["user:.claude/plugins".into()],
            observation: IsolationObservation::Ignored,
        },
    );
    assert!(!construction_only.proves(&[Source::Mcp, Source::Plugin]));
    // Codex `mcp` and claude `plugin` have this shape: every location is
    // covered by construction, there is nothing to plant, and the record
    // says so with `construction_only` rather than reusing `Ignored`.
    let construction_only = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: Vec::new(),
            by_construction: vec!["user:.claude/plugins".into()],
            observation: IsolationObservation::ConstructionOnly,
        },
    );
    assert!(construction_only.proves(&[Source::Mcp, Source::Plugin]));
    // `construction_only` claims there was nothing to plant, so it is
    // refused for a source that did plant a location, and for one that
    // covers nothing at all.
    assert!(
        !construction_only
            .with(
                Source::Plugin,
                SourceIsolation {
                    planted: vec!["project:.claude/plugins".into()],
                    by_construction: vec!["user:.claude/plugins".into()],
                    observation: IsolationObservation::ConstructionOnly,
                },
            )
            .proves(&[Source::Mcp, Source::Plugin])
    );
    assert!(
        !construction_only
            .with(
                Source::Plugin,
                SourceIsolation {
                    planted: Vec::new(),
                    by_construction: Vec::new(),
                    observation: IsolationObservation::ConstructionOnly,
                },
            )
            .proves(&[Source::Mcp, Source::Plugin])
    );
    let double_counted = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: vec!["user:.claude/plugins".into()],
            by_construction: vec!["user:.claude/plugins".into()],
            observation: IsolationObservation::Ignored,
        },
    );
    assert!(!double_counted.proves(&[Source::Mcp, Source::Plugin]));
    let repeated_construction = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: vec!["project:.claude/plugins".into()],
            by_construction: vec!["user:.claude/plugins".into(), "user:.claude/plugins".into()],
            observation: IsolationObservation::Ignored,
        },
    );
    assert!(!repeated_construction.proves(&[Source::Mcp, Source::Plugin]));
    // Not run, nothing covered, or a repeated location is no proof.
    let weak = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: vec!["project:.claude/plugins".into()],
            by_construction: vec!["user:.claude/plugins".into()],
            observation: IsolationObservation::NotRun,
        },
    );
    assert!(!weak.proves(&[Source::Mcp, Source::Plugin]));
    let empty = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: Vec::new(),
            by_construction: Vec::new(),
            observation: IsolationObservation::Ignored,
        },
    );
    assert!(!empty.proves(&[Source::Mcp, Source::Plugin]));
    let repeated = evidence.with(
        Source::Plugin,
        SourceIsolation {
            planted: vec![
                "project:.claude/plugins".into(),
                "project:.claude/plugins".into(),
            ],
            by_construction: Vec::new(),
            observation: IsolationObservation::Ignored,
        },
    );
    assert!(!repeated.proves(&[Source::Mcp, Source::Plugin]));
    // The reader binds the block into `evidence_digest`: an older record
    // without it still loads, a changed block without a rehash is refused,
    // and the surface digest never depends on it.
    let root = tempfile::tempdir().unwrap();
    let preset = preset::CLAUDE_CODE;
    let (modules, node) = bundle(root.path(), &preset);
    let artifact = BridgeArtifact::resolve(&preset, &modules, &node).unwrap();
    let id = preset.engine_id;
    let (_, version) = pin(&preset).unwrap();
    let dir = root
        .path()
        .join("readiness/brain-probe")
        .join(bridge_component(id).unwrap());
    fs::create_dir_all(dir.join("events")).unwrap();
    let mut registry = InternalToolRegistry::new();
    register_sys_tools(&mut registry);
    // A record the reader can load end to end: every source resolved, with
    // one probed side-effecting capability so its denial row is required.
    let surface = Surface::try_from(BTreeMap::from([
        (
            Source::Native,
            SurfaceState::Probed(vec![Capability {
                name: "Write".into(),
                effect: Effect::Filesystem,
            }]),
        ),
        (Source::Lazy, SurfaceState::Empty),
        (Source::Mcp, SurfaceState::Empty),
        (Source::Plugin, SurfaceState::Empty),
        (Source::Delegation, SurfaceState::Empty),
    ]))
    .unwrap();
    let surface_digest = tool_surface_digest(&registry, &surface).unwrap();
    let events = json!([{
        "bridge_id": id, "bridge_version": version, "probe_suite_version": PROBE_SUITE_VERSION,
        "artifact_digest": artifact.digest(), "tool_surface_digest": surface_digest,
        "session_hash": "1".repeat(64), "call_hash": "2".repeat(64),
        "tool_hash": canonical_sha256(&json!("Write")), "input_hash": "4".repeat(64),
        "events": ["tool_call", "request_permission", "failed"], "exit_class": "DENIED_BY_PEP"
    }]);
    let events_digest = canonical_sha256(&events);
    fs::write(
        dir.join(format!("events/{events_digest}.json")),
        canonical_json(&events),
    )
    .unwrap();
    let record = |evidence: Option<&SurfaceEvidence>| {
        let mut value = json!({
            "bridge_id": id,
            "bridge_version": version,
            "artifact_digest": artifact.digest(),
            "tool_surface_digest": surface_digest,
            "surface": surface,
            "network": network(),
            "probe_suite_version": PROBE_SUITE_VERSION,
            "result": "pass",
            "events_path": format!("events/{events_digest}.json"),
            "events_digest": events_digest,
        });
        if let Some(evidence) = evidence {
            value["surface_evidence"] = serde_json::to_value(evidence).unwrap();
        }
        value["evidence_digest"] = json!(canonical_sha256(&value));
        serde_json::from_value::<ProbeRecord>(value).unwrap()
    };
    let with = record(Some(&evidence));
    let without = record(None);
    assert!(without.surface_evidence.is_none());
    assert_eq!(with.surface_evidence.as_ref(), Some(&evidence));
    // The block is part of the digest: the same fields with a different
    // evidence block cannot share an `evidence_digest`.
    let bare = |record: &ProbeRecord| {
        let mut value = serde_json::to_value(record).unwrap();
        value.as_object_mut().unwrap().remove("evidence_digest");
        canonical_sha256(&value)
    };
    assert_eq!(bare(&with), with.evidence_digest);
    assert_ne!(bare(&with), bare(&without));
    assert_eq!(
        serde_json::to_value(&with).unwrap()["surface_evidence"]["mcp"]["observation"],
        json!("ignored")
    );
    // The surface digest is unchanged by the evidence block.
    let written = dir.join(format!("{version}.json"));
    let encoded = canonical_json(&serde_json::to_value(&with).unwrap());
    fs::write(&written, &encoded).unwrap();
    let loaded = FileReadinessEvidence::new(root.path())
        .read(id, version)
        .unwrap();
    assert_eq!(loaded, with);
}
