<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# CLI reference

Examples use the binary names directly. For a local release build, prefix them with `./target/release/`.

## Start the service

```bash
octog
```

With no arguments, octog reads the [environment](./configuration), claims the data directory, reconciles stored state and starts the HTTP listener. Stop the service with **Ctrl+C**.

| Exit code | Meaning during startup |
| --- | --- |
| 1 | Other failure |
| 2 | Invalid configuration |
| 3 | Data directory in use |
| 4 | Listen address in use |

## Validate an agent

```text
octog agents validate <dir> [--enable-workspace-plugin <path>]...
```

The directory must contain `config.yaml`. Pass one flag per [workspace plugin](./plugins). The validator exits with `0` on success, `1` on validation failure, and `2` for invalid command syntax. It neither claims the service data directory nor starts a worker.

## Run an agent

```text
octog run <dir> <goal>
```

The run command checks the coordinator and worker sessions before sending the goal. Look at `brain_readiness` and `configured_harnesses` in the preflight report. The run needs an admitted coordinator, at least one selectable worker and an `agent_defaults.agent_dir` setting that points to the same directory as `<dir>`.

The pinned bridges currently lack the session manifest required by [RFC 0057](https://github.com/octog/octog/blob/main/docs/rfcs/0057-acp-session-confinement-and-readiness.en.md). A launcher can pass validation while the session fails admission. In that case the command stops before sending the goal.

## MCP relay

```text
octog mcp serve --bridge-dir <dir>
```

An ACP bridge starts this relay to connect its standard streams to the runtime. For a normal local service, start `octog` without arguments.

## Supervisor {#supervisor}

```text
octog-supervisor anchor --config <file>
octog-supervisor run --config <file>
```

`anchor` records the stable version. `run` starts one bounded check of the candidate. Under specific conditions this can reset the managed checkout, rebuild, and restart once. Read the [deployment guide](https://github.com/octog/octog/blob/main/docs/DEPLOYMENT.md) before running either command. Use a dedicated managed checkout.
