<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# octog website and blog

English | [简体中文](README.zh-CN.md)

The site builds independently of the Rust workspace. It uses VitePress 1.6.4, Vue 3 and local search. The English homepage lives at `/`, the Chinese homepage at `/zh/`. Read the [guides](guide/getting-started.md) or browse the [blog sources](blog/).

## Run locally

Use Node.js 22 and npm to match CI. Start at the repository root.

```sh
cd website
npm ci
npm run docs:dev
```

Open the URL printed by VitePress. Visit `/blog/` or `/zh/blog/` to read the articles.

## Add an article

Create `blog/<slug>.md` and `zh/blog/<slug>.md` with matching filenames and publication dates. Use a quoted date and translate the title, summary, heading and body. See [an English example](blog/agent-validation.md) and [its translation](zh/blog/agent-validation.md).

```markdown
---
title: How octog checks a launcher
description: Check whether an agent can find the program it needs.
date: "2026-12-31"
---

# How octog checks a launcher
```

The blog index sorts by date, newest first. Each homepage shows its three most recent articles. The build checks that both translations have the same date. Use `guide/` and `zh/guide/` for new guides and add their navigation entries in `.vitepress/config.ts`.

## Build and preview

Run from `website/` for a site served at the domain root.

```sh
npm run docs:build
npm run docs:preview
```

For a project site hosted under `/octog/`, use the same base for both commands.

```sh
OCTOG_SITE_BASE=/octog/ npm run docs:build
OCTOG_SITE_BASE=/octog/ npm run docs:preview
```

Publish only the contents of `website/.vitepress/dist/`. The host must resolve clean URLs such as `/blog/agent-validation` to the corresponding HTML files. The [VitePress deployment guide](https://vitepress.dev/guide/deploy) describes static hosting options. Building and previewing do not publish the site.

## GitHub Pages

The [Website workflow](../.github/workflows/website.yml) builds both paths for site changes. A pull request produces a downloadable `github-pages` artifact for the `/octog/` path. Pull requests cannot deploy through this workflow.

Publishing is off by default. To enable it for the project site, a maintainer selects **GitHub Actions** in **Settings → Pages**, sets the repository variable `OCTOG_PAGES_ENABLED` to `true`, and runs **Website** on `main`. Subsequent pushes to `main` that change the site or workflow publish the new build. The deployment uses the built-in GitHub token and the `github-pages` environment.
