<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 安装说明

octog 目前从源码构建。主程序内置 SQLite，无需单独启动数据库进程。

## 准备工具

安装 Git、[rustup](https://rustup.rs/) 和 C 编译工具链。仓库固定使用 Rust **1.95.0**，同时包含 rustfmt 和 Clippy。在仓库内运行构建命令，rustup 才能读到指定版本。

## macOS 和 Linux

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
```

```bash
./target/release/octog agents validate examples/polly
```

## Windows

准备好 C 编译工具链。克隆仓库后，在 PowerShell 里进入仓库根目录，运行下面的命令。

```powershell
cargo build --locked --release -p octog --bin octog
.\target\release\octog.exe agents validate examples/polly
```

## 可选的进程监管器

首次本地运行只需要 `octog`。需要受控升级时，再单独编译 `octog-supervisor`。[从源码构建](./building)介绍了升级时如何标识构建版本。
