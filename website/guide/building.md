<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Building from source

Run Cargo at the root of the checkout. Keep `--locked` to use the committed dependency versions. The [installation guide](./installation) covers prerequisites.

## Development build

```bash
cargo build --locked -p octog --bin octog
./target/debug/octog agents validate examples/polly
```

This produces the main executable under `target/debug/`. Use `--release` to build the optimized binary under `target/release/`.

## Build identity for upgrades

```bash
OCTOG_COMMIT=$(git rev-parse HEAD) cargo build --locked --release -p octog
cargo build --locked --release -p octog-supervisor
```

The build embeds the 40-character commit hash in octog. After startup, compare `GET /healthz` with the expected commit. A missing or invalid build identity appears as `unknown`. Setting the variable after the build cannot change the embedded value.

## Local checks

```bash
cargo fmt --all -- --check
cargo check --locked -p octog --bin octog
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo run --locked --quiet -p octog-archcheck
cargo run --locked --quiet -p octog-archcheck --bin octog-test-isolation
```

The standalone binary check catches missing production features. The architecture check inspects crate boundaries. The isolation check looks for tests that could use the developer’s home directory. See the [repository guidelines](https://github.com/octog/octog/blob/main/AGENTS.md) for the full requirements.
