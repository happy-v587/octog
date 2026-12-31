<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Plugin development

A harness plugin describes how to launch an ACP process over standard input and output. You can test discovery without installing an agent. Use the following two files in a new `demo/` directory at the repository root.

## Declare the launcher

Save this as `demo/.octog/plugins/editor/plugin.yaml`. The fictional command is intentional. It lets you see the difference between a valid manifest and an installed launcher.

```yaml
id: acp:editor
transport: acp-stdio
command: example-editor
```

## Reference it from an agent

Create `demo/config.yaml` with a matching harness ID.

```yaml
spec_version: 1
name: demo
description: Check a local launcher
executor:
  type: omnigent
  config:
    harness: acp:editor
prompt: Summarize the change.
os_env:
  cwd: .
spawn: false
async: false
cancellable: false
timers: false
```

## Enable the workspace plugin

```bash
./target/release/octog agents validate demo \
  --enable-workspace-plugin demo/.octog/plugins/editor
```

With no `example-editor` on your path, the report includes `binary-missing` and validation still passes. The manifest was read successfully. No executable ran.

Try again without the flag. Unless you enabled the plugin elsewhere, the validator reports an unknown harness and exits with code `1`. A workspace directory alone does not grant permission to load its plugins.

## Scope

User plugins live under `$OCTOG_HOME/plugins`. Explicit command-line selections take priority over configured workspace paths, followed by user defaults. A manifest cannot declare MCP servers or tools. Read the [plugin discovery rules](https://github.com/octog/octog/blob/main/src/adapters/engines/acp/plugin.rs) for accepted fields.
