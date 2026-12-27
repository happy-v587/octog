// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! A-04 and A-12: a link at any level, a special file, a name that cannot be addressed, and a
//! root that is not a directory are rejected with one specific error. No digest and no content
//! is returned, and no link target is read.

use crate::prototype::{SkillTree, TreeDigestError};
use crate::support::Fixture;

/// Every error message stays free of the absolute root: it names a relative path only.
#[cfg(unix)]
fn assert_relative(error: &TreeDigestError, root: &std::path::Path) {
    let text = error.to_string();
    assert!(!text.contains(&root.display().to_string()), "{text}");
}

/// The root itself must be a real directory.
#[test]
fn a04_the_root_must_be_a_real_directory() {
    let fixture = Fixture::new();
    let missing = fixture.root().join("missing");
    assert_eq!(
        SkillTree::digest_of(&missing).err(),
        Some(TreeDigestError::RootNotFound)
    );
    let file = fixture.root().join("a-file");
    std::fs::write(&file, b"not a directory").expect("write");
    assert_eq!(
        SkillTree::digest_of(&file).err(),
        Some(TreeDigestError::RootNotDirectory)
    );
}

/// A-12: a link at the root, at the first level, at a deep level, as a file and as a
/// directory, pointing outside, to a parent, to nothing and to itself. Each is rejected with
/// its own path, and the tree that contains it has no digest.
#[cfg(unix)]
#[test]
fn a12_links_at_every_level_are_rejected_by_what_they_are() {
    let outside = Fixture::new_named("outside");
    outside.file(
        "SKILL.md",
        b"---\nname: Outside\ndescription: d\n---\nsecret\n",
    );
    outside.file("secret.md", b"outside content must never be read");
    let cases: Vec<crate::support::LinkCase> = vec![
        (
            ".",
            Box::new(|f, o| {
                std::fs::remove_dir(f.root()).expect("remove the empty directory");
                std::os::unix::fs::symlink(o, f.root()).expect("symlink");
            }),
        ),
        (
            "SKILL.md",
            Box::new(|f, o| f.symlink("SKILL.md", o.join("secret.md"))),
        ),
        ("linked-dir", Box::new(|f, o| f.symlink("linked-dir", o))),
        (
            "level-2/link.md",
            Box::new(|f, o| {
                f.dir("level-2");
                f.symlink("level-2/link.md", o.join("secret.md"));
            }),
        ),
        (
            "a/b/c/link",
            Box::new(|f, o| {
                f.dir("a/b/c");
                f.symlink("a/b/c/link", o.join("secret.md"));
            }),
        ),
        (
            "escape",
            Box::new(|f, _o| {
                f.symlink("escape", "../../../etc/passwd");
            }),
        ),
        (
            "parent",
            Box::new(|f, _o| {
                f.symlink("parent", "..");
            }),
        ),
        (
            "dangling",
            Box::new(|f, _o| {
                f.symlink("dangling", "does-not-exist");
            }),
        ),
        (
            "loop",
            Box::new(|f, _o| {
                f.symlink("loop", "loop");
            }),
        ),
        (
            "mutual-a",
            Box::new(|f, _o| {
                f.symlink("mutual-a", "mutual-b");
                f.symlink("mutual-b", "mutual-a");
            }),
        ),
    ];
    for (path, make) in &cases {
        let fixture = Fixture::new_named("skill");
        make(&fixture, outside.root());
        let error = SkillTree::digest_of(fixture.root())
            .err()
            .unwrap_or_else(|| panic!("{path}: a tree with a link has no digest"));
        assert_eq!(
            error,
            TreeDigestError::Link {
                path: path.to_string()
            },
            "{path}"
        );
        assert_relative(&error, fixture.root());
    }
}

/// The root itself as a link is reported as `"."`.
#[cfg(unix)]
#[test]
fn a04_a_linked_root_is_rejected_before_its_target_is_read() {
    let outside = Fixture::new_named("outside");
    outside.file(
        "SKILL.md",
        b"---\nname: Outside\ndescription: d\n---\nsecret\n",
    );
    let fixture = Fixture::new_named("linked");
    std::fs::remove_dir(fixture.root()).expect("remove the empty directory");
    std::os::unix::fs::symlink(outside.root(), fixture.root()).expect("symlink");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::Link {
            path: ".".to_string()
        })
    );
}

/// A special file is refused with its kind: a named pipe, a socket, and on this platform the
/// device files the system exposes.
#[cfg(unix)]
#[test]
fn a04_special_files_are_rejected_with_their_kind() {
    use crate::prototype::EntryKind;
    use crate::support::within_blocking_limit;
    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    fixture.dir("pipes");
    let status = std::process::Command::new("mkfifo")
        .arg(fixture.root().join("pipes").join("channel"))
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo failed");
    assert_eq!(
        within_blocking_limit("verify a tree with a named pipe", || {
            SkillTree::digest_of(fixture.root()).err()
        }),
        Some(TreeDigestError::UnsupportedEntry {
            path: "pipes/channel".to_string(),
            kind: EntryKind::Fifo,
        })
    );
    assert_eq!(EntryKind::Fifo.to_string(), "fifo");

    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    let socket = fixture.root().join("socket");
    let _listener = std::os::unix::net::UnixListener::bind(&socket).expect("bind socket");
    assert_eq!(
        within_blocking_limit("verify a tree with a socket", || {
            SkillTree::digest_of(fixture.root()).err()
        }),
        Some(TreeDigestError::UnsupportedEntry {
            path: "socket".to_string(),
            kind: EntryKind::Socket,
        })
    );
}

/// A name that is not valid UTF-8 cannot be addressed by a relative path, so the tree is
/// refused instead of carrying a file no read could ever name. Linux and the other Unix
/// systems except macOS accept such a name; APFS refuses it, so the case cannot run there.
#[cfg(all(unix, not(target_os = "macos")))]
#[test]
fn a04_a_name_that_is_not_utf8_is_rejected() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;
    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    let name = OsStr::from_bytes(b"bad\xffname");
    std::fs::write(fixture.root().join(name), b"x").expect("write");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::UnrepresentableName {
            path: "bad\u{FFFD}name".to_string()
        })
    );
}

/// The walk names the first rejected entry in digest order, whatever later entries contain.
#[cfg(unix)]
#[test]
fn a04_the_first_rejected_entry_in_digest_order_is_named() {
    use crate::prototype::EntryKind;
    use crate::support::within_blocking_limit;
    let outside = Fixture::new_named("outside");
    let fixture = Fixture::new_named("skill");
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    fixture.dir("a");
    let status = std::process::Command::new("mkfifo")
        .arg(fixture.root().join("a").join("channel"))
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo failed");
    fixture.dir("b");
    fixture.symlink("b/link", outside.root());
    assert_eq!(
        within_blocking_limit("verify a tree with a named pipe and a link", || {
            SkillTree::digest_of(fixture.root()).err()
        }),
        Some(TreeDigestError::UnsupportedEntry {
            path: "a/channel".to_string(),
            kind: EntryKind::Fifo,
        }),
        "the named pipe sorts before the link"
    );
    std::fs::remove_file(fixture.root().join("a").join("channel")).expect("remove");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::Link {
            path: "b/link".to_string()
        })
    );
}
