// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! A-10: the memory and the work of verification are bounded by the contract limits. A tree
//! over a limit is refused; a tree under the limits is verified and its kept content is exactly
//! the sum of the file sizes.

use crate::prototype::{
    Limit, MAX_ENTRIES, MAX_FILE_BYTES, MAX_TOTAL_BYTES, SkillTree, TreeDigestError,
};
use crate::support::Fixture;

/// A file of exactly the limit verifies; one byte more is refused.
#[test]
fn a10_one_file_is_bounded() {
    let fixture = Fixture::new();
    fixture.file("big.bin", &vec![7; MAX_FILE_BYTES as usize]);
    let tree = SkillTree::verify(fixture.root()).expect("the limit is allowed");
    assert_eq!(tree.stored_bytes(), MAX_FILE_BYTES);
    fixture.replace("big.bin", &vec![7; MAX_FILE_BYTES as usize + 1]);
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::FileBytes
        })
    );
}

/// Files that add up to exactly the limit verify; one byte more is refused.
#[test]
fn a10_the_total_size_is_bounded() {
    let fixture = Fixture::new();
    fixture.dir("parts");
    let full = MAX_TOTAL_BYTES / MAX_FILE_BYTES;
    for index in 0..full {
        fixture.file(
            &format!("parts/part-{index:02}"),
            &vec![index as u8; MAX_FILE_BYTES as usize],
        );
    }
    let tree = SkillTree::verify(fixture.root()).expect("the limit is allowed");
    assert_eq!(tree.stored_bytes(), MAX_TOTAL_BYTES);
    fixture.file("parts/one-more", b"x");
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::TotalBytes
        })
    );
}

/// The number of entries is bounded.
#[test]
fn a10_the_entry_count_is_bounded() {
    let fixture = Fixture::new();
    for index in 0..MAX_ENTRIES {
        fixture.file(&format!("f-{index:04}"), b"x");
    }
    let tree = SkillTree::verify(fixture.root()).expect("the limit is allowed");
    assert_eq!(
        tree.manifest().len(),
        MAX_ENTRIES + 1,
        "the root is not counted"
    );
    fixture.file("f-one-more", b"x");
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::Entries
        })
    );
}

/// A tree with many files: verification and one read complete, and the kept content is the
/// sum of the file sizes, under the limit. Run under `/usr/bin/time -l` for the memory note.
#[test]
fn a10_a_tree_of_many_files_is_verified_with_bounded_memory() {
    const FILES: usize = 1000;
    const SIZE: usize = 16 * 1024;
    let fixture = Fixture::new();
    let content = vec![0x5a; SIZE];
    for index in 0..FILES {
        fixture.file(&format!("file-{index:04}.bin"), &content);
    }
    let tree = SkillTree::verify(fixture.root()).expect("many files verify");
    let total = (FILES * SIZE) as u64;
    assert!(total <= MAX_TOTAL_BYTES);
    assert_eq!(tree.stored_bytes(), total);
    assert_eq!(tree.read("file-0500.bin"), Ok(&content[..]));
    assert_eq!(
        tree.manifest()
            .iter()
            .filter(|entry| !entry.is_directory)
            .count(),
        FILES
    );
}
