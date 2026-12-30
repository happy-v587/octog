// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Supplementary Phase 5 acceptance for the rows of the slice contract that the
//! closeout matrix did not cover (#97, verification-only).
//!
//! Each test asserts the behaviour one contract row names, against the current
//! production code. Rows whose behaviour does not exist are either recorded
//! NOT_RUN in the #97 closing comment (no test can observe a missing API) or
//! pinned by a `#[ignore]` test whose body demonstrates the gap, so the suite
//! stays green and the row is recorded FAIL. No test in this file may be
//! satisfied by changing production code from inside this slice.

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
    for (slot, budget) in [
        (ContextSlot::Identity, 10_usize),
        (ContextSlot::CoreMemory, 20),
        (ContextSlot::DynamicScope, 30),
        (ContextSlot::WorkingHistory, 40),
        (ContextSlot::Retrieval, 25),
    ] {
        entries.push(entry(slot, "fill", budget));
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
    assert_eq!(included.len(), 5, "one fill per slot fits");
    assert_eq!(references.len(), 5, "one overflow per slot is offloaded");
    assert!(
        references
            .iter()
            .all(|reference| reference.summary == "overflow"),
        "only the overflow entries leave the budget"
    );

    // Discriminating case: two Identity entries of 6 against an Identity budget of
    // 10 while every other slot has room. Per-slot accounting offloads the second;
    // a single global pool with the same total would include both.
    let (included, references) = manager.assemble(vec![
        entry(ContextSlot::Identity, "identity-a", 6),
        entry(ContextSlot::Identity, "identity-b", 6),
    ]);
    assert_eq!(
        included.len(),
        1,
        "the Identity slot is full after the first entry"
    );
    assert_eq!(
        references.len(),
        1,
        "the second Identity entry is offloaded"
    );
    assert_eq!(references[0].summary, "identity-b");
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

// A-03 (#53 item 6): a confirmed Memory written through the Memory Port is
// searchable through the derived index. The "feeds the CoreMemory slot" half of
// the row has no code path: nothing in production turns a Memory record into a
// ContextEntry, so that arrow is recorded NOT_RUN in #97 and is not asserted here.
#[tokio::test]
async fn confirmed_memory_written_through_the_port_is_searchable() {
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
    assert_eq!(hits[0].title, "Core fact");
}

// A-04 (#53 item 5, persistence half): a DLP hit is rejected before persistence.
// This half is enforced today and is a real PASS.
#[tokio::test]
async fn dlp_denied_memory_is_not_persisted() {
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
        "the DLP pattern denies the write"
    );
    let hits = manager.search("secret-token", 5).await.expect("search");
    assert!(
        hits.is_empty(),
        "a denied write leaves nothing in the derived index"
    );
}

// A-04 (#53 item 5, "entering Context" half): `RuntimeContextManager::assemble`
// has no DLP gate; a raw string the Memory Manager would deny is placed into a
// Context slot unchanged. This pins "no gate inside assemble"; the row is
// recorded FAIL in #97. `#[ignore]` so it is not misread as a pass.
#[test]
#[ignore = "#97 A-04: no DLP gate on the Context path; recorded FAIL"]
fn a_dlp_denied_string_enters_a_context_slot_unchanged() {
    let context = RuntimeContextManager::new(ContextBudget::default());
    let (included, _) = context.assemble(vec![entry(
        ContextSlot::CoreMemory,
        "use secret-token for prod",
        10,
    )]);
    assert_eq!(included.len(), 1);
    assert_eq!(included[0].content, "use secret-token for prod");
}

// A-05 (history compression): WorkingHistory over budget must be compressed.
// The budget only drops overflow entries and leaves a per-call positional
// reference with a 160-character prefix. The body demonstrates the gap; the row
// is recorded FAIL in #97. `#[ignore]` so it is not misread as a pass.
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
    assert_eq!(references[0].summary, "turn-2");
    assert_eq!(references[1].summary, "turn-3");
    assert_eq!(references[0].artifact_id, "artifact-0");
    assert_eq!(references[1].artifact_id, "artifact-1");

    // The id is positional per call: a second assemble that offloads a different
    // entry reuses "artifact-0" for it, so the id cannot resolve across calls.
    let (_, again) = manager.assemble(vec![
        entry(ContextSlot::WorkingHistory, "other-turn-1", 6),
        entry(ContextSlot::WorkingHistory, "other-turn-2", 6),
    ]);
    assert_eq!(again.len(), 1);
    assert_eq!(again[0].summary, "other-turn-2");
    assert_eq!(
        again[0].artifact_id, "artifact-0",
        "the id is reused across calls for a different entry"
    );
}
