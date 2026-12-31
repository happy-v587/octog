<!-- Copyright (c) 2026 octog Authors. -->
<!-- SPDX-License-Identifier: Apache-2.0 -->

# Contributing

A good first contribution is a reproducible example. Include the command, expected behavior, actual result, operating system and commit. Remove credentials, prompts, model output and private paths before sharing.

## Choose a starting point

- For unexpected behavior, search [existing issues](https://github.com/octog/octog/issues) and describe the smallest case that reproduces it.
- For a new capability, agree on the contract through the [RFC process](https://github.com/octog/octog/blob/main/docs/rfcs/README.en.md) before implementation.
- For a documentation correction, update both English and Chinese copies. Run examples against the current checkout.

## Verify a change

Start with a failing regression test for a reproducible defect. Run the [local checks](./building) and record exactly which checks passed. A scripted launcher can show how the runtime handles a response. Verification with a real agent is a separate step.

## Report sensitive issues privately

Use the [private reporting process](https://github.com/octog/octog/blob/main/SECURITY.md). Keep sensitive details out of public discussions.

[Contribution guidelines](https://github.com/octog/octog/blob/main/CONTRIBUTING.md)
