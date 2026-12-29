// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Tests of the Skills tree digest contract and its isolated prototype (octog/octog#64,
//! parent octog/octog#62).
//!
//! The contract is RFC 0083 (`docs/rfcs/0083-skills-tree-digest.md` and
//! `0083-skills-tree-digest.en.md`); the prototype is `skills_tree_digest/prototype.rs`. Nothing in `src/` calls the prototype. The tests use the
//! real file system inside one temporary root per test, with synthetic Skill trees only.

// The prototype and its tests live in a directory of their own, so they are not mistaken for
// standalone integration tests.
#[path = "skills_tree_digest/bounds.rs"]
mod bounds;
#[path = "skills_tree_digest/concurrency.rs"]
mod concurrency;
#[path = "skills_tree_digest/digest.rs"]
mod digest;
#[path = "skills_tree_digest/prototype.rs"]
mod prototype;
#[path = "skills_tree_digest/read_after_verify.rs"]
mod read_after_verify;
#[path = "skills_tree_digest/rejection.rs"]
mod rejection;
#[path = "skills_tree_digest/support.rs"]
mod support;
