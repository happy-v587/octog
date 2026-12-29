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

/// A name that the read path rejects is refused by the walk, so no tree is accepted with a
/// file that no read can address. Both entry points refuse it, and no snapshot is returned.
#[cfg(unix)]
#[test]
fn a04_a_name_the_read_path_rejects_is_refused() {
    use octog::adapters::skills::paths::validate_relative_path;
    const NAMES: [&str; 15] = [
        "a:b.md",
        "less<than",
        "more>than",
        "quote\"name",
        "pipe|name",
        "q?.md",
        "q*.md",
        "notes.",
        "notes ",
        "ctrl\u{7f}name",
        "NUL.txt",
        "con",
        "LPT1.log",
        "CONOUT$",
        "nul .md",
    ];
    for name in NAMES {
        assert!(
            validate_relative_path(name).is_err(),
            "{name:?} is a name the read path rejects"
        );
        let fixture = Fixture::new();
        fixture.standard();
        fixture.dir("dir");
        let expected = fixture.digest();
        std::fs::write(fixture.root().join("dir").join(name), b"x").expect("write");
        let path = format!("dir/{name}");
        assert_eq!(
            SkillTree::digest_of(fixture.root()).err(),
            Some(TreeDigestError::InvalidName { path: path.clone() }),
            "{name:?} is refused by digest_of"
        );
        assert_eq!(
            SkillTree::verify_expected(fixture.root(), &expected).err(),
            Some(crate::prototype::ExpectedDigestError::Tree(
                TreeDigestError::InvalidName { path }
            )),
            "{name:?} is refused by verify_expected"
        );
    }
}

/// The first rejected name in digest order is the one reported.
#[cfg(unix)]
#[test]
fn a04_the_first_rejected_name_in_digest_order_is_reported() {
    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    std::fs::write(fixture.root().join("z|z"), b"x").expect("write");
    std::fs::write(fixture.root().join("b<n"), b"x").expect("write");
    fixture.file("a", b"x");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::InvalidName {
            path: "b<n".to_string()
        }),
        "`b<n` sorts before `z|z` and after `a`"
    );
    std::fs::remove_file(fixture.root().join("b<n")).expect("remove");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::InvalidName {
            path: "z|z".to_string()
        })
    );
}

/// A name the read path allows is accepted and the file can be read. The rule is the rule of
/// the read path and nothing more: an unusual but allowed name is not refused.
#[test]
fn a04_a_name_the_read_path_allows_is_accepted() {
    use octog::adapters::skills::paths::validate_relative_path;
    let names = vec![
        "a b.md",
        "it's.md",
        "semi;colon",
        "[bracket].md",
        "dot.name.md",
        ".hidden",
        "NULx.txt",
        "console",
        "CONSOLE.txt",
    ];
    #[cfg(unix)]
    let names = {
        let mut names = names;
        names.extend(["back\\slash.md", "quote'.md"]);
        names
    };
    for name in names {
        assert!(
            validate_relative_path(name).is_ok(),
            "{name:?} is a name the read path allows"
        );
        let fixture = Fixture::new();
        fixture.file(name, b"content");
        let tree = fixture.verified();
        assert_eq!(tree.read(name), Ok(&b"content"[..]), "{name:?}");
    }
}

/// A file name can hold a line break or an escape sequence. The error message shows them
/// escaped, so a log or a terminal that prints it keeps its layout.
#[cfg(unix)]
#[test]
fn a04_control_characters_in_a_name_are_escaped_in_the_message() {
    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    let name = "first\nline\u{1b}[31mred";
    std::fs::write(fixture.root().join(name), b"x").expect("write");
    let error = SkillTree::digest_of(fixture.root()).expect_err("the name is refused");
    let text = error.to_string();
    assert_eq!(
        text,
        "file name is not allowed at first\\nline\\u{1b}[31mred"
    );
    assert!(!text.contains('\n') && !text.contains('\u{1b}'));
}

/// The debug output of a snapshot shows the digest and the size, not the path of the root
/// and not the name or the content of a file.
#[test]
fn a07_the_debug_output_does_not_show_the_root_or_the_content() {
    let fixture = Fixture::new();
    fixture.file("SKILL.md", b"content-that-must-stay-hidden");
    let tree = fixture.verified();
    let text = format!("{tree:?}");
    assert!(text.contains(tree.digest()), "{text}");
    assert!(text.contains("stored_bytes"), "{text}");
    assert!(
        !text.contains(&fixture.root().display().to_string()),
        "{text}"
    );
    assert!(!text.contains("SKILL.md"), "{text}");
    assert!(!text.contains("content-that-must-stay-hidden"), "{text}");
}

/// The open of a file does not follow a link and does not wait on a named pipe. A regular
/// file opens as before.
#[cfg(unix)]
#[test]
fn a12_the_open_refuses_a_link_and_does_not_wait_on_a_pipe() {
    use crate::prototype::open_without_following;
    let fixture = Fixture::new();
    fixture.file("f", b"abc");
    let file = open_without_following(&fixture.root().join("f")).expect("a regular file opens");
    assert!(file.metadata().expect("metadata").is_file());
    fixture.symlink("l", "f");
    assert!(
        open_without_following(&fixture.root().join("l")).is_err(),
        "a link is refused by the open"
    );
    let status = std::process::Command::new("mkfifo")
        .arg(fixture.root().join("pipe"))
        .status()
        .expect("mkfifo");
    assert!(status.success(), "mkfifo failed");
    crate::support::within_blocking_limit("open a named pipe", || {
        assert!(
            open_without_following(&fixture.root().join("pipe")).is_ok(),
            "the open of a named pipe without a writer returns"
        );
    });
}

/// A junction is a link under this contract, like any other reparse point. It is created with
/// the system tool, as the standard library has no call for it. A maintainer ran this test on
/// Windows 11 for `x86_64-pc-windows-msvc` at `7332a07` of the RFC PR, and it passed there.
#[cfg(windows)]
#[test]
fn a12_a_windows_junction_is_rejected_as_a_link() {
    let outside = Fixture::new_named("outside");
    outside.file("api.md", b"outside");
    let fixture = Fixture::new_named("skill");
    fixture.file("SKILL.md", b"---\nname: X\ndescription: d\n---\nb\n");
    let link = fixture.root().join("linked");
    let status = std::process::Command::new("cmd")
        .args(["/C", "mklink", "/J"])
        .arg(&link)
        .arg(outside.root())
        .status()
        .expect("cmd");
    assert!(status.success(), "mklink /J failed");
    assert_eq!(
        SkillTree::digest_of(fixture.root()).err(),
        Some(TreeDigestError::Link {
            path: "linked".to_string()
        })
    );
}
