// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! The read-after-verify binding (A-07): a read serves the verified snapshot. A file
//! replaced, added, removed or changed between verification and read makes the read fail, and
//! the replaced content is never returned.

use crate::prototype::{ExpectedDigestError, ReadError, SkillTree, TreeDigestError};
use crate::support::Fixture;

fn verified() -> (Fixture, SkillTree) {
    let fixture = Fixture::new();
    fixture.standard();
    let tree = SkillTree::verify(fixture.root()).expect("standard tree verifies");
    (fixture, tree)
}

/// The read path returns the content that was verified, for a nested file and for the file
/// of one byte.
#[test]
fn a_read_returns_the_verified_content() {
    let (_fixture, tree) = verified();
    assert_eq!(tree.read("references/api.md"), Ok(&b"api\n"[..]));
    assert_eq!(
        tree.read("scripts/deploy.sh"),
        Ok(&b"#!/bin/sh\necho deploy\n"[..])
    );
    assert_eq!(tree.read("one.bin"), Ok(&b"x"[..]));
    assert_eq!(tree.read("empty.bin"), Ok(&b""[..]));
    // The bytes are the ones the manifest digested.
    let api = tree
        .manifest()
        .iter()
        .find(|e| e.path == "references/api.md")
        .expect("manifest entry");
    assert_eq!(
        api.content_digest,
        octog::adapters::skills::paths::digest_bytes(b"api\n")
    );
}

/// A file replaced between verification and read: the read fails and the replaced content is
/// never returned. Restoring the file restores the read, so the read is bound to the digest,
/// not to the clock.
#[test]
fn a07_a_file_replaced_after_verification_fails_the_read() {
    let (fixture, tree) = verified();
    fixture.replace("references/api.md", b"REPLACED api\n");
    assert_eq!(tree.read("references/api.md"), Err(ReadError::TreeChanged));
    // No other file of the changed tree is returned either.
    assert_eq!(tree.read("SKILL.md"), Err(ReadError::TreeChanged));
    fixture.replace("references/api.md", b"api\n");
    assert_eq!(tree.read("references/api.md"), Ok(&b"api\n"[..]));
}

/// Every kind of change after verification fails the read: an edit of the same length, an
/// added file, a removed file, a removed empty directory, a rename and a mode change.
#[test]
fn a07_every_change_after_verification_fails_the_read() {
    let cases: Vec<(&str, crate::support::Change)> = vec![
        (
            "edit of the same length",
            Box::new(|f| f.replace("references/api.md", b"api!")),
        ),
        (
            "edit of the one-byte file",
            Box::new(|f| f.replace("one.bin", b"y")),
        ),
        (
            "added file",
            Box::new(|f| f.file("references/new.md", b"new")),
        ),
        ("removed file", Box::new(|f| f.remove("references/api.md"))),
        (
            "removed empty directory",
            Box::new(|f| f.remove_dir("assets")),
        ),
        (
            "added empty directory",
            Box::new(|f| {
                f.dir("extra");
            }),
        ),
        (
            "renamed file",
            Box::new(|f| f.rename("empty.bin", "void.bin")),
        ),
    ];
    for (name, change) in &cases {
        let (fixture, tree) = verified();
        change(&fixture);
        assert_eq!(
            tree.read("SKILL.md"),
            Err(ReadError::TreeChanged),
            "{name}: an unchanged file is not returned from a changed tree"
        );
        assert_eq!(
            tree.read("references/api.md"),
            Err(ReadError::TreeChanged),
            "{name}"
        );
    }
}

/// A mode change alone (the `0644` / `0755` drift) fails the read.
#[cfg(unix)]
#[test]
fn a07_a_mode_change_after_verification_fails_the_read() {
    let (fixture, tree) = verified();
    fixture.set_mode("references/api.md", 0o755);
    assert_eq!(tree.read("references/api.md"), Err(ReadError::TreeChanged));
    fixture.set_mode("references/api.md", 0o644);
    assert_eq!(tree.read("references/api.md"), Ok(&b"api\n"[..]));
}

/// A-12: a file replaced by a link between verification and read. The read fails while the
/// link is in place, and after the link is replaced by the original file the verified content
/// is returned. The link target is never read.
#[cfg(unix)]
#[test]
fn a12_a_file_replaced_by_a_link_after_verification_fails_the_read() {
    let (fixture, tree) = verified();
    let secret = Fixture::new_named("outside");
    secret.file("api.md", b"outside content must never be returned");
    std::fs::remove_file(fixture.root().join("references/api.md")).expect("remove");
    fixture.symlink("references/api.md", secret.root().join("api.md"));
    assert_eq!(
        tree.read("references/api.md"),
        Err(ReadError::NoLongerVerifiable(TreeDigestError::Link {
            path: "references/api.md".to_string()
        }))
    );
    assert_eq!(
        tree.read("SKILL.md"),
        Err(ReadError::NoLongerVerifiable(TreeDigestError::Link {
            path: "references/api.md".to_string()
        }))
    );
    fixture.replace("references/api.md", b"api\n");
    assert_eq!(tree.read("references/api.md"), Ok(&b"api\n"[..]));
}

/// A tree that no longer exists or no longer verifies fails the read with that cause.
#[test]
fn a_read_fails_when_the_tree_can_no_longer_be_verified() {
    let (fixture, tree) = verified();
    std::fs::remove_dir_all(fixture.root()).expect("remove tree");
    assert_eq!(
        tree.read("SKILL.md"),
        Err(ReadError::NoLongerVerifiable(TreeDigestError::RootNotFound))
    );
}

/// The read accepts only valid relative paths that name a file of the verified tree.
#[test]
fn a_read_rejects_invalid_and_unknown_paths() {
    let (_fixture, tree) = verified();
    for path in [
        "",
        ".",
        "..",
        "../skill/SKILL.md",
        "/etc/passwd",
        "a/../SKILL.md",
    ] {
        assert_eq!(
            tree.read(path),
            Err(ReadError::InvalidRelativePath),
            "{path:?}"
        );
    }
    assert_eq!(tree.read("references"), Err(ReadError::NoSuchFile));
    assert_eq!(
        tree.read("references/missing.md"),
        Err(ReadError::NoSuchFile)
    );
    assert_eq!(tree.read("skill/SKILL.md"), Err(ReadError::NoSuchFile));
}

/// The snapshot is the one that was verified: its content matches the manifest, and the digest
/// of its normalized stream is the tree digest.
#[test]
fn the_snapshot_is_internally_consistent() {
    let (_fixture, tree) = verified();
    let stream = tree.normalized_stream();
    assert_eq!(
        octog::adapters::skills::paths::digest_bytes(&stream),
        tree.digest()
    );
    for entry in tree
        .manifest()
        .iter()
        .filter(|e| !e.is_directory && !e.path.is_empty())
    {
        assert_eq!(
            octog::adapters::skills::paths::digest_bytes(tree.read(&entry.path).expect("read")),
            entry.content_digest,
            "{}",
            entry.path
        );
    }
}

/// A tree is accepted against the digest that was recorded for it, and refused against any
/// other digest. An accepted tree serves the content of exactly that digest.
#[test]
fn a_tree_is_accepted_only_against_its_recorded_digest() {
    let fixture = Fixture::new();
    fixture.standard();
    let recorded = crate::digest::STANDARD_DIGEST;
    let tree = SkillTree::verify_expected(fixture.root(), recorded).expect("the installed tree");
    assert_eq!(tree.digest(), recorded);
    assert_eq!(tree.read("references/api.md"), Ok(&b"api\n"[..]));

    // The tree on disk is edited: it is no longer the tree that was recorded.
    fixture.replace("references/api.md", b"api!\n");
    let edited = SkillTree::verify(fixture.root())
        .expect("still a tree")
        .digest()
        .to_string();
    assert_eq!(
        SkillTree::verify_expected(fixture.root(), recorded).err(),
        Some(ExpectedDigestError::DigestMismatch {
            expected: recorded.to_string(),
            actual: edited.clone(),
        })
    );
    // The other way round: a digest that was never recorded for this tree is refused too.
    assert_eq!(
        SkillTree::verify_expected(fixture.root(), &"0".repeat(64)).err(),
        Some(ExpectedDigestError::DigestMismatch {
            expected: "0".repeat(64),
            actual: edited,
        })
    );
    // A tree that cannot be digested is reported with the cause.
    std::fs::remove_dir_all(fixture.root()).expect("remove tree");
    assert_eq!(
        SkillTree::verify_expected(fixture.root(), recorded).err(),
        Some(ExpectedDigestError::Tree(TreeDigestError::RootNotFound))
    );
}
