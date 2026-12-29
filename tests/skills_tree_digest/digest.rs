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
/// domain, then every entry in order. The root has mode `0755` and two children. Every file
/// is `0644`, so the value is the same on Windows and on Unix; a maintainer confirmed the
/// Windows value at `7332a07` of the RFC PR.
#[test]
fn a01_the_standard_tree_has_the_pinned_digest() {
    let fixture = Fixture::new();
    fixture.standard();
    let tree = fixture.verified();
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
    second.file("references/api.md", b"api\n");
    second.file("one.bin", b"x");
    second.file("empty.bin", b"");
    second.dir("assets");
    second.file(
        "SKILL.md",
        b"---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n",
    );

    let a = first.verified();
    let b = second.verified();
    assert_eq!(a.digest(), b.digest());
    assert_eq!(a.digest(), STANDARD_DIGEST);
    assert_eq!(
        a.manifest(),
        b.manifest(),
        "the manifest holds relative paths only"
    );
    // Repeated verification of one tree is stable, for the digest and for the snapshot.
    assert_eq!(first.digest(), a.digest());
    assert_eq!(first.verified().digest(), a.digest());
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
    let tree = fixture.verified();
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
    let tree = fixture.verified();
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
        (a.digest(), b.digest())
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
            Box::new(|f| f.file("references/api.md", b"api\n")),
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
        let before = fixture.digest();
        assert_eq!(before, STANDARD_DIGEST, "{name}");
        apply(&fixture);
        let after = fixture.digest();
        assert_ne!(after, before, "{name}: the digest must change");
        assert!(
            seen.insert(after.clone(), *name).is_none(),
            "{name} shares a digest with an earlier case"
        );
        undo(&fixture);
        assert_eq!(
            fixture.digest(),
            before,
            "{name}: undoing the change restores the digest"
        );
    }
    // Control: writing the same content again changes nothing.
    let fixture = Fixture::new();
    fixture.standard();
    fixture.replace("references/api.md", b"api\n");
    assert_eq!(fixture.digest(), STANDARD_DIGEST);
}

/// A-02: an empty file, a one-byte file and an empty directory each have a defined entry, and
/// they are three different trees.
#[test]
fn a02_empty_and_single_byte_values_are_defined() {
    let digest_of = |build: &dyn Fn(&Fixture)| {
        let fixture = Fixture::new();
        build(&fixture);
        fixture.digest()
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
    let tree = fixture.verified();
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
    let tree = fixture.verified();
    assert!(tree.manifest().iter().any(|e| e.path == path));

    // A sibling of the leaf, one directory deeper.
    let deeper = format!("{path}-dir/one-more");
    fixture.file(&deeper, b"too deep");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::Depth
        })
    );
}

/// A-02: a long path (the longest component the file systems share, at the deepest level) has
/// a defined digest, 317 bytes below the root. The limits of the contract are upper bounds:
/// a platform stores this path only within its own path limit. Linux and macOS store it under
/// a temporary directory at the usual depth. A maintainer ran this test on Windows 11 for
/// `x86_64-pc-windows-msvc` at `7332a07` of the RFC PR, and it passed there.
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
    let tree = fixture.verified();
    assert!(tree.manifest().iter().any(|e| e.path == full));
    assert_eq!(tree.read(&full).expect("a long path is readable"), b"long");
}

/// A-02 on Windows: a name can be 255 UTF-16 code units and more than 255 UTF-8 bytes there.
/// The limit of the contract is in bytes, so such a name is refused. Each `\u{20ac}` is one
/// code unit and three bytes. A maintainer ran this test on Windows 11 for
/// `x86_64-pc-windows-msvc` at `7332a07` of the RFC PR, and it passed there.
#[cfg(windows)]
#[test]
fn a02_a_name_over_the_limit_is_refused() {
    let fixture = Fixture::new();
    fixture.file("ok", b"x");
    let name = "\u{20ac}".repeat(86);
    assert_eq!(name.len(), 258);
    fixture.file(&name, b"x");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::LimitExceeded {
            limit: Limit::NameBytes
        })
    );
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
        fixture.digest()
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
    let tree = fixture.verified();
    assert_eq!(
        tree.manifest()[1].mode,
        0o644,
        "normalized to the nine bits"
    );
    // The root and a directory carry a mode as well.
    fixture.set_mode("", 0o700);
    assert_ne!(fixture.verified().digest(), tree.digest());
}

/// A-03: a file that an application writes without a mode of its own is digested with the
/// bits the file system gave it. The fixture sets `0644` explicitly, so this test creates the
/// file as an application does: with the creation mode `0666`, which the umask of the process
/// masks. The digest follows the mode the file has, under any umask.
#[cfg(unix)]
#[test]
fn a03_the_default_mode_is_normalized() {
    use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
    let fixture = Fixture::new();
    let path = fixture.root().join("f");
    let mut file = std::fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o666)
        .open(&path)
        .expect("create with the default creation mode");
    std::io::Write::write_all(&mut file, b"x").expect("write");
    drop(file);
    let on_disk = std::fs::symlink_metadata(&path)
        .expect("metadata")
        .permissions()
        .mode()
        & 0o777;
    // `0666` as the umasks 022, 002 and 077 leave it.
    assert!(
        [0o644, 0o664, 0o600].contains(&on_disk),
        "mode on disk: {on_disk:o}"
    );
    let tree = fixture.verified();
    assert_eq!(
        tree.manifest()[1].mode,
        on_disk,
        "the digest holds the nine bits the file has"
    );
}

/// A-03: a file with no read permission is an error with its kind, not an empty file.
#[cfg(unix)]
#[test]
fn a03_an_unreadable_file_is_an_error_not_empty_content() {
    let fixture = Fixture::new();
    fixture.file("f", b"secret");
    fixture.set_mode("f", 0o000);
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::Io {
            path: "f".to_string(),
            kind: "PermissionDenied".to_string(),
        })
    );
    fixture.set_mode("f", 0o200);
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::Io {
            path: "f".to_string(),
            kind: "PermissionDenied".to_string(),
        })
    );
}

/// A-03 on Windows: the read-only attribute is the only permission state, and it changes the
/// digest. A maintainer ran this test on Windows 11 for `x86_64-pc-windows-msvc` at `7332a07`
/// of the RFC PR, and it passed there.
#[cfg(windows)]
#[test]
fn a03_windows_read_only_state_changes_the_digest() {
    let fixture = Fixture::new();
    fixture.file("f", b"x");
    let writable = fixture.verified();
    assert_eq!(writable.manifest()[1].mode, 0o644);
    // Gives the mode of the file back when the test ends, also when an assertion fails: the
    // removal of a directory with a read-only file leaves the directory behind on Windows.
    struct Restore(std::path::PathBuf, std::fs::Permissions);
    impl Drop for Restore {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(&self.0, self.1.clone());
        }
    }
    let path = fixture.root().join("f");
    let original = std::fs::metadata(&path).expect("metadata").permissions();
    let _restore = Restore(path.clone(), original.clone());
    let mut permissions = original;
    permissions.set_readonly(true);
    std::fs::set_permissions(&path, permissions).expect("read only");
    let read_only = fixture.verified();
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

/// The digest of `Fixture::standard`, where every file is `0644` and every directory is
/// `0755`. It is the golden vector of the contract, and it is the same on Windows and on Unix.
/// On Windows a file is `0644` or `0444` only, so a tree with every file at `0644` is the
/// only standard tree that has one digest on both platforms.
pub const STANDARD_DIGEST: &str =
    "13effa73ca3a01b83661f08efa037883c1b99ae1a9f2ac8a554d29f583790dc4";

/// The digest of the standard tree with `scripts/deploy.sh` at `0755`. A Windows file cannot
/// carry this mode, so the value exists on Unix only.
#[cfg(unix)]
pub const EXECUTABLE_STANDARD_DIGEST: &str =
    "5adbaa9d301a166e36bf92df35d834af5740b91d8c150787fa1b542fe9e5e807";

/// A-02: the limits of the contract are upper bounds. The path limit of the platform applies
/// first: a Skill root whose path is longer than the platform stores is refused with the error
/// of the platform.
///
/// The directories above the root exist. Only the length of the path of the root makes the
/// platform refuse it, so the result is not the one for a missing root. Measured on macOS:
/// `Io { path: ".", kind: "InvalidFilename" }`. The same value was measured on Linux, where
/// the limit is 4096 bytes: the `test` job on Ubuntu of CI run 52069221685 of the RFC PR
/// passed this test at `be0794b`.
#[cfg(unix)]
#[test]
fn a02_a_path_too_long_for_the_platform_is_reported() {
    let temp = tempfile::TempDir::new().expect("temp dir");
    // Forty levels of 200 bytes are longer than the path limit of every Unix system.
    const LEVELS: usize = 40;
    const LEVEL_BYTES: usize = 200;
    let name = "d".repeat(LEVEL_BYTES);
    let mut parent = temp.path().to_path_buf();
    let mut refused = None;
    for _ in 0..LEVELS {
        let next = parent.join(&name);
        match std::fs::create_dir(&next) {
            Ok(()) => parent = next,
            Err(error) => {
                refused = Some(error);
                break;
            }
        }
    }
    let refused = refused.expect("the platform refuses a path of forty levels");
    assert_eq!(
        refused.kind(),
        std::io::ErrorKind::InvalidFilename,
        "the platform refuses the path because it is too long"
    );
    // The parent of the root exists. The root itself is one level below it.
    let root = parent.join(&name);
    assert!(root.as_os_str().len() > LEVEL_BYTES);
    assert_eq!(
        SkillTree::digest_of(&root).err(),
        Some(TreeDigestError::Io {
            path: ".".to_string(),
            kind: "InvalidFilename".to_string()
        })
    );
    // Control: a root that does not exist below a directory that exists is reported as
    // missing, which is another error.
    assert_eq!(
        SkillTree::digest_of(&temp.path().join("missing")).err(),
        Some(TreeDigestError::RootNotFound)
    );
}

/// A-02: the deepest tree the contract allows is stored only where the path of the platform
/// is long enough. A directory is created at each level with a long name until the platform
/// refuses the next one; the refusal is the error of the platform, and the tree at the
/// deepest level that exists has a digest.
#[cfg(unix)]
#[test]
fn a02_the_platform_path_limit_applies_before_the_contract_limit() {
    use crate::prototype::MAX_DEPTH;
    let fixture = Fixture::new();
    let name = "d".repeat(200);
    let mut path = String::new();
    let mut refused = None;
    for _ in 1..MAX_DEPTH {
        let next = format!("{path}{name}");
        match std::fs::create_dir(fixture.root().join(&next)) {
            Ok(()) => path = format!("{next}/"),
            Err(error) => {
                refused = Some(error);
                break;
            }
        }
    }
    if let Some(error) = refused {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::InvalidFilename,
            "the platform refused the path"
        );
    }
    assert!(!path.is_empty(), "the first level exists on every platform");
    fixture.file(
        &format!("{path}SKILL.md"),
        b"---\nname: X\ndescription: d\n---\nb\n",
    );
    let tree = fixture.verified();
    assert_eq!(
        tree.read(&format!("{path}SKILL.md"))
            .expect("the deepest file is read"),
        b"---\nname: X\ndescription: d\n---\nb\n"
    );
}

/// A-01 on Unix: the standard tree with one executable file has its own pinned digest. A
/// Windows file cannot carry `0755`, so this tree has a digest on Unix only. The test also
/// pins that the executable bit alone moves the digest away from the golden vector.
#[cfg(unix)]
#[test]
fn a01_the_standard_tree_with_an_executable_file_has_the_pinned_digest() {
    let fixture = Fixture::new();
    fixture.standard_with_executable();
    let tree = fixture.verified();
    assert_eq!(tree.digest(), EXECUTABLE_STANDARD_DIGEST);
    assert_ne!(tree.digest(), STANDARD_DIGEST);
    let deploy = tree
        .manifest()
        .iter()
        .find(|entry| entry.path == "scripts/deploy.sh")
        .expect("the tree has the script");
    assert_eq!(deploy.mode, 0o755);

    let plain = Fixture::new();
    plain.standard();
    let plain = plain.verified();
    let deploy = plain
        .manifest()
        .iter()
        .find(|entry| entry.path == "scripts/deploy.sh")
        .expect("the tree has the script");
    assert_eq!(
        deploy.mode, 0o644,
        "the golden vector has no executable file"
    );
}
