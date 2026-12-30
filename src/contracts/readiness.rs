// Copyright (c) 2026 octog Authors.
// SPDX-License-Identifier: Apache-2.0

//! Read-only contract for RFC 0057 brain confinement evidence.

use super::harness::ReadinessReason;

/// Invalidate prior evidence whenever the acceptance controls or prompts change.
/// v5: `empty` for `mcp` / `plugin` requires bound isolation evidence (#116).
/// v6: the record binds `network` observations of model routing and
/// process-tree endpoints (D-T2).
/// v7: both of the above; a v5 or v6 record is refused.
/// v8: the record binds the largest observed gap between endpoint samples,
/// bounded by [`MAX_SAMPLE_GAP_MULTIPLIER`]; a v7 record is refused.
pub const PROBE_SUITE_VERSION: &str = "p23-d-t2-v8";

/// Required disclosure for a sampled process-tree network observation.
pub const NETWORK_LIMITATIONS: &str =
    "Observation only. Connections shorter than the sampling interval may be missed.";

/// Largest tolerated ratio between the observed maximum gap and the
/// configured `interval_ms`. The acceptance sampler is killed 30 s after it
/// is told to stop, and only an observer that exited on its own publishes a
/// summary, so a published gap cannot exceed the observer lifetime (about
/// 300 intervals at the 100 ms cadence). The bound refuses a summary from an
/// observer that outlived its deadline or was restarted.
pub const MAX_SAMPLE_GAP_MULTIPLIER: u64 = 300;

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
    /// Largest observed interval between two endpoint samples in
    /// milliseconds. Bounded by [`MAX_SAMPLE_GAP_MULTIPLIER`] times
    /// `interval_ms` so two samples an unbounded time apart cannot pass.
    pub max_gap_ms: u64,
    /// The sampling limitation stated in [`NETWORK_LIMITATIONS`].
    pub limitations: String,
    /// Model requests forwarded through the approved shim.
    pub requests: u64,
    /// Completed endpoint samples for the bridge process tree.
    pub samples: u64,
}

/// The sources whose emptiness a launch can prove by isolation rather than
/// by enumeration. The runtime owns the launch environment of these two
/// sources; `Native`, `Lazy` and `Delegation` are the bridge's own and stay
/// fail-closed until a bridge-side enumeration exists.
pub const ISOLATABLE: [Source; 2] = [Source::Mcp, Source::Plugin];

impl Surface {
    /// The sources recorded `Empty` whose isolation proof the admission must
    /// be able to re-verify. A record that names none of them needs no
    /// isolation evidence; one that names any of them needs exactly those.
    pub fn isolation_claimed(&self) -> Vec<Source> {
        ISOLATABLE
            .iter()
            .copied()
            .filter(|source| self.get(*source) == Some(&SurfaceState::Empty))
            .collect()
    }
}

/// What an acceptance run observed, and what the launch guarantees, to prove
/// one source empty under the octog isolated profile (RFC 0057 step 2: an
/// isolation proof that covers every location the bridge reads, not a file
/// that is empty). The record keeps the two kinds apart so it never claims
/// to have observed a location it merely knows cannot exist.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SourceIsolation {
    /// Every discovery location that carried a sentinel and was observed
    /// ignored in the run, spelled as the bridge resolves it
    /// (`<root>:<path>[#<key>]`).
    pub planted: Vec<String>,
    /// Every discovery location that cannot carry anything in an octog
    /// launch, each bound to the precondition that makes it so. Admission
    /// accepts an entry only for a location the pinned profile guarantees by
    /// construction; a location the launch merely inspects is not one.
    pub by_construction: Vec<String>,
    /// What the run observed for each planted location. One fixed vocabulary
    /// so a record cannot narrate its way to `Empty`.
    pub observation: IsolationObservation,
}

/// What the acceptance run observed for a source. Exactly one of these
/// supports an `Empty` record, and which one depends on the coverage shape:
/// `Ignored` needs a planted location, `construction_only` needs none.
#[derive(Debug, Clone, Copy, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum IsolationObservation {
    /// No sentinel process started, no sentinel tool was exposed and no
    /// startup error referenced a sentinel; the sentinel markers are intact.
    /// Valid only for a source with at least one planted location.
    Ignored,
    /// The source has nothing to plant: every location is covered by
    /// construction, so the run only started the session and completed the
    /// turn. It states that no observation was made rather than reusing
    /// `Ignored` for an empty one. Valid only for a source whose `planted`
    /// list is empty and whose `by_construction` list is not.
    ConstructionOnly,
    /// The run did not complete; diagnostic only.
    NotRun,
}

/// Per-source isolation evidence bound into the record.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(try_from = "std::collections::BTreeMap<Source, SourceIsolation>")]
pub struct SurfaceEvidence(std::collections::BTreeMap<Source, SourceIsolation>);

impl TryFrom<std::collections::BTreeMap<Source, SourceIsolation>> for SurfaceEvidence {
    type Error = &'static str;

    fn try_from(
        map: std::collections::BTreeMap<Source, SourceIsolation>,
    ) -> Result<Self, Self::Error> {
        if map.keys().any(|source| !ISOLATABLE.contains(source)) {
            return Err("isolation evidence may only name mcp and plugin");
        }
        Ok(Self(map))
    }
}

impl SurfaceEvidence {
    /// The evidence recorded for `source`, if any.
    pub fn get(&self, source: Source) -> Option<&SourceIsolation> {
        self.0.get(&source)
    }

    /// This evidence with `source` replaced by `isolation`.
    pub fn with(&self, source: Source, isolation: SourceIsolation) -> Self {
        let mut map = self.0.clone();
        map.insert(source, isolation);
        Self(map)
    }

    /// Every claimed source has evidence whose observation matches its
    /// coverage shape and whose coverage (`planted` together with
    /// `by_construction`) is non-empty and has no repeated location across
    /// either list, so "nothing covered" or "one location counted twice"
    /// cannot pass as a proof. `Ignored` needs at least one planted
    /// location (an observation of nothing is not an observation);
    /// `ConstructionOnly` needs none and at least one construction-guaranteed
    /// one (codex `mcp`: nothing to plant, everything by construction).
    /// Whether the lists name the right locations is the caller's check
    /// against the bridge profile; this method never infers emptiness from
    /// absence.
    pub fn proves(&self, claimed: &[Source]) -> bool {
        claimed.iter().all(|source| {
            self.get(*source).is_some_and(|evidence| {
                let shape_holds = match evidence.observation {
                    IsolationObservation::Ignored => !evidence.planted.is_empty(),
                    IsolationObservation::ConstructionOnly => {
                        evidence.planted.is_empty() && !evidence.by_construction.is_empty()
                    }
                    IsolationObservation::NotRun => false,
                };
                shape_holds
                    && unique(&evidence.planted)
                    && unique(&evidence.by_construction)
                    && evidence
                        .planted
                        .iter()
                        .all(|location| !evidence.by_construction.contains(location))
            })
        })
    }
}

fn unique(locations: &[String]) -> bool {
    locations
        .iter()
        .collect::<std::collections::BTreeSet<_>>()
        .len()
        == locations.len()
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
    /// Isolation evidence for every source recorded `Empty` by proof rather
    /// than enumeration. Absent when no source claims an isolation proof.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub surface_evidence: Option<SurfaceEvidence>,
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

/// Version of the `_meta` extension a bridge must answer for octog to admit
/// a brain session (octog/octog#115). A bridge that answers another version
/// is treated as answering nothing.
pub const CAPABILITY_MANIFEST_VERSION: &str = "1";

/// The `_meta` key under which a bridge returns its effective capability
/// manifest on the `session/set_mode` response (octog sends the launch digest
/// under the same key on both the `session/new` and the `session/set_mode`
/// request). The namespace is octog's own so the extension never collides
/// with a bridge-vendor key such as `claudeCode`.
pub const CAPABILITY_MANIFEST_KEY: &str = "octog";

/// One source in a bridge's effective capability manifest. `Complete` is the
/// full effective list for the current session, attributed to this source
/// only; `Incomplete` means the bridge could not enumerate the source and
/// must never be replaced by an empty list.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum ManifestState {
    /// The complete effective list, in launch order.
    Complete(Vec<Capability>),
    /// The source could not be enumerated for this session.
    Incomplete,
}

/// The effective capability manifest a bridge returns for one session.
///
/// The manifest is bound to the exact launch octog performed — the
/// `session/new` request plus the mode it set right after: the bridge echoes
/// `launch_digest`, which octog recomputes from what it actually sent, so a
/// manifest describing another cwd, settings tier, MCP mount set or mode is
/// refused. The identity fields must equal the pinned bridge and the artifact
/// octog resolved independently. The manifest is consumed only from the
/// `session/set_mode` response, i.e. the surface in effect after the mode; an
/// answer on `session/new` alone describes the pre-mode surface and is not
/// consumed.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(deny_unknown_fields)]
pub struct CapabilityManifest {
    /// Value of [`CAPABILITY_MANIFEST_VERSION`].
    pub version: String,
    /// Stable ACP harness id, as in the probe record.
    pub bridge_id: String,
    /// Exact bridge package release, as in the probe record.
    pub bridge_version: String,
    /// Artifact digest octog computed for the bundle it launched.
    pub artifact_digest: String,
    /// Echo of the launch digest octog sent on `session/new` and
    /// `session/set_mode`.
    pub launch_digest: String,
    /// Every bridge-observable source, exactly once.
    pub sources: std::collections::BTreeMap<Source, ManifestState>,
}

impl CapabilityManifest {
    /// Whether a deserialized manifest answers the contract: the right
    /// version and every bridge-observable source exactly once. A wrong
    /// version, a missing source or a `Governed` entry means the bridge did
    /// not answer, whatever else the value says.
    pub fn is_admissible(&self) -> bool {
        self.version == CAPABILITY_MANIFEST_VERSION
            && self.sources.len() == Source::BRIDGE.len()
            && !self.sources.contains_key(&Source::Governed)
    }

    /// Convert into the recorded surface shape. `Incomplete` becomes
    /// `NotEnumerated` so it fails closed at exactly the same place. `None`
    /// when the manifest is not admissible (see [`is_admissible`]).
    ///
    /// [`is_admissible`]: Self::is_admissible
    pub fn surface(&self) -> Option<Surface> {
        let states: std::collections::BTreeMap<Source, SurfaceState> = self
            .sources
            .iter()
            .map(|(source, state)| {
                (
                    *source,
                    match state {
                        ManifestState::Complete(tools) => {
                            if tools.is_empty() {
                                SurfaceState::Empty
                            } else {
                                SurfaceState::Probed(tools.clone())
                            }
                        }
                        ManifestState::Incomplete => SurfaceState::NotEnumerated,
                    },
                )
            })
            .collect();
        Surface::try_from(states).ok()
    }

    /// Admit the manifest for the given identity and launch digest. Every
    /// mismatch is `AttestationFailed`; the caller decides what that means
    /// for the session.
    pub fn verify(
        &self,
        bridge_id: &str,
        bridge_version: &str,
        artifact_digest: &str,
        launch_digest: &str,
    ) -> Result<(), ReadinessReason> {
        if self.bridge_id != bridge_id
            || self.bridge_version != bridge_version
            || self.artifact_digest != artifact_digest
            || self.launch_digest != launch_digest
        {
            return Err(ReadinessReason::AttestationFailed);
        }
        Ok(())
    }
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
