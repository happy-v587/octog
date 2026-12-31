<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# octog 官网与博客

[English](README.md) | 简体中文

站点使用 VitePress 1.6.4、Vue 3 和本地搜索，独立于 Rust 工作区构建。英文首页在 `/`，中文首页在 `/zh/`。可以直接阅读[快速开始](zh/guide/getting-started.md)或浏览[博客源文件](zh/blog/)。

## 本地运行

使用和 CI 一致的 Node.js 22 和 npm，在仓库根目录执行以下命令。

```sh
cd website
npm ci
npm run docs:dev
```

打开 VitePress 输出的地址，访问 `/blog/` 或 `/zh/blog/` 阅读文章。

## 添加文章

在 `blog/<slug>.md` 和 `zh/blog/<slug>.md` 各写一份。两个文件的文件名和发布日期保持一致。日期用引号包裹，分别翻译标题、摘要、正文标题和内容。可以参考[英文示例](blog/agent-validation.md)和[中文译文](zh/blog/agent-validation.md)。

```markdown
---
title: octog 如何检查启动器
description: 检查智能体能否找到需要的程序。
date: "2026-12-31"
---

# octog 如何检查启动器
```

博客按日期倒序排列。中英文首页各展示对应语言的最新 3 篇文章。构建时会检查两种语言的发布日期是否一致。新指南放在 `guide/` 和 `zh/guide/`，然后在 `.vitepress/config.ts` 中登记导航。

## 构建与预览

部署到域名根路径时，在 `website/` 目录执行以下命令。

```sh
npm run docs:build
npm run docs:preview
```

部署到 `/octog/` 子路径时，构建和预览都要设置同一个前缀。

```sh
OCTOG_SITE_BASE=/octog/ npm run docs:build
OCTOG_SITE_BASE=/octog/ npm run docs:preview
```

发布时只需要 `website/.vitepress/dist/` 里的内容。静态服务器需要把 `/blog/agent-validation` 这样的地址解析到对应的 HTML 文件。具体托管方式见 [VitePress 部署指南](https://vitepress.dev/guide/deploy)。构建和预览命令不会对外发布网站。

## GitHub Pages

网站有改动时，[Website 工作流](../.github/workflows/website.yml)会分别构建根路径和子路径版本。PR 会生成可下载的 `github-pages` 构建产物，适用于 `/octog/` 路径。PR 无法通过这个工作流发布网站。

发布默认关闭。要启用项目站点，维护者需在 **Settings → Pages** 中选择 **GitHub Actions**，把仓库变量 `OCTOG_PAGES_ENABLED` 设为 `true`，然后在 `main` 上手动运行 **Website**。之后，推送到 `main` 的网站或工作流改动会自动发布。发布任务使用 GitHub 内置令牌和 `github-pages` 环境。
