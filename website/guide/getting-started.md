<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Getting started with octog

Start by checking an agent directory. Then start the service and save a task. You can do both without a model account.

## Build the binary

Install Git, rustup and a C compiler for bundled SQLite. See [Installation](./installation) for Windows and toolchain details.

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
```

## Check your first agent

```bash
./target/release/octog agents validate examples/polly
```

The report for Polly should list two peers, three YAML files, and three skills. The check exits without launching an agent. [Read the report](/blog/agent-validation) to see what each line means.

## Start the service

Run the following in your first terminal. Keep it open. The HTTP service has no built-in authentication or TLS. Keep the listener on loopback.

```bash
export OCTOG_DATA_DIR="$HOME/.octog/quickstart"
export OCTOG_SERVICE_BIND=127.0.0.1:8080
./target/release/octog
```

In a second terminal, check both endpoints.

```bash
curl -s http://127.0.0.1:8080/healthz
curl -s http://127.0.0.1:8080/readyz
```

The first response includes `"status":"ok"` and a new `boot_id` for this launch. The second should return `{"ready":true}`. If it returns `503`, check the [data directory and startup configuration](./configuration).

## Create a task

```bash
curl -i http://127.0.0.1:8080/api/tasks \
  -H 'Content-Type: application/json' \
  -d '{"task_id":"first-task","created_at_millis":1766000000000}'

curl -s http://127.0.0.1:8080/api/tasks/first-task
```

Expect `201` from the POST and `"status":"created"` from the GET. Use a fresh ID for each new task. This endpoint stores the record without scheduling work or calling a model.

Follow [the cancellation example](/blog/task-lifecycle) or press **Ctrl+C** in the first terminal to stop the service.
