---
title: The tool ran. Did the ticket change?
description: A crash between a remote update and a local write leaves two possible outcomes. Here is how octog handles the missing reply.
date: "2026-12-31"
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# The tool ran. Did the ticket change?

Suppose an agent adds a comment to a ticket. A few milliseconds later, the runtime stops. When it comes back up, the last local record says `Executing`. Should it submit the comment again?

## Two histories leave the same record

In the first case, the process stops just before it sends the request. In the second, the remote system saves the comment but the process stops before it records the response. Both histories end with the same local row.

| Step | First case | Second case |
| --- | --- | --- |
| Commit `Executing` | Yes | Yes |
| Send request | No | Yes |
| Ticket updated | No | Yes |
| Save result locally | No | No |

Retrying helps in the first case and duplicates the comment in the second. Counting retries or waiting longer cannot tell these cases apart.

## Why record the intent first?

The runtime commits `Executing` **before** it lets the call leave the process. That ordering is what makes an earlier `Pending` record useful. A pending action can be considered for scheduling again only when the runtime can prove that it was never sent.

On startup, octog changes an unresolved `Executing` operation to `Unknown`. The associated running task moves to `NeedsHumanCheck`. The runtime preserves the uncertainty instead of guessing whether the ticket changed.

## What can a human check?

Look for the original comment in the remote ticket history. A matching external record can resolve a question that local state alone cannot answer. The standalone service rejects unauthenticated operation reviews. Recording a review requires a trusted host with the appropriate authorization.

This ticket example illustrates the [recovery contract](https://github.com/octog/octog/blob/main/docs/RECOVERY_BOUNDARIES.md). It assumes a tool that can write tickets. Creating a [task over HTTP](/blog/task-lifecycle) alone never calls such a tool.
