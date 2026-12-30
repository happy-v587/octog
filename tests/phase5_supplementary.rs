// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Supplementary Phase 5 acceptance for the rows of the slice contract that the
//! closeout matrix did not cover (#97, verification-only).
//!
//! Each test asserts the behaviour one contract row names, against the current
//! production code. A row whose behaviour does not exist is either recorded
//! NOT_RUN in the #97 closing comment (no test can observe a missing API) or
//! pinned by an `#[ignore]` test whose body demonstrates the gap, so the suite
//! stays green and the row is recorded FAIL. No test in this file may be
//! satisfied by changing production code from inside this slice.

use std::sync::Arc;

use octog::{
    adapters::storage::sqlite::memory_fts::SqliteFtsMemoryRepository,
    contracts::{
        errors::MemoryError,
        memory::{MemoryKind, MemoryStatus, MemoryWrite},
        ports::MemoryRepository,
    },
    kernel::context_budget::{ContextBudget, ContextEntry, ContextSlot},
    runtime::{context_manager::RuntimeContextManager, memory_manager::MemoryManager},
};
use tempfile::TempDir;

const ALL_SLOTS: [ContextSlot; 5] = [
    ContextSlot::Identity,
    ContextSlot::CoreMemory,
    ContextSlot::DynamicScope,
    ContextSlot::WorkingHistory,
    ContextSlot::Retrieval,
];

const SLOT_BUDGETS: [usize; 5] = [10, 20, 30, 40, 25];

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

fn custom_budget() -> ContextBudget {
    ContextBudget {
        identity: 3,
        core_memory: 5,
        dynamic_scope: 7,
        working_history: 11,
        retrieval: 13,
    }
}

async fn open_manager(
    temp: &TempDir,
    deny_patterns: Vec<String>,
) -> (MemoryManager, Arc<dyn MemoryRepository>) {
    let root = temp.path().join("memory");
    std::fs::create_dir_all(&root).expect("create memory root");
    let database = temp.path().join("octog.db");
    let repository = Arc::new(
        SqliteFtsMemoryRepository::open(&root, &database)
            .await
            .expect("open repository"),
    );
    let manager = MemoryManager::new(repository.clone(), deny_patterns);
    (manager, repository)
}

// A-06 (Q-5SLOT a): every slot has its own budget; overflow in one slot is
// offloaded even while every other slot has room. Each slot is probed on its
// own, so a global pool or a pool shared by any subset of slots fails.
#[test]
fn five_slots_are_independent_and_overflow_is_per_slot() {
    let manager = RuntimeContextManager::new(ContextBudget {
        identity: 10,
        core_memory: 20,
        dynamic_scope: 30,
        working_history: 40,
        retrieval: 25,
    });
    for (index, slot) in ALL_SLOTS.iter().copied().enumerate() {
        let budget = SLOT_BUDGETS[index];
        let half = budget / 2 + 1;
        let (included, references) = manager.assemble(vec![
            entry(slot, "first", half),
            entry(slot, "second", half),
        ]);
        assert_eq!(
            included.len(),
            1,
            "{slot:?}: the slot is full after the first entry"
        );
        assert_eq!(
            references.len(),
            1,
            "{slot:?}: the second entry is offloaded although other slots are empty"
        );
        assert_eq!(references[0].summary, "second", "{slot:?}");
        assert_eq!(included[0].content, "first", "{slot:?}");
    }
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

// A-06 (Q-5SLOT c): rotation fires on the five-slot total or on the model
// window. A non-default budget proves the total is derived from the five slots
// rather than being a fixed constant.
#[test]
fn rotation_fires_on_the_five_slot_total_or_the_model_window() {
    let manager = RuntimeContextManager::new(ContextBudget::default());
    assert!(manager.should_rotate(7_000, 128_000), "total reached");
    assert!(manager.should_rotate(6_999, 6_999), "window reached");
    assert!(!manager.should_rotate(6_999, 128_000), "below both");

    let custom = RuntimeContextManager::new(custom_budget());
    assert_eq!(custom_budget().total(), 39);
    assert!(custom.should_rotate(39, 128_000), "custom total reached");
    assert!(!custom.should_rotate(38, 128_000), "below the custom total");
    assert!(custom.should_rotate(20, 20), "custom window reached");
}

// A-03 (#53 item 6): a confirmed Memory written through the Memory Port is
// searchable through the derived index. The "feeds the CoreMemory slot" half of
// the row has no code path: nothing in production turns a Memory record into a
// ContextEntry, so that arrow is recorded NOT_RUN in #97 and is not asserted here.
#[tokio::test]
async fn confirmed_memory_written_through_the_port_is_searchable() {
    let temp = TempDir::new().expect("temporary directory");
    let (manager, _repository) = open_manager(&temp, Vec::new()).await;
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

// A-04 (#53 item 5, persistence half): a DLP hit is rejected before anything is
// written. Absence is checked against the authoritative repository, not only
// against the derived index. This half is enforced today and is a real PASS.
#[tokio::test]
async fn dlp_denied_memory_is_not_persisted() {
    let temp = TempDir::new().expect("temporary directory");
    let (manager, repository) = open_manager(&temp, vec!["secretpattern".to_string()]).await;
    let denied = manager
        .write_confirmed(
            "leak".to_string(),
            write(MemoryKind::Core, "Creds", "use secretpattern for prod"),
            1,
        )
        .await;
    assert!(
        matches!(denied, Err(MemoryError::DlpDenied { .. })),
        "the DLP pattern denies the write"
    );
    assert!(
        matches!(
            repository.read("leak").await,
            Err(MemoryError::NotFound { memory_id }) if memory_id == "leak"
        ),
        "a denied write leaves no authoritative record (NotFound, not a storage error)"
    );
    let hits = manager.search("secretpattern", 5).await.expect("search");
    assert!(
        hits.is_empty(),
        "a denied write leaves nothing in the index"
    );
}

// A-05 (history compression): WorkingHistory over budget must be compressed.
// The budget only drops overflow entries: the included entry is the raw first
// turn, unchanged, and the overflow is referenced by a 160-character prefix.
// The body demonstrates the gap; the row is recorded FAIL in #97. `#[ignore]`
// so it is not misread as a pass.
#[test]
#[ignore = "#97 A-05: history compression is not implemented; recorded FAIL"]
fn working_history_overflow_is_dropped_not_compressed() {
    let manager = RuntimeContextManager::new(ContextBudget {
        working_history: 10,
        ..ContextBudget::default()
    });
    let long_tail: String = "x".repeat(200);
    let second = format!("turn-2 {long_tail}");
    let (included, references) = manager.assemble(vec![
        entry(ContextSlot::WorkingHistory, "turn-1", 6),
        entry(ContextSlot::WorkingHistory, &second, 6),
        entry(ContextSlot::WorkingHistory, "turn-3", 6),
    ]);
    assert_eq!(included.len(), 1, "only the first turn fits");
    assert_eq!(included[0].slot, ContextSlot::WorkingHistory);
    assert_eq!(
        included[0].content, "turn-1",
        "the kept turn is raw, not compressed"
    );
    assert_eq!(included[0].token_count, 6);
    assert_eq!(
        references.len(),
        2,
        "the other two are offloaded, not compressed"
    );
    let expected_prefix: String = second.chars().take(160).collect();
    assert_eq!(
        references[0].summary, expected_prefix,
        "a 160-character prefix"
    );
    assert!(
        !references[0].summary.ends_with(&long_tail),
        "the tail beyond 160 characters is not carried anywhere"
    );
    assert_eq!(references[1].summary, "turn-3");
}
