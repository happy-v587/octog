// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! A-09: a tree that changes while it is verified. A read never returns content that was not
//! covered by the digest the caller accepted.
//!
//! The first five tests change the real tree at a known point of a pass, through the observer
//! of `verify_with`. The last one runs a real second thread that keeps replacing three files
//! while the tree is verified again and again; its assertions hold for every interleaving.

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
    SkillTree::verify(fixture.root())
        .expect("complete tree")
        .digest()
        .to_string()
}

/// A file changed after it was captured in the first pass: the two passes disagree and no
/// snapshot is returned.
#[test]
fn a09_a_change_between_the_passes_yields_no_snapshot() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut changed = false;
    let result = SkillTree::verify_with(fixture.root(), &mut |event| {
        // `SKILL.md` is captured before `assets`; the change lands after the first capture.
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
        "no snapshot of a tree that changed between the passes"
    );
}

/// A file changed before it was captured, and the change is over before the second pass: both
/// passes read the same tree, the later one, and the snapshot is that tree.
#[test]
fn a09_a_change_seen_by_both_passes_is_the_later_tree() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut changed = false;
    let tree = SkillTree::verify_with(fixture.root(), &mut |event| {
        // `one.bin` is captured after `assets`.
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
    assert_eq!(tree.read("one.bin"), Ok(&b"y"[..]));
    assert_eq!(
        SkillTree::verify(fixture.root()).expect("tree").digest(),
        tree.digest(),
        "the snapshot is the tree as it is on disk"
    );
}

/// A file replaced while it was open is reported: the bytes that were read belong to the
/// object that was checked, and that object is no longer at the path.
#[cfg(unix)]
#[test]
fn a09_a_file_replaced_while_it_was_open_is_reported() {
    let fixture = Fixture::new();
    fixture.standard();
    let mut replaced = false;
    let result = SkillTree::verify_with(fixture.root(), &mut |event| {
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

/// A link swapped in during the confirming pass is rejected by that pass.
#[cfg(unix)]
#[test]
fn a09_a_link_swapped_in_during_the_confirming_pass_is_rejected() {
    let fixture = Fixture::new();
    fixture.standard();
    let outside = Fixture::new_named("outside");
    outside.file("api.md", b"outside");
    let mut in_second_pass = false;
    let result = SkillTree::verify_with(fixture.root(), &mut |event| match event {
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
/// progress across both passes is read the same way twice: the first file before the change
/// and the other two after it, in each pass. Both digests agree, so `verify` returns a
/// snapshot of a state that never existed as a whole. Its digest equals the digest of neither
/// complete tree, so `verify_expected` refuses it for both.
#[test]
fn a09_a_change_spanning_both_passes_is_refused_by_the_expected_digest() {
    let digest_of_one = digest_of_generation(1);
    let digest_of_two = digest_of_generation(2);

    let fixture = Fixture::new();
    set_generation(&fixture, 1);
    let mut changed = false;
    let mixed = SkillTree::verify_with(fixture.root(), &mut |event| {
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
    .expect("both passes read the same mixed state");
    assert!(changed, "the observer must have run");
    // The snapshot is bound to its own digest: it serves what it hashed.
    assert_eq!(mixed.read("a.md"), Ok(&b"1"[..]));
    assert_eq!(mixed.read("b.md"), Ok(&b"2"[..]));
    assert_eq!(mixed.read("c.md"), Ok(&b"2"[..]));
    let mixed_digest = mixed.digest();
    assert_ne!(mixed_digest, digest_of_one);
    assert_ne!(mixed_digest, digest_of_two);

    for expected in [&digest_of_one, &digest_of_two] {
        assert_eq!(
            SkillTree::verify_expected(fixture.root(), expected).err(),
            Some(ExpectedDigestError::DigestMismatch {
                expected: expected.clone(),
                actual: mixed_digest.to_string(),
            })
        );
    }
}

/// A real concurrent writer moves the tree between two complete states, one file at a time.
/// While it runs, the tree is verified again and again against the digest of state one and of
/// state two.
///
/// - A snapshot accepted for a digest holds exactly the state with that digest.
/// - Every refusal has one of the causes the contract names.
/// - `verify` without an expected digest is counted: it may return a mixed state, which the
///   test reports instead of asserting a number.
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
            match SkillTree::verify(&root) {
                Ok(tree) => {
                    plain.fetch_add(1, Ordering::Relaxed);
                    if tree.digest() != digest_of_one && tree.digest() != digest_of_two {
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
         {} snapshots from verify without an expected digest, {} of them mixed",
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
    let result = SkillTree::verify_with(fixture.root(), &mut |event| {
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
