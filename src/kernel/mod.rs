// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Local rules and policy: deterministic, IO-free.
//!
//! Modules: effort routing, engine routing policy, tool-name normalization, the fail-closed
//! permission policy, the tool metadata registry, the context budget, and the event bus.
//! Phase history is in spec §16.

pub mod agent_spec_validation;
pub mod context_budget;
pub mod effort_router;
pub mod json_digest;
pub mod notice_headline;
pub mod permission;
pub mod policy;
pub mod policy_scope;
pub mod retention_audit;
pub mod routing;
pub mod scoped_token;
pub mod signal_headline;
pub mod tool_name;
pub mod tool_registry;
