// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! A-09: a tree that changes while it is read. A digest says what was read, and a snapshot is
//! returned only for a tree that has the digest the caller expects.
//!
//! The tests that change the real tree at a known point of a pass do so through the observer of
//! `capture_with` and of `verify_expected_with`. One test runs a real second thread that keeps replacing three files while the
//! tree is read again and again; its assertions hold for every interleaving.

use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

use crate::prototype::{CaptureEvent, ExpectedDigestError, SkillTree, TreeDigestError};
use crate::support::Fixture;

const NAMES: [&str; 3] = ["a.md", "b.md", "c.md"];

/// Puts the three files into one generation: every file holds the generation number.
fn set_generation(fixture: &Fixture, generation: u8) {
    for name in NAMES {
        fixture.replace(name, &[b'0' + generation]);
    }
}

/// The digest of one complete generation.
fn digest_of_generation(generation: u8) -> String {
    let fixture = Fixture::new();
    set_generation(&fixture, generation);
    fixture.digest()
}

/// A file changed after it was read in the first pass: the two passes disagree and no digest
/// is returned.
#[test]
fn a09_a_change_between_the_passes_yields_no_digest() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut changed = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| {
        // `SKILL.md` is read before `assets`; the change lands after the first read.
        if let CaptureEvent::Entry { path } = &event
            && path == "assets"
            && !changed
        {
            changed = true;
            fixture.replace(
                "SKILL.md",
                b"---\nname: Other\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n",
            );
        }
    });
    assert!(changed, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ConcurrentModification),
        "no digest of a tree that changed between the passes"
    );
}

/// The same for the entry point that returns a snapshot: when the tree changes between the
/// two passes of `verify_expected`, the change is reported and no snapshot is returned, also
/// when the content of the first pass has the expected digest.
#[test]
fn a09_a_change_between_the_passes_of_verify_expected_yields_no_snapshot() {
    let fixture = Fixture::new();
    fixture.standard();
    let expected = fixture.digest();
    let mut changed = false;
    let result = SkillTree::verify_expected_with(fixture.root(), &expected, &mut |event| {
        if let CaptureEvent::PassFinished { pass: 1 } = event
            && !changed
        {
            changed = true;
            fixture.replace("one.bin", b"y");
        }
    });
    assert!(changed, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(ExpectedDigestError::Tree(
            TreeDigestError::ConcurrentModification
        )),
        "no snapshot of a tree that changed between the passes"
    );
    // The tree is stable again: it has another digest now, and that one is accepted.
    assert_eq!(
        SkillTree::verify_expected(fixture.root(), &expected).err(),
        Some(ExpectedDigestError::DigestMismatch {
            expected,
            actual: fixture.digest(),
        })
    );
    let tree = fixture.verified();
    assert_eq!(tree.read("one.bin"), Ok(&b"y"[..]));
}

/// A file changed before it was read, and the change is over before the second pass: both
/// passes read the same tree, the later one. Its digest is the digest of the tree on disk, and
/// a snapshot of that tree serves the later content.
#[test]
fn a09_a_change_seen_by_both_passes_is_the_later_tree() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut changed = false;
    let digest = SkillTree::capture_with(fixture.root(), &mut |event| {
        // `one.bin` is read after `assets`.
        if let CaptureEvent::Entry { path } = &event
            && path == "assets"
            && !changed
        {
            changed = true;
            fixture.replace("one.bin", b"y");
        }
    })
    .expect("both passes read the same tree");
    assert!(changed, "the observer must have run");
    assert_eq!(
        digest,
        fixture.digest(),
        "the digest is the digest of the tree as it is on disk"
    );
    let tree = fixture.verified();
    assert_eq!(tree.digest(), digest);
    assert_eq!(tree.read("one.bin"), Ok(&b"y"[..]));
}

/// A file replaced while it was open is reported: the bytes that were read belong to the
/// object that was checked, and that object is no longer at the path.
#[cfg(unix)]
#[test]
fn a09_a_file_replaced_while_it_was_open_is_reported() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut replaced = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| {
        if let CaptureEvent::FileOpened { path } = &event
            && path == "one.bin"
            && !replaced
        {
            replaced = true;
            fixture.replace("one.bin", b"y");
        }
    });
    assert!(replaced, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ChangedDuringCapture {
            path: "one.bin".to_string()
        })
    );
}

/// The identity of step 3 of the contract is the object. A file that is replaced while it is
/// open is reported also when the replacement has the same size and the same modification
/// time. Size and time are all that a reader without a file ID could compare, and they are
/// equal here.
#[cfg(unix)]
#[test]
fn a09_a_file_replaced_by_an_object_of_the_same_size_and_time_is_reported() {
    use std::os::unix::fs::MetadataExt;
    let fixture = Fixture::new();
    fixture.file("f", b"old");
    let path = fixture.root().join("f");
    let before = std::fs::symlink_metadata(&path).expect("metadata");
    let mut replaced = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| {
        if let CaptureEvent::FileOpened { path } = &event
            && path == "f"
            && !replaced
        {
            replaced = true;
            fixture.replace("f", b"new");
            let file = std::fs::OpenOptions::new()
                .write(true)
                .open(fixture.root().join("f"))
                .expect("open the replacement");
            file.set_times(
                std::fs::FileTimes::new().set_modified(before.modified().expect("mtime")),
            )
            .expect("copy the modification time");
        }
    });
    assert!(replaced, "the observer must have run");
    let after = std::fs::symlink_metadata(&path).expect("metadata");
    assert_eq!(
        (after.len(), after.modified().expect("mtime")),
        (before.len(), before.modified().expect("mtime")),
        "the precondition: size and modification time are equal"
    );
    assert_ne!((after.dev(), after.ino()), (before.dev(), before.ino()));
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ChangedDuringCapture {
            path: "f".to_string()
        })
    );
}

/// Step 2 of the contract: the listing follows the path, so the directory must be the same
/// object after it was listed. A directory that is replaced while it was listed is reported,
/// also when the replacement has the same children. The listing alone cannot tell the two.
#[test]
fn a09_a_directory_replaced_while_it_was_listed_is_reported() {
    let fixture = Fixture::new();
    fixture.file("d/one", b"1");
    fixture.file("d/two", b"2");
    let mut replaced = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| {
        if let CaptureEvent::DirectoryListed { path } = &event
            && path == "d"
            && !replaced
        {
            replaced = true;
            fixture.rename("d", "gone");
            fixture.file("d/one", b"1");
            fixture.file("d/two", b"2");
        }
    });
    assert!(replaced, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ChangedDuringCapture {
            path: "d".to_string()
        })
    );
}

/// Step 2 of the contract for the Skill root, which is listed like every other directory. The
/// root is reported as `"."`.
#[test]
fn a09_a_root_replaced_while_it_was_listed_is_reported() {
    let fixture = Fixture::new();
    fixture.file("f", b"f");
    let root = fixture.root().to_path_buf();
    let mut replaced = false;
    let result = SkillTree::capture_with(&root, &mut |event| {
        if let CaptureEvent::DirectoryListed { path } = &event
            && path == "."
            && !replaced
        {
            replaced = true;
            let gone = root.with_file_name("gone");
            std::fs::rename(&root, &gone).expect("move the root away");
            std::fs::create_dir(&root).expect("create the new root");
            std::fs::write(root.join("f"), b"f").expect("same child in the new root");
        }
    });
    assert!(replaced, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ChangedDuringCapture {
            path: ".".to_string()
        })
    );
}

/// A link swapped in during the confirming pass is rejected by that pass.
#[cfg(unix)]
#[test]
fn a09_a_link_swapped_in_during_the_confirming_pass_is_rejected() {
    let fixture = Fixture::new();
    fixture.standard();
    let outside = Fixture::new_named("outside");
    outside.file("api.md", b"outside");
    let mut in_second_pass = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| match event {
        CaptureEvent::PassFinished { pass: 1 } => in_second_pass = true,
        CaptureEvent::Entry { path } if path == "." && in_second_pass => {
            std::fs::remove_file(fixture.root().join("references/api.md")).expect("remove");
            fixture.symlink("references/api.md", outside.root().join("api.md"));
            in_second_pass = false;
        }
        _ => {}
    });
    assert_eq!(
        result.err(),
        Some(TreeDigestError::Link {
            path: "references/api.md".to_string()
        })
    );
}

/// The limit of two passes, and the defence against it. A multi-file change that is in
/// progress while the tree is read can be read as a mix of two states: the first file before
/// its replacement and the other two after theirs, in each pass. Both digests agree, so the
/// digest-only entry point returns the digest of that mix. That digest is the digest of
/// neither complete state.
///
/// A snapshot is returned only against an expected digest, so the mix is never returned as
/// content: `verify_expected` refuses the tree for both complete states.
#[test]
fn a09_a_change_spanning_both_passes_is_refused_by_the_expected_digest() {
    let digest_of_one = digest_of_generation(1);
    let digest_of_two = digest_of_generation(2);

    let fixture = Fixture::new();
    set_generation(&fixture, 1);
    let mut changed = false;
    let mix = SkillTree::capture_with(fixture.root(), &mut |event| {
        // The change lands after `a.md` was read and before `b.md` is read, in every pass.
        if let CaptureEvent::Entry { path } = &event
            && path == "a.md"
            && !changed
        {
            changed = true;
            for name in ["b.md", "c.md"] {
                fixture.replace(name, b"2");
            }
        }
    })
    .expect("both passes read the same mix");
    assert!(changed, "the observer must have run");
    assert_ne!(mix, digest_of_one);
    assert_ne!(mix, digest_of_two);
    // The tree stopped changing, so the mix is on disk to stay and is read again.
    assert_eq!(fixture.digest(), mix);
    for expected in [&digest_of_one, &digest_of_two] {
        assert_eq!(
            SkillTree::verify_expected(fixture.root(), expected).err(),
            Some(ExpectedDigestError::DigestMismatch {
                expected: expected.clone(),
                actual: mix.clone(),
            }),
            "a snapshot is not returned for {expected}"
        );
    }
}

/// The digest-only entry point reports what it read, which can be a state the tree has left
/// again when the call returns. Such a digest is refused later, so a caller that keeps it as
/// the expected digest of the Skill gets a failure and not wrong content.
#[test]
fn a09_a_digest_can_describe_a_state_the_tree_has_left() {
    let digest_of_two = digest_of_generation(2);

    let fixture = Fixture::new();
    set_generation(&fixture, 1);
    let mut changed = false;
    let read = SkillTree::capture_with(fixture.root(), &mut |event| match event {
        CaptureEvent::Entry { path } if path == "a.md" && !changed => {
            changed = true;
            for name in ["b.md", "c.md"] {
                fixture.replace(name, b"2");
            }
        }
        // The last file of the change lands after both passes read `a.md`.
        CaptureEvent::PassFinished { pass: 2 } => fixture.replace("a.md", b"2"),
        _ => {}
    })
    .expect("both passes read the same mix");
    assert!(changed, "the observer must have run");
    assert_ne!(read, digest_of_two);
    assert_eq!(
        fixture.digest(),
        digest_of_two,
        "the tree is in state two now"
    );
    assert_eq!(
        SkillTree::verify_expected(fixture.root(), &read).err(),
        Some(ExpectedDigestError::DigestMismatch {
            expected: read.clone(),
            actual: digest_of_two,
        }),
        "a digest kept from this read does not open the tree"
    );
}

/// A real concurrent writer moves the tree between two complete states, one file at a time.
/// While it runs, the tree is read again and again against the digest of state one and of state
/// two.
///
/// - A snapshot accepted for a digest holds exactly the state with that digest.
/// - Every refusal has one of the causes the contract names.
/// - The digest-only entry point is counted: its digest can be the digest of neither complete
///   state. The test reports that count instead of asserting a number.
#[test]
fn a09_a_concurrent_writer_never_yields_a_read_outside_the_accepted_digest() {
    const WANTED_PER_STATE: usize = 20;
    const MAX_ATTEMPTS: usize = 20000;
    const WRITE_PAUSE: std::time::Duration = std::time::Duration::from_millis(2);

    let digest_of_one = digest_of_generation(1);
    let digest_of_two = digest_of_generation(2);
    let fixture = Fixture::new();
    set_generation(&fixture, 1);
    let root = fixture.root().to_path_buf();
    let stop = AtomicBool::new(false);
    let accepted = [AtomicUsize::new(0), AtomicUsize::new(0)];
    let plain = AtomicUsize::new(0);
    let mixed = AtomicUsize::new(0);
    let mut attempts = 0;

    std::thread::scope(|scope| {
        // Set even when an assertion below panics: otherwise the scope would wait forever for
        // the writer.
        struct StopOnDrop<'a>(&'a AtomicBool);
        impl Drop for StopOnDrop<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        let _stop_on_panic = StopOnDrop(&stop);

        scope.spawn(|| {
            let mut generation: u8 = 2;
            while !stop.load(Ordering::Relaxed) {
                set_generation(&fixture, generation);
                generation = if generation == 1 { 2 } else { 1 };
                // Leave the tree unchanged for a moment, so verification can succeed.
                std::thread::sleep(WRITE_PAUSE);
            }
        });

        while attempts < MAX_ATTEMPTS
            && (accepted[0].load(Ordering::Relaxed) < WANTED_PER_STATE
                || accepted[1].load(Ordering::Relaxed) < WANTED_PER_STATE)
        {
            attempts += 1;
            for (index, expected) in [&digest_of_one, &digest_of_two].into_iter().enumerate() {
                match SkillTree::verify_expected(&root, expected) {
                    Ok(tree) => {
                        let generation = [b"1", b"2"][index];
                        for name in NAMES {
                            // The writer may have moved on: then the read is refused. It is
                            // never content of the other state.
                            match tree.read(name) {
                                Ok(content) => assert_eq!(
                                    content, generation,
                                    "a snapshot accepted for one digest must hold exactly that state"
                                ),
                                Err(error) => assert!(
                                    matches!(
                                        error,
                                        crate::prototype::ReadError::TreeChanged
                                            | crate::prototype::ReadError::NoLongerVerifiable(_)
                                    ),
                                    "unexpected read failure: {error:?}"
                                ),
                            }
                        }
                        accepted[index].fetch_add(1, Ordering::Relaxed);
                    }
                    Err(error) => assert!(
                        matches!(
                            error,
                            ExpectedDigestError::DigestMismatch { .. }
                                | ExpectedDigestError::Tree(
                                    TreeDigestError::ConcurrentModification
                                        | TreeDigestError::ChangedDuringCapture { .. }
                                )
                        ),
                        "a changing tree must be refused with a named cause, got {error:?}"
                    ),
                }
            }
            match SkillTree::digest_of(&root) {
                Ok(digest) => {
                    plain.fetch_add(1, Ordering::Relaxed);
                    if digest != digest_of_one && digest != digest_of_two {
                        mixed.fetch_add(1, Ordering::Relaxed);
                    }
                }
                Err(error) => assert!(
                    matches!(
                        error,
                        TreeDigestError::ConcurrentModification
                            | TreeDigestError::ChangedDuringCapture { .. }
                    ),
                    "a changing tree must be refused with a named cause, got {error:?}"
                ),
            }
        }
        stop.store(true, Ordering::Relaxed);
    });
    for (index, count) in accepted.iter().enumerate() {
        let count = count.load(Ordering::Relaxed);
        assert!(
            count >= WANTED_PER_STATE,
            "verification must succeed while the tree is unchanged: {} accepted for state {}, {} attempts",
            count,
            index + 1,
            attempts
        );
    }
    eprintln!(
        "concurrent writer: {attempts} attempts, {} accepted for state one, {} for state two, \
         {} digests from the digest-only entry point, {} of them of neither complete state",
        accepted[0].load(Ordering::Relaxed),
        accepted[1].load(Ordering::Relaxed),
        plain.load(Ordering::Relaxed),
        mixed.load(Ordering::Relaxed)
    );
}

/// A file that is removed after the walk decided to read it and before it is checked is
/// reported as a change, not as an I/O error and not as a smaller tree.
#[test]
fn a09_a_file_removed_before_it_was_read_is_reported() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut removed = false;
    let result = SkillTree::capture_with(fixture.root(), &mut |event| {
        // `assets` is hashed before `one.bin` is checked.
        if let CaptureEvent::Entry { path } = &event
            && path == "assets"
            && !removed
        {
            removed = true;
            std::fs::remove_file(fixture.root().join("one.bin")).expect("remove");
        }
    });
    assert!(removed, "the observer must have run");
    assert_eq!(
        result.err(),
        Some(TreeDigestError::ChangedDuringCapture {
            path: "one.bin".to_string()
        })
    );
}
