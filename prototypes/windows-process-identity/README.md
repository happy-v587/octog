# Windows process identity prototype (octog/octog#67)

A proof of concept for two questions about a Windows worker whose supervisor restarts:

1. **Process identity.** Is the PID in a stored record still the process that was started?
2. **Process tree stop confirmation.** Have the worker and every one of its descendants exited?

The prototype records what candidate mechanisms do in the scenarios of the #67 acceptance
matrix. It does not decide what the product should do, and nothing here is production code.
The design text, the sub-clause definitions and the results table are in
`docs/rfcs/0143-windows-process-identity-and-stop-confirmation.en.md`.

## Why this directory

The prototype calls Win32 APIs (`CreateJobObjectW`, `AssignProcessToJobObject`,
`QueryInformationJobObject`, `CreateToolhelp32Snapshot`, `GetProcessTimes`) through
hand-written `unsafe extern "system"` declarations in `src/win.rs`. The product forbids
`unsafe` (AGENTS.md invariant 8) and `#![forbid(unsafe_code)]`. The owner authorized
these declarations for this dev-only directory (octog/octog#67, comment 8248475018).
Keeping the prototype out of the product crates, the root workspace and the architecture
gate scope means the mainline, the dependency allowlist, the phase value and `Cargo.lock`
stay unchanged. The commands below are registered in AGENTS.md "Acceptance commands".

- `Cargo.toml` declares an empty `[workspace]` table, so cargo treats this directory as its
  own root and the root manifest does not list it.
- There are no dependencies. The prototype does not add `windows-sys` or any other crate.
- `target/` and the `evidence-*.txt` files written by `run` and `red` are ignored.

## Commands

Run from this directory on Windows. The repository's `rust-toolchain.toml` pins the
toolchain because rustup walks up from the working directory.

```
cargo fmt --check
cargo clippy --locked --all-targets -- -D warnings
cargo run --locked --quiet -- run [--scenario <name>]... [--evidence <file>]
cargo run --locked --quiet -- red --mutant pid-only-identity [--evidence <file>]
cargo run --locked --quiet -- red --mutant assume-stopped [--evidence <file>]
```

On other platforms the binary prints `NOT_RUN` and exits.

`run` executes every scenario, or the named ones, and prints one `RESULT`, `NOTE`, `ASSERT`
or `ENV` line per observation, followed by `SUMMARY passed=<n> failed=<n>`. The exit code
is `0` only when every assertion passed. `red` copies the prototype into a disposable
directory, changes one statement, builds the copy, and requires the named assertion to fail
in the copy and to pass in the unmodified binary. The copy is deleted afterwards.

## Roles

The binary runs every role itself through subcommands: `worker`, `child`, `grandchild`,
`node` (a node of a deep tree), `job-holder` (keeps a second handle on a named job),
`crash-subject` (a supervisor that exits without cleanup) and `resume` (a supervisor that
starts from a record file). Roles receive a cleared environment and communicate through
files in one scenario directory under the temp directory. Every role exits by itself after
at most sixty seconds.

## Safety rule

The prototype terminates only processes it started and recorded itself: the worker, child,
grandchild, deep-tree nodes, job holder, crash subject and decoy. Before every termination
it opens a handle, reads the creation time through that handle and compares it with the
time recorded when the process was started, so a PID that has been reused is left alone.
It never terminates processes by name.

The result of a parent-chain walk is used only to decide whether a stop counts as proven
or unknown. A process the walk attributes to the tree but which the prototype did not
start is recorded in a `not-owned` line and is never terminated, by the emergency reclaim
or by the enumeration mechanism. One exception is unavoidable: the `taskkill /T /F`
mechanism is the product's own command and walks the parent chain itself, so the prototype
cannot limit what it ends. That mechanism is measured because the product uses it; run the
prototype on a disposable machine.

## What this prototype cannot show

A green run shows the recorded behaviour on the machine that ran it. It does not show
that any mechanism is safe for production, and it does not justify a change to invariant 8,
the dependency allowlist or the phase value.

## Results and known limitations

The measured results are recorded in the RFC. On the fourth Windows run (head `14fa269`,
[job log](https://github.com/octog/octog/actions/runs/52934636357/job/163885624505)) 124 of
126 assertions passed. Two limitations of the prototype follow from that run:

- A parent-chain walk from a root whose PID was used before by another process pulls in
  processes outside the tree (`a10-deep-tree-job`: 169 pids for a 40-process tree). The
  `outside-job` diagnostic lines record their image names and creation times. The stop
  result stays `unknown(breakaway)` under the existing rules.
- Earlier runs let the emergency reclaim and the enumeration mechanism terminate every
  PID the walk found. They now terminate recorded processes only (creation time checked);
  the `taskkill /T /F` mechanism cannot be limited in the same way, see "Safety rule".
