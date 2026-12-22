//! The compatibility domain model shared by every crate in the workspace.

use std::fmt;

use serde::{Deserialize, Serialize};

/// A Stellar protocol version number (e.g. `28`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct ProtocolVersion(pub u32);

impl fmt::Display for ProtocolVersion {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

impl From<u32> for ProtocolVersion {
    fn from(value: u32) -> Self {
        ProtocolVersion(value)
    }
}

/// A compatibility surface a project can be checked against.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Surface {
    Xdr,
    Rpc,
    Soroban,
}

impl fmt::Display for Surface {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Surface::Xdr => "xdr",
            Surface::Rpc => "rpc",
            Surface::Soroban => "soroban",
        };
        f.write_str(name)
    }
}

impl std::str::FromStr for Surface {
    type Err = String;

    /// Parses the lowercase name that [`Surface`]'s `Display` writes.
    ///
    /// Matching is exact: other casing, surrounding whitespace and the empty
    /// string are rejected.
    ///
    /// # Errors
    ///
    /// Returns a message naming the rejected input and the accepted values.
    ///
    /// # Examples
    ///
    /// ```
    /// use std::str::FromStr;
    ///
    /// use canary_core::Surface;
    ///
    /// assert_eq!(Surface::from_str("xdr"), Ok(Surface::Xdr));
    /// assert_eq!("soroban".parse(), Ok(Surface::Soroban));
    ///
    /// assert_eq!(
    ///     Surface::from_str("XDR"),
    ///     Err("unknown surface \"XDR\": expected 'xdr', 'rpc', or 'soroban'".to_string())
    /// );
    /// ```
    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "xdr" => Ok(Surface::Xdr),
            "rpc" => Ok(Surface::Rpc),
            "soroban" => Ok(Surface::Soroban),
            other => Err(format!(
                "unknown surface {other:?}: expected 'xdr', 'rpc', or 'soroban'"
            )),
        }
    }
}

/// The outcome of running a single compatibility test.
///
/// `Fail` means the compatibility assertion ran and failed; `Error` means
/// the test could not be executed correctly (e.g. a network timeout). Do
/// not conflate the two: a `Fail` is real, reproducible evidence about
/// compatibility, while an `Error` says nothing about compatibility at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Pass,
    Warning,
    Fail,
    Skipped,
    Error,
}

impl fmt::Display for Status {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            Status::Pass => "pass",
            Status::Warning => "warning",
            Status::Fail => "fail",
            Status::Skipped => "skipped",
            Status::Error => "error",
        };
        f.write_str(name)
    }
}

/// Where a [`CompatibilityResult`] came from.
///
/// A cached result is a recording of an earlier run, not an observation made
/// now. Reports carry this so a reader can tell the two apart.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ResultSource {
    /// The fixture was executed during this run.
    Live,
    /// The result was replayed from the local result cache.
    Cache,
    /// Not recorded: the result was read from a report written by a version
    /// that did not record its source. This is not a claim that it was live.
    #[default]
    Unknown,
}

impl ResultSource {
    /// The lowercase name used in the JSON report: `live`, `cache` or
    /// `unknown`.
    pub fn as_str(self) -> &'static str {
        match self {
            ResultSource::Live => "live",
            ResultSource::Cache => "cache",
            ResultSource::Unknown => "unknown",
        }
    }
}

impl fmt::Display for ResultSource {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// The normalized result of a single compatibility test, produced by every
/// surface runner and consumed by every reporter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct CompatibilityResult {
    /// Identifies the check. The surface runners set it to the fixture id.
    pub test_id: String,
    /// The protocol version the check was run for.
    pub protocol: ProtocolVersion,
    /// The compatibility surface the check exercised.
    pub surface: Surface,
    /// The outcome of the check.
    pub status: Status,
    /// A short human-readable description of the outcome.
    pub summary: String,
    /// Further diagnostics, such as an error message, when there are any.
    pub details: Option<String>,
    /// How long the check took, in milliseconds.
    pub duration_ms: u64,
    /// The [`FixtureMetadata::id`] of the fixture that was run, or `None` for
    /// a result not tied to a fixture.
    pub fixture_id: Option<String>,
    /// Whether this result was executed now or replayed from the cache.
    /// Runners set [`ResultSource::Live`]; the result cache sets
    /// [`ResultSource::Cache`] when it serves an entry.
    #[serde(default)]
    pub source: ResultSource,
}

impl CompatibilityResult {
    /// Whether this single result should fail a run: `true` for
    /// [`Status::Fail`] and [`Status::Error`], `false` otherwise.
    ///
    /// This is public API for external consumers of `canary-core` that
    /// inspect individual results. The CLI does not call it: its run-level
    /// decision uses `canary_runner::ResultSummary::has_required_failure`,
    /// which applies the same `Fail`/`Error` rule to summary counts. Keep
    /// the two in sync if either rule changes.
    ///
    /// ```
    /// use canary_core::{CompatibilityResult, ProtocolVersion, Status, Surface};
    ///
    /// let result = CompatibilityResult {
    ///     test_id: "t1".into(),
    ///     protocol: ProtocolVersion(28),
    ///     surface: Surface::Xdr,
    ///     status: Status::Error,
    ///     summary: "rpc timeout".into(),
    ///     details: None,
    ///     duration_ms: 1,
    ///     fixture_id: None,
    ///     source: canary_core::ResultSource::Live,
    /// };
    /// assert!(result.is_required_failure());
    /// ```
    pub fn is_required_failure(&self) -> bool {
        matches!(self.status, Status::Fail | Status::Error)
    }
}

/// How a project was classified by [project detection](crate::ProjectContext).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ProjectType {
    Soroban,
    RpcConsumer,
    StellarSdk,
    GenericStellar,
    Unknown,
}

impl fmt::Display for ProjectType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let name = match self {
            ProjectType::Soroban => "soroban",
            ProjectType::RpcConsumer => "rpc-consumer",
            ProjectType::StellarSdk => "stellar-sdk",
            ProjectType::GenericStellar => "generic-stellar",
            ProjectType::Unknown => "unknown",
        };
        f.write_str(name)
    }
}

/// A declared or detected capability of the project under test.
///
/// Used by the runner's fixture planner (see `canary-runner`'s scheduler) to
/// decide whether a fixture that requires a capability is applicable.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Capability {
    SorobanContract,
    RpcClient,
    StellarSdkDependency,
    WasmArtifact,
    RawLedgerAccess,
}

impl Capability {
    /// Alias for [`Capability::StellarSdkDependency`] representing Python SDK detection.
    #[allow(non_upper_case_globals)]
    pub const PythonSdk: Capability = Capability::StellarSdkDependency;
    /// Constant alias for Python SDK capability.
    pub const PYTHON_SDK: Capability = Capability::StellarSdkDependency;

    /// Every capability variant the engine can declare, in declaration order.
    ///
    /// This is the engine side of the capability vocabulary shared with the
    /// fixture validator: the canonical vector in `tests/fixtures/
    /// capabilities.json` must name exactly these variants (kebab-case, as
    /// serialized by [`Capability`]'s `serde` representation), and the
    /// `capability_parity` integration test fails when either side grows a
    /// tag the other lacks. Keep this list in step with `CAPABILITIES` in
    /// ProtocolCanary-Fixtures' `tools/validate/validate.py` and with the
    /// `required_capabilities` enum in its `schemas/fixture-v1.schema.json`
    /// (CF-07 section 9).
    pub fn all() -> &'static [Capability] {
        &[
            Capability::SorobanContract,
            Capability::RpcClient,
            Capability::StellarSdkDependency,
            Capability::WasmArtifact,
            Capability::RawLedgerAccess,
        ]
    }
}

/// Everything the pipeline knows about the project being checked.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectContext {
    /// The project root directory that was inspected.
    pub root: std::path::PathBuf,
    /// The display name: the final component of `root`, or `"project"` when
    /// `root` has none.
    pub name: String,
    /// The detected project type, or the one set explicitly in
    /// `.stellar-canary.toml`.
    pub project_type: ProjectType,
    /// The capabilities available to fixtures; see
    /// [`ProjectContext::has_capability`].
    pub capabilities: Vec<Capability>,
}

impl ProjectContext {
    /// Whether this project declares `capability` in its capability list.
    ///
    /// The check is an exact match on [`Capability`] against the stored
    /// [`ProjectContext::capabilities`] (the same equality used by
    /// `Vec::contains`); it does not infer capabilities from the project type,
    /// name or dependencies, and aliases such as
    /// [`Capability::PythonSdk`] compare equal to the variant they alias.
    /// Nothing is detected, mutated or loaded here, so the method cannot
    /// fail or panic: an empty list, or a capability that was not detected,
    /// simply yields `false`.
    ///
    /// Fixture planning uses this to apply a fixture's `required_capabilities`
    /// (see `canary_runner::build_plan`): a fixture requiring an undeclared
    /// capability is skipped rather than run. Callers reporting why a fixture
    /// was skipped can use it for the same purpose.
    ///
    /// # Examples
    ///
    /// ```
    /// use canary_core::{Capability, ProjectContext, ProjectType};
    ///
    /// let project = ProjectContext {
    ///     root: ".".into(),
    ///     name: "example".into(),
    ///     project_type: ProjectType::Soroban,
    ///     capabilities: vec![Capability::SorobanContract],
    /// };
    ///
    /// assert!(project.has_capability(&Capability::SorobanContract));
    /// assert!(!project.has_capability(&Capability::RpcClient));
    /// ```
    pub fn has_capability(&self, capability: &Capability) -> bool {
        self.capabilities.contains(capability)
    }
}

/// Which Stellar network a live check targets.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum NetworkName {
    Testnet,
    Mainnet,
    Futurenet,
    Custom(String),
}

impl fmt::Display for NetworkName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            NetworkName::Testnet => f.write_str("testnet"),
            NetworkName::Mainnet => f.write_str("mainnet"),
            NetworkName::Futurenet => f.write_str("futurenet"),
            NetworkName::Custom(name) => f.write_str(name),
        }
    }
}

/// The network a live (RPC/Soroban) check runs against.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct NetworkContext {
    /// The network being targeted.
    pub name: NetworkName,
    /// The Stellar RPC endpoint. Empty when the run makes no live checks.
    pub rpc_url: String,
    /// The network passphrase. Empty when the run makes no live checks.
    pub passphrase: String,
    /// The protocol version the endpoint reported, or `None` when it was not
    /// queried or did not answer. This can differ from the target protocol.
    pub observed_protocol: Option<ProtocolVersion>,
}

/// Git repository metadata for a run, when the project is a Git checkout.
///
/// Fields are `None` rather than an error when Git metadata is genuinely
/// unavailable (not a repository, no commits yet, etc.) — normal CLI usage
/// outside of Git must not fail a compatibility run.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitContext {
    /// The full hash of the `HEAD` commit.
    pub commit: Option<String>,
    /// The current branch name; also `None` when `HEAD` is detached.
    pub branch: Option<String>,
    /// Whether `git status` lists any change, untracked files included.
    /// `canary-git` reports `Some(false)`, not `None`, outside a repository, so
    /// read this together with `commit`.
    pub is_dirty: Option<bool>,
}

/// User-controlled knobs for a single run, populated from CLI flags and
/// configuration file defaults (CLI flags win).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct RunOptions {
    /// Include skip reasons in reports and log each RPC attempt to stderr.
    pub verbose: bool,
    /// Shorten terminal output to a single status line.
    pub quiet: bool,
    /// Maximum number of RPC and Soroban fixtures in flight at once. The
    /// runner treats `0` as `1`. Defaults to `4`.
    pub max_concurrency: u32,
    /// Timeout for each RPC request, in seconds. Defaults to `10`.
    pub rpc_timeout: u64,
    /// Maximum retries after a failed RPC attempt: `0` disables retries
    /// (one attempt is always made, and the first network error fails the
    /// call). Defaults to the CLI flag's default of `3`. The serde default
    /// keeps payloads written before this field existed deserializing to
    /// that documented value.
    #[serde(default = "default_rpc_max_retries")]
    pub rpc_max_retries: u32,
    /// Base delay between RPC retry attempts, in milliseconds (exponential
    /// backoff: the wait after attempt *n* is `base_delay * 2^(n-1)`).
    #[serde(default = "default_rpc_retry_delay_ms")]
    pub rpc_retry_delay_ms: u64,
}

fn default_rpc_max_retries() -> u32 {
    3
}

fn default_rpc_retry_delay_ms() -> u64 {
    500
}

impl Default for RunOptions {
    fn default() -> Self {
        RunOptions {
            verbose: false,
            quiet: false,
            max_concurrency: 4,
            rpc_timeout: 10,
            rpc_max_retries: default_rpc_max_retries(),
            rpc_retry_delay_ms: default_rpc_retry_delay_ms(),
        }
    }
}

/// Metadata describing one fixture, independent of its surface-specific
/// input/expectation payload (which lives in the surface crate that
/// interprets it, e.g. `canary-xdr::XdrFixture`).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixtureMetadata {
    /// The unique fixture id, for example `p28-xdr-cap83-001`.
    pub id: String,
    /// The protocol version the fixture applies to, matched exactly against
    /// the target protocol of a run.
    pub protocol: ProtocolVersion,
    /// The compatibility surface that runs the fixture.
    pub surface: Surface,
    /// A free-text grouping label, for example `cap-83`.
    pub category: String,
    /// A human-readable description of what the fixture checks.
    pub description: String,
    /// The upstream source the fixture is derived from, for example
    /// `CAP-0083`.
    pub source_reference: Option<String>,
    /// Capabilities the project must have for the fixture to run; it is
    /// skipped when any is missing. Empty means it applies to every project.
    pub required_capabilities: Vec<Capability>,
    /// SHA-256 (lowercase hex) of everything that defines this fixture's
    /// behavior: the fixture file's bytes and the bytes of any `input_file`
    /// and `expected_file` it references. Empty when the metadata was built
    /// in memory rather than loaded from disk. It is part of the result
    /// cache key, so editing a fixture or its payload cannot reuse a result.
    #[serde(default)]
    pub content_digest: String,
}

/// An in-memory collection of loaded, validated fixture metadata.
///
/// This holds metadata only; the surface-specific fixture body is loaded
/// separately by the runner that needs it, keyed by [`FixtureMetadata::id`].
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct FixtureStore {
    fixtures: Vec<FixtureMetadata>,
}

impl FixtureStore {
    /// Builds a store from metadata that has already been loaded and
    /// validated.
    ///
    /// Entries are kept in the given order and are not validated,
    /// deduplicated, or sorted here. Callers loading fixtures from disk
    /// should run `canary_fixtures::validate` first, so duplicate ids and
    /// unsafe file references are rejected before a plan is built. An empty
    /// vector is accepted and produces an empty store (see
    /// [`FixtureStore::is_empty`]); construction neither fails nor panics.
    ///
    /// # Examples
    ///
    /// ```
    /// use canary_core::{FixtureMetadata, FixtureStore, ProtocolVersion, Surface};
    ///
    /// let fixture = FixtureMetadata {
    ///     id: "p28-xdr-cap83-001".into(),
    ///     protocol: ProtocolVersion(28),
    ///     surface: Surface::Xdr,
    ///     category: "cap-83".into(),
    ///     description: "StellarValue roundtrip".into(),
    ///     source_reference: Some("CAP-0083".into()),
    ///     required_capabilities: vec![],
    ///     content_digest: String::new(),
    /// };
    /// let store = FixtureStore::new(vec![fixture]);
    /// assert_eq!(store.len(), 1);
    /// ```
    pub fn new(fixtures: Vec<FixtureMetadata>) -> Self {
        FixtureStore { fixtures }
    }

    /// Borrows every [`FixtureMetadata`] entry in insertion order, with no
    /// filtering.
    ///
    /// Unlike [`FixtureStore::for_protocol`] and
    /// [`FixtureStore::for_surface`], this returns all entries regardless of
    /// their protocol or compatibility surface. The returned slice borrows
    /// from the store, so it stays valid only while the store does; entries
    /// are not copied. An empty store yields an empty slice, never `None`.
    ///
    /// # Examples
    ///
    /// ```
    /// use canary_core::{FixtureMetadata, FixtureStore, ProtocolVersion, Surface};
    ///
    /// let fixture = FixtureMetadata {
    ///     id: "p28-xdr-cap83-001".into(),
    ///     protocol: ProtocolVersion(28),
    ///     surface: Surface::Xdr,
    ///     category: "cap-83".into(),
    ///     description: "StellarValue roundtrip".into(),
    ///     source_reference: None,
    ///     required_capabilities: vec![],
    ///     content_digest: String::new(),
    /// };
    /// let store = FixtureStore::new(vec![fixture]);
    /// assert_eq!(store.all().len(), 1);
    /// assert_eq!(store.all()[0].id, "p28-xdr-cap83-001");
    /// assert!(FixtureStore::default().all().is_empty());
    /// ```
    pub fn all(&self) -> &[FixtureMetadata] {
        &self.fixtures
    }

    /// Returns the number of fixture metadata entries in the store.
    ///
    /// This counts all entries regardless of protocol or compatibility
    /// surface. Use [`FixtureStore::is_empty`] when only checking whether
    /// any fixtures are present.
    pub fn len(&self) -> usize {
        self.fixtures.len()
    }

    /// Returns `true` when the store holds no fixtures.
    ///
    /// Equivalent to `self.len() == 0`. An empty store means loading and
    /// validation produced nothing for any protocol or surface, so a run
    /// planned from it executes no checks — a configuration error (exit 2)
    /// unless `--allow-empty` is given.
    ///
    /// # Examples
    ///
    /// ```
    /// use canary_core::FixtureStore;
    ///
    /// let store = FixtureStore::default();
    /// assert!(store.is_empty());
    /// assert_eq!(store.len(), 0);
    /// ```
    pub fn is_empty(&self) -> bool {
        self.fixtures.is_empty()
    }

    /// Currently unused outside this crate's tests.
    pub fn by_id(&self, id: &str) -> Option<&FixtureMetadata> {
        self.fixtures.iter().find(|f| f.id == id)
    }

    /// Currently unused outside this crate's tests.
    pub fn for_surface(&self, surface: Surface) -> impl Iterator<Item = &FixtureMetadata> {
        self.fixtures.iter().filter(move |f| f.surface == surface)
    }

    /// Iterates over the fixtures that declare `protocol`.
    ///
    /// The comparison is an exact match against each fixture's `protocol`
    /// metadata: no compatibility range is applied, so a store holding only
    /// protocol 27 fixtures yields an empty iterator — never an error — when
    /// asked for `ProtocolVersion(28)`, and a fixture's position in the
    /// store is preserved. `canary-cli`'s `fixtures` command uses this to
    /// list one target protocol's fixture ids grouped by surface.
    ///
    /// # Examples
    ///
    /// ```
    /// use canary_core::{FixtureMetadata, FixtureStore, ProtocolVersion, Surface};
    ///
    /// let fixture = |protocol| FixtureMetadata {
    ///     id: "p28-xdr-001".into(),
    ///     protocol: ProtocolVersion(protocol),
    ///     surface: Surface::Xdr,
    ///     category: "cap-83".into(),
    ///     description: "roundtrip".into(),
    ///     source_reference: None,
    ///     required_capabilities: vec![],
    ///     content_digest: String::new(),
    /// };
    /// let store = FixtureStore::new(vec![fixture(27), fixture(28)]);
    ///
    /// assert_eq!(store.for_protocol(ProtocolVersion(28)).count(), 1);
    /// assert_eq!(store.for_protocol(ProtocolVersion(29)).count(), 0);
    /// ```
    pub fn for_protocol(
        &self,
        protocol: ProtocolVersion,
    ) -> impl Iterator<Item = &FixtureMetadata> {
        self.fixtures.iter().filter(move |f| f.protocol == protocol)
    }
}

/// The set of fixtures known for a given protocol version.
///
/// **Currently unused:** nothing constructs a `ProtocolPack`. Which fixtures
/// apply to a run is decided per fixture by `canary_runner::build_plan`,
/// which compares each fixture's `protocol` metadata against the run's
/// target protocol, so adding a protocol version means adding fixtures that
/// declare it (see `CONTRIBUTING.md`, "Adding a new protocol pack").
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProtocolPack {
    /// The protocol version the pack covers.
    pub version: ProtocolVersion,
    /// Metadata for the fixtures in the pack.
    pub fixtures: Vec<FixtureMetadata>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn surface_parsing_accepts_only_exact_lowercase_names() {
        for surface in [Surface::Xdr, Surface::Rpc, Surface::Soroban] {
            assert_eq!(surface.to_string().parse(), Ok(surface));
        }
        for input in ["", "XDR", " rpc", "soroban ", "horizon"] {
            assert_eq!(
                input.parse::<Surface>(),
                Err(format!(
                    "unknown surface {input:?}: expected 'xdr', 'rpc', or 'soroban'"
                ))
            );
        }
    }

    #[test]
    fn protocol_version_displays_as_its_number() {
        assert_eq!(ProtocolVersion(28).to_string(), "28");
    }

    #[test]
    fn protocol_versions_order_numerically() {
        assert!(ProtocolVersion(27) < ProtocolVersion(28));
    }

    #[test]
    fn statuses_display_as_their_reporter_names() {
        assert_eq!(Status::Pass.to_string(), "pass");
        assert_eq!(Status::Warning.to_string(), "warning");
        assert_eq!(Status::Fail.to_string(), "fail");
        assert_eq!(Status::Skipped.to_string(), "skipped");
        assert_eq!(Status::Error.to_string(), "error");
    }

    #[test]
    fn fixture_store_filters_by_surface_and_protocol() {
        let store = FixtureStore::new(vec![
            FixtureMetadata {
                id: "p28-xdr-cap83-001".into(),
                protocol: ProtocolVersion(28),
                surface: Surface::Xdr,
                category: "cap-83".into(),
                description: "StellarValue roundtrip".into(),
                source_reference: Some("CAP-0083".into()),
                required_capabilities: vec![],
                content_digest: String::new(),
            },
            FixtureMetadata {
                id: "p27-rpc-001".into(),
                protocol: ProtocolVersion(27),
                surface: Surface::Rpc,
                category: "network".into(),
                description: "network identity".into(),
                source_reference: None,
                required_capabilities: vec![],
                content_digest: String::new(),
            },
        ]);

        assert_eq!(store.len(), 2);
        assert_eq!(store.for_surface(Surface::Xdr).count(), 1);
        assert_eq!(store.for_protocol(ProtocolVersion(28)).count(), 1);
        assert!(store.by_id("p28-xdr-cap83-001").is_some());
        assert!(store.by_id("missing").is_none());
    }

    #[test]
    fn compatibility_result_distinguishes_fail_from_error() {
        let fail = CompatibilityResult {
            test_id: "t1".into(),
            protocol: ProtocolVersion(28),
            surface: Surface::Xdr,
            status: Status::Fail,
            summary: "decode mismatch".into(),
            details: None,
            duration_ms: 1,
            fixture_id: Some("p28-xdr-cap83-001".into()),
            source: crate::model::ResultSource::Live,
        };
        let error = CompatibilityResult {
            status: Status::Error,
            ..fail.clone()
        };
        assert!(fail.is_required_failure());
        assert!(error.is_required_failure());
        assert_ne!(fail.status, error.status);
    }

    #[test]
    fn project_context_reports_declared_capabilities() {
        let ctx = ProjectContext {
            root: std::path::PathBuf::from("."),
            name: "example".into(),
            project_type: ProjectType::Soroban,
            capabilities: vec![Capability::SorobanContract],
        };
        assert!(ctx.has_capability(&Capability::SorobanContract));
        assert!(!ctx.has_capability(&Capability::RawLedgerAccess));
    }
}
