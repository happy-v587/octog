// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Builders for synthetic Skill trees inside one temporary root per test.
//!
//! Every tree is written below a `tempfile::TempDir`. No test reads the developer's home
//! directory or touches a Skill directory outside its own temporary root.
//!
//! Every builder sets the permission bits of what it creates: a file is `0644`, a directory is
//! `0755`. A file created without an explicit mode gets `0666` masked by the umask of the
//! process, so the same tree would have different digests under `umask 022`, `002` and `077`.
//! The fixtures do not depend on the umask. Tests about the creation mode create their file
//! themselves.
//!
//! Every temporary root is registered while its fixture lives. The one path that ends the test
//! process without running a destructor, the time limit of [`within_blocking_limit`], removes
//! the registered roots first, so a failure leaves no temporary directory behind.

use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

use crate::prototype::SkillTree;

/// A change applied to a fixture.
pub type Change = Box<dyn Fn(&Fixture)>;
/// A link case: the relative path the error must name, and the closure that creates the link.
#[cfg(unix)]
pub type LinkCase = (&'static str, Box<dyn Fn(&Fixture, &Path)>);

/// One temporary root holding one Skill directory named `skill`.
pub struct Fixture {
    /// Keeps the temporary directory alive for as long as the fixture lives.
    _keeper: tempfile::TempDir,
    /// The temporary directory itself, registered for the removal before an abnormal exit.
    temp: PathBuf,
    root: PathBuf,
}

/// The temporary directories of the fixtures that live now.
static TEMP_ROOTS: Mutex<Vec<PathBuf>> = Mutex::new(Vec::new());

fn temp_roots() -> std::sync::MutexGuard<'static, Vec<PathBuf>> {
    TEMP_ROOTS
        .lock()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let mut roots = temp_roots();
        if let Some(index) = roots.iter().position(|path| path == &self.temp) {
            roots.swap_remove(index);
        }
    }
}

impl Fixture {
    /// A temporary root holding an empty Skill directory.
    pub fn new() -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let temp = dir.path().to_path_buf();
        let root = dir.path().join("skill");
        create_root(&root);
        temp_roots().push(temp.clone());
        Self {
            _keeper: dir,
            temp,
            root,
        }
    }

    /// An independent temporary root whose Skill directory carries the given name, so equal
    /// trees can live at different paths.
    pub fn new_named(name: &str) -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path().join(name);
        create_root(&root);
        temp_roots().push(dir.path().to_path_buf());
        Self {
            temp: dir.path().to_path_buf(),
            _keeper: dir,
            root,
        }
    }

    /// The Skill root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Creates a directory and every missing directory above it, each with mode `0755`.
    /// Directories that exist keep their mode.
    pub fn dir(&self, relative: &str) {
        self.ensure_dir(&self.root.join(relative));
    }

    /// Writes a regular file with mode `0644` and every missing directory above it with mode
    /// `0755`.
    pub fn file(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            self.ensure_dir(parent);
        }
        write_with_mode(&path, bytes, FILE_MODE);
    }

    /// Replaces a file atomically: the new content is written beside the target and renamed
    /// over it, the same way the Skill write path replaces a file. The file keeps the mode of
    /// the file it replaces, or gets `0644` when there was no file.
    pub fn replace(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        let temp = path.with_extension("tmp-replace");
        // Only a regular file passes its mode on. A link at the path is not followed for that.
        let mode = fs::symlink_metadata(&path)
            .ok()
            .filter(|metadata| metadata.is_file())
            .map(|metadata| mode_of(&metadata))
            .unwrap_or(FILE_MODE);
        write_with_mode(&temp, bytes, mode);
        fs::rename(&temp, &path).expect("rename over target");
    }

    /// The digest of the tree as it is now, from the digest-only entry point of the prototype.
    pub fn digest(&self) -> String {
        SkillTree::digest_of(&self.root).expect("the tree has a digest")
    }

    /// The snapshot of the tree as it is now.
    ///
    /// A snapshot exists only for a tree that was accepted against an expected digest. This
    /// helper states the digest first and then asks for the snapshot, which is what a caller
    /// does the first time it sees a Skill. No test changes the tree between the two calls.
    pub fn verified(&self) -> SkillTree {
        let digest = self.digest();
        SkillTree::verify_expected(&self.root, &digest)
            .expect("the tree has the digest just computed")
    }

    /// Creates `path`, which must be the root or below it, one level at a time, so that each
    /// new directory gets its mode explicitly.
    fn ensure_dir(&self, path: &Path) {
        let mut current = self.root.clone();
        for component in path.strip_prefix(&self.root).expect("path below the root") {
            current.push(component);
            match fs::create_dir(&current) {
                Ok(()) => set_mode(&current, DIR_MODE),
                // A directory that exists keeps its mode: a test may have set it on purpose.
                Err(error) if error.kind() == ErrorKind::AlreadyExists => {}
                Err(error) => panic!("create dir: {error}"),
            }
        }
    }

    /// Removes a file.
    pub fn remove(&self, relative: &str) {
        fs::remove_file(self.root.join(relative)).expect("remove file");
    }

    /// Removes an empty directory.
    pub fn remove_dir(&self, relative: &str) {
        fs::remove_dir(self.root.join(relative)).expect("remove dir");
    }

    /// Renames or moves a file or directory.
    pub fn rename(&self, from: &str, to: &str) {
        fs::rename(self.root.join(from), self.root.join(to)).expect("rename");
    }

    /// Creates a symbolic link; the target is stored as given and never followed here.
    #[cfg(unix)]
    pub fn symlink(&self, relative: &str, target: impl AsRef<Path>) {
        std::os::unix::fs::symlink(target.as_ref(), self.root.join(relative)).expect("symlink");
    }

    /// The standard tree of the tests: nested files and directories, an empty file, a file of
    /// one byte, an empty directory and one executable file.
    ///
    /// ```text
    /// SKILL.md            0644
    /// assets/             0755 (empty)
    /// empty.bin          0644 (0 bytes)
    /// one.bin             0644 (1 byte)
    /// references/        0755
    /// references/api.md  0644
    /// scripts/           0755
    /// scripts/deploy.sh  0644
    /// ```
    ///
    /// Every file is `0644` and every directory is `0755`, which is the state in which a tree
    /// has the same digest on Windows and on Unix. [`Self::standard_with_executable`]
    /// builds the variant with an executable file, which exists on Unix only.
    pub fn standard(&self) {
        self.file(
            "SKILL.md",
            b"---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n",
        );
        self.dir("assets");
        self.file("empty.bin", b"");
        self.file("one.bin", b"x");
        self.file("references/api.md", b"api\n");
        self.file("scripts/deploy.sh", b"#!/bin/sh\necho deploy\n");
    }

    /// The standard tree with `scripts/deploy.sh` at `0755`: the state of a checked-out
    /// repository that keeps the executable bit.
    #[cfg(unix)]
    pub fn standard_with_executable(&self) {
        self.standard();
        self.set_mode("scripts/deploy.sh", 0o755);
    }

    /// Sets the nine permission bits of a file or directory. Exists on Unix only: a Windows
    /// file has the read-only attribute and nothing else.
    #[cfg(unix)]
    pub fn set_mode(&self, relative: &str, mode: u32) {
        set_mode(&self.root.join(relative), mode);
    }
}

const FILE_MODE: u32 = 0o644;
const DIR_MODE: u32 = 0o755;

fn create_root(root: &Path) {
    create_dir(root);
}

fn create_dir(path: &Path) {
    fs::create_dir(path).expect("create dir");
    set_mode(path, DIR_MODE);
}

fn write_with_mode(path: &Path, bytes: &[u8], mode: u32) {
    fs::write(path, bytes).expect("write file");
    set_mode(path, mode);
}

#[cfg(unix)]
fn mode_of(metadata: &fs::Metadata) -> u32 {
    use std::os::unix::fs::PermissionsExt;
    metadata.permissions().mode() & 0o777
}

#[cfg(not(unix))]
fn mode_of(metadata: &fs::Metadata) -> u32 {
    let _ = metadata;
    FILE_MODE
}

fn set_mode(path: &Path, mode: u32) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(path, fs::Permissions::from_mode(mode)).expect("set mode");
    }
    #[cfg(not(unix))]
    {
        let _ = (path, mode);
    }
}

/// Runs `check` and fails the test process when it does not return within one minute.
///
/// A check that blocks on a file-system call does not fail on its own: the test binary waits
/// forever, and the test suite hangs instead of reporting a failure. This happens when the
/// prototype loses the check of the file type and opens a named pipe. The check runs on a
/// second thread. When it has not returned in time, the process writes a message to the
/// standard error stream, removes the temporary directories of the fixtures and exits. Other
/// tests of the same binary end with it.
///
/// Enforcement point for the diagnostics and the removal: the exit skips every destructor, and
/// the test harness captures what `eprintln!` writes and discards it. The message is therefore
/// written to the standard error stream directly, and the temporary directories are removed
/// before the exit. Several tests can reach the time limit together. Only the first thread
/// that reaches it removes the directories and ends the process: a second thread that found
/// the registry empty would end the process while the first one is still removing.
#[cfg(unix)]
pub fn within_blocking_limit<T: Send>(what: &str, check: impl FnOnce() -> T + Send) -> T {
    use std::io::Write;
    use std::sync::{Once, mpsc};
    use std::time::Duration;

    const BLOCKING_LIMIT: Duration = Duration::from_secs(60);
    /// Set by the one thread that performs the removal and the exit.
    static ON_TIME_LIMIT: Once = Once::new();

    fn write_stderr(text: &str) {
        let mut stderr = std::io::stderr().lock();
        let _ = stderr.write_all(text.as_bytes());
        let _ = stderr.flush();
    }
    let (send, receive) = mpsc::channel();
    std::thread::scope(|scope| {
        // `move` is required: the sender must be dropped when the thread of the check ends,
        // or a panic in the check would look like a timeout until the limit passes.
        scope.spawn(move || {
            let _ = send.send(check());
        });
        match receive.recv_timeout(BLOCKING_LIMIT) {
            Ok(value) => value,
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                // The thread of the check ended without a result: the check panicked. That
                // is a failure of the check and not a hang, so the process is not ended
                // here. The temporary directories are removed on the way out: the fixture
                // owns its directory and removes it when the stack unwinds, as for any
                // failed test. The message of the panic was printed by the thread that
                // panicked.
                panic!("{what} ended without a result: the check panicked")
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {
                // The raw stream: `eprintln!` output is captured by the test harness here.
                write_stderr(&format!(
                    "{what} did not return within {BLOCKING_LIMIT:?}: it blocks on a file-system call\n"
                ));
                ON_TIME_LIMIT.call_once(|| {
                    let roots = std::mem::take(&mut *temp_roots());
                    let removed = roots
                        .iter()
                        .filter(|path| fs::remove_dir_all(path).is_ok())
                        .count();
                    write_stderr(&format!(
                        "removed {removed} of {} registered temporary root(s) of the fixtures before exit\n",
                        roots.len()
                    ));
                    std::process::exit(101);
                });
                // The thread that entered the closure ends the process.
                unreachable!("a thread returned from the time limit")
            }
        }
    })
}

/// A panic inside the time limit is a panic. It is reported by the test that ran the check,
/// not as a timeout that ends the whole test binary.
///
/// Enforcement point: the sender of the result is moved into the thread of the check, so it
/// is dropped when that thread ends, also when the check panics.
#[cfg(unix)]
#[test]
fn a_panic_inside_the_time_limit_is_reported_as_a_panic() {
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        within_blocking_limit("the probe of the time limit", || -> u8 {
            panic!("the probe failed on purpose")
        })
    }));
    assert!(result.is_err(), "the panic reached the caller of the check");
}
