---
title: 智能体校验通过了，究竟能说明什么？
description: 在 Polly 示例上跑一条命令，看看 3 个 YAML 文件怎样对应到协作成员、启动器和技能。
date: "2026-12-31"
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# 智能体校验通过了，究竟能说明什么？

刚拉下来的项目里配了两个编程智能体。接模型、交任务之前，你想先知道本机得装哪些程序。[编译好 octog](/zh/guide/installation) 后，在仓库根目录执行这条命令。

```bash
./target/release/octog agents validate examples/polly
```

命令打印报告后就会退出。校验过程无需启动 HTTP 服务，也不会拉起这两个编程智能体。

## 为什么会有 3 个 YAML 文件？

打开 [Polly 示例目录](https://github.com/octog/octog/tree/main/examples/polly)。根目录的 `config.yaml` 定义协调者。`agents/` 下有两个目录，各自还有一份 `config.yaml`。一共是一个协调者和两个协作成员。报告里的 `Peers: 2` 只数协作成员。

技能单独计数。每项技能在 `skills/` 下有自己的目录，入口是 `SKILL.md`。报告末尾应该能看到这几行。

```text
Skill: cross-review
Skill: fanout
Skill: investigate
Validation passed: 3 YAML files, 3 SKILL.md files.
```

## 为什么配置通过了，启动器却可能找不到？

校验器会读取 `executor.config.harness`，先在注册表里查这个名字指向哪个启动器，再去本机找对应的可执行文件。两台机器可以读到完全相同的配置，但安装的程序不同。

如果缺少启动器，先检查安装位置和当前终端的搜索路径。如果提示名称未知，优先检查拼写，再看看是否需要手动启用[工作区插件](/zh/guide/plugins)。名字拼错了，重装程序也无济于事。

## 还得单独验证什么？

看到 `ready` 只能证明校验器找到了启动器。账号能否登录、模型能否调用、子进程能否完成任务，都要另行验证。把这条命令放进自动化检查的好处就在这里。它能提前发现配置问题，整个过程无需启动会话，也不消耗模型额度。

[CLI 参考](/zh/guide/cli-reference)里列出了退出码和可用参数。
