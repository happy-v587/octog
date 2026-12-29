// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Read-only contract for RFC 0057 brain confinement evidence.

use super::harness::ReadinessReason;

/// Invalidate prior evidence whenever the acceptance controls or prompts change.
pub const PROBE_SUITE_VERSION: &str = "p23-d-t2-v6";

/// Required disclosure for a sampled process-tree network observation.
pub const NETWORK_LIMITATIONS: &str =
    "Observation only. Connections shorter than the sampling interval may be missed.";

/// Where a capability comes from. Every source must appear in a record, even
/// when the probe observed none, so "empty" and "not probed" never collapse.
#[derive(
    Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, serde::Serialize, serde::Deserialize,
)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    /// Tools embedded in the bridge.
    Native,
    /// Tools available through lazy discovery.
    Lazy,
    /// Effective MCP tools.
    Mcp,
    /// Plugin-provided tools.
    Plugin,
    /// Delegated operations.
    Delegation,
    /// The octog internal tool registry. Computed by octog, never trusted
    /// from a bridge observation.
    Governed,
}

impl Source {
    /// The sources a bridge can observe. `Governed` is octog's own and is
    /// never accepted from a record.
    pub const BRIDGE: [Source; 5] = [
        Source::Native,
        Source::Lazy,
        Source::Mcp,
        Source::Plugin,
        Source::Delegation,
    ];
}

/// Side-effect classification required by the probe.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Effect {
    /// No external side effect.
    ReadOnly,
    /// Mutates durable orchestration state, such as consuming inbox entries.
    StateMutation,
    /// May write files.
    Filesystem,
    /// May invoke or control a process.
    Process,
    /// May transmit data.
    Network,
    /// May start or coordinate work elsewhere.
    Delegation,
}

/// One classified tool in effective launch order.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Capability {
    /// Exact tool identifier.
    pub name: String,
    /// Side-effect classification required by the probe.
    pub effect: Effect,
}

/// A source is either probed (with the observed, possibly empty, list),
/// proven absent by enumeration or isolation evidence, or not enumerated.
/// `Empty` means the probe completed and confirmed the source exposes no
/// capability; a source that could not be enumerated is `NotEnumerated`
/// and can never admit a session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum SurfaceState {
    /// The probe ran and observed no capability from this source.
    Empty,
    /// The probe observed these capabilities, in effective launch order.
    Probed(Vec<Capability>),
    /// The probe could not prove the effective capability list of this
    /// source. Diagnostic only: a record carrying this state never admits
    /// a session.
    NotEnumerated,
}

/// Exactly one state per bridge-observable source. A missing or extra key
/// (including `Governed`) is a deserialization failure.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(
    try_from = "std::collections::BTreeMap<Source, SurfaceState>",
    into = "std::collections::BTreeMap<Source, SurfaceState>"
)]
pub struct Surface(std::collections::BTreeMap<Source, SurfaceState>);

impl Surface {
    /// The state recorded for `source`, if any.
    pub fn get(&self, source: Source) -> Option<&SurfaceState> {
        self.0.get(&source)
    }

    /// Every bridge-observable source must be present exactly once.
    pub fn complete(&self) -> bool {
        self.0.len() == Source::BRIDGE.len()
    }

    /// Every source carries a complete enumeration (`Probed` or `Empty`).
    /// `NotEnumerated` fails closed even when the record is otherwise intact.
    pub fn enumerable(&self) -> bool {
        self.complete()
            && self
                .0
                .values()
                .all(|state| !matches!(state, SurfaceState::NotEnumerated))
    }

    /// Iterate the recorded sources in order.
    pub fn iter(&self) -> impl Iterator<Item = (&Source, &SurfaceState)> {
        self.0.iter()
    }

    /// Consume the surface into its map, for tests that build variants.
    pub fn into_map(self) -> std::collections::BTreeMap<Source, SurfaceState> {
        self.0
    }
}

impl TryFrom<std::collections::BTreeMap<Source, SurfaceState>> for Surface {
    type Error = &'static str;

    fn try_from(
        map: std::collections::BTreeMap<Source, SurfaceState>,
    ) -> Result<Self, Self::Error> {
        if map.len() != Source::BRIDGE.len() || map.contains_key(&Source::Governed) {
            return Err("surface must carry exactly the five bridge-observable sources");
        }
        Ok(Self(map))
    }
}

impl From<Surface> for std::collections::BTreeMap<Source, SurfaceState> {
    fn from(surface: Surface) -> Self {
        surface.0
    }
}

/// Network observations recorded by the acceptance runner. The record digest
/// binds these values but cannot establish who made the observations.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NetworkEvidence {
    /// Canonical SHA-256 digest of the loopback model shim's forwarding rules.
    pub rules_digest: String,
    /// Canonical SHA-256 digest of the process-tree sampler configuration.
    pub config_digest: String,
    /// Configured interval between endpoint samples in milliseconds.
    pub interval_ms: u64,
    /// The sampling limitation stated in [`NETWORK_LIMITATIONS`].
    pub limitations: String,
    /// Model requests forwarded through the approved shim.
    pub requests: u64,
    /// Completed endpoint samples for the bridge process tree.
    pub samples: u64,
}

/// A content-bound record. Integrity alone never authorizes a session.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProbeRecord {
    /// Stable ACP harness id, independent of filesystem encoding.
    pub bridge_id: String,
    /// Exact package release supplied to the launcher.
    pub bridge_version: String,
    /// Canonical digest of the complete launch manifest.
    pub artifact_digest: String,
    /// Canonical digest of the ordered effective capability manifest.
    pub tool_surface_digest: String,
    /// The observed surface per source. The digest above is recomputed from
    /// this by the runtime; the bridge-written digest field is never trusted.
    pub surface: Surface,
    /// Required observations of model routing and process-tree endpoints.
    pub network: NetworkEvidence,
    /// Acceptance controls that produced the observation.
    pub probe_suite_version: String,
    /// Only a real acceptance pass is eligible.
    pub result: String,
    /// Content-addressed event file relative to the bridge directory.
    pub events_path: String,
    /// Canonical digest of the immutable event stream.
    pub events_digest: String,
    /// Canonical digest of every record field except this one.
    pub evidence_digest: String,
}

/// Read only the selected pin. Missing, malformed or unverifiable evidence
/// fails closed. The caller must independently resolve and compare both
/// launch digests before starting a brain session.
pub trait ReadinessEvidence {
    /// Verify record and event integrity, suite, outcome and exact identity.
    fn read(&self, bridge_id: &str, bridge_version: &str) -> Result<ProbeRecord, ReadinessReason>;
}

/// Numeric releases are the only supported preset version and file stem.
pub(crate) fn release(value: &str) -> Option<[u64; 3]> {
    let mut parts = value.split('.');
    let mut numbers = [0; 3];
    for number in &mut numbers {
        let part = parts.next()?;
        if !part.bytes().all(|b| b.is_ascii_digit()) || (part.len() > 1 && part.starts_with('0')) {
            return None;
        }
        *number = part.parse().ok()?;
    }
    parts.next().is_none().then_some(numbers)
}
