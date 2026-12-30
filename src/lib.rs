// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! octog: the Agent execution runtime, layered internally by dependency direction.
//!
//! Layering and dependency direction are enforced by `tools/archcheck`
//! (binary `octog-archcheck`, spec §3.2):
//!
//! - [`contracts`]: Ports and shared types; depends on no infrastructure crate;
//! - [`domain`]: deterministic domain logic (Task state machine, approvals, decision cores);
//!   depends on `contracts` only;
//! - [`kernel`]: local rules and policy (effort routing, engine routing, permissions,
//!   tool registry); depends on `contracts`/`domain` only;
//! - [`runtime`]: orchestration over Ports; depends only on `contracts`, `kernel` and `domain`;
//! - [`adapters`]: engine, storage, process and network adapters; implement Ports;
//! - [`bootstrap`]: configuration loading and the single composition point.
//!
//! Which modules are wired into the main composition root, and which are accepted at library
//! level only, is recorded in `AGENTS.md` ("Current status"); do not infer production wiring
//! from the presence of a module here.

#![forbid(unsafe_code)]
#![warn(missing_docs)]

pub mod adapters;
pub mod bootstrap;
pub mod contracts;
pub mod domain;
pub mod kernel;
pub mod runtime;

/// Version of this crate (from `Cargo.toml`).
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
