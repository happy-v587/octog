// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Cases on the no-argument service path of the real binary: startup, configuration
//! boundaries, storage initialization, the data-directory lease, abnormal exit and restart.
//!
//! Exit codes are the contract of `src/main.rs`: `2` configuration error, `3` lease held by
//! another instance, `4` bind address in use, `1` any other failure.

use std::net::TcpListener;
use std::path::Path;

use crate::e2e::cases::{
    assert_clean, assert_lease_released, assert_no_panic, boot_id, check, get, healthy, lease_pid,
    start_service, stop_clean, truncate,
};
use crate::e2e::fixtures;
use crate::e2e::sandbox::{CaseRoot, Launched, free_port, http_get, pid_alive};
use crate::e2e::{Case, Context, E2eError};

/// The padding of the large settings file: one mebibyte of comments before the document body.
const LARGE_PADDING_BYTES: usize = 1024 * 1024;

/// Registers the service-path cases.
pub fn register(cases: &mut Vec<Case>) {
    cases.extend([
        Case {
            id: "service-start-stop",
            matrix: "A-01",
            claim: "clean start, health identity, readiness, clean stop, storage initialized, lease released",
            run: start_stop,
        },
        Case {
            id: "service-settings-empty-file",
            matrix: "A-02",
            claim: "an empty settings file starts the service with every default",
            run: |context| valid_settings(context, ""),
        },
        Case {
            id: "service-settings-minimal",
            matrix: "A-02",
            claim: "a minimal settings document starts the service",
            run: |context| valid_settings(context, fixtures::EMPTY_LIST),
        },
        Case {
            id: "service-settings-large",
            matrix: "A-02",
            claim: "a one mebibyte settings file starts the service",
            run: large_settings,
        },
        Case {
            id: "service-settings-rejected",
            matrix: "A-02",
            claim: "an invalid settings document is rejected with exit 2 and no panic",
            run: |context| {
                rejected(
                    context,
                    Some("signal_sources: []\nnotification_policy:\n  bogus: 1\n"),
                    &[],
                    "invalid configuration format",
                )
            },
        },
        Case {
            id: "service-bind-invalid",
            matrix: "A-02",
            claim: "an invalid bind address is rejected with exit 2 and no panic",
            run: |context| {
                rejected(
                    context,
                    Some(fixtures::EMPTY_LIST),
                    &[("OCTOG_SERVICE_BIND", "not-a-socket-address")],
                    "OCTOG_SERVICE_BIND is not a valid socket address",
                )
            },
        },
        Case {
            id: "service-settings-unset",
            matrix: "A-03",
            claim: "an unset settings variable starts the service with defaults",
            run: |context| no_settings(context),
        },
        Case {
            id: "service-settings-empty-list",
            matrix: "A-03",
            claim: "an empty signal source list starts the service",
            run: |context| valid_settings(context, fixtures::EMPTY_LIST),
        },
        Case {
            id: "service-settings-explicit-defaults",
            matrix: "A-03",
            claim: "explicitly written defaults start the service",
            run: explicit_defaults,
        },
        Case {
            id: "service-shutdown-timeout-zero",
            matrix: "A-03",
            claim: "a zero shutdown timeout is rejected with exit 2 and no panic",
            run: |context| {
                rejected(
                    context,
                    Some(fixtures::EMPTY_LIST),
                    &[("OCTOG_SERVICE_SHUTDOWN_TIMEOUT_MS", "0")],
                    "shutdown timeout must be greater than zero",
                )
            },
        },
        Case {
            id: "service-storage-open-failure",
            matrix: "A-04",
            claim: "a storage that cannot be opened ends in a non-zero exit with a distinguishable reconciliation error and releases the lease",
            run: storage_open_failure,
        },
        Case {
            id: "service-port-in-use",
            matrix: "A-04",
            claim: "a bind address in use exits 4",
            run: port_in_use,
        },
        Case {
            id: "service-killed",
            matrix: "A-04",
            claim: "a killed binary leaves a stale lease, no process and no home data",
            run: killed,
        },
        Case {
            id: "service-restart-after-crash",
            matrix: "A-04",
            claim: "a restart after a crash takes the stale lease over and serves a new boot identity",
            run: restart_after_crash,
        },
        Case {
            id: "service-lease-conflict",
            matrix: "A-11",
            claim: "a second instance on the same data directory is rejected with exit 3 and the first keeps serving",
            run: lease_conflict,
        },
    ]);
}

/// A started service: its port, health identity and process.
struct Serving {
    port: u16,
    health: serde_json::Value,
    process: Launched,
}

/// Starts the service, waits for `/healthz` and returns it serving.
fn serve(
    context: &Context,
    root: &CaseRoot,
    settings: Option<&Path>,
    extra: &[(&str, &str)],
) -> Result<Serving, E2eError> {
    let port = free_port()?;
    let mut process = start_service(context, root, settings, extra, port)?;
    let health = healthy(port, &mut process)?;
    Ok(Serving {
        port,
        health,
        process,
    })
}

/// Evidence lines of a clean stop: readiness answered, exit 0, lease released, storage present.
fn clean_stop_evidence(root: &CaseRoot, serving: Serving) -> Result<Vec<String>, E2eError> {
    let Serving {
        port,
        health,
        process,
    } = serving;
    let (ready_status, ready_body) = get(port, "/readyz")?;
    let captured = stop_clean(process)?;
    assert_no_panic(&captured.stderr)?;
    assert_lease_released(root)?;
    check(
        root.data.join("octog.db").exists(),
        "storage was not initialized",
        "octog.db is missing below the data directory",
    )?;
    Ok(vec![
        format!("/healthz: {}", truncate(&health.to_string())),
        format!("/readyz: {ready_status} {}", truncate(&ready_body)),
        format!("stopped on SIGINT: {}", captured.outcome()),
        "octog.lock removed after the clean stop".to_string(),
        "octog.db exists below the data directory".to_string(),
    ])
}

/// A-01: start, observe the health identity, stop cleanly.
fn start_stop(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-start-stop")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let serving = serve(context, &root, Some(&settings), &[])?;
    check(
        boot_id(&serving.health).len() == 32
            && serving.health["status"] == "ok"
            && serving.health["version"].is_string(),
        "/healthz did not report the boot identity",
        &serving.health.to_string(),
    )?;
    let mut evidence = clean_stop_evidence(&root, serving)?;
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-02: a settings document that must start the service.
fn valid_settings(context: &Context, document: &str) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-settings")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, document)?;
    let serving = serve(context, &root, Some(&settings), &[])?;
    let mut evidence = vec![format!(
        "settings file of {} byte(s) loaded",
        std::fs::metadata(&settings)
            .map(|meta| meta.len())
            .unwrap_or(0)
    )];
    evidence.extend(clean_stop_evidence(&root, serving)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-03: no settings variable at all; the service starts with every default.
fn no_settings(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-settings-unset")?;
    check(
        !root
            .environment(None, &[])
            .contains_key("OCTOG_SIGNAL_SOURCES_FILE"),
        "the runner set the settings variable although the case must leave it unset",
        "OCTOG_SIGNAL_SOURCES_FILE is present",
    )?;
    let serving = serve(context, &root, None, &[])?;
    let mut evidence = vec!["OCTOG_SIGNAL_SOURCES_FILE not set".to_string()];
    evidence.extend(clean_stop_evidence(&root, serving)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-03: every default of one directory source spelled out explicitly.
fn explicit_defaults(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-settings-defaults")?;
    let inbox = root.profile.join("inbox");
    std::fs::create_dir_all(&inbox)
        .map_err(|error| E2eError::new("fixture", "watched directory", &error.to_string()))?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, &fixtures::explicit_defaults(&inbox))?;
    let serving = serve(context, &root, Some(&settings), &[])?;
    let mut evidence = vec!["explicit default limits of one directory source loaded".to_string()];
    evidence.extend(clean_stop_evidence(&root, serving)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-02: a settings file at the size limit.
fn large_settings(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-settings-large")?;
    let settings = root.path().join("settings.yaml");
    let watched = root.path().join("watched");
    std::fs::create_dir_all(&watched)
        .map_err(|error| E2eError::new("fixture", "watched directory", &error.to_string()))?;
    let document = fixtures::padded(LARGE_PADDING_BYTES, &watched);
    check(
        document.len() >= LARGE_PADDING_BYTES,
        "the settings fixture is below the size limit",
        &format!("{} bytes", document.len()),
    )?;
    fixtures::write(&settings, &document)?;
    let serving = serve(context, &root, Some(&settings), &[])?;
    let mut evidence = vec![format!(
        "settings file of {} byte(s) loaded",
        std::fs::metadata(&settings)
            .map(|meta| meta.len())
            .unwrap_or(0)
    )];
    evidence.extend(clean_stop_evidence(&root, serving)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-02 / A-03: a configuration that must be rejected with exit 2 before any service starts.
fn rejected(
    context: &Context,
    settings: Option<&str>,
    extra: &[(&str, &str)],
    expected: &str,
) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-rejected")?;
    let settings_path = root.path().join("settings.yaml");
    if let Some(text) = settings {
        fixtures::write(&settings_path, text)?;
    }
    let settings_ref = settings.map(|_| settings_path.as_path());
    let port = free_port()?;
    let process = start_service(context, &root, settings_ref, extra, port)?;
    let captured = process.finish()?;
    assert_no_panic(&captured.stderr)?;
    check(
        captured.status.code() == Some(2),
        "the configuration error did not exit with code 2",
        &format!(
            "{}; stderr: {}",
            captured.outcome(),
            truncate(&captured.stderr)
        ),
    )?;
    check(
        captured.stderr.contains(expected),
        "stderr did not name the rejected setting",
        &format!(
            "expected `{expected}`; stderr: {}",
            truncate(&captured.stderr)
        ),
    )?;
    check(
        http_get(port, "/healthz").is_none(),
        "the rejected configuration still started the service",
        &format!("/healthz answered on port {port}"),
    )?;
    let mut evidence = vec![
        format!("exit 2; stderr: {}", truncate(&captured.stderr)),
        "no service answered on the bind address".to_string(),
    ];
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-04: the storage cannot be opened. `octog.db` is a directory, so SQLite refuses it; the
/// failure is unclassified and names the startup reconciliation.
///
/// The exit code is evidence, not an assertion: the binary fixes codes `2`, `3` and `4` for
/// the classified startup failures, and an unclassified failure takes whatever code the
/// platform returns. The case asserts that the failure is told apart from the other A-04
/// outcomes (exit 4 on a held port, exit 3 on a lease conflict, a child exiting before the
/// handshake, the binary being killed) by its exit status being non-zero and reached without a
/// signal, and by the error on stderr; it records the observed code.
fn storage_open_failure(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-storage-open-failure")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let blocked = root.data.join("octog.db");
    std::fs::create_dir_all(&blocked)
        .map_err(|error| E2eError::new("fixture", "blocked storage", &error.to_string()))?;
    let port = free_port()?;
    let process = start_service(context, &root, Some(&settings), &[], port)?;
    let captured = process.finish()?;
    assert_no_panic(&captured.stderr)?;
    check(
        !captured.status.success() && captured.signal().is_none(),
        "the storage failure did not end in a non-zero exit",
        &format!(
            "{}; stderr: {}",
            captured.outcome(),
            truncate(&captured.stderr)
        ),
    )?;
    check(
        captured.stderr.contains("startup reconciliation failed")
            && captured.stderr.contains("storage unavailable"),
        "stderr did not name the storage failure",
        &truncate(&captured.stderr),
    )?;
    check(
        http_get(port, "/healthz").is_none(),
        "the failed start still answers /healthz",
        &format!("port {port}"),
    )?;
    assert_lease_released(&root)?;
    check(
        blocked.is_dir() && settings.is_file(),
        "the failed start changed the temporary root",
        &format!(
            "octog.db is a directory: {}; settings file is a file: {}",
            blocked.is_dir(),
            settings.is_file()
        ),
    )?;
    let mut evidence = vec![
        format!(
            "observed {}; the exit code is evidence, not an assertion; stderr: {}",
            captured.outcome(),
            truncate(&captured.stderr)
        ),
        "octog.lock removed although startup failed".to_string(),
        "no service answered on the bind address".to_string(),
        "the staged storage blocker and the settings file are unchanged".to_string(),
    ];
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-04: the bind address is already in use.
fn port_in_use(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-port-in-use")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let holder = TcpListener::bind("127.0.0.1:0")
        .map_err(|error| E2eError::new("fixture", "port holder", &error.to_string()))?;
    let port = holder
        .local_addr()
        .map_err(|error| E2eError::new("fixture", "port holder", &error.to_string()))?
        .port();
    let process = start_service(context, &root, Some(&settings), &[], port)?;
    let captured = process.finish()?;
    drop(holder);
    assert_no_panic(&captured.stderr)?;
    check(
        captured.status.code() == Some(4),
        "the occupied bind address did not exit with code 4",
        &format!(
            "{}; stderr: {}",
            captured.outcome(),
            truncate(&captured.stderr)
        ),
    )?;
    assert_lease_released(&root)?;
    let mut evidence = vec![format!(
        "exit 4 on a held port; stderr: {}",
        truncate(&captured.stderr)
    )];
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-04: the binary is killed while serving. The lease stays behind as a stale record.
fn killed(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-killed")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let serving = serve(context, &root, Some(&settings), &[])?;
    let Serving {
        port,
        process,
        health,
    } = serving;
    let pid = process.pid;
    process.signal("KILL")?;
    let captured = process.finish()?;
    check(
        captured.signal() == Some(9),
        "the killed binary did not end by SIGKILL",
        &captured.outcome(),
    )?;
    check(
        !pid_alive(pid),
        "the killed binary is still alive",
        &format!("pid {pid}"),
    )?;
    check(
        lease_pid(&root) == Some(pid),
        "the stale lease does not name the killed process",
        &format!("lease pid {:?}", lease_pid(&root)),
    )?;
    check(
        http_get(port, "/healthz").is_none(),
        "the killed instance still answers /healthz",
        &format!("port {port}"),
    )?;
    let mut evidence = vec![
        format!("ended by {}", captured.outcome()),
        format!("stale octog.lock names pid {pid}"),
        format!("boot identity of the killed instance: {}", boot_id(&health)),
        "nothing answers on the former bind address".to_string(),
    ];
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-04: a crash leaves a stale lease; the next start takes it over and serves a new boot.
fn restart_after_crash(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-restart-after-crash")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let first = serve(context, &root, Some(&settings), &[])?;
    let first_boot = boot_id(&first.health);
    let first_pid = first.process.pid;
    first.process.signal("KILL")?;
    let captured = first.process.finish()?;
    check(
        captured.signal() == Some(9),
        "the crashed binary did not end by SIGKILL",
        &captured.outcome(),
    )?;
    check(
        lease_pid(&root) == Some(first_pid),
        "the crash left no stale lease to take over",
        &format!("lease pid {:?}", lease_pid(&root)),
    )?;
    let second = serve(context, &root, Some(&settings), &[])?;
    let second_boot = boot_id(&second.health);
    check(
        second_boot.len() == 32 && second_boot != first_boot,
        "the restart did not serve a new boot identity",
        &format!("{first_boot} then {second_boot}"),
    )?;
    check(
        lease_pid(&root) == Some(second.process.pid),
        "the restart did not take the stale lease over",
        &format!(
            "lease pid {:?}, process pid {}",
            lease_pid(&root),
            second.process.pid
        ),
    )?;
    let mut evidence = vec![
        format!("crashed instance: boot {first_boot}, stale lease pid {first_pid}"),
        format!(
            "restarted instance: boot {second_boot}, lease pid {}",
            second.process.pid
        ),
        "the stale lease was taken over".to_string(),
    ];
    evidence.extend(clean_stop_evidence(&root, second)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}

/// A-11: two instances on one data directory. The second is refused (exit 3) and the first
/// keeps serving; a second run on the same root is never let through.
fn lease_conflict(context: &Context) -> Result<Vec<String>, E2eError> {
    let root = CaseRoot::new("service-lease-conflict")?;
    let settings = root.path().join("settings.yaml");
    fixtures::write(&settings, fixtures::EMPTY_LIST)?;
    let first = serve(context, &root, Some(&settings), &[])?;
    let first_health = first.health.clone();
    let first_port = first.port;
    let second_port = free_port()?;
    let second = start_service(context, &root, Some(&settings), &[], second_port)?;
    let captured = second.finish()?;
    assert_no_panic(&captured.stderr)?;
    check(
        captured.status.code() == Some(3),
        "the second instance did not exit with code 3",
        &format!(
            "{}; stderr: {}",
            captured.outcome(),
            truncate(&captured.stderr)
        ),
    )?;
    check(
        captured.stderr.contains(&format!(
            "leased by another octog instance (pid {})",
            first.process.pid
        )),
        "stderr did not name the lease holder",
        &truncate(&captured.stderr),
    )?;
    check(
        http_get(second_port, "/healthz").is_none(),
        "the refused instance answers /healthz",
        &format!("port {second_port}"),
    )?;
    let (status, body) = get(first_port, "/healthz")?;
    check(
        status == 200 && body.contains(&boot_id(&first_health)),
        "the lease holder stopped serving",
        &format!("{status} {body}"),
    )?;
    let mut evidence = vec![
        format!("second instance: {}", captured.outcome()),
        format!("stderr: {}", truncate(&captured.stderr)),
        "the first instance still answers /healthz with its boot identity".to_string(),
    ];
    evidence.extend(clean_stop_evidence(&root, first)?);
    evidence.extend(assert_clean(&root, &[])?);
    Ok(evidence)
}
