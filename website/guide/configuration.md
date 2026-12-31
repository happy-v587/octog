<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Configuration

The main service reads environment variables at startup. A validator invocation can use a different plugin directory without changing where the service persists tasks.

## Local defaults

| Variable | Default | Purpose |
| --- | --- | --- |
| `OCTOG_DATA_DIR` | `~/.octog/workspace` | Service data and exclusive directory lease |
| `OCTOG_HOME` | `~/.octog` | Parent of the validator’s user plugin directory |
| `OCTOG_SERVICE_BIND` | `127.0.0.1:8080` | Local listener |
| `OCTOG_SERVICE_SHUTDOWN_TIMEOUT_MS` | `10000` | Shutdown budget in milliseconds |

Two instances need separate data directories **and** different listen addresses. The service has no built-in authentication or TLS. Keep it on loopback.

## Engine selection

`OCTOG_ENGINE_CHAT` selects the interactive engine. `OCTOG_ENGINE_TASK` selects the background engine. Each uses an `acp:` or `llm:` ID. The corresponding fallback variables are `OCTOG_ENGINE_FALLBACK_CHAT` and `OCTOG_ENGINE_FALLBACK_TASK`.

For a direct provider, supply the endpoint and model together. This example assumes that the process already has a variable named `OPENAI_API_KEY`.

```bash
export OCTOG_LLM_BASE_URL=https://api.openai.com/v1
export OCTOG_LLM_MODEL=gpt-4o
export OCTOG_LLM_PROVIDER=openai
export OCTOG_LLM_API_KEY_ENV=OPENAI_API_KEY
```

The last line contains the **name** of a variable. Keep the value out of project files. Configuring a provider does not change the behavior of [task creation](/blog/task-lifecycle).

## Optional YAML

`OCTOG_SIGNAL_SOURCES_FILE` points to a strict YAML file for external signals and optional policies. An unknown key stops startup. The supervisor reads a separate YAML file passed with `--config`.

[Full configuration reference](https://github.com/octog/octog/blob/main/docs/CONFIGURATION.md)
