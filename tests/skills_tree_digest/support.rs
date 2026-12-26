// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Builders for synthetic Skill trees inside one temporary root per test.
//!
//! Every tree is written below a `tempfile::TempDir`. No test reads the developer's home
//! directory or touches a Skill directory outside its own temporary root.

use std::fs;
use std::path::{Path, PathBuf};

/// A change applied to a fixture.
pub type Change = Box<dyn Fn(&Fixture)>;
/// A link case: the relative path the error must name, and the closure that creates the link.
pub type LinkCase = (&'static str, Box<dyn Fn(&Fixture, &Path)>);

/// One temporary root holding one Skill directory named `skill`.
pub struct Fixture {
    /// Keeps the temporary directory alive for as long as the fixture lives.
    _keeper: tempfile::TempDir,
    root: PathBuf,
}

impl Fixture {
    /// A temporary root holding an empty Skill directory.
    pub fn new() -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path().join("skill");
        create_root(&root);
        Self { _keeper: dir, root }
    }

    /// An independent temporary root whose Skill directory carries the given name, so equal
    /// trees can live at different paths.
    pub fn new_named(name: &str) -> Self {
        let dir = tempfile::TempDir::new().expect("temp dir");
        let root = dir.path().join(name);
        create_root(&root);
        Self { _keeper: dir, root }
    }

    /// The Skill root.
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// Creates a directory and every missing parent.
    pub fn dir(&self, relative: &str) {
        let path = self.root.join(relative);
        fs::create_dir_all(&path).expect("create dir");
        set_mode(&self.root, 0o755);
        set_mode(&path, 0o755);
    }

    /// Writes a regular file and every missing parent.
    pub fn file(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("create parent");
        }
        fs::write(&path, bytes).expect("write file");
    }

    /// Replaces a file atomically: the new content is written beside the target and renamed
    /// over it, the same way the Skill write path replaces a file.
    pub fn replace(&self, relative: &str, bytes: &[u8]) {
        let path = self.root.join(relative);
        let temp = path.with_extension("tmp-replace");
        fs::write(&temp, bytes).expect("write temp");
        fs::rename(&temp, &path).expect("rename over target");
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
    /// scripts/deploy.sh  0755
    /// ```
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
        self.set_mode("scripts/deploy.sh", 0o755);
        for relative in ["SKILL.md", "empty.bin", "one.bin", "references/api.md"] {
            self.set_mode(relative, 0o644);
        }
    }

    /// Sets the nine permission bits of a file or directory. No effect where POSIX modes do
    /// not exist.
    pub fn set_mode(&self, relative: &str, mode: u32) {
        set_mode(&self.root.join(relative), mode);
    }
}

fn create_root(root: &Path) {
    fs::create_dir_all(root).expect("create root");
    set_mode(root, 0o755);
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
