---
title: "RFC 0127 draft: Shell output bounds and timeout"
description: "An isolated Unix prototype for bounded shell output, stop evidence and final pipe drain."
---

English | [简体中文](0127-shell-bounds.md)

- Proposal Name: `shell_bounds`
- Start Date: 2026-12-30
- RFC PR: [octog/octog#127](https://github.com/octog/octog/pull/127)
- Tracking Issue: [octog/octog#65](https://github.com/octog/octog/issues/65)

# Summary and motivation

The production `sys_os_shell` reads stdout and stderr to EOF before it takes the last
8 KiB of each stream. A child can keep the call waiting or send more bytes than octog
can afford to store. This draft demonstrates a bounded runner in the `shell_bounds`
integration test target. Issue #65 remains **DRAFT / NOT STARTABLE**.

If a fixture writes 64 MiB to each pipe, the pumps read all 128 MiB and retain the
last 8 KiB per pipe. If a fixture exceeds its execution deadline, the runner first
stops its owned process group. A stop the runner cannot confirm receives its own
outcome even if the pipe drain would also stall.

# State machine

| State | Event and transition |
| --- | --- |
| Before launch | A pending cancellation gives `Cancelled`. A zero execution budget gives `TimedOut`. Both cases skip launch. A spawn error gives `SpawnFailed`, an unsuccessful command result. |
| Running | Pump both pipes while waiting for the leader, the monotonic execution deadline or cancellation. When observations are simultaneous, cancellation wins over the deadline, and the deadline wins over exit. |
| Terminating | On timeout or cancellation, send TERM to the owned group, then wait up to the grace budget for the leader. If grace expires, send KILL to the group while its leader is still owned and unreaped. |
| Confirming | Reap the leader if necessary and look for `ESRCH` from the process-group existence check within a separate confirmation budget. If the leader was already reaped, only observe the group. An existing group, wait error or missing proof gives `StopUnconfirmed` and skips the final drain. Signal delivery and pipe EOF do not constitute stop evidence. |
| Draining | Once stop is confirmed, allow a separate, shared budget for the two pumps to finish. If final drain is disabled, close the readers at this point and keep the bytes already collected. If both results are already available, use them. Otherwise, new cancellation can interrupt the drain. Cancellation that triggered termination already takes a bounded drain. |
| Complete | EOF on both pipes preserves the exit status, timeout or cancellation. Expiry of the drain budget gives `DrainTimedOut`. A completed drain with a read error gives `ReadFailed`. Closing the readers preserves the captured tails. The execution or cancellation trigger remains in the transition trace. |

Each pipe has an 8 KiB byte ring and an 8 KiB read buffer. Every read updates the
ring and byte counter even once the ring is full. The two retained tails use 16 KiB
total, and the pumps use 16 KiB of read buffers. Those bounds cover the prototype's
output storage and exclude OS pipe buffers, process memory and allocator overhead.
Holding a ring of raw bytes also makes a cap that splits UTF-8 unambiguous. Decoding
and the production result shape are outside this prototype.

# Evidence and limits

The positive tests run commands built from local shell built-ins or the integration
test binary, with a temporary working directory, cleared environment and a fixture
mode explicitly set where needed. The process group starts at launch. The tree
fixture identifies a real descendant in that group. Every hanging fixture has a
finite lifetime. A drop guard can signal the owned group if the state machine
cannot prove its stop and the leader is still unreaped. This emergency cleanup
cannot upgrade the result. The drain fault holds the reader's completion after
real EOF. The unconfirmed-stop fault withholds force delivery to a real child
that survives TERM.

The measured budgets and output cap are prototype values. The execution clock
starts before the local launch call, which is synchronous. The confirmation
budget is separate from both the grace period and the final drain. When the
leader has been reaped and descendants remain, this prototype conservatively
returns `StopUnconfirmed` if the group persists through confirmation. No
signal is sent using a reaped leader's numeric ID. Group absence is valid for
these fixtures because their descendants stay in the group. It does not establish
containment of arbitrary shell descendants.

A post-hoc slice bounds the returned value but lets the execution buffer grow.
Stopping reads at the cap lets a child block on a full pipe. Processing each
pipe in a fixed ring avoids both behaviors. Killing only the leader or treating
successful signal delivery as proof would weaken [RFC 0006 §2.4](0006-phase23-declarative-agent-orchestration.en.md#24-approval-timeout-cancellation-and-crash-recovery).
The prototype grants no authority to release locks, tickets, worktrees or dispatch
records. Under that RFC, an unconfirmed stop keeps these resources and leaves the
operation `Unknown`.

Production wiring, C-22 shell cancellation and Windows process identity remain
follow-up decisions. The prototype has no Windows stop implementation. The
production shell, `taskkill /T /F` behavior, dependencies and phase are unchanged.
