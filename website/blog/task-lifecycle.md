---
title: Why does my task stay in created?
description: Create a task over HTTP, read the response, then cancel it. See exactly where the request stops before any engine runs.
date: "2026-12-31"
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Why does my task stay in created?

You send a request, get `201 Created`, and wait. A minute later the task is still in `created`. Changing the model configuration will have no effect on this request. The endpoint stores a task record and returns as soon as it is saved.

## Read the first response

[Start the local service](/guide/getting-started) and use a new task ID. The timestamps below are fixed example values in epoch milliseconds.

```bash
curl -i http://127.0.0.1:8080/api/tasks \
  -H 'Content-Type: application/json' \
  -d '{"task_id":"draft-1","created_at_millis":1766000000000}'
```

The response tells you what made it to storage.

```json
{
  "task_id": "draft-1",
  "status": "created",
  "created_at_millis": 1766000000000,
  "updated_at_millis": 1766000000000
}
```

The creation and update times match. There is no model output to poll for. In [TaskManager](https://github.com/octog/octog/blob/main/src/runtime/task_manager.rs), creation validates the ID and timestamp, sets the initial state, then calls the repository. It never hands a prompt to an engine or schedules work.

## What can you do with the record?

Cancel it, then read it back using the same ID.

```bash
curl -i http://127.0.0.1:8080/api/tasks/draft-1/cancel \
  -H 'Content-Type: application/json' \
  -d '{"cancelled_at_millis":1766000005000}'

curl -s http://127.0.0.1:8080/api/tasks/draft-1
```

The cancellation returns `200`. The subsequent read shows `cancelled`. Restart the service with the same data directory and repeat the GET. The record survives the restart.

## What if two clients race?

Only one client can move the record from `created` to `cancelled`. If both read `created`, the losing write returns `409`. If a client reads the task after the first cancellation has committed, another cancellation is an illegal transition and returns `422`. Read the current state before deciding what to do. A later timestamp cannot override a completed transition.

For valid IDs, other status codes, and the request schema, see the [HTTP API](https://github.com/octog/octog/blob/main/docs/API.md).
