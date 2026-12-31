<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# CLI 参考

下面直接使用程序名。本地构建发布版本后，请在命令前加上 `./target/release/`。

## 启动服务

```bash
octog
```

不带参数启动时，octog 读取[环境变量](./configuration)，独占数据目录，核对持久化状态，然后开始监听 HTTP 请求。按 **Ctrl+C** 停止服务。

| 退出码 | 启动时的含义 |
| --- | --- |
| 1 | 其他错误 |
| 2 | 配置无效 |
| 3 | 数据目录被占用 |
| 4 | 监听地址被占用 |

## 校验智能体

```text
octog agents validate <dir> [--enable-workspace-plugin <path>]...
```

目录中必须有 `config.yaml`。每个[工作区插件](./plugins)单独传一次参数。校验成功返回 `0`，校验失败返回 `1`，命令格式错误返回 `2`。校验不会占用服务数据目录，也不会启动工作进程。

## 运行智能体

```text
octog run <dir> <goal>
```

发送目标前，命令会检查协调者和工作进程的会话。先看预检报告中的 `brain_readiness` 和 `configured_harnesses`。协调者需要通过准入检查，至少有一个可选的工作进程，配置中的 `agent_defaults.agent_dir` 还要和 `<dir>` 指向同一个目录。

当前锁定版本的桥接程序还无法提供 [RFC 0057](https://github.com/octog/octog/blob/main/docs/rfcs/0057-acp-session-confinement-and-readiness.md) 要求的会话能力清单。即使校验器找到了启动器，会话仍可能无法通过准入检查。这时命令会在发送目标前停止。

## MCP 中继

```text
octog mcp serve --bridge-dir <dir>
```

ACP 桥接程序会启动中继，把标准输入输出连接到运行时。日常启动本地服务时，直接运行不带参数的 `octog` 即可。

## 进程监管器 {#supervisor}

```text
octog-supervisor anchor --config <file>
octog-supervisor run --config <file>
```

`anchor` 记录稳定版本。`run` 会对候选版本执行一次有时限的启动检查。满足特定条件时，监管器可能重置受管工作目录，重新构建并重启一次。请使用独立的受管目录，在运行命令前先读[部署指南](https://github.com/octog/octog/blob/main/docs/DEPLOYMENT.zh-CN.md)。
