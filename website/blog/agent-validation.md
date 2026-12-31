---
title: What does a passing agent check prove?
description: Follow one command through the Polly example to see how three YAML files turn into a list of peers, launchers, and skills.
date: "2026-12-31"
---

<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# What does a passing agent check prove?

You just cloned a project that declares two coding agents. You want to know which programs it expects on your machine before you connect a model or give it a task. Start at the repository root with a [local build](/guide/installation).

```bash
./target/release/octog agents validate examples/polly
```

The command exits after printing a report. You can run it without starting the HTTP service. It does not launch either coding agent.

## Where do the three YAML files come from?

Open [the Polly directory](https://github.com/octog/octog/tree/main/examples/polly). The root `config.yaml` defines the coordinator. The two folders under `agents/` each contain their own `config.yaml`. That gives you one coordinator and two peers. The line `Peers: 2` excludes the coordinator.

The skills have a separate count. Each skill lives in its own folder under `skills/` and has a `SKILL.md` entry point. The end of the report should look like this.

```text
Skill: cross-review
Skill: fanout
Skill: investigate
Validation passed: 3 YAML files, 3 SKILL.md files.
```

## Why can a launcher be missing?

The validator reads `executor.config.harness` and resolves the name against the harness registry. It then looks for a local launcher. Two machines can agree on every declaration and still have different executables available.

If a launcher is missing, check its installation and the path visible to your shell. If the name itself is unknown, first check for a typo or a [workspace plugin](/guide/plugins) that needs to be explicitly enabled. Installing a binary cannot fix a misspelled harness name.

## What should you test separately?

A `ready` line means the launcher was found. Authentication, model access, and successful work by a child process each need a separate check. This distinction matters when you use the validator in automation. It can catch a broken configuration without spending model tokens or starting a session.

[Read the CLI reference](/guide/cli-reference) for exit codes and command options.
