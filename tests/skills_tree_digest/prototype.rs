// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Isolated prototype of the Skills tree digest contract (octog/octog#64).
//!
//! This is not production code and nothing in `src/` calls it. It exists to prove that the
//! contract in RFC 0083 (`docs/rfcs/0083-skills-tree-digest.en.md`) is implementable: a deterministic digest over a
//! normalized Skill tree, rejection of links at every level, and a read path that serves the
//! verified snapshot instead of reopening the original paths.
//!
//! Nothing here changes `SkillCatalog`, `SkillFilePort`, the evolution Skill write path, the
//! single-file digests or the existing link rejection. The prototype reuses `sha2` and the
//! existing helpers `is_link_metadata`, `is_valid_segment` and `validate_relative_path`; a
//! file's content digest equals `digest_bytes` of its content. It adds no dependency.
//!
//! A file the walk accepts is a file a read can address: the walk applies `is_valid_segment`,
//! the name rule of the read path, to every name. A file is opened without following a link.
//!
//! Limits: a snapshot holds the tree in memory, bounded by [`MAX_TOTAL_BYTES`] and
//! [`MAX_ENTRIES`]. Every read repeats one digest-only pass over the tree, so a read costs a
//! full walk.
//!
//! Two entry points, and no third:
//!
//! - [`SkillTree::digest_of`] computes the digest of a tree and keeps no content.
//! - [`SkillTree::verify_expected`] returns a snapshot, and only for a tree whose digest is the
//!   one the caller expects.

use std::collections::BTreeMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use sha2::{Digest, Sha256};

use octog::adapters::skills::paths::{is_link_metadata, is_valid_segment, validate_relative_path};

/// Domain separation: the first bytes hashed, so a tree digest can never equal a digest of
/// bare file content.
pub const DOMAIN: &[u8] = b"octog/skills-tree-digest/v1";
/// Maximum number of path components below the Skill root.
pub const MAX_DEPTH: usize = 32;
/// Maximum number of entries (files and directories) below the Skill root.
pub const MAX_ENTRIES: usize = 1024;
/// Maximum size of one file, in bytes.
pub const MAX_FILE_BYTES: u64 = 1 << 20;
/// Maximum sum of all file sizes, in bytes.
pub const MAX_TOTAL_BYTES: u64 = 16 << 20;
/// Maximum length of one path component, in UTF-8 bytes.
pub const MAX_NAME_BYTES: usize = 255;
/// Size of one read step; a file is never loaded in one step.
const READ_CHUNK: usize = 64 * 1024;

/// Why a Skill tree has no digest, or why a read against a verified tree failed.
///
/// Every variant names one cause. `path` is relative to the Skill root and is `"."` for the
/// root itself; it never contains an absolute path. A failed call returns no digest and no
/// content.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum TreeDigestError {
    /// The Skill root does not exist.
    #[error("skill root not found")]
    RootNotFound,
    /// The Skill root exists but is not a directory.
    #[error("skill root is not a directory")]
    RootNotDirectory,
    /// A link at `path`: a symbolic link, or on Windows a junction or any other reparse point.
    #[error("link at {}", escaped(path))]
    Link {
        /// Relative path of the link.
        path: String,
    },
    /// An entry that is neither a regular file nor a directory.
    #[error("unsupported entry at {}: {kind}", escaped(path))]
    UnsupportedEntry {
        /// Relative path of the entry.
        path: String,
        /// What the entry is.
        kind: EntryKind,
    },
    /// The entry at `path` is not the object it was when the walk decided to read it.
    #[error("entry changed while it was read: {}", escaped(path))]
    ChangedDuringCapture {
        /// Relative path of the entry.
        path: String,
    },
    /// A path component that is not valid UTF-8. It cannot be written as a relative path, so
    /// no read could ever address it.
    #[error("file name is not valid UTF-8 at {}", escaped(path))]
    UnrepresentableName {
        /// The parent directory and the name shown with replacement characters.
        path: String,
    },
    /// A name the read path rejects (`is_valid_segment`): it holds one of the characters
    /// `: < > " | ? *` or a control character, it ends with a dot or a space, or it is a
    /// reserved device name. A read could not address the file, so the tree is refused.
    #[error("file name is not allowed at {}", escaped(path))]
    InvalidName {
        /// The relative path of the entry with the rejected name.
        path: String,
    },
    /// A contract limit was exceeded.
    #[error("limit exceeded: {limit}")]
    LimitExceeded {
        /// The limit that was exceeded.
        limit: Limit,
    },
    /// Two passes over the tree produced different digests: the tree changed while it was
    /// verified, so no snapshot is returned.
    #[error("tree changed while it was verified")]
    ConcurrentModification,
    /// A read, open or directory listing failed. `kind` is the I/O error kind only. A path that
    /// is too long for the platform is reported here.
    #[error("i/o error at {}: {kind}", escaped(path))]
    Io {
        /// Relative path of the entry.
        path: String,
        /// The `io::ErrorKind` of the failure.
        kind: String,
    },
}

/// An entry type the contract does not accept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EntryKind {
    /// A named pipe.
    #[cfg(unix)]
    Fifo,
    /// A socket.
    #[cfg(unix)]
    Socket,
    /// A character device.
    #[cfg(unix)]
    CharacterDevice,
    /// A block device.
    #[cfg(unix)]
    BlockDevice,
    /// Anything else that is not a regular file or a directory. On Unix the walk names every
    /// file type the platform has, so this variant is reached only on Windows.
    Other,
}

impl std::fmt::Display for EntryKind {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            #[cfg(unix)]
            Self::Fifo => "fifo",
            #[cfg(unix)]
            Self::Socket => "socket",
            #[cfg(unix)]
            Self::CharacterDevice => "character device",
            #[cfg(unix)]
            Self::BlockDevice => "block device",
            Self::Other => "not a regular file",
        })
    }
}

/// A bound of the contract.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Limit {
    /// More than [`MAX_DEPTH`] components below the root.
    Depth,
    /// More than [`MAX_ENTRIES`] entries.
    Entries,
    /// A file larger than [`MAX_FILE_BYTES`].
    FileBytes,
    /// More than [`MAX_TOTAL_BYTES`] of file content.
    TotalBytes,
    /// A path component longer than [`MAX_NAME_BYTES`]. APFS and ext4 refuse a longer name
    /// before the walk can see it, so this limit applies on a file system that allows one.
    NameBytes,
}

impl std::fmt::Display for Limit {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(match self {
            Self::Depth => "path depth",
            Self::Entries => "entry count",
            Self::FileBytes => "file size",
            Self::TotalBytes => "total size",
            Self::NameBytes => "name length",
        })
    }
}

/// Why a tree was not accepted as the tree with an expected digest.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ExpectedDigestError {
    /// The tree has a digest other than the expected one: it was changed, or a multi-file
    /// change was in progress while it was read (RFC 0083, "Concurrent change").
    #[error("the skill tree digest differs from the expected digest")]
    DigestMismatch {
        /// The digest the caller expects.
        expected: String,
        /// The digest the tree has.
        actual: String,
    },
    /// The tree cannot be digested.
    #[error(transparent)]
    Tree(#[from] TreeDigestError),
}

/// Why a read against a verified tree failed.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum ReadError {
    /// The relative path is not valid under the existing Skill path rules.
    #[error("invalid relative path")]
    InvalidRelativePath,
    /// No regular file with that path is part of the verified tree.
    #[error("no such file in the verified tree")]
    NoSuchFile,
    /// The tree on disk no longer has the verified digest.
    #[error("the skill tree changed after verification")]
    TreeChanged,
    /// The tree on disk can no longer be digested (a link, an unsupported entry, a limit).
    #[error("the skill tree can no longer be verified: {0}")]
    NoLongerVerifiable(#[from] TreeDigestError),
}

/// One entry of the normalized tree, in digest order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ManifestEntry {
    /// Relative path, components joined with `/`. The root is the empty string.
    pub path: String,
    /// Whether the entry is a directory.
    pub is_directory: bool,
    /// The nine permission bits (`rwxrwxrwx`), normalized as the contract states.
    pub mode: u32,
    /// For a directory, its number of children; for a file, its size in bytes.
    pub count_or_len: u64,
    /// For a file, the lowercase hex SHA-256 of its content; empty for a directory.
    pub content_digest: String,
}

/// An event reported to the observer of [`SkillTree::capture_with`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CaptureEvent {
    /// One entry was read and hashed, in digest order.
    Entry {
        /// Relative path of the entry; `"."` for the root.
        path: String,
    },
    /// A directory was listed, and the listing is about to be confirmed against the object
    /// that was checked before it.
    DirectoryListed {
        /// Relative path of the directory; `"."` for the root.
        path: String,
    },
    /// A file was opened and is about to be read.
    FileOpened {
        /// Relative path of the file.
        path: String,
    },
    /// One pass over the tree finished.
    PassFinished {
        /// `1` for the pass whose content is kept, `2` for the confirming pass.
        pass: u8,
    },
}

/// A verified Skill tree: the digest, the manifest and the content of every file.
///
/// The object is produced only by [`Self::verify_expected`]. A read serves the content kept
/// here, never a path that is opened again. There is no entry point that returns a snapshot of a
/// tree whose digest the caller did not state first.
///
/// [`Debug`] shows the digest, the number of entries and the number of stored bytes. It shows
/// neither the path of the Skill root nor the name or the content of a file.
pub struct SkillTree {
    root: PathBuf,
    digest: String,
    manifest: Vec<ManifestEntry>,
    contents: BTreeMap<String, Vec<u8>>,
    stored_bytes: u64,
}

impl std::fmt::Debug for SkillTree {
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter
            .debug_struct("SkillTree")
            .field("digest", &self.digest)
            .field("entries", &self.manifest.len())
            .field("stored_bytes", &self.stored_bytes)
            .finish()
    }
}

impl SkillTree {
    /// Computes the digest of the Skill tree rooted at `root`. No content is kept.
    ///
    /// Enforcement point: the tree is walked twice and nothing is kept. The first pass yields
    /// the digest; the second pass hashes only. If the two digests differ, the tree changed
    /// while it was read and [`TreeDigestError::ConcurrentModification`] is returned.
    ///
    /// This function returns a digest and never a snapshot. A digest says what was read, and
    /// only that: when several files are replaced one by one while the tree is read, the result
    /// can be the digest of neither complete state (RFC 0083, "Concurrent change"). A digest to
    /// keep as the expected digest of a Skill must be computed from a tree that is not being
    /// written. A snapshot is returned only by [`Self::verify_expected`], which refuses such a
    /// tree.
    ///
    /// A link at the root or at any level below it is rejected before anything it points to
    /// is read. Ancestors of `root` are not examined: that is the caller's boundary (see
    /// RFC 0083, "Scope of the checks").
    pub fn digest_of(root: &Path) -> Result<String, TreeDigestError> {
        Self::capture_with(root, &mut |_| {})
    }

    /// [`Self::digest_of`] with an observer that receives every captured entry.
    ///
    /// The observer exists for tests that change the real tree at a known point of a pass. It
    /// receives no content.
    pub(crate) fn capture_with(
        root: &Path,
        observer: &mut dyn FnMut(CaptureEvent),
    ) -> Result<String, TreeDigestError> {
        let (digest, _, _, _) = Walk::new(root, false, 1, observer).run()?;
        let (confirmed, _, _, _) = Walk::new(root, false, 2, observer).run()?;
        if confirmed != digest {
            return Err(TreeDigestError::ConcurrentModification);
        }
        Ok(digest)
    }

    /// Verifies the Skill tree and returns its snapshot only when its digest is `expected`.
    ///
    /// Enforcement point: this is the only way to get a snapshot, and the form a production read
    /// path must use. The digest computed by [`Self::digest_of`] says only what was read;
    /// comparing it with the digest recorded when the Skill was installed is what turns "some
    /// tree was read" into "the installed tree was read". A tree that is being changed file by
    /// file can be read as a mix of two states. The digest of that mix is the digest of no
    /// installed tree, so the mix is refused here.
    ///
    /// Failure semantics: the two passes of the tree disagree, or the tree cannot be digested,
    /// gives [`ExpectedDigestError::Tree`]. Any other digest gives
    /// [`ExpectedDigestError::DigestMismatch`]. No failure returns content.
    pub fn verify_expected(root: &Path, expected: &str) -> Result<Self, ExpectedDigestError> {
        Self::verify_expected_with(root, expected, &mut |_| {})
    }

    /// [`Self::verify_expected`] with the observer of [`Self::capture_with`].
    ///
    /// The observer exists for tests that change the real tree between the two passes.
    pub(crate) fn verify_expected_with(
        root: &Path,
        expected: &str,
        observer: &mut dyn FnMut(CaptureEvent),
    ) -> Result<Self, ExpectedDigestError> {
        let (digest, manifest, contents, stored_bytes) =
            Walk::new(root, true, 1, observer).run()?;
        // The confirming pass keeps nothing: memory stays bounded by one snapshot.
        let (confirmed, _, _, _) = Walk::new(root, false, 2, observer).run()?;
        if confirmed != digest {
            return Err(ExpectedDigestError::Tree(
                TreeDigestError::ConcurrentModification,
            ));
        }
        if digest != expected {
            return Err(ExpectedDigestError::DigestMismatch {
                expected: expected.to_string(),
                actual: digest,
            });
        }
        Ok(Self {
            root: root.to_path_buf(),
            digest,
            manifest,
            contents,
            stored_bytes,
        })
    }

    /// The lowercase hex SHA-256 digest of the normalized tree.
    pub fn digest(&self) -> &str {
        &self.digest
    }

    /// The normalized entries in digest order; the root comes first with an empty path.
    pub fn manifest(&self) -> &[ManifestEntry] {
        &self.manifest
    }

    /// The exact byte stream that is hashed, rebuilt from the manifest.
    pub fn normalized_stream(&self) -> Vec<u8> {
        let mut stream = DOMAIN.to_vec();
        for entry in &self.manifest {
            push_entry(
                &mut stream,
                entry.path.rsplit('/').next().unwrap_or(""),
                entry.is_directory,
                entry.mode,
                entry.count_or_len,
                entry.content_digest.as_str(),
            );
        }
        stream
    }

    /// The sum of the file sizes kept in memory; never more than [`MAX_TOTAL_BYTES`].
    pub fn stored_bytes(&self) -> u64 {
        self.stored_bytes
    }

    /// Reads one file of the verified tree.
    ///
    /// Enforcement point: the content comes from this snapshot and no path is reopened for
    /// content. Before the content is returned the tree on disk is hashed once more without
    /// keeping anything. A digest other than the verified one, or a tree that can no longer be
    /// digested, fails the read. A file replaced between verification and read is therefore
    /// never returned, and neither is the verified content once the tree has changed.
    ///
    /// Failure semantics: an invalid path gives [`ReadError::InvalidRelativePath`], a path that
    /// is not a file of the snapshot gives [`ReadError::NoSuchFile`], a changed tree gives
    /// [`ReadError::TreeChanged`] and a tree that can no longer be digested gives
    /// [`ReadError::NoLongerVerifiable`]. A failed read returns no content.
    pub fn read(&self, relative_path: &str) -> Result<&[u8], ReadError> {
        let shown = validate_relative_path(relative_path)
            .map_err(|_| ReadError::InvalidRelativePath)?
            .to_forward_slash_string();
        match Walk::digest_only(&self.root) {
            Ok(current) if current == self.digest => {}
            Ok(_) => return Err(ReadError::TreeChanged),
            Err(error) => return Err(ReadError::NoLongerVerifiable(error)),
        }
        self.contents
            .get(&shown)
            .map(Vec::as_slice)
            .ok_or(ReadError::NoSuchFile)
    }
}

/// One pass over the tree.
struct Walk<'a> {
    root: &'a Path,
    keep_content: bool,
    manifest: Vec<ManifestEntry>,
    contents: BTreeMap<String, Vec<u8>>,
    entry_count: usize,
    total_bytes: u64,
    hasher: Sha256,
    /// `1` for the pass whose content is kept, `2` for the confirming pass.
    pass: u8,
    observer: &'a mut dyn FnMut(CaptureEvent),
}

impl<'a> Walk<'a> {
    fn new(
        root: &'a Path,
        keep_content: bool,
        pass: u8,
        observer: &'a mut dyn FnMut(CaptureEvent),
    ) -> Self {
        let mut hasher = Sha256::new();
        hasher.update(DOMAIN);
        Self {
            root,
            keep_content,
            manifest: Vec::new(),
            contents: BTreeMap::new(),
            entry_count: 0,
            total_bytes: 0,
            hasher,
            pass,
            observer,
        }
    }

    /// Walks the whole tree and returns the digest with whatever this pass kept.
    #[allow(clippy::type_complexity)]
    fn run(
        mut self,
    ) -> Result<(String, Vec<ManifestEntry>, BTreeMap<String, Vec<u8>>, u64), TreeDigestError> {
        self.directory("", 0)?;
        (self.observer)(CaptureEvent::PassFinished { pass: self.pass });
        Ok((
            self.digest(),
            self.manifest,
            self.contents,
            self.total_bytes,
        ))
    }

    /// Hashes the tree at `root` and returns the digest, keeping no content.
    fn digest_only(root: &Path) -> Result<String, TreeDigestError> {
        let mut silent = |_| {};
        Walk::new(root, false, 2, &mut silent)
            .run()
            .map(|(digest, _, _, _)| digest)
    }

    /// The digest of everything hashed so far.
    fn digest(&self) -> String {
        hex(&self.hasher.clone().finalize())
    }

    /// Reads the directory at relative `path` and hashes it together with its subtree.
    fn directory(&mut self, path: &str, depth: usize) -> Result<(), TreeDigestError> {
        let full = self.full_path(path);
        let before = self.entry_metadata(&full, path)?;
        if !before.is_dir() {
            return Err(if path.is_empty() {
                TreeDigestError::RootNotDirectory
            } else {
                TreeDigestError::ChangedDuringCapture {
                    path: path.to_string(),
                }
            });
        }
        let mut children: Vec<String> = Vec::new();
        let mut read = fs::read_dir(&full).map_err(|error| self.map_missing(&error, path))?;
        for child in read.by_ref() {
            // Enforcement point for memory: the count is checked while the names are read,
            // so the names of a directory with a great number of entries are not held in
            // memory first. At most `MAX_ENTRIES + 1` names are read from one directory.
            if children.len() >= MAX_ENTRIES {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::Entries,
                });
            }
            let child = child.map_err(|error| self.map_missing(&error, path))?;
            let name = child.file_name();
            let Some(name) = name.to_str() else {
                return Err(TreeDigestError::UnrepresentableName {
                    path: join(path, &name.to_string_lossy()),
                });
            };
            if name.len() > MAX_NAME_BYTES {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::NameBytes,
                });
            }
            children.push(name.to_string());
        }
        // Bytewise order of the UTF-8 names, independent of the order the file system returns.
        // The listing handle is released before the directory is confirmed: the walk holds
        // nothing open that a replacement of the directory has to share with.
        drop(read);
        children.sort();
        // Enforcement point for names: a name the read path rejects is refused here, in
        // digest order, so every file of an accepted tree can be addressed by a read.
        for name in &children {
            if !is_valid_segment(name) {
                return Err(TreeDigestError::InvalidName {
                    path: join(path, name),
                });
            }
        }
        (self.observer)(CaptureEvent::DirectoryListed { path: shown(path) });
        // The listing follows the path, so the directory must still be the same object now.
        self.same_object(&full, path, &before)?;

        self.hash_entry(path, true, mode(&before), children.len() as u64, "");
        for name in children {
            let child_path = join(path, &name);
            let depth = depth + 1;
            if depth > MAX_DEPTH {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::Depth,
                });
            }
            self.entry_count += 1;
            if self.entry_count > MAX_ENTRIES {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::Entries,
                });
            }
            let full = self.full_path(&child_path);
            let metadata = self.entry_metadata(&full, &child_path)?;
            if metadata.is_dir() {
                self.directory(&child_path, depth)?;
            } else {
                self.file(&child_path, &full, &metadata)?;
            }
        }
        Ok(())
    }

    /// Streams one regular file into the hash and, in the first pass, into the snapshot.
    fn file(
        &mut self,
        path: &str,
        full: &Path,
        before: &fs::Metadata,
    ) -> Result<(), TreeDigestError> {
        let len = before.len();
        // Checked before anything is allocated: a huge file must not reserve memory first.
        if len > MAX_FILE_BYTES {
            return Err(TreeDigestError::LimitExceeded {
                limit: Limit::FileBytes,
            });
        }
        if self.total_bytes + len > MAX_TOTAL_BYTES {
            return Err(TreeDigestError::LimitExceeded {
                limit: Limit::TotalBytes,
            });
        }
        let capacity = usize::try_from(len).unwrap_or(usize::MAX);
        let mut content = Vec::with_capacity(if self.keep_content { capacity } else { 0 });
        // Enforcement point for links at the open: the file is opened without following a
        // link, so a link that took the place of the path after its check is not read.
        let mut file = match open_without_following(full) {
            Ok(file) => file,
            Err(error) => {
                // The entry is checked first: a path that is no longer the entry that was
                // decided to be read is reported as what it is now.
                self.same_object(full, path, before)?;
                return Err(self.map_missing(&error, path));
            }
        };
        (self.observer)(CaptureEvent::FileOpened {
            path: path.to_string(),
        });
        // Nothing is read before the entry is confirmed again: the open of a reparse point
        // on Windows gives the reparse point itself, not what it points to.
        self.same_object(full, path, before)?;
        let mut hasher = Sha256::new();
        let mut buffer = vec![0u8; READ_CHUNK];
        let mut read_total = 0u64;
        loop {
            let read = file
                .read(&mut buffer)
                .map_err(|error| self.io(&error, path))?;
            if read == 0 {
                break;
            }
            read_total += read as u64;
            // The length seen before the read can be outdated: stop here instead of reading on.
            if read_total > MAX_FILE_BYTES {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::FileBytes,
                });
            }
            if self.total_bytes + read_total > MAX_TOTAL_BYTES {
                return Err(TreeDigestError::LimitExceeded {
                    limit: Limit::TotalBytes,
                });
            }
            hasher.update(&buffer[..read]);
            if self.keep_content {
                content.extend_from_slice(&buffer[..read]);
            }
        }
        drop(file);
        // The bytes that were read belong to the object that was opened: it must still be at
        // the path now.
        self.same_object(full, path, before)?;
        if read_total != len {
            return Err(TreeDigestError::ChangedDuringCapture {
                path: path.to_string(),
            });
        }
        self.total_bytes += len;
        let digest = hex(&hasher.finalize());
        self.hash_entry(path, false, mode(before), len, &digest);
        if self.keep_content {
            self.contents.insert(path.to_string(), content);
        }
        Ok(())
    }

    /// Stat without following a link, with the link and type checks that apply to every level.
    fn entry_metadata(&self, full: &Path, path: &str) -> Result<fs::Metadata, TreeDigestError> {
        let metadata =
            fs::symlink_metadata(full).map_err(|error| self.map_missing(&error, path))?;
        if is_link_metadata(&metadata) {
            return Err(TreeDigestError::Link { path: shown(path) });
        }
        if metadata.is_file() || metadata.is_dir() {
            return Ok(metadata);
        }
        Err(TreeDigestError::UnsupportedEntry {
            path: shown(path),
            kind: entry_kind(&metadata),
        })
    }

    /// Re-checks an entry after it was read: a path swapped for a link is rejected here, and a
    /// replaced object is reported instead of hashed under the old entry's metadata.
    fn same_object(
        &self,
        full: &Path,
        path: &str,
        before: &fs::Metadata,
    ) -> Result<(), TreeDigestError> {
        let after = self.entry_metadata(full, path)?;
        if Identity::of(&after) != Identity::of(before) {
            return Err(TreeDigestError::ChangedDuringCapture { path: shown(path) });
        }
        Ok(())
    }

    /// Adds one entry to the digest stream and, in the first pass, to the manifest.
    fn hash_entry(
        &mut self,
        path: &str,
        is_directory: bool,
        mode: u32,
        count_or_len: u64,
        content_digest: &str,
    ) {
        let mut bytes = Vec::new();
        push_entry(
            &mut bytes,
            path.rsplit('/').next().unwrap_or(""),
            is_directory,
            mode,
            count_or_len,
            content_digest,
        );
        self.hasher.update(&bytes);
        if self.keep_content {
            self.manifest.push(ManifestEntry {
                path: path.to_string(),
                is_directory,
                mode,
                count_or_len,
                content_digest: content_digest.to_string(),
            });
        }
        (self.observer)(CaptureEvent::Entry { path: shown(path) });
    }

    fn full_path(&self, path: &str) -> PathBuf {
        if path.is_empty() {
            self.root.to_path_buf()
        } else {
            self.root.join(Path::new(path))
        }
    }

    /// Maps a failed access to a path. An entry below the root that was there a moment ago and
    /// is gone now was replaced while the tree was read. A missing root is reported as such.
    fn map_missing(&self, error: &std::io::Error, path: &str) -> TreeDigestError {
        if error.kind() != std::io::ErrorKind::NotFound {
            return self.io(error, path);
        }
        if path.is_empty() {
            TreeDigestError::RootNotFound
        } else {
            TreeDigestError::ChangedDuringCapture {
                path: path.to_string(),
            }
        }
    }

    fn io(&self, error: &std::io::Error, path: &str) -> TreeDigestError {
        TreeDigestError::Io {
            path: shown(path),
            kind: format!("{:?}", error.kind()),
        }
    }
}

/// The parts of an entry's metadata that must be the same before and after it is read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Identity {
    len: u64,
    modified: Option<(u64, u32)>,
    #[cfg(unix)]
    unix: (u64, u64),
}

impl Identity {
    fn of(metadata: &fs::Metadata) -> Self {
        let modified = metadata
            .modified()
            .ok()
            .and_then(|time| time.duration_since(UNIX_EPOCH).ok())
            .map(|elapsed| (elapsed.as_secs(), elapsed.subsec_nanos()));
        Self {
            len: metadata.len(),
            modified,
            #[cfg(unix)]
            unix: {
                use std::os::unix::fs::MetadataExt;
                (metadata.dev(), metadata.ino())
            },
        }
    }
}

/// Lowercase hex of a digest. It equals `digest_bytes(content)`, but takes the digest itself,
/// so content streamed through a hasher is not hashed a second time.
fn hex(digest: &[u8]) -> String {
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The contract encoding of one entry, appended to `out`.
fn push_entry(
    out: &mut Vec<u8>,
    name: &str,
    is_directory: bool,
    mode: u32,
    count_or_len: u64,
    content_digest: &str,
) {
    out.push(if is_directory { b'D' } else { b'F' });
    out.extend_from_slice(&(name.len() as u32).to_be_bytes());
    out.extend_from_slice(name.as_bytes());
    out.extend_from_slice(&mode.to_be_bytes());
    out.extend_from_slice(&count_or_len.to_be_bytes());
    if !is_directory {
        out.extend_from_slice(content_digest.as_bytes());
    }
}

/// The nine permission bits of `metadata`, normalized per platform.
fn mode(metadata: &fs::Metadata) -> u32 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        // Set-user-ID, set-group-ID and sticky are owner and administrator concerns and are
        // not part of the Skill content.
        metadata.permissions().mode() & 0o777
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_READONLY: u32 = 0x1;
        if metadata.is_dir() {
            0o755
        } else if metadata.file_attributes() & FILE_ATTRIBUTE_READONLY != 0 {
            0o444
        } else {
            0o644
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = metadata;
        0o644
    }
}

fn entry_kind(metadata: &fs::Metadata) -> EntryKind {
    #[cfg(unix)]
    {
        use std::os::unix::fs::FileTypeExt;
        let file_type = metadata.file_type();
        if file_type.is_fifo() {
            EntryKind::Fifo
        } else if file_type.is_socket() {
            EntryKind::Socket
        } else if file_type.is_block_device() {
            EntryKind::BlockDevice
        } else if file_type.is_char_device() {
            EntryKind::CharacterDevice
        } else {
            EntryKind::Other
        }
    }
    #[cfg(not(unix))]
    {
        let _ = metadata;
        EntryKind::Other
    }
}

/// The path shown in an error: `"."` for the root, otherwise the relative path.
fn shown(path: &str) -> String {
    if path.is_empty() {
        ".".to_string()
    } else {
        path.to_string()
    }
}

fn join(parent: &str, name: &str) -> String {
    if parent.is_empty() {
        name.to_string()
    } else {
        format!("{parent}/{name}")
    }
}

/// Opens a file for reading without following a link at the last component of the path.
///
/// On Unix the open refuses a symbolic link with `ELOOP` and does not wait on a named
/// pipe or a socket. On Windows it opens the reparse point itself, so the caller must
/// confirm the entry again before it reads.
pub(crate) fn open_without_following(full: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(NO_FOLLOW_FLAGS);
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_FLAG_OPEN_REPARSE_POINT: u32 = 0x0020_0000;
        options.custom_flags(FILE_FLAG_OPEN_REPARSE_POINT);
    }
    options.open(full)
}

/// `O_NOFOLLOW | O_NONBLOCK` of the platform, the values of the C library headers. On a Unix
/// system that is not listed here both are `0`: the open then follows a link and waits on a
/// named pipe, and the check after the open is the only guard.
#[cfg(unix)]
const NO_FOLLOW_FLAGS: i32 = {
    #[allow(unused_assignments, unused_variables)]
    let mut flags = 0;
    #[cfg(any(
        target_os = "macos",
        target_os = "ios",
        target_os = "tvos",
        target_os = "visionos"
    ))]
    {
        flags = 0x100 | 0x4;
    }
    #[cfg(any(target_os = "linux", target_os = "android"))]
    {
        flags = 0o400_000 | 0o4000;
    }
    #[cfg(any(
        target_os = "freebsd",
        target_os = "dragonfly",
        target_os = "openbsd",
        target_os = "netbsd"
    ))]
    {
        flags = 0x100 | 0x4;
    }
    #[cfg(any(target_os = "illumos", target_os = "solaris"))]
    {
        flags = 0x20000 | 0x80;
    }
    flags
};

/// The path in an error message, with control characters escaped. A file name can hold a line
/// break or an escape sequence; shown as it is, it would change the layout of a log or a
/// terminal that prints the message.
fn escaped(path: &str) -> String {
    path.chars()
        .map(|character| {
            if character.is_control() {
                character.escape_debug().collect::<String>()
            } else {
                character.to_string()
            }
        })
        .collect()
}
