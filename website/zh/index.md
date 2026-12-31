---
layout: home
hero:
  name: octog
  text: 用 Rust 构建的<br>个人智能体运行时
  tagline: 用 YAML 描述智能体。任务执行到哪一步、资源由谁占用、何时需要审批、崩溃后如何恢复，都交给 octog 管理。
  actions:
    - theme: brand
      text: 快速开始
      link: /zh/guide/getting-started
    - theme: alt
      text: 在 GitHub 上查看
      link: https://github.com/octog/octog

features:
  - icon: ⚡
    title: 原生 Rust
    details: 主服务编译为单个可执行文件，内置 SQLite，在本机运行时无需单独部署数据库。
    link: /zh/guide/installation
  - icon: 🧠
    title: 声明式智能体
    details: 把智能体、协作成员和可复用的技能放在同一个目录里，用一条命令检查整套配置。
    link: /zh/blog/agent-validation
  - icon: 🌐
    title: 任务 API
    details: 通过 HTTP 创建、查询和取消任务记录。客户端可根据带版本号的 JSON Schema 检查请求。
    link: /zh/blog/task-lifecycle
  - icon: 🔌
    title: 可插拔引擎
    details: 通过 ACP 接入外部智能体，也可以直接调用模型。交互和后台任务可分别指定首选引擎和备用引擎。
    link: /zh/guide/configuration
  - icon: 🛡️
    title: 人工审批
    details: 等待审批时释放资源锁。恢复执行前重新检查工作区，确认无误后才能使用一次性票据。
    link: /zh/guide/features#approval
  - icon: 🔒
    title: 资源锁
    details: 一个任务所需的资源一起申请。只要其中一项被占用，整批申请就会回滚。
    link: /zh/guide/features#locks
  - icon: 🔄
    title: 崩溃恢复
    details: 调用外部工具前先记账。重启后如果无法确定上次操作是否成功，任务会停下来等待人工核验。
    link: /zh/blog/crash-recovery
  - icon: 💬
    title: 本地收件箱
    details: 集中查看通知，关闭已处理的消息，忽略不感兴趣的消息。默认关闭外部推送。
    link: /zh/guide/features#inbox
  - icon: 🎯
    title: 进程监管
    details: 升级时核对新进程身份。只有满足全部回退条件时，监管器才会尝试一次受控回退。
    link: /zh/guide/cli-reference#supervisor
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

<script setup>
import Posts from '../.vitepress/theme/Posts.vue'
</script>

## 为什么用 octog？

假设你让智能体更新一张工单。工单系统已经保存了改动，智能体还没来得及记录响应就崩溃了。重启后，这次更新要不要再发一遍？

**octog** 在请求发出前就记录这次操作。重启时，如果账本里缺少执行结果，运行时会把结果标为未知，暂停任务，等人核验。[看看这次恢复如何判断](/zh/blog/crash-recovery)。

## 快速对比

| 使用场景 | 命令行校验 | HTTP 服务 |
| --- | --- | --- |
| 输入 | 智能体目录 | 任务 ID 和时间戳 |
| 首次检查 | `agents validate examples/polly` | `GET /readyz` |
| 返回结果 | 智能体、协作成员、启动器和技能 | 存储是否就绪 |
| 持久化 | 只读 | SQLite |
| 下一步 | [检查插件](/zh/guide/plugins) | [创建任务](/zh/blog/task-lifecycle) |

## 主要能力

### 智能体配置

- 用 YAML 和 Markdown 描述主智能体、协作成员和技能。
- 在联调前检查 octog 能找到哪些启动器。

### 任务历史

- 一次事务同时保存任务状态、事件和待投递消息。
- 通过 ID 查询任务，服务重启后也能查到。

### 运行监控

- 用 `/healthz` 核对进程身份，用 `/readyz` 检查存储是否就绪。
- 用 `/api/status` 查看任务数量，也可以在可信网络内采集 `/metrics`。

## 快速开始

```bash
git clone https://github.com/octog/octog.git
cd octog
cargo build --locked --release -p octog --bin octog
./target/release/octog agents validate examples/polly
```

按[快速开始指南](/zh/guide/getting-started)启动本地服务。

## 博客文章

<Posts :limit="3" />

[全部文章 →](/zh/blog/)

## 社区与支持

- [查看源码](https://github.com/octog/octog)
- [反馈问题](https://github.com/octog/octog/issues)
- [参与贡献](/zh/guide/contributing)

## 许可证

octog 采用 [Apache 2.0 许可证](https://github.com/octog/octog/blob/main/LICENSE)。

---

**用 Rust 和 ❤️ 构建。**
