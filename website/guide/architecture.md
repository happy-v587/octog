<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Architecture

Follow a cancellation request through octog. One HTTP response depends on three decisions. Does the task exist? Can its state change? Does the stored state still match the one the runtime checked?

## Request path

```text
POST /api/tasks/{task_id}/cancel
  └─ cancel_task_route
      └─ TaskManager::cancel
          ├─ get(task_id)
          ├─ is_allowed(current, Cancelled)
          └─ commit_transition
              ├─ tasks
              ├─ task_events
              └─ outbox
```

The [HTTP adapter](https://github.com/octog/octog/blob/main/src/adapters/http/task_api.rs) decodes the request. The [task manager](https://github.com/octog/octog/blob/main/src/runtime/task_manager.rs) loads the record and consults the [state machine](https://github.com/octog/octog/blob/main/src/domain/task_fsm.rs). The repository accepts a transition only if its original state still matches.

## Transaction boundary

SQLite commits the state, the event, and an outbox entry in the same write transaction. A consumer might see the same event twice after a retry. It can use `event_id` to deduplicate delivery.

The operations ledger answers a different question. It tracks whether a tool call with external effects might already have happened. See [crash recovery](/blog/crash-recovery).

## Where engines fit

An ACP adapter talks to an external process. A model provider adapter calls a model directly. Both implement interfaces declared under `contracts/`. Cancelling a newly created record requires neither engine.

## Where to make a change

| Concern | Location |
| --- | --- |
| Permitted transitions | `src/domain/` |
| Use cases and recovery | `src/runtime/` |
| Interfaces and data models | `src/contracts/` |
| HTTP, SQLite and engines | `src/adapters/` |
| Service wiring | `src/bootstrap/composition_root.rs` |

The [architecture check](./building) verifies the dependency directions.
