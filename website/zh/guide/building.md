<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 从源码构建

在仓库根目录运行 Cargo。保留 `--locked` 参数，使用仓库锁定的依赖版本。准备工作见[安装说明](./installation)。

## 开发构建

```bash
cargo build --locked -p octog --bin octog
./target/debug/octog agents validate examples/polly
```

主程序生成在 `target/debug/` 下。加上 `--release` 后，优化版本会生成在 `target/release/` 下。

## 为升级构建带版本标识的程序

```bash
OCTOG_COMMIT=$(git rev-parse HEAD) cargo build --locked --release -p octog
cargo build --locked --release -p octog-supervisor
```

构建时，octog 会写入完整的 40 位提交哈希。启动后，把 `GET /healthz` 返回的提交与预期版本进行比较。如果构建时缺少有效标识，接口会返回 `unknown`。编译完成后再设置变量不会改变程序内的值。

## 本地检查

```bash
cargo fmt --all -- --check
cargo check --locked -p octog --bin octog
cargo clippy --locked --workspace --all-targets -- -D warnings
cargo test --locked --workspace
cargo run --locked --quiet -p octog-archcheck
cargo run --locked --quiet -p octog-archcheck --bin octog-test-isolation
```

单独检查主程序可以发现生产构建缺失的依赖特性。架构检查验证模块边界，隔离检查查找可能误用开发者主目录的测试。完整要求见[仓库协作规范](https://github.com/octog/octog/blob/main/AGENTS.md)。
