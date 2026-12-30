// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Supplementary Phase 5 acceptance for the rows of the slice contract that the
//! closeout matrix did not cover (#97, verification-only).
//!
//! Every test here asserts the behaviour the contract row names. Where the
//! production code has no path that could exhibit the behaviour, the test pins
//! the observable gap (for example: an offloaded entry is reported but no
//! reference carries it, and no rotation handoff exists) so that the closing
//! comment can record FAIL against a named test rather than against an
//! absence. No test in this file may be satisfied by changing production code
//! from inside this slice.

use std::sync::Arc;

use octog::{
    adapters::storage::sqlite::memory_fts::SqliteFtsMemoryRepository,
    contracts::{
        errors::MemoryError,
        memory::{MemoryKind, MemoryStatus, MemoryWrite},
    },
    kernel::context_budget::{ContextBudget, ContextEntry, ContextSlot},
    runtime::{context_manager::RuntimeContextManager, memory_manager::MemoryManager},
};
use tempfile::TempDir;

fn entry(slot: ContextSlot, content: &str, token_count: usize) -> ContextEntry {
    ContextEntry {
        slot,
        content: content.to_string(),
        token_count,
    }
}

fn write(kind: MemoryKind, title: &str, body: &str) -> MemoryWrite {
    MemoryWrite {
        kind,
        title: title.to_string(),
        body: body.to_string(),
        source: "user:test".to_string(),
        status: MemoryStatus::Pending,
    }
}

async fn open_manager(temp: &TempDir, deny_patterns: Vec<String>) -> MemoryManager {
    let root = temp.path().join("memory");
    std::fs::create_dir_all(&root).expect("create memory root");
    let database = temp.path().join("octog.db");
    let repository = SqliteFtsMemoryRepository::open(&root, &database)
        .await
        .expect("open repository");
    MemoryManager::new(Arc::new(repository), deny_patterns)
}

// A-06 (Q-5SLOT a): all five slots are independent and overflow is per slot.
#[test]
fn five_slots_are_independent_and_overflow_is_per_slot() {
    let manager = RuntimeContextManager::new(ContextBudget {
        identity: 10,
        core_memory: 20,
        dynamic_scope: 30,
        working_history: 40,
        retrieval: 25,
    });
    let mut entries = Vec::new();
    let mut expected_included = 0_usize;
    for (slot, budget) in [
        (ContextSlot::Identity, 10_usize),
        (ContextSlot::CoreMemory, 20),
        (ContextSlot::DynamicScope, 30),
        (ContextSlot::WorkingHistory, 40),
        (ContextSlot::Retrieval, 25),
    ] {
        entries.push(entry(slot, "fill", budget));
        expected_included += 1;
    }
    for slot in [
        ContextSlot::Identity,
        ContextSlot::CoreMemory,
        ContextSlot::DynamicScope,
        ContextSlot::WorkingHistory,
        ContextSlot::Retrieval,
    ] {
        entries.push(entry(slot, "overflow", 1));
    }
    let (included, references) = manager.assemble(entries);
    assert_eq!(included.len(), expected_included, "one fill per slot fits");
    assert_eq!(references.len(), 5, "one overflow per slot is offloaded");
    assert!(
        references
            .iter()
            .all(|reference| reference.summary == "overflow"),
        "only the overflow entries leave the budget"
    );
}

// A-06 (Q-5SLOT b): the defaults equal the spec section 13 reference values.
#[test]
fn default_budget_matches_the_spec_reference_values() {
    let budget = ContextBudget::default();
    assert_eq!(budget.identity, 500);
    assert_eq!(budget.core_memory, 1500);
    assert_eq!(budget.dynamic_scope, 2000);
    assert_eq!(budget.working_history, 2000);
    assert_eq!(budget.retrieval, 1000);
    assert_eq!(budget.total(), 7_000);
}

// A-06 (Q-5SLOT c): rotation fires on the five-slot total or on the model window.
#[test]
fn rotation_fires_on_the_five_slot_total_or_the_model_window() {
    let manager = RuntimeContextManager::new(ContextBudget::default());
    assert!(manager.should_rotate(7_000, 128_000), "total reached");
    assert!(manager.should_rotate(6_999, 6_999), "window reached");
    assert!(!manager.should_rotate(6_999, 128_000), "below both");
}

// A-01 / A-02 (#53 item 4): a rotation decision must carry confirmed Memory and
// task state forward. There is no handoff path to exercise: `should_rotate` is a
// boolean and `assemble` has no notion of a rotation. The body asserts the gap;
// it is `#[ignore]` so the suite stays green and the row is recorded FAIL in #97.
#[test]
#[ignore = "#97 A-01/A-02: no rotation handoff exists; recorded FAIL, not a pass"]
fn rotation_decision_has_no_handoff_that_could_carry_memory_or_task_state() {
    let manager = RuntimeContextManager::new(ContextBudget::default());
    let confirmed_memory = entry(ContextSlot::CoreMemory, "memory:confirmed-fact", 10);
    let task_state = entry(ContextSlot::DynamicScope, "task:T-1", 10);
    let (included, offloaded) = manager.assemble(vec![confirmed_memory, task_state]);
    assert!(included.len() == 2 && offloaded.is_empty(), "both fit");
    let rotate = manager.should_rotate(7_000, 128_000);
    assert!(rotate, "a rotation is due");
    // The only observable "rotation" surface is the boolean; nothing consumes
    // `included`, so the test can only assert that no API carries state across.
    let again = manager.assemble(Vec::new());
    assert!(
        again.0.is_empty() && again.1.is_empty(),
        "a fresh assemble has no memory of the previous context: no handoff exists"
    );
}

// A-03 (#53 item 6): a confirmed Memory written through the Memory Port is
// searchable and can be placed in the CoreMemory slot by the caller.
#[tokio::test]
async fn confirmed_memory_written_through_the_port_feeds_the_core_memory_slot() {
    let temp = TempDir::new().expect("temporary directory");
    let manager = open_manager(&temp, Vec::new()).await;
    let record = manager
        .write_confirmed(
            "core-fact".to_string(),
            write(
                MemoryKind::Core,
                "Core fact",
                "SQLite FTS5 is a derived index",
            ),
            1,
        )
        .await
        .expect("write confirmed memory");
    assert_eq!(record.status, MemoryStatus::Confirmed);

    let hits = manager.search("derived index", 5).await.expect("search");
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].id, "core-fact");

    let context = RuntimeContextManager::new(ContextBudget::default());
    let (included, offloaded) =
        context.assemble(vec![entry(ContextSlot::CoreMemory, &record.body, 10)]);
    assert_eq!(
        included.len(),
        1,
        "the confirmed memory fits the Core Memory slot"
    );
    assert!(offloaded.is_empty());
}

// A-04 (#53 item 5, "entering Context" half): a record denied by DLP must not be
// placeable into a Context slot. The Memory Manager rejects persistence; the
// Context Manager has no DLP hook, so a raw string can be placed directly. This
// pins that the "entering Context" half is not enforced; `#[ignore]` so the
// persistence half is not misread as a PASS for the whole row.
#[tokio::test]
#[ignore = "#97 A-04: DLP is not enforced on the Context path; recorded FAIL"]
async fn dlp_denied_memory_cannot_be_persisted_but_a_raw_string_can_enter_context() {
    let temp = TempDir::new().expect("temporary directory");
    let manager = open_manager(&temp, vec!["secret-token".to_string()]).await;
    let denied = manager
        .write_confirmed(
            "leak".to_string(),
            write(MemoryKind::Core, "Creds", "use secret-token for prod"),
            1,
        )
        .await;
    assert!(
        matches!(denied, Err(MemoryError::DlpDenied { .. })),
        "persistence half: the DLP pattern denies the write"
    );

    let context = RuntimeContextManager::new(ContextBudget::default());
    let (included, _) = context.assemble(vec![entry(
        ContextSlot::CoreMemory,
        "use secret-token for prod",
        10,
    )]);
    assert_eq!(
        included.len(),
        1,
        "context half: no DLP gate exists between a string and a Context slot"
    );
}

// A-05 (#53 goal "history compression", spec section 13): WorkingHistory over
// budget must be compressed. The budget only drops overflow entries; the
// offloaded entry leaves a non-resolvable reference. The body asserts the gap;
// `#[ignore]` so the row is recorded FAIL in #97.
#[test]
#[ignore = "#97 A-05: history compression is not implemented; recorded FAIL"]
fn working_history_overflow_is_dropped_not_compressed() {
    let manager = RuntimeContextManager::new(ContextBudget {
        working_history: 10,
        ..ContextBudget::default()
    });
    let (included, references) = manager.assemble(vec![
        entry(ContextSlot::WorkingHistory, "turn-1", 6),
        entry(ContextSlot::WorkingHistory, "turn-2", 6),
        entry(ContextSlot::WorkingHistory, "turn-3", 6),
    ]);
    assert_eq!(included.len(), 1, "only the first turn fits");
    assert_eq!(
        references.len(),
        2,
        "the other two are offloaded, not compressed"
    );
    assert!(
        references
            .iter()
            .all(|reference| reference.summary.starts_with("turn-")),
        "the summary is a prefix of the raw content; no compression replaces it"
    );
    assert_eq!(
        references[0].artifact_id, "artifact-0",
        "the reference id is per-call positional, not stable across calls"
    );
    assert_eq!(references[1].artifact_id, "artifact-1");
}
