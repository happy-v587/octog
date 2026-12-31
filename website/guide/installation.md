<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Installation

octog currently builds from source. The main service bundles SQLite. No separate database process is required.

## Prerequisites

Install Git, [rustup](https://rustup.rs/) and a C toolchain. The repository pins Rust **1.95.0** and includes rustfmt and Clippy. Run the build inside the checkout so rustup reads the pinned version.

## macOS and Linux

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
```

```bash
./target/release/octog agents validate examples/polly
```

## Windows

Use PowerShell with a working C toolchain. After cloning the repository, run these commands at its root.

```powershell
cargo build --locked --release -p octog --bin octog
.\target\release\octog.exe agents validate examples/polly
```

## Optional supervisor

Build `octog-supervisor` separately if you need a controlled upgrade. A first local run needs only `octog`. See [Building from source](./building) for the build identity used during upgrades.
