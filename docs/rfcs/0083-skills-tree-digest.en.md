---
title: "RFC 0083: Skills tree digest contract"
description: "RFC 0083: a digest over the whole tree of one Skill, and a read path that returns content only for a tree with an expected digest."
---

English | [简体中文](0083-skills-tree-digest.md)

- Proposal Name: `skills_tree_digest`
- Start Date: 2026-12-27
- RFC PR: [octog/octog#83](https://github.com/octog/octog/pull/83)
- Tracking Issue: [octog/octog#64](https://github.com/octog/octog/issues/64)

# Summary

octog finds a changed Skill file by the digest of that one file. A Skill is a tree. This RFC
defines a digest over the whole tree of one Skill, and a read path whose content is bound to that
digest. A snapshot of a tree is returned only for a tree whose digest is the digest the caller
expects.

The RFC is the contract of an isolated prototype under `tests/skills_tree_digest/`. The
prototype is not production code, nothing in `src/` calls it, and this RFC does not change any
production behaviour. It introduces no dependency, and it does not change the evolution Skill
write path, the single-file digests or the existing link rejection.

# Motivation

A Skill is a directory tree. octog detects a changed Skill file by the digest of that one file.
A change to a file the Skill references, such as `references/api.md`, or an added or renamed
file, changes what the Skill does without changing the digest of `SKILL.md`.

The work is step 2 of the hardening sequence tracked by
[octog/octog#62](https://github.com/octog/octog/issues/62). The issue for this step,
[octog/octog#64](https://github.com/octog/octog/issues/64), asks for three things before any
decision on production wiring: a written digest contract, an isolated prototype that implements
it, and tests that prove detection, including the read-after-verify window.

The owner of the work authorized a direct start without a separate contract approval step, at
contract version 1, and decided that the contract is published as an RFC pair in Chinese and
in English with the same number and the same content
([authorization](https://github.com/octog/octog/issues/64#issuecomment-8110934749)). This RFC is
that pair.

# Guide-level explanation

The contract answers three questions:

1. Which bytes of a Skill tree determine its digest ("Normalization rules")?
2. When is a tree refused instead of digested ("Limits" and "Rejection")?
3. Why is the content a read returns the content that was verified ("Snapshot and read after
   verification")?

The prototype has two entry points, and no third:

- `SkillTree::digest_of(root)` computes the digest of a tree and keeps no content.
- `SkillTree::verify_expected(root, expected)` returns a snapshot, and only for a tree whose
  digest is `expected`.

A caller that computes a digest learns what it read, and only that. A caller that wants content
must state the digest of the tree it expects. A tree that is being changed file by file can be
read as a mix of two states. The digest of that mix is the digest of no complete tree, so no
snapshot of it is returned for a digest of a complete state.

A read against a snapshot never opens a path to get content. Before content is returned, the
tree on disk is hashed once more. A file replaced between verification and read is never
returned, and neither is the verified content once the tree has changed.

# Reference-level explanation

## Terms

- **Skill root**: the directory of one Skill, `skills_dir/<slug>`.
- **Entry**: the Skill root, a directory below it, or a regular file below it.
- **Relative path**: the components from the Skill root to an entry, joined with `/`. The Skill
  root has the empty relative path; an error reports it as `"."`.
- **Link**: a symbolic link, a junction, a mount point or any other reparse point. The prototype
  decides with the existing `is_link_metadata` helper: the reparse-point attribute on Windows,
  the symbolic-link file type elsewhere. On Unix the helper sees symbolic links only. A mount
  point there is a directory of another file system and is an ordinary directory under this
  contract; a bind mount or a mounted file system inside a Skill root is not detected.
- **Hard link**: a second name of one file. A hard link is a regular file and is an ordinary
  file under this contract. A hard link to a file outside the Skill root puts the content of
  that file into the digest of the tree, and a writer of the other name can change the content
  through it.
- **Snapshot**: the content of every file of one capture, held in memory with the manifest.
- **Expected digest**: the tree digest a caller has on record for the Skill.
- **Complete state**: a state of the tree in which every file belongs to the same version of the
  tree. A mix holds files from two versions.

## Normalization rules

### Nodes

The tree has two kinds of nodes: regular files and directories. Every other entry is refused
("Rejection"). The Skill root is a directory.

### Names

- One name is one path component, in UTF-8.
- Names are used exactly as the file system returns them. The contract applies no case folding
  and no Unicode normalization. Two names that differ in one byte are two entries.
- A name that is not valid UTF-8 is refused. It cannot be written as a relative path, so no
  read could address it. This matches the path policy of RFC 0268, which refuses such a path as
  malformed.
- A name is refused when the existing read path cannot address it. The rule is the existing
  `is_valid_segment` helper of the Skill read path, unchanged. It refuses a name that holds one
  of the characters `: < > " | ? *` or a control character, a name that ends with a dot or a
  space, and a reserved device name of Windows with or without an extension (`CON`, `NUL`,
  `COM1`, `LPT1`, `CONIN$`, `CONOUT$` and the like). The rule is the same on every platform,
  so a tree that is accepted on one platform can be copied to another. When a directory holds
  more than one such name, the first one in digest order is reported.
- `/` is the only separator in a relative path. The separator is not part of a name.

### Order

Entries are hashed in depth-first order. The Skill root comes first. The children of a directory
follow the directory, sorted by the bytes of their UTF-8 names. The order does not depend on the
file system, the locale or the order in which entries were created.

Because the sort compares names and not full paths, a directory comes before a sibling whose
name extends it: `a`, `a/b`, `a-b`.

### Encoding

```
tree_digest = lowercase hex SHA-256( DOMAIN || entry_1 || ... || entry_n )

DOMAIN = the 27 ASCII bytes of "octog/skills-tree-digest/v1"

directory entry = 'D' || u32be(len(name)) || name || u32be(mode) || u64be(child_count)
file entry      = 'F' || u32be(len(name)) || name || u32be(mode) || u64be(length) || content_digest

name            = UTF-8 bytes of one component; empty for the Skill root
u32be, u64be    = unsigned integer, big-endian, 4 or 8 bytes
len(name)      = number of bytes in name
content_digest = 64 ASCII bytes: lowercase hex SHA-256 of the file content
```

- Every variable-length field has a length prefix, so two different trees cannot produce the
  same byte stream.
- The domain prefix is hashed first. A tree digest can therefore not equal the digest of file
  content.
- An empty file has `length = 0` and the SHA-256 of the empty input. An empty directory has
  `child_count = 0`. Both are entries and both change the digest.
- `content_digest` equals `digest_bytes(content)`, the existing single-file digest, for content
  of any size.

### Mode

`mode` is the nine permission bits `rwxrwxrwx` of the entry, as an integer.

| Platform | Rule |
| --- | --- |
| Unix | `st_mode & 0o777`. Set-user-ID, set-group-ID and the sticky bit are not part of the digest. |
| Windows, directory | `0o755` |
| Windows, file, read-only attribute set | `0o444` |
| Windows, file, read-only attribute clear | `0o644` |

The rule has these consequences:

- On Unix, `0644` against `0755` is a change of the digest.
- The mode of every directory is part of the digest, including the Skill root.
- The same tree gives the same digest on Windows and on Unix when every Unix file is `0644` and
  every Unix directory is `0755`. The golden vector is such a tree, and its digest was confirmed
  on both platforms. A Unix file with another mode, such as `0755`, has no counterpart on
  Windows: the same tree then has another digest on Unix.

### Content

Content is hashed as the raw bytes of the file. The contract applies no line-ending or encoding
normalization.

### Metadata that is not part of the digest

Modification time, owner, group, inode, file ID, creation time and allocated size are not
hashed. Two copies of one tree have one digest.

## Limits

A tree over a limit is refused. The limits bound the memory a snapshot holds.

The limits are upper bounds of the contract. The path limit of the platform applies first: a
tree that the limits allow can be impossible to store on a platform. A path of 32 components of
255 bytes has a relative path of 8 KiB. macOS accepts a path of 1024 bytes, so with a Skill
root in a temporary directory it cannot store the deepest levels of such a tree. A root or an entry whose path the platform
refuses is reported with the error of the platform. A path that is too long is `Io { path, kind }`
where `kind` is what the platform answers. A Skill root whose directory above exists and whose
path is longer than the limit of the platform is refused with `ENAMETOOLONG`, and the prototype
reports `Io { path: ".", kind: "InvalidFilename" }`. `RootNotFound` is reported only for a path
that is missing, also when that path is long. The value was measured on macOS, where the limit
is 1024 bytes, and on Linux, where the limit is 4096 bytes: the `test` job on Ubuntu of CI run
52069221685 of the RFC PR passed the test that asserts it, at `be0794b`.

| Limit | Value | Meaning |
| --- | --- | --- |
| Depth | 32 | Components below the Skill root. |
| Entries | 1024 | Files and directories below the Skill root. The root is not counted. |
| File size | 1 MiB | One file. |
| Total size | 16 MiB | Sum of all file sizes. |
| Name length | 255 bytes | One path component. |

The limits are checked before memory is reserved for a file. A file is read in steps of 64 KiB.
The entry count is checked while a directory is listed: the walk stops the listing when it
holds 1024 names and finds one more entry. It fetches at most 1025 entries of one directory, and
it holds at most 1024 names in memory. A directory that also holds a rejected name is refused in
both cases: the entry count is checked during the listing and the name rule after it, so which
of the two errors is reported depends on the order in which the file system returns the names.

**Name length.** The limit is in UTF-8 bytes. APFS and ext4 do not accept a name of more than 255
bytes, so a tree over this limit cannot be built on them and the check has no test there.
Windows accepts a name of up to 255 UTF-16 code units, which can be 765 bytes in UTF-8. The
check is kept as a bound for file systems with a longer limit.

## Digest

`digest_of(root)` returns the lowercase hex digest of the tree, or an error. It keeps no content
and never returns part of a digest.

1. The walk starts at the Skill root.
2. For each directory, the walk lists the children, releases the listing, sorts them, then
   confirms that the directory is still the same object as before the listing. A directory that
   was replaced while it was listed is reported, also when the replacement has the same
   children.
3. For each file, the walk checks the entry, opens it, streams the content into a hasher, then
   confirms that the file is still the same object as before the read and that the number of
   bytes read equals the size seen before the read.
4. The first pass yields the digest. A second pass hashes the same tree and keeps nothing. If
   the second digest differs, `digest_of` fails with `ConcurrentModification`.

The identity compared in steps 2 and 3 is device and inode on Unix, and size and modification
time elsewhere. A file that is replaced while it is open is therefore reported on Unix also
when the replacement has the same size and the same modification time.

The error of every rejected tree is listed under "Rejection".

## Snapshot and read after verification

`verify_expected(root, expected)` returns a snapshot of the tree when the digest of the tree is
`expected`, and an error otherwise. It is the only entry point that returns a snapshot.

1. The first pass reads the tree as under "Digest" and keeps the content of every file.
2. The second pass hashes the tree again and keeps nothing. When the two digests differ, there
   is no snapshot (`ConcurrentModification`).
3. When the digest is not the expected one, there is no snapshot (`DigestMismatch`).

A read never opens a path to get content. This is the enforcement point that closes the
time-of-check to time-of-use window.

1. `read(relative_path)` accepts only a path that passes the existing `validate_relative_path`
   rules.
2. Before content is returned, the tree on disk is hashed once more and nothing is kept. The
   read fails when this digest differs from the verified digest (`TreeChanged`) or when the tree
   can no longer be digested (`NoLongerVerifiable`, with the cause).
3. The content is then taken from the snapshot.

Consequences:

- A file replaced, added, removed, renamed or changed between verification and read makes every
  read fail. The replaced content is never returned. Neither is the verified content.
- When the tree is restored to the verified state, the read succeeds again. The read is bound
  to the digest, not to a point in time.
- A read costs one digest-only walk of the tree.

### The expected digest

`digest_of` computes a digest. It cannot say whether that digest is the digest of the Skill that
was installed. `verify_expected` compares the digest of the tree with the expected one and
returns no snapshot when they differ.

**A production read path must use `verify_expected`.** The source of the expected digest is a
production design decision that this RFC does not make ("Unresolved questions"). The expected
digest must be the digest of a complete state: it must be computed from a tree with no write in
progress.

## Rejection

A rejected tree has no digest and no snapshot. Each error names one cause and a relative path.
No error message contains an absolute path.

| Input | Error |
| --- | --- |
| The Skill root does not exist. | `RootNotFound` |
| The Skill root is not a directory. | `RootNotDirectory` |
| A link is the Skill root, a directory, or a file, at any level. This includes a link that points outside the Skill root, to a parent, to a path that does not exist, or to itself. | `Link { path }` |
| A named pipe, a socket, a character device, a block device, or any other entry that is neither a regular file nor a directory. | `UnsupportedEntry { path, kind }` |
| A name that is not valid UTF-8. | `UnrepresentableName { path }` |
| A name that the Skill read path rejects: one of the characters `: < > " | ? *`, a control character, a trailing dot or space, or a reserved device name ("Names"). | `InvalidName { path }` |
| An entry is gone, or is not the same object, between the check and the read. | `ChangedDuringCapture { path }` |
| A limit under "Limits" is exceeded. | `LimitExceeded { limit }` |
| The two passes under "Digest" disagree. | `ConcurrentModification` |
| A read, open or listing fails. This includes a path that is too long for the platform ("Limits"). | `Io { path, kind }` |

A link is decided by what it is, with `symlink_metadata`, not by where it points. A link that
is in the tree is never followed and its target is never read. A file is opened in a way that
does not follow a link at its own path: with `O_NOFOLLOW` on Unix and with the reparse point
opened instead of its target on Windows. The entry is checked again after the open and before
anything is read.

One case is different: a directory that is replaced by a link while the tree is read. The open
of a file is by path, and the protection of the open applies to the last component of the path
only. A file below a directory that is a link at that moment is opened through the link, and its
content is hashed in the pass that keeps it. The tree is then refused: the check of the
directory, or the second pass, reports `Link { path }` or `ConcurrentModification`. No digest
and no content are returned, but the target of that link is read. "Known limits of the
prototype" states this limit.

A file name can hold a line break or an escape sequence. Control characters in a name are
escaped in an error message, so a log or a terminal that prints the message keeps its layout.

### Scope of the checks

The checks cover the Skill root and every entry below it. The prototype does not examine the
ancestors of the Skill root, for two reasons:

- System directories above a temporary or data directory can be links. On macOS, `/var` and
  `/tmp` are links. A check of every ancestor would refuse every tree under a temporary
  directory.
- Discovery already refuses a linked `skills_dir` (`SkillCatalog::discover`). The boundary
  between a linked ancestor and the Skill root is the caller's responsibility.

A production wiring must state which component checks the path from `skills_dir` down to the
Skill root.

## Concurrent change

Two passes over the tree detect a change that lands between the two passes, or a change that
lands inside the first pass after the changed file was read. Such a read fails with
`ConcurrentModification`.

**Limit.** The passes read the files one after the other. A change that replaces several files
one by one can be in progress while the tree is read. The first pass can then read the first file
before its replacement and the other files after theirs, and the second pass can read the same
mix. Both digests agree, and `digest_of` returns the digest of a state that is neither of the
two complete states. The tree can also have moved on when the call returns, so that the digest
describes no state that is on disk at that moment.

No reader without a file-system transaction can tell such a mix from a complete state. The
contract handles this with the two entry points:

- `digest_of` returns a digest only. A caller that keeps the digest of a mix as the expected
  digest of the Skill has kept a digest of no complete state.
- `verify_expected` returns a snapshot only when the digest of the tree is the expected one. The
  digest of a mix is the digest of no complete state, so a mix is refused for any digest of a
  complete state. There is no entry point that returns a snapshot of a tree whose digest the
  caller did not state.

The protection holds for an expected digest of a complete state. That is why "The expected
digest" requires the expected digest to be computed from a tree with no write in progress. An
expected digest that was computed from a mix is the digest of that mix only: `verify_expected`
returns a snapshot when it reads that same mix again, and refuses every complete state.

## Golden vector

The tests build this tree with the modes shown:

```
SKILL.md            0644  "---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n"
assets/             0755  (empty)
empty.bin          0644  (empty)
one.bin             0644  "x"
references/        0755
references/api.md  0644  "api\n"
scripts/           0755
scripts/deploy.sh  0644  "#!/bin/sh\necho deploy\n"
```

Every file is `0644` and every directory is `0755`. The tree digest is the same on Windows and
on Unix:

```
13effa73ca3a01b83661f08efa037883c1b99ae1a9f2ac8a554d29f583790dc4
```

On Unix, the same tree with `scripts/deploy.sh` at `0755`, the state of a repository that
keeps the executable bit, has this digest:

```
5adbaa9d301a166e36bf92df35d834af5740b91d8c150787fa1b542fe9e5e807
```

The second value has no counterpart on Windows. A tree is equal to a recorded digest only on
the platform that has the modes of that tree.

## Known limits of the prototype

- **Identity on Windows.** The standard library gives no stable file ID there. The prototype
  compares size and modification time. A link that replaces a file during its read is still
  refused by the check after the read.
- **Device number.** The identity on Unix is the pair of device number and inode. Only the inode
  part has a test: two files on different devices cannot be at one path of one Skill root in a
  test without a mount.
- **A special file swapped in during the capture.** The type check comes before the open, so a
  tree that holds a named pipe is refused and never opened. A pipe that replaces a file between
  its check and its open is opened, and nothing is read: the open uses `O_NONBLOCK`, the check
  after the open refuses the entry, and an open that waits is not possible. The flags
  `O_NOFOLLOW` and `O_NONBLOCK` are the values of the C library of macOS, Linux, the BSDs and
  Solaris/illumos. On another Unix system they are `0`: the open follows a link there and the
  checks after the open are the only guard.
- **The open is by path.** The walk opens a file by its full path. The open refuses a link and
  the entry is checked again before the first byte is read, so a link that takes the place of a
  file between its check and its open is refused with `Link`. The open is not relative to the
  handle of the directory, which is what the Phase 19 directory adapter does on Unix.
- **A directory that becomes a link during the capture.** The open of a file protects the last
  component of its path only. When a directory is replaced by a link after the walk checked it,
  a file below it is opened through that link and its content is hashed in the pass that keeps
  it. The tree is refused with `Link { path }` or `ConcurrentModification`, and no digest and
  no content are returned. The target of the link is read for the hash, which contradicts the
  rule that the target of a link is never read. An open relative to the handle of the directory
  closes this gap.
- **Bytes read against size seen.** The comparison of the number of bytes read with the size
  seen before the read is a second line of defence behind the identity check after the read.
  It matters only for an in-place write that keeps the same size and the same modification
  time.
- **Alternate data streams** (Windows) and **extended attributes** are not part of the digest.

## Verification status

This RFC describes the design. The results of the test runs of the prototype are recorded in the
description of the RFC PR and not here, because they change with every change to the prototype.

One limit of the proposal as tested belongs here:

- **Windows: run by a maintainer, not by the author.** The author had no Windows machine and ran
  no test there. A maintainer ran the prototype on Windows 11 with toolchain 1.95.0 for
  `x86_64-pc-windows-msvc`, at commit `4f6b612` of the RFC PR: `cargo test --locked --test
  skills_tree_digest` gave 36 passed, 0 failed and 0 ignored, and the golden-vector tests pass with
  every file of the vector at `0644`. The other four commands of the acceptance set (`cargo fmt`,
  `cargo clippy -D warnings`, `octog-archcheck` and `octog-test-isolation`) exited `0`. The
  `0755` variant of the golden vector is a Unix-only value. The first run, at `7332a07`, gave 32
  passed and 4 failed; all four failures came from the golden vector of that commit, which had a
  file at `0755`, a mode a Windows file cannot carry.

# Drawbacks

- **Cost.** Every read walks and hashes the whole tree once.
- **Mode and raw bytes in the digest.** A Git checkout, a copy made with another umask, and
  line-ending conversion on Windows each change the digest of an unchanged Skill.
- **A limit that stays open.** A multi-file change in progress while the tree is read can give
  the digest of a mix. The contract handles the mix, but it cannot detect it.
- **More refusal.** A link, a special file or a name that is not UTF-8 anywhere in the tree
  makes the whole Skill unusable until the tree is repaired.

# Rationale and alternatives

- **A digest over the tree instead of per-file digests.** Per-file digests do not cover an
  added or a removed file. They also need a list of the files that belong to the Skill. The tree
  digest covers the list and the content in one value.
- **One entry point that returns a snapshot after two passes.** The first version of the
  prototype had it. Two passes cannot prove that the tree was in one state, so the snapshot of a
  caller without a digest was not bound to anything. The prototype now has `digest_of` and
  `verify_expected`.
- **A file-system transaction or a snapshot of the volume.** Either one would remove the limit
  of "Concurrent change". Both need privileges or file-system support that octog does not
  require, and neither exists on every supported platform.
- **Leaving the mode out of the digest.** This would make the digest stable across a copy with
  another umask. It would also hide a change between `0644` and `0755`. The contract includes the
  mode; a production contract can decide otherwise ("Unresolved questions").
- **The impact of not doing this.** A change to a file the Skill references stays invisible to
  the detection of changed Skill files.

# Prior art

- RFC 0268 defines the Skill Tier of Phase 21. It digests one file, writes atomically with a
  temporary file and a rename, and refuses a link at a path. This RFC reuses its path rules and
  its link predicate, and extends the digest from one file to the tree.
- Git tracks a directory as a tree object that hashes its entries by name. The encoding of this
  RFC follows the same idea: names, sorted, with a length prefix for every variable-length
  field.
- The Phase 19 directory adapter opens entries relative to a directory handle on Unix, so a
  swapped path is refused before it is read. The prototype confirms the object after the read
  instead, because the standard library of Rust offers no handle-relative open.

# Unresolved questions

These points need a decision before any production wiring:

1. **Source of the expected digest.** `verify_expected` needs a recorded digest for one Skill.
   The audit repository of the evolution pipeline records single-file digests. A tree digest
   needs a place of record for one Skill.
2. **Mode in the digest.** Git checkout, a copy with another umask, and line-ending conversion
   on Windows all change the digest of an unchanged Skill. The contract includes the mode and
   the raw bytes; a production contract may normalize them.
3. **Where the wiring belongs.** `SkillCatalog` discovery, the read path, or both.
4. **Cost.** Every read walks and hashes the whole tree once. A production path can verify once
   per turn, or per session, instead of per read.
5. **Handle-relative opens.** The prototype opens files by path and confirms the object after
   the read. An open relative to the directory handle, with `O_NOFOLLOW`, as the Phase 19
   directory adapter does on Unix, refuses a swapped path before it is read.

# Future possibilities

- A verification once per turn or once per session, which removes the cost of a walk per read.
- A normalization of the mode and of line endings, if the source of a Skill makes them vary.
- A handle-relative open on Unix, which refuses a swapped path before it is read and does not
  block on a named pipe.
