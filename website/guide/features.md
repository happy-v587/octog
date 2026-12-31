<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Core features

The API gives you a durable task record. The runtime also defines how a worker acquires resources, pauses for a decision, and recovers when the outcome of an action is uncertain.

## Task records

A new record starts in `created`. The API supports listing, reading and cancelling tasks. For a runnable example, [create and cancel a task](/blog/task-lifecycle). The API does not accept a prompt.

## Resource locks {#locks}

Suppose a task needs both a repository and a worktree. The runtime sorts resource keys and acquires them together in one transaction. If another task already holds the worktree, the new task keeps neither lock. This leaves the repository available to other work.

## Human approval {#approval}

The approval flow releases the locks when a task enters `WaitingApproval`. Approval returns the task to the queue. Before work resumes, the runtime must acquire the locks again, check the worktree against the recorded snapshot and consume a single-use ticket within 45 seconds. A changed HEAD sends the task to `NeedsHumanCheck`.

These are runtime rules. The standalone HTTP service does not expose a general approval console.

## Recovery

An operation with an uncertain outcome stops automatic replay. [See the ticket example](/blog/crash-recovery) for the difference between a task and an operation.

## Local inbox {#inbox}

```bash
curl -s 'http://127.0.0.1:8080/api/inbox?limit=20'
```

The newest notices appear first. Use `POST /api/inbox/{intent_id}/close` to mark a notice handled, or `POST /api/inbox/{intent_id}/ignore` to dismiss it. Repeating the same action is safe. The default setup does not forward notices to external channels.
