# Skills tree digest contract (prototype, version 1)

English | [简体中文](CONTRACT.zh-CN.md)

Status: contract of the isolated prototype delivered with
[octog/octog#64](https://github.com/octog/octog/issues/64), step 2 of the hardening sequence
([octog/octog#62](https://github.com/octog/octog/issues/62)).

- It is implemented only by `prototype.rs` next to this file, under `tests/`. Nothing in `src/`
  calls it. It changes no production behaviour.
- It has no RFC number. Whether it ships as an RFC pair is an open maintainer decision (#64,
  "Items requiring a human decision"). Until then this file is the contract.
- The source of the rules below is this contract, not the current implementation of
  `src/adapters/skills`. The tests derive their expectations from the rules.

## 1. Purpose

octog detects a changed Skill file by the digest of that one file. A Skill is a tree: a change
to a referenced file such as `references/api.md`, or an added or renamed file, changes what the
Skill does without changing the digest of `SKILL.md`. This contract defines a digest for the
whole tree of one Skill, and a read path whose content is bound to that digest.

The contract answers three questions:

1. Which bytes of a Skill tree determine its digest (section 3)?
2. When is a tree refused instead of digested (sections 4 and 7)?
3. Why the content a read returns is the content that was verified (section 6)?

## 2. Terms

- **Skill root**: the directory of one Skill, `skills_dir/<slug>`.
- **Entry**: the Skill root, a directory below it, or a regular file below it.
- **Relative path**: the components from the Skill root to an entry, joined with `/`. The Skill
  root has the empty relative path; an error reports it as `"."`.
- **Link**: a symbolic link, a junction, a mount point or any other reparse point. The prototype
  decides with the existing `is_link_metadata` helper: the reparse-point attribute on Windows,
  the symbolic-link file type elsewhere.
- **Snapshot**: the content of every file of one capture, held in memory with the manifest.
- **Expected digest**: the tree digest a caller has on record for the Skill.

## 3. Normalization rules

### 3.1 Nodes

The tree has two kinds of nodes: regular files and directories. Every other entry is refused
(section 7). The Skill root is a directory.

### 3.2 Names

- One name is one path component, in UTF-8.
- Names are used exactly as the file system returns them. The contract applies no case folding
  and no Unicode normalization. Two names that differ in one byte are two entries.
- A name that is not valid UTF-8 is refused. It cannot be written as a relative path, so no
  read could address it. This matches the path policy of RFC 0268, which refuses such a path as
  malformed.
- `/` is the only separator in a relative path. The separator is not part of a name.

### 3.3 Order

Entries are hashed in depth-first order. The Skill root comes first. The children of a directory
follow the directory, sorted by the bytes of their UTF-8 names. The order does not depend on the
file system, the locale or the order in which entries were created.

Because the sort compares names and not full paths, a directory comes before a sibling whose
name extends it: `a`, `a/b`, `a-b`.

### 3.4 Encoding

```
tree_digest = lowercase hex SHA-256( DOMAIN || entry_1 || ... || entry_n )

DOMAIN = the 27 ASCII bytes of "octog/skills-tree-digest/v1"

directory entry = 'D' || u32be(len(name)) || name || u32be(mode) || u64be(child_count)
file entry      = 'F' || u32be(len(name)) || name || u32be(mode) || u64be(length) || content_digest

name            = UTF-8 bytes of one component; empty for the Skill root
u32be, u64be    = unsigned integer, big-endian, 4 or 8 bytes
len(name)      = number of bytes in name
content_digest  = 64 ASCII bytes: lowercase hex SHA-256 of the file content
```

- Every variable-length field has a length prefix, so two different trees cannot produce the
  same byte stream.
- The domain prefix is hashed first. A tree digest can therefore not equal the digest of file
  content.
- An empty file has `length = 0` and the SHA-256 of the empty input. An empty directory has
  `child_count = 0`. Both are entries and both change the digest.
- `content_digest` equals `digest_bytes(content)`, the existing single-file digest, for content
  of any size.

### 3.5 Mode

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
  every Unix directory is `0755`.

### 3.6 Content

Content is hashed as the raw bytes of the file. The contract applies no line-ending or encoding
normalization.

### 3.7 Metadata that is not part of the digest

Modification time, owner, group, inode, file ID, creation time and allocated size are not
hashed. Two copies of one tree have one digest.

## 4. Limits

A tree over a limit is refused. The limits bound the memory a snapshot holds.

| Limit | Value | Meaning |
| --- | --- | --- |
| Depth | 32 | Components below the Skill root. |
| Entries | 1024 | Files and directories below the Skill root. The root is not counted. |
| File size | 1 MiB | One file. |
| Total size | 16 MiB | Sum of all file sizes. |
| Name length | 255 bytes | One path component. |

The limits are checked before memory is reserved for a file. A file is read in steps of 64 KiB.

## 5. Verification

`verify(root)` returns a snapshot, or an error. It never returns part of a digest.

1. The walk starts at the Skill root.
2. For each directory, the walk lists the children, sorts them, then confirms that the directory
   is still the same object as before the listing. A link that replaced the directory is
   reported at this point.
3. For each file, the walk checks the entry, opens it, streams the content into a hasher and, in
   the first pass, into the snapshot, then confirms that the file is still the same object as before the
   read and that the number of bytes read equals the size seen before the read.
4. The first pass keeps the content and yields the digest. A second pass hashes the same tree
   and keeps nothing. If the second digest differs, verification fails with
   `ConcurrentModification` and no snapshot is returned.

The identity compared in steps 2 and 3 is device and inode on Unix, and size and modification
time elsewhere.

## 6. Read after verification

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

`verify(root)` computes a digest. It cannot say whether that digest is the digest of the Skill
that was installed. `verify_expected(root, expected)` compares the computed digest with the
expected one and refuses the tree when they differ.

**A production read path must use `verify_expected`.** The source of the expected digest is a
production design decision that this contract does not make (section 10).

## 7. Rejection

A rejected tree has no digest and no snapshot. Each error names one cause and a relative path.
No error message contains an absolute path.

| Input | Error |
| --- | --- |
| The Skill root does not exist. | `RootNotFound` |
| The Skill root is not a directory. | `RootNotDirectory` |
| A link is the Skill root, a directory, or a file, at any level. This includes a link that points outside the Skill root, to a parent, to a path that does not exist, or to itself. | `Link { path }` |
| A named pipe, a socket, a character device, a block device, or any other entry that is neither a regular file nor a directory. | `UnsupportedEntry { path, kind }` |
| A name that is not valid UTF-8. | `UnrepresentableName { path }` |
| An entry is gone, or is not the same object, between the check and the read. | `ChangedDuringCapture { path }` |
| A limit of section 4 is exceeded. | `LimitExceeded { limit }` |
| The two passes of section 5 disagree. | `ConcurrentModification` |
| A read, open or listing fails. | `Io { path, kind }` |

A link is decided by what it is, with `symlink_metadata`, not by where it points. The target of a
link is never read, and a link is never followed.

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

## 8. Concurrent change

Two passes over the tree detect a change that lands between the two passes, or a change that
lands inside the first pass after the changed file was read. Such a verification fails with
`ConcurrentModification`.

**Limit.** The passes read the files one after the other. A change that replaces several files
one by one can be in progress across both passes. Each pass then reads the first file before its
replacement and the other files after theirs. Both digests agree, and `verify` returns a
snapshot of a state that never existed as a whole.

The digest of such a mixed state is the digest of no complete tree. `verify_expected` refuses
it. A reader that only computes a digest cannot tell a mixed state from a complete one, because
no reader without a file-system transaction can. This is why section 6 makes the expected digest
mandatory.

## 9. Golden vector

The tests build this tree with the modes shown:

```
SKILL.md            0644  "---\nname: Deploy\ndescription: d\nfiles:\n  - references/api.md\n---\nbody\n"
assets/             0755  (empty)
empty.bin          0644  (empty)
one.bin             0644  "x"
references/        0755
references/api.md  0644  "api\n"
scripts/           0755
scripts/deploy.sh  0755  "#!/bin/sh\necho deploy\n"
```

The tree digest is:

```
5adbaa9d301a166e36bf92df35d834af5740b91d8c150787fa1b542fe9e5e807
```

## 10. What the prototype does not decide

These points need a decision before any production wiring:

1. **Source of the expected digest.** The audit repository of the evolution pipeline records
   single-file digests. A tree digest needs a place of record for one Skill.
2. **Mode in the digest.** Git checkout, a copy with another umask, and line-ending conversion
   on Windows all change the digest of an unchanged Skill. The contract includes the mode and
   the raw bytes; a production contract may normalize them.
3. **Where the wiring belongs.** `SkillCatalog` discovery, the read path, or both.
4. **Cost.** Every read walks and hashes the whole tree once. A production path can verify once
   per turn, or per session, instead of per read.
5. **Handle-relative opens.** The prototype opens files by path and confirms the object after
   the read. An open relative to the directory handle, with `O_NOFOLLOW`, as the Phase 19
   directory adapter does on Unix, refuses a swapped path before it is read.

## 11. Residuals

- **Windows: not verified.** The code compiles for Windows with the rules of section 3.5, and
  the Windows test of the read-only state exists. It was not run on Windows.
- **Identity on Windows.** The standard library gives no stable file ID there. The prototype
  compares size and modification time. A link that replaces a file during its read is still
  refused by the check after the read.
- **A name that is not UTF-8.** APFS refuses such a name, so the test runs on Linux and on the
  other Unix systems, not on macOS.
- **A special file swapped in during the capture.** The type check comes before the open, so a
  tree that holds a named pipe is refused and never opened. A pipe that replaces a file between
  its check and its open blocks the open. An open relative to the directory handle with
  `O_NOFOLLOW` and `O_NONBLOCK`, as the Phase 19 directory adapter does on Unix, refuses and
  does not block.
- **Alternate data streams** (Windows) and **extended attributes** are not part of the digest.
