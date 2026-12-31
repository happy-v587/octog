---
layout: home
hero:
  name: octog
  text: A Rust Runtime for Personal AI Agents
  tagline: Describe your agents in YAML. Let octog manage task state, resource locks, human approvals, and crash recovery.
  actions:
    - theme: brand
      text: Get Started
      link: /guide/getting-started
    - theme: alt
      text: View on GitHub
      link: https://github.com/octog/octog

features:
  - icon: ⚡
    title: Native Rust
    details: Build a single service binary with bundled SQLite. Run it locally without a separate database server.
    link: /guide/installation
  - icon: 🧠
    title: Declarative Agents
    details: Define an agent, its workers, and reusable skills in a directory. Check the whole setup with one command.
    link: /blog/agent-validation
  - icon: 🌐
    title: Task API
    details: Create, inspect, and cancel task records over HTTP. Track state changes through a local API with a versioned schema.
    link: /blog/task-lifecycle
  - icon: 🔌
    title: Pluggable Engines
    details: Choose an external agent over ACP or a direct model provider. Configure a fallback for each execution track.
    link: /guide/configuration
  - icon: 🛡️
    title: Human Approval
    details: Release locks while a decision is pending. Recheck the worktree before using a one-time approval ticket.
    link: /guide/features#approval
  - icon: 🔒
    title: Resource Locks
    details: Acquire a task’s resources together. A conflict on one key rolls back the entire request.
    link: /guide/features#locks
  - icon: 🔄
    title: Crash Recovery
    details: Record external actions before calling a tool. If the outcome is uncertain after a restart, pause for human review.
    link: /blog/crash-recovery
  - icon: 💬
    title: Local Inbox
    details: Read notices in one place, close the ones you handled, and ignore the rest. External delivery is off by default.
    link: /guide/features#inbox
  - icon: 🎯
    title: Process Supervision
    details: Check the identity of a new process during an upgrade and allow at most one controlled rollback.
    link: /guide/cli-reference#supervisor
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

<script setup>
import Posts from './.vitepress/theme/Posts.vue'
</script>

## Why octog?

Imagine an agent that updates a ticket. The ticket server accepts the change, then the agent crashes before it saves the reply. Should the next run send the update again?

**octog** records the operation before the request leaves the process. If the reply is missing on restart, the runtime marks the outcome as unknown and holds the task for review. [Follow the recovery decision](/blog/crash-recovery).

## Quick Comparison

| Use case | Command-line validator | HTTP service |
| --- | --- | --- |
| Input | Agent directory | Task ID and timestamp |
| First check | `agents validate examples/polly` | `GET /readyz` |
| Result | Agent, peers, harnesses and skills | Storage readiness |
| Persistence | Read-only | SQLite |
| Next step | [Check a plugin](/guide/plugins) | [Create a task](/blog/task-lifecycle) |

## Key Capabilities

### Agent configuration

- Describe peers and skills alongside the main agent in YAML and Markdown.
- Check which launchers octog can find before running an integration.

### Task history

- Save task state, its event and the outgoing notification in one transaction.
- Read the current state by ID, including after a service restart.

### Operations

- Read the service identity at `/healthz` and storage readiness at `/readyz`.
- Inspect task counts at `/api/status` or scrape `/metrics` on a trusted network.

## Getting Started

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
./target/release/octog agents validate examples/polly
```

Continue with [Getting Started](/guide/getting-started) to run the local service.

## From the Blog

<Posts :limit="3" />

[All posts →](/blog/)

## Community & Support

- [Source code](https://github.com/octog/octog)
- [Report an issue](https://github.com/octog/octog/issues)
- [Contributing guide](/guide/contributing)

## License

octog is available under the [Apache 2.0 License](https://github.com/octog/octog/blob/main/LICENSE).

---

**Built with ❤️ in Rust.**
