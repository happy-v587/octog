// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! A-01, A-02, A-03 and the digest half of A-07: the digest is deterministic, defined for
//! every boundary value, normalized for every permission state, and changes for every change
//! to the tree.

use std::collections::BTreeMap;

use octog::adapters::skills::paths::digest_bytes;

use crate::prototype::{Limit, SkillTree, TreeDigestError};
use crate::support::Fixture;

/// The standard tree of `Fixture::standard`, as bytes of the digest stream:
/// domain, then every entry in order. The root has mode `0755` and two children.
#[test]
fn a01_the_standard_tree_has_the_pinned_digest() {
    let fixture = Fixture::new();
    fixture.standard();
    let tree = SkillTree::verify(fixture.root()).expect("standard tree verifies");
    assert_eq!(
        tree.digest(),
        STANDARD_DIGEST,
        "the contract's golden vector"
    );
    let paths: Vec<&str> = tree.manifest().iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "",
            "SKILL.md",
            "assets",
            "empty.bin",
            "one.bin",
            "references",
            "references/api.md",
            "scripts",
            "scripts/deploy.sh",
        ]
    );
}

/// The same tree at a different path, built in a different order, has the same digest. The
/// digest covers the tree, not its location or its creation history.
#[test]
fn a01_identical_trees_have_the_identical_digest() {
    let first = Fixture::new();
    first.standard();
    let second = Fixture::new_named("a-much-longer-skill-directory-name");
    // Built from the last entry to the first.
    second.file("scripts/deploy.sh", b"#!/bin/sh\necho deploy\n");
    second.set_mode("scripts/deploy.sh", 0o755);
    second.file("references/api.md", b"api\n");
    second.set_mode("references/api.md", 0o644);
    second.file("one.bin", b"x");
    second.file("empty.bin", b"");
    second.set_mode("one.bin", 0o644);
    second.set_mode("empty.bin", 0o644);
    second.dir("assets");
    second.file(
        "SKILL.md",
        b"---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n",
    );
    second.set_mode("SKILL.md", 0o644);

    let a = SkillTree::verify(first.root()).expect("first tree");
    let b = SkillTree::verify(second.root()).expect("second tree");
    assert_eq!(a.digest(), b.digest());
    assert_eq!(a.digest(), STANDARD_DIGEST);
    assert_eq!(
        a.manifest(),
        b.manifest(),
        "the manifest holds relative paths only"
    );
    // Repeated verification of one tree is stable.
    assert_eq!(
        SkillTree::verify(first.root()).expect("again").digest(),
        a.digest()
    );
}

/// Entries are ordered by the bytes of their names, not by creation order, locale or case.
#[test]
fn a01_entries_are_ordered_bytewise() {
    let fixture = Fixture::new();
    fixture.file("a.txt", b"lower-case");
    fixture.file("B.txt", b"upper-case");
    fixture.file("a-b", b"dash sorts before a slash in a flat listing");
    fixture.file("a/b", b"inside the directory a");
    fixture.file("Z", b"z");
    fixture.file("10", b"ten");
    fixture.file("9", b"nine");
    let tree = SkillTree::verify(fixture.root()).expect("tree");
    let paths: Vec<&str> = tree.manifest().iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        ["", "10", "9", "B.txt", "Z", "a", "a/b", "a-b", "a.txt"],
        "bytewise: digits, upper case, lower case; a directory comes before a sibling whose name extends it"
    );
}

/// The byte stream is pinned field by field: domain, tag, big-endian length prefix, name,
/// mode, count or length, and for a file the hex content digest.
#[test]
fn a01_the_normalized_stream_is_length_prefixed_and_unambiguous() {
    let fixture = Fixture::new();
    fixture.file("a", b"");
    fixture.dir("d");
    fixture.file("d/f", b"content");
    fixture.dir("e");
    let tree = SkillTree::verify(fixture.root()).expect("tree");
    let empty_digest = digest_bytes(b"");
    let content_digest = digest_bytes(b"content");
    let mut expected = Vec::new();
    // root: directory, empty name, mode 0755, three children.
    expected
        .extend_from_slice(b"octog/skills-tree-digest/v1D\0\0\0\0\0\0\x01\xed\0\0\0\0\0\0\0\x03");
    expected.extend(entry(b'F', "a", 0o644, 0, Some(&empty_digest)));
    expected.extend(entry(b'D', "d", 0o755, 1, None));
    expected.extend(entry(b'F', "f", 0o644, 7, Some(&content_digest)));
    expected.extend(entry(b'D', "e", 0o755, 0, None));
    assert_eq!(tree.normalized_stream(), expected);
}

fn entry(tag: u8, name: &str, mode: u32, count_or_len: u64, digest: Option<&str>) -> Vec<u8> {
    let mut out = vec![tag];
    out.extend_from_slice(&(name.len() as u32).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&mode.to_be_bytes());
    out.extend_from_slice(&count_or_len.to_be_bytes());
    if let Some(digest) = digest {
        out.extend_from_slice(digest.as_bytes());
    }
    out
}

/// Length prefixes keep two different trees from sharing one byte stream.
#[test]
fn a01_structures_that_could_alias_have_different_digests() {
    let pair = |left: &dyn Fn(&Fixture), right: &dyn Fn(&Fixture)| {
        let a = Fixture::new();
        left(&a);
        let b = Fixture::new();
        right(&b);
        (
            SkillTree::verify(a.root())
                .expect("left")
                .digest()
                .to_string(),
            SkillTree::verify(b.root())
                .expect("right")
                .digest()
                .to_string(),
        )
    };
    // `ab` holding "c" against `a` holding "bc".
    let (x, y) = pair(&|f| f.file("ab", b"c"), &|f| f.file("a", b"bc"));
    assert_ne!(x, y);
    // One file of two bytes against two files of one byte.
    let (x, y) = pair(&|f| f.file("ab", b"xy"), &|f| {
        f.file("a", b"x");
        f.file("b", b"y");
    });
    assert_ne!(x, y);
    // A directory named `x` with a child against a file named `x` with content.
    let (x, y) = pair(&|f| f.file("x/y", b"z"), &|f| f.file("x", b"y/z"));
    assert_ne!(x, y);
}

/// A-07 (digest half): add, delete, rename and edit each change the digest, and undoing the
/// change restores it. The edit keeps the file length, so only the content can tell.
#[test]
fn a07_every_change_to_the_tree_changes_the_digest() {
    type Undo = crate::support::Change;
    let cases: Vec<(&str, Undo, Undo)> = vec![
        (
            "add a file",
            Box::new(|f| f.file("new.md", b"new")),
            Box::new(|f| f.remove("new.md")),
        ),
        (
            "delete a file",
            Box::new(|f| f.remove("references/api.md")),
            Box::new(|f| {
                f.file("references/api.md", b"api\n");
                f.set_mode("references/api.md", 0o644);
            }),
        ),
        (
            "rename a file",
            Box::new(|f| f.rename("one.bin", "uno.bin")),
            Box::new(|f| f.rename("uno.bin", "one.bin")),
        ),
        (
            "rename a directory",
            Box::new(|f| f.rename("references", "docs")),
            Box::new(|f| f.rename("docs", "references")),
        ),
        (
            "edit a file, same length",
            Box::new(|f| f.replace("references/api.md", b"api!")),
            Box::new(|f| f.replace("references/api.md", b"api\n")),
        ),
        (
            "edit a file, other length",
            Box::new(|f| f.replace("SKILL.md", b"---\nname: Deploy\n---\nbody\n")),
            Box::new(|f| {
                f.replace(
                    "SKILL.md",
                    b"---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n",
                )
            }),
        ),
        (
            "edit an empty file into a one-byte file",
            Box::new(|f| f.replace("empty.bin", b"x")),
            Box::new(|f| f.replace("empty.bin", b"")),
        ),
        (
            "move a file into another directory",
            Box::new(|f| f.rename("one.bin", "assets/one.bin")),
            Box::new(|f| f.rename("assets/one.bin", "one.bin")),
        ),
        (
            "add an empty directory",
            Box::new(|f| {
                f.dir("more");
            }),
            Box::new(|f| f.remove_dir("more")),
        ),
        (
            "delete an empty directory",
            Box::new(|f| f.remove_dir("assets")),
            Box::new(|f| {
                f.dir("assets");
            }),
        ),
    ];
    let mut seen = BTreeMap::new();
    for (name, apply, undo) in &cases {
        let fixture = Fixture::new();
        fixture.standard();
        let before = SkillTree::verify(fixture.root())
            .expect("baseline")
            .digest()
            .to_string();
        assert_eq!(before, STANDARD_DIGEST, "{name}");
        apply(&fixture);
        let after = SkillTree::verify(fixture.root()).expect("mutated tree still verifies");
        assert_ne!(after.digest(), before, "{name}: the digest must change");
        assert!(
            seen.insert(after.digest().to_string(), *name).is_none(),
            "{name} shares a digest with an earlier case"
        );
        undo(&fixture);
        let restored = SkillTree::verify(fixture.root()).expect("restored tree");
        assert_eq!(
            restored.digest(),
            before,
            "{name}: undoing the change restores the digest"
        );
    }
    // Control: writing the same content again changes nothing.
    let fixture = Fixture::new();
    fixture.standard();
    fixture.replace("references/api.md", b"api\n");
    assert_eq!(
        SkillTree::verify(fixture.root()).expect("control").digest(),
        STANDARD_DIGEST
    );
}

/// A-02: an empty file, a one-byte file and an empty directory each have a defined entry, and
/// they are three different trees.
#[test]
fn a02_empty_and_single_byte_values_are_defined() {
    let digest_of = |build: &dyn Fn(&Fixture)| {
        let fixture = Fixture::new();
        build(&fixture);
        SkillTree::verify(fixture.root())
            .expect("tree")
            .digest()
            .to_string()
    };
    let empty_file = digest_of(&|f| f.file("f", b""));
    let one_byte = digest_of(&|f| f.file("f", b"x"));
    let empty_dir = digest_of(&|f| {
        f.dir("f");
    });
    let empty_root = digest_of(&|_| {});
    assert_ne!(empty_file, one_byte);
    assert_ne!(empty_file, empty_dir);
    assert_ne!(empty_dir, empty_root);

    let fixture = Fixture::new();
    fixture.file("f", b"");
    let tree = SkillTree::verify(fixture.root()).expect("tree");
    let file = &tree.manifest()[1];
    assert_eq!(
        (file.count_or_len, file.content_digest.as_str()),
        (0, EMPTY_SHA256)
    );
    assert_eq!(file.content_digest, digest_bytes(b""));
}

/// A-02: the deepest path the contract allows verifies; one level more is refused.
#[test]
fn a02_depth_is_bounded() {
    let fixture = Fixture::new();
    let mut path = String::new();
    for _ in 0..crate::prototype::MAX_DEPTH - 1 {
        path.push_str("d/");
        fixture.dir(&path);
    }
    path.push_str("leaf");
    fixture.file(&path, b"deep");
    let tree = SkillTree::verify(fixture.root()).expect("depth limit is allowed");
    assert!(tree.manifest().iter().any(|e| e.path == path));

    // A sibling of the leaf, one directory deeper.
    let deeper = format!("{path}-dir/one-more");
    fixture.file(&deeper, b"too deep");
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::Depth
        })
    );
}

/// A-02: a long path (the longest component the file systems share, at the deepest level) has
/// a defined digest.
#[test]
fn a02_a_long_path_is_defined() {
    let fixture = Fixture::new();
    let long_name = "n".repeat(255);
    let mut path = String::new();
    for _ in 0..crate::prototype::MAX_DEPTH - 1 {
        path.push_str("d/");
        fixture.dir(&path);
    }
    let full = format!("{path}{long_name}");
    fixture.file(&full, b"long");
    let tree = SkillTree::verify(fixture.root()).expect("long path verifies");
    assert!(tree.manifest().iter().any(|e| e.path == full));
    assert_eq!(tree.read(&full).expect("a long path is readable"), b"long");
}

/// A-03: the mode is the nine permission bits and nothing else. Every change to one of them
/// changes the digest; a bit outside the nine is not part of the content.
#[cfg(unix)]
#[test]
fn a03_mode_is_the_nine_permission_bits() {
    let digest_with = |mode: u32| {
        let fixture = Fixture::new();
        fixture.file("f", b"x");
        fixture.set_mode("f", mode);
        SkillTree::verify(fixture.root())
            .expect("tree")
            .digest()
            .to_string()
    };
    let mut seen = BTreeMap::new();
    for mode in [
        0o400,
        0o444,
        0o600,
        0o644,
        0o644 | 0o100,
        0o664,
        0o700,
        0o755,
    ] {
        let digest = digest_with(mode);
        assert!(
            seen.insert(digest, mode).is_none(),
            "mode {mode:o} shares a digest with another mode"
        );
    }
    // The `0644` / `0755` drift the contract names.
    assert_ne!(digest_with(0o644), digest_with(0o755));
    // Set-user-ID, set-group-ID and sticky are owner and administrator concerns.
    assert_eq!(digest_with(0o644), digest_with(0o1644));
    assert_eq!(digest_with(0o644), digest_with(0o2644));
    assert_eq!(digest_with(0o755), digest_with(0o1755));

    let fixture = Fixture::new();
    fixture.file("f", b"x");
    fixture.set_mode("f", 0o1644);
    let tree = SkillTree::verify(fixture.root()).expect("tree");
    assert_eq!(
        tree.manifest()[1].mode,
        0o644,
        "normalized to the nine bits"
    );
    // The root and a directory carry a mode as well.
    fixture.set_mode("", 0o700);
    assert_ne!(
        SkillTree::verify(fixture.root()).expect("tree").digest(),
        tree.digest()
    );
}

/// A-03: a file that is created with the platform default is normalized, never skipped.
#[cfg(unix)]
#[test]
fn a03_the_default_mode_is_normalized() {
    let fixture = Fixture::new();
    fixture.file("f", b"x");
    let tree = SkillTree::verify(fixture.root()).expect("tree");
    let mode = tree.manifest()[1].mode;
    assert_eq!(mode & !0o777, 0, "only the nine bits remain: {mode:o}");
    // Written by the owner with the usual default umask.
    assert_eq!(mode, 0o644);
}

/// A-03: a file with no read permission is an error with its kind, not an empty file.
#[cfg(unix)]
#[test]
fn a03_an_unreadable_file_is_an_error_not_empty_content() {
    let fixture = Fixture::new();
    fixture.file("f", b"secret");
    fixture.set_mode("f", 0o000);
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::Io {
            path: "f".to_string(),
            kind: "PermissionDenied".to_string(),
        })
    );
    fixture.set_mode("f", 0o200);
    assert_eq!(
        SkillTree::verify(fixture.root()).err(),
        Some(TreeDigestError::Io {
            path: "f".to_string(),
            kind: "PermissionDenied".to_string(),
        })
    );
}

/// A-03 on Windows: the read-only attribute is the only permission state, and it changes the
/// digest.
#[cfg(windows)]
#[test]
fn a03_windows_read_only_state_changes_the_digest() {
    let fixture = Fixture::new();
    fixture.file("f", b"x");
    let writable = SkillTree::verify(fixture.root()).expect("tree");
    assert_eq!(writable.manifest()[1].mode, 0o644);
    let mut permissions = std::fs::metadata(fixture.root().join("f"))
        .expect("metadata")
        .permissions();
    permissions.set_readonly(true);
    std::fs::set_permissions(fixture.root().join("f"), permissions).expect("read only");
    let read_only = SkillTree::verify(fixture.root()).expect("tree");
    assert_eq!(read_only.manifest()[1].mode, 0o444);
    assert_ne!(read_only.digest(), writable.digest());
}

/// A-05: the single-file digest and the link predicate the prototype reuses keep their values.
#[test]
fn a05_single_file_digest_and_link_predicate_are_unchanged() {
    use octog::adapters::skills::paths::{digest_bytes, digest_file, is_link_metadata};
    assert_eq!(
        digest_bytes(b"abc"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    assert_eq!(digest_bytes(b""), EMPTY_SHA256);
    let fixture = Fixture::new();
    fixture.file("f", b"abc");
    assert_eq!(
        digest_file(&fixture.root().join("f")).expect("digest"),
        "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
    );
    let metadata = std::fs::symlink_metadata(fixture.root().join("f")).expect("metadata");
    assert!(!is_link_metadata(&metadata));
    #[cfg(unix)]
    {
        fixture.symlink("l", "f");
        let metadata = std::fs::symlink_metadata(fixture.root().join("l")).expect("metadata");
        assert!(is_link_metadata(&metadata));
        assert_eq!(
            digest_file(&fixture.root().join("l")).expect("follows like before"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }
}

/// The SHA-256 of the empty input, in the lowercase hex the Skill digests use.
pub const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

/// The digest of `Fixture::standard`. It is the golden vector of the contract.
pub const STANDARD_DIGEST: &str =
    "5adbaa9d301a166e36bf92df35d834af5740b91d8c150787fa1b542fe9e5e807";
