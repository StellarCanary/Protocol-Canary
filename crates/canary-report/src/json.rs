//! Machine-readable JSON output.
//!
//! The JSON shape is defined explicitly here rather than derived directly
//! from `canary_core::CompatibilityResult`, so that a change to that
//! internal type can never silently change this schema — only an
//! intentional edit to this file can, and that edit must bump
//! [`SCHEMA_VERSION`].

use serde::{Deserialize, Serialize};

use canary_core::{
    CompatibilityResult, GitContext, NetworkName, PolicyDecision, ProjectType, ProtocolVersion,
    ResultSource, SkipCode, Status, Surface,
};

use crate::{NetworkSummary, ProjectSummary, ReportInput, RunSummary, SkipSummary};

/// The current JSON report schema version. Bump this, and keep the old
/// shape available if practical, whenever a change here would not be
/// backward compatible for an existing consumer. Purely additive fields
/// (like `git`) do not require a bump.
pub const SCHEMA_VERSION: u32 = 1;

#[derive(Debug, Serialize, Deserialize)]
struct JsonReport {
    #[serde(rename = "schemaVersion")]
    schema_version: u32,
    #[serde(rename = "toolVersion")]
    tool_version: String,
    #[serde(rename = "targetProtocol")]
    target_protocol: u32,
    project: JsonProject,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    network: Option<JsonNetwork>,
    status: String,
    #[serde(default)]
    counts: JsonCounts,
    results: Vec<JsonResult>,
    #[serde(skip_serializing_if = "Vec::is_empty", default)]
    skipped: Vec<JsonSkip>,
    #[serde(default)]
    git: JsonGit,
    #[serde(default)]
    verbose: bool,
    /// Build provenance of the engine (CF-01 `run`). Absent in reports
    /// written before the field existed, which means *not recorded*.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    run: Option<JsonRun>,
}

/// `run` in the report. `toolBuildCommit` is always written when `run` is,
/// as a string or an explicit `null`, so "recorded, unknown" is
/// distinguishable from "not recorded" (no `run` at all).
#[derive(Debug, Serialize, Deserialize)]
struct JsonRun {
    #[serde(rename = "toolBuildCommit", default)]
    tool_build_commit: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JsonProject {
    name: String,
    #[serde(rename = "type")]
    project_type: String,
}

#[derive(Debug, Serialize, Deserialize)]
struct JsonNetwork {
    name: String,
    #[serde(rename = "observedProtocol", skip_serializing_if = "Option::is_none")]
    observed_protocol: Option<u32>,
    #[serde(skip_serializing_if = "Option::is_none")]
    error: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JsonResult {
    #[serde(rename = "testId")]
    test_id: String,
    protocol: u32,
    surface: String,
    status: String,
    summary: String,
    #[serde(skip_serializing_if = "Option::is_none", default)]
    details: Option<String>,
    #[serde(rename = "durationMs")]
    duration_ms: u64,
    #[serde(rename = "fixtureId", skip_serializing_if = "Option::is_none", default)]
    fixture_id: Option<String>,
    /// `"live"` or `"cache"`. Absent in reports written before the field
    /// existed (and when the source is not recorded), which is not a claim
    /// that the result was live.
    #[serde(skip_serializing_if = "Option::is_none", default)]
    source: Option<String>,
}

#[derive(Debug, Serialize, Deserialize)]
struct JsonSkip {
    #[serde(rename = "fixtureId")]
    fixture_id: String,
    surface: String,
    reason: String,
    /// The stable machine-readable skip code (CF-01). Always written by
    /// this version. It is absent only in reports written before the field
    /// existed, and an unrecognized spelling reads back as
    /// [`SkipCode::Unknown`] — like `results[].source`, a value this build
    /// does not know is tolerated rather than rejected.
    #[serde(default)]
    code: String,
}

/// Aggregate counts over `results` (never over `skipped`, which is
/// reported separately: a skip is neither a pass nor a failure).
///
/// This is computed here rather than reusing `canary_runner::ResultSummary`
/// because `canary-report` must not depend on `canary-runner` (the runner
/// depends on the reporters' input types' sibling crates, not the other
/// way around) — the two are intentionally kept in sync by hand instead.
#[derive(Debug, Default, Serialize, Deserialize)]
struct JsonCounts {
    total: usize,
    passed: usize,
    failed: usize,
    warnings: usize,
    errors: usize,
    #[serde(default)]
    skipped: usize,
}

impl JsonCounts {
    fn from_results(results: &[CompatibilityResult], skipped: usize) -> Self {
        let mut counts = JsonCounts {
            total: results.len(),
            skipped,
            ..JsonCounts::default()
        };
        for result in results {
            match result.status {
                Status::Pass => counts.passed += 1,
                Status::Fail => counts.failed += 1,
                Status::Warning => counts.warnings += 1,
                Status::Error => counts.errors += 1,
                Status::Skipped => {}
            }
        }
        counts
    }
}

#[derive(Debug, Default, Serialize, Deserialize)]
struct JsonGit {
    #[serde(default)]
    commit: Option<String>,
    #[serde(default)]
    branch: Option<String>,
    #[serde(rename = "isDirty", default)]
    is_dirty: Option<bool>,
}

impl From<&ReportInput> for JsonReport {
    fn from(input: &ReportInput) -> Self {
        JsonReport {
            schema_version: SCHEMA_VERSION,
            tool_version: input.tool_version.clone(),
            target_protocol: input.target_protocol.0,
            project: JsonProject {
                name: input.project.name.clone(),
                project_type: input.project.project_type.to_string(),
            },
            network: input.network.as_ref().map(|n| JsonNetwork {
                name: n.name.to_string(),
                observed_protocol: n.observed_protocol.map(|p| p.0),
                error: n.error.clone(),
            }),
            status: input.overall_status().as_str().to_string(),
            counts: JsonCounts::from_results(&input.results, input.skipped.len()),
            results: input
                .results
                .iter()
                .map(|r| JsonResult {
                    test_id: r.test_id.clone(),
                    protocol: r.protocol.0,
                    surface: r.surface.to_string(),
                    status: r.status.to_string(),
                    summary: r.summary.clone(),
                    details: r.details.clone(),
                    duration_ms: r.duration_ms,
                    fixture_id: r.fixture_id.clone(),
                    source: match r.source {
                        ResultSource::Unknown => None,
                        known => Some(known.as_str().to_string()),
                    },
                })
                .collect(),
            skipped: input
                .skipped
                .iter()
                .map(|s| JsonSkip {
                    fixture_id: s.fixture_id.clone(),
                    surface: s.surface.to_string(),
                    reason: s.reason.clone(),
                    code: s.code.as_str().to_string(),
                })
                .collect(),
            git: JsonGit {
                commit: input.git.commit.clone(),
                branch: input.git.branch.clone(),
                is_dirty: input.git.is_dirty,
            },
            verbose: input.verbose,
            run: input.run.as_ref().map(|run| JsonRun {
                tool_build_commit: run.tool_build_commit.clone(),
            }),
        }
    }
}

/// Why a rendered JSON report could not be read back into a
/// [`ReportInput`], as returned by [`JsonReporter::parse`].
///
/// The variants separate input this version cannot even decode
/// ([`JsonReportError::Parse`]) from input that is well-formed but was
/// produced by a different version of the tool
/// ([`JsonReportError::UnsupportedSchemaVersion`]), carries an enum
/// spelling introduced after this version was built
/// ([`JsonReportError::UnknownSurface`], [`JsonReportError::UnknownStatus`]),
/// or repeats a `(surface, id)` result identity that CF-01 section 4
/// requires to be unique ([`JsonReportError::DuplicateResultIdentity`]).
#[derive(Debug, thiserror::Error)]
pub enum JsonReportError {
    /// The text is not valid JSON, or it does not match the report
    /// schema: a field is missing, has the wrong type, or is otherwise
    /// rejected by the deserializer.
    #[error("failed to parse JSON report: {0}")]
    Parse(#[from] serde_json::Error),

    /// The report was written against a schema version other than
    /// [`SCHEMA_VERSION`]: `found` is the version in the document,
    /// `expected` is the one this build understands.
    #[error("unsupported schema version (found {found}, expected {expected})")]
    UnsupportedSchemaVersion { found: u32, expected: u32 },

    /// A result or skipped entry names a surface this version does not
    /// know; the offending spelling is carried for the error message.
    #[error("unrecognized surface {0:?} in JSON report")]
    UnknownSurface(String),

    /// A result entry names a status this version does not know; the
    /// offending spelling is carried for the error message.
    #[error("unrecognized status {0:?} in JSON report")]
    UnknownStatus(String),

    /// Two entries share the same `(surface, id)` identity: two in
    /// `results`, two in `skipped`, or one in each.
    ///
    /// CF-01 section 4 requires every fixture of a run to be identified by
    /// its surface and fixture id, and a fixture either ran or was skipped,
    /// once; a report that repeats an identity is corrupted or
    /// manipulated, so it is rejected outright rather than silently
    /// truncating or merging the conflicting entries. `surface` is the
    /// spelling as it appears in the document and `id` is the duplicated
    /// `testId` (the `fixtureId` of a skipped entry).
    #[error("duplicate result identity in JSON report: surface {surface:?}, id {id:?}")]
    DuplicateResultIdentity { surface: String, id: String },
}

fn parse_surface(value: &str) -> Result<Surface, JsonReportError> {
    match value {
        "xdr" => Ok(Surface::Xdr),
        "rpc" => Ok(Surface::Rpc),
        "soroban" => Ok(Surface::Soroban),
        other => Err(JsonReportError::UnknownSurface(other.to_string())),
    }
}

fn parse_status(value: &str) -> Result<Status, JsonReportError> {
    match value {
        "pass" => Ok(Status::Pass),
        "warning" => Ok(Status::Warning),
        "fail" => Ok(Status::Fail),
        "skipped" => Ok(Status::Skipped),
        "error" => Ok(Status::Error),
        other => Err(JsonReportError::UnknownStatus(other.to_string())),
    }
}

/// An unrecognized spelling is kept as "not recorded" rather than rejected:
/// `source` is an open string field, so a later version may add values.
fn parse_source(value: Option<&str>) -> ResultSource {
    match value {
        Some("live") => ResultSource::Live,
        Some("cache") => ResultSource::Cache,
        _ => ResultSource::Unknown,
    }
}

fn parse_network_name(value: &str) -> NetworkName {
    match value {
        "testnet" => NetworkName::Testnet,
        "mainnet" => NetworkName::Mainnet,
        "futurenet" => NetworkName::Futurenet,
        other => NetworkName::Custom(other.to_string()),
    }
}

fn parse_project_type(value: &str) -> ProjectType {
    match value {
        "soroban" => ProjectType::Soroban,
        "rpc-consumer" => ProjectType::RpcConsumer,
        "stellar-sdk" => ProjectType::StellarSdk,
        "generic-stellar" => ProjectType::GenericStellar,
        _ => ProjectType::Unknown,
    }
}

impl TryFrom<JsonReport> for ReportInput {
    type Error = JsonReportError;

    fn try_from(report: JsonReport) -> Result<Self, Self::Error> {
        // CF-01 section 4: each (surface, id) identity may appear at most
        // once across the check results and the skip list. The spelling is tracked before any
        // conversion so a duplicate is rejected with the identity as it
        // appears in the document.
        let mut seen_identities = std::collections::HashSet::new();
        let results = report
            .results
            .into_iter()
            .map(|r| {
                if !seen_identities.insert((r.surface.clone(), r.test_id.clone())) {
                    return Err(JsonReportError::DuplicateResultIdentity {
                        surface: r.surface,
                        id: r.test_id,
                    });
                }
                Ok(CompatibilityResult {
                    test_id: r.test_id,
                    protocol: ProtocolVersion(r.protocol),
                    surface: parse_surface(&r.surface)?,
                    status: parse_status(&r.status)?,
                    summary: r.summary,
                    details: r.details,
                    duration_ms: r.duration_ms,
                    fixture_id: r.fixture_id,
                    source: parse_source(r.source.as_deref()),
                })
            })
            .collect::<Result<Vec<_>, JsonReportError>>()?;

        let skipped = report
            .skipped
            .into_iter()
            .map(|s| {
                if !seen_identities.insert((s.surface.clone(), s.fixture_id.clone())) {
                    return Err(JsonReportError::DuplicateResultIdentity {
                        surface: s.surface,
                        id: s.fixture_id,
                    });
                }
                Ok(SkipSummary {
                    fixture_id: s.fixture_id,
                    surface: parse_surface(&s.surface)?,
                    reason: s.reason,
                    // An absent or unrecognized code (a report from a newer
                    // build, or one written before the field existed) reads
                    // back as the safe fallback, never as an empty string.
                    code: SkipCode::parse(&s.code),
                })
            })
            .collect::<Result<Vec<_>, JsonReportError>>()?;

        // The stored "status" is the overall outcome (with an execution
        // error already taking precedence, see ReportInput::overall_status),
        // not the raw policy decision. Re-deriving a decision from it is
        // lossy only for the "error" case, and that case is recovered
        // automatically: `results` still carries any Status::Error entries,
        // so `overall_status()` reports Error regardless of this fallback.
        let decision = match report.status.as_str() {
            "pass" => PolicyDecision::Pass,
            "warning" => PolicyDecision::Warning,
            _ => PolicyDecision::Fail,
        };

        Ok(ReportInput {
            tool_version: report.tool_version,
            target_protocol: ProtocolVersion(report.target_protocol),
            project: ProjectSummary {
                name: report.project.name,
                project_type: parse_project_type(&report.project.project_type),
            },
            network: report.network.map(|n| NetworkSummary {
                name: parse_network_name(&n.name),
                observed_protocol: n.observed_protocol.map(ProtocolVersion),
                error: n.error,
            }),
            results,
            skipped,
            // A stored JSON report carries no verification evidence:
            // that lives with the fixture pack, not with a run (CF-04
            // section 2).
            verification: Vec::new(),
            decision,
            git: GitContext {
                commit: report.git.commit,
                branch: report.git.branch,
                is_dirty: report.git.is_dirty,
            },
            verbose: report.verbose,
            run: report.run.map(|run| RunSummary {
                tool_build_commit: run.tool_build_commit,
            }),
        })
    }
}

/// Renders a [`ReportInput`] as versioned, deterministic JSON.
pub struct JsonReporter;

impl JsonReporter {
    /// Serializes a report input into the stable, versioned JSON wire format.
    ///
    /// Serialization failures are returned as a JSON error object because
    /// report generation is expected to remain printable even when a future
    /// schema change introduces an unsupported value.
    pub fn render(input: &ReportInput) -> String {
        let report = JsonReport::from(input);
        serde_json::to_string_pretty(&report)
            .unwrap_or_else(|e| format!("{{\"error\": \"failed to serialize report: {e}\"}}"))
    }

    /// Streams the same JSON bytes as [`render`](JsonReporter::render)
    /// directly to `writer`, without building the whole report in memory.
    pub fn write_to(input: &ReportInput, writer: impl std::io::Write) -> std::io::Result<()> {
        let report = JsonReport::from(input);
        serde_json::to_writer_pretty(writer, &report).map_err(std::io::Error::other)
    }

    /// Streams the JSON report atomically to `path`.
    pub fn write_atomic(path: &std::path::Path, input: &ReportInput) -> std::io::Result<()> {
        crate::atomic_write_report_with(path, |file| Self::write_to(input, file))
    }

    /// Parses a previously rendered JSON report back into a [`ReportInput`]
    /// so it can be re-rendered in another format without re-running
    /// anything.
    pub fn parse(json_text: &str) -> Result<ReportInput, JsonReportError> {
        let report: JsonReport = serde_json::from_str(json_text)?;
        if report.schema_version != SCHEMA_VERSION {
            return Err(JsonReportError::UnsupportedSchemaVersion {
                found: report.schema_version,
                expected: SCHEMA_VERSION,
            });
        }
        report.try_into()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{NetworkSummary, ProjectSummary, SkipSummary};
    use canary_core::{
        CompatibilityResult, GitContext, NetworkName, PolicyDecision, ProjectType, ProtocolVersion,
        Status, Surface,
    };

    fn input() -> ReportInput {
        ReportInput {
            tool_version: "0.1.0".into(),
            target_protocol: ProtocolVersion(28),
            project: ProjectSummary {
                name: "example".into(),
                project_type: ProjectType::Soroban,
            },
            network: Some(NetworkSummary {
                name: NetworkName::Testnet,
                observed_protocol: Some(ProtocolVersion(28)),
                error: None,
            }),
            verification: Vec::new(),
            results: vec![CompatibilityResult {
                test_id: "p28-xdr-1".into(),
                protocol: ProtocolVersion(28),
                surface: Surface::Xdr,
                status: Status::Pass,
                summary: "decoded successfully".into(),
                details: None,
                duration_ms: 3,
                fixture_id: Some("p28-xdr-1".into()),
                source: canary_core::ResultSource::Live,
            }],
            skipped: vec![SkipSummary {
                fixture_id: "p28-soroban-1".into(),
                surface: Surface::Soroban,
                reason: "requires a capability not declared by this project".into(),
                code: SkipCode::MissingCapability,
            }],
            decision: PolicyDecision::Pass,
            git: GitContext::default(),
            verbose: false,
            run: None,
        }
    }

    fn rendered_value(input: &ReportInput) -> serde_json::Value {
        serde_json::from_str(&JsonReporter::render(input)).expect("rendered JSON parses")
    }

    const COMMIT: &str = "0123456789abcdef0123456789abcdef01234567";

    #[test]
    fn streaming_writer_matches_render_byte_for_byte() {
        let report = input();
        let mut streamed = Vec::new();
        JsonReporter::write_to(&report, &mut streamed).unwrap();
        assert_eq!(streamed, JsonReporter::render(&report).into_bytes());
    }

    #[test]
    fn run_is_absent_when_the_build_commit_was_not_recorded() {
        let value = rendered_value(&input());
        assert!(value.get("run").is_none());
    }

    #[test]
    fn run_records_the_tool_build_commit() {
        let mut report = input();
        report.run = Some(RunSummary {
            tool_build_commit: Some(COMMIT.to_string()),
        });
        let value = rendered_value(&report);
        assert_eq!(value["run"]["toolBuildCommit"], COMMIT);
        // The additive field must not disturb the fields CF-01 already fixes.
        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["toolVersion"], "0.1.0");
    }

    #[test]
    fn run_records_an_unknown_commit_as_an_explicit_null() {
        let mut report = input();
        report.run = Some(RunSummary {
            tool_build_commit: None,
        });
        let value = rendered_value(&report);
        let run = value["run"].as_object().expect("run is an object");
        assert!(run.contains_key("toolBuildCommit"));
        assert!(run["toolBuildCommit"].is_null());
        assert!(!JsonReporter::render(&report).contains("unknown"));
    }

    #[test]
    fn run_survives_a_render_and_parse_round_trip() {
        let mut report = input();
        report.run = Some(RunSummary {
            tool_build_commit: Some(COMMIT.to_string()),
        });
        let parsed = JsonReporter::parse(&JsonReporter::render(&report)).unwrap();
        assert_eq!(
            parsed.run,
            Some(RunSummary {
                tool_build_commit: Some(COMMIT.to_string())
            })
        );

        report.run = Some(RunSummary::default());
        let parsed = JsonReporter::parse(&JsonReporter::render(&report)).unwrap();
        assert_eq!(parsed.run, Some(RunSummary::default()));
    }

    #[test]
    fn a_report_without_run_parses_as_not_recorded() {
        // A report written before the field existed has no `run` at all.
        let parsed = JsonReporter::parse(&JsonReporter::render(&input())).unwrap();
        assert_eq!(parsed.run, None);
    }

    #[test]
    fn a_run_object_without_the_commit_key_parses_as_unknown() {
        let mut value = rendered_value(&input());
        value["run"] = serde_json::json!({});
        let parsed = JsonReporter::parse(&value.to_string()).unwrap();
        assert_eq!(parsed.run, Some(RunSummary::default()));
    }

    #[test]
    fn matches_the_documented_top_level_shape() {
        let json_text = JsonReporter::render(&input());
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();

        assert_eq!(value["schemaVersion"], 1);
        assert_eq!(value["toolVersion"], "0.1.0");
        assert_eq!(value["targetProtocol"], 28);
        assert_eq!(value["project"]["name"], "example");
        assert_eq!(value["project"]["type"], "soroban");
        assert_eq!(value["network"]["name"], "testnet");
        assert_eq!(value["network"]["observedProtocol"], 28);
        assert_eq!(value["status"], "pass");
        assert!(value["results"].is_array());
        assert_eq!(value["results"][0]["testId"], "p28-xdr-1");
        assert_eq!(value["skipped"][0]["fixtureId"], "p28-soroban-1");
        assert_eq!(value["counts"]["total"], 1);
        assert_eq!(value["counts"]["passed"], 1);
        assert_eq!(value["counts"]["failed"], 0);
        // Skipped fixtures never ran, so they count separately from `total`
        // (which is over `results` only), not as part of it.
        assert_eq!(value["counts"]["skipped"], 1);
    }

    /// The `skipped` field is annotated
    /// `#[serde(skip_serializing_if = "Vec::is_empty")]`: an empty list must
    /// make the key *absent*, not present-and-empty. The shape test above
    /// always supplies a skipped fixture, so the omission branch had no
    /// coverage, and a consumer that distinguishes "nothing skipped" from
    /// "the reporter did not report it" depends on which of the two it is.
    #[test]
    fn omits_the_skipped_field_when_no_fixture_was_skipped() {
        let mut clean = input();
        clean.skipped.clear();

        let json_text = JsonReporter::render(&clean);
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();

        assert!(
            value.get("skipped").is_none(),
            "`skipped` must be omitted entirely when empty, got: {json_text}"
        );
        // The counts block still reports the (zero) tally, so the absence of
        // the key is not a missing section.
        assert_eq!(value["counts"]["skipped"], 0);
        assert_eq!(value["counts"]["total"], 1);

        // Absent must stay loadable: `skipped` carries `default` precisely so
        // an omitted key parses back to an empty list rather than failing.
        let parsed = JsonReporter::parse(&json_text).expect("a key-omitted report must parse");
        assert!(parsed.skipped.is_empty());
    }

    #[test]
    fn counts_reflect_a_mix_of_outcomes() {
        let mut mixed = input();
        mixed.results.push(CompatibilityResult {
            test_id: "p28-rpc-1".into(),
            protocol: ProtocolVersion(28),
            surface: Surface::Rpc,
            status: Status::Fail,
            summary: "mismatch".into(),
            details: None,
            duration_ms: 1,
            fixture_id: Some("p28-rpc-1".into()),
            source: canary_core::ResultSource::Live,
        });
        mixed.results.push(CompatibilityResult {
            test_id: "p28-soroban-1".into(),
            protocol: ProtocolVersion(28),
            surface: Surface::Soroban,
            status: Status::Warning,
            summary: "deprecated".into(),
            details: None,
            duration_ms: 1,
            fixture_id: Some("p28-soroban-1".into()),
            source: canary_core::ResultSource::Live,
        });

        let json_text = JsonReporter::render(&mixed);
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        assert_eq!(value["counts"]["total"], 3);
        assert_eq!(value["counts"]["passed"], 1);
        assert_eq!(value["counts"]["failed"], 1);
        assert_eq!(value["counts"]["warnings"], 1);
        assert_eq!(value["counts"]["errors"], 0);
    }

    #[test]
    fn an_execution_error_is_reflected_in_the_status_field() {
        let mut input = input();
        input.results[0].status = Status::Error;
        let json_text = JsonReporter::render(&input);
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        assert_eq!(value["status"], "error");
    }

    #[test]
    fn omits_the_network_field_entirely_for_an_offline_run() {
        let mut input = input();
        input.network = None;
        let json_text = JsonReporter::render(&input);
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        assert!(value.get("network").is_none());
    }

    #[test]
    fn omits_the_skipped_field_entirely_when_nothing_was_skipped() {
        let mut input = input();
        input.skipped.clear();
        let json_text = JsonReporter::render(&input);
        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        assert!(value.get("skipped").is_none());
        assert_eq!(value["counts"]["skipped"], 0);
    }

    #[test]
    fn output_is_deterministic_for_the_same_input() {
        let a = JsonReporter::render(&input());
        let b = JsonReporter::render(&input());
        assert_eq!(a, b);
    }

    #[test]
    fn parses_its_own_rendered_output_back_into_an_equivalent_report() {
        let original = input();
        let json_text = JsonReporter::render(&original);
        let parsed = JsonReporter::parse(&json_text).expect("parses");

        assert_eq!(parsed.tool_version, original.tool_version);
        assert_eq!(parsed.target_protocol, original.target_protocol);
        assert_eq!(parsed.project, original.project);
        assert_eq!(parsed.network, original.network);
        assert_eq!(parsed.results, original.results);
        assert_eq!(parsed.skipped, original.skipped);
        assert_eq!(parsed.overall_status(), original.overall_status());
    }

    #[test]
    fn parsing_preserves_an_error_outcome_even_though_decision_is_approximated() {
        let mut original = input();
        original.results[0].status = Status::Error;
        let json_text = JsonReporter::render(&original);
        let parsed = JsonReporter::parse(&json_text).expect("parses");
        assert_eq!(parsed.overall_status(), crate::ReportStatus::Error);
    }

    #[test]
    fn parsing_preserves_verbose_flag() {
        let mut original = input();
        original.verbose = true;
        let json_text = JsonReporter::render(&original);
        let parsed = JsonReporter::parse(&json_text).expect("parses");
        assert!(parsed.verbose);

        let value: serde_json::Value = serde_json::from_str(&json_text).unwrap();
        assert_eq!(value["verbose"], true);
    }

    #[test]
    fn rejects_malformed_json() {
        let err = JsonReporter::parse("not json").unwrap_err();
        assert!(matches!(err, JsonReportError::Parse(_)));
    }

    #[test]
    fn rejects_a_result_with_an_unrecognized_surface() {
        let mut json = serde_json::to_value(JsonReport::from(&input())).unwrap();
        json["results"][0]["surface"] = "wire".into();
        let json_text = serde_json::to_string(&json).unwrap();

        let err = JsonReporter::parse(&json_text).unwrap_err();
        assert!(matches!(err, JsonReportError::UnknownSurface(surface) if surface == "wire"));
    }

    #[test]
    fn rejects_a_result_with_an_unrecognized_status() {
        let mut json = serde_json::to_value(JsonReport::from(&input())).unwrap();
        json["results"][0]["status"] = "inconclusive".into();
        let json_text = serde_json::to_string(&json).unwrap();

        let err = JsonReporter::parse(&json_text).unwrap_err();
        assert!(matches!(err, JsonReportError::UnknownStatus(status) if status == "inconclusive"));
    }

    #[test]
    fn rejects_a_report_with_an_unsupported_schema_version() {
        let mut json = serde_json::to_value(JsonReport::from(&input())).unwrap();
        json["schemaVersion"] = 999.into();
        let json_text = serde_json::to_string(&json).unwrap();

        let err = JsonReporter::parse(&json_text).unwrap_err();
        match err {
            JsonReportError::UnsupportedSchemaVersion { found, expected } => {
                assert_eq!(found, 999);
                assert_eq!(expected, SCHEMA_VERSION);
            }
            _ => panic!("Expected UnsupportedSchemaVersion error, got {err:?}"),
        }
    }

    #[test]
    fn a_live_and_a_cached_result_render_their_source() {
        let mut report = input();
        report.results.push(CompatibilityResult {
            test_id: "p28-xdr-2".into(),
            fixture_id: Some("p28-xdr-2".into()),
            source: ResultSource::Cache,
            ..report.results[0].clone()
        });
        let value: serde_json::Value =
            serde_json::from_str(&JsonReporter::render(&report)).unwrap();
        assert_eq!(value["results"][0]["source"], "live");
        assert_eq!(value["results"][1]["source"], "cache");
    }

    #[test]
    fn the_source_survives_a_render_and_parse_round_trip() {
        let mut report = input();
        report.results[0].source = ResultSource::Cache;
        let parsed = JsonReporter::parse(&JsonReporter::render(&report)).unwrap();
        assert_eq!(parsed.results[0].source, ResultSource::Cache);
        assert_eq!(parsed.cached_count(), 1);
    }

    #[test]
    fn a_report_without_source_is_accepted_and_not_assumed_live() {
        // Every report written by 0.1.1 looks like this.
        let mut report = input();
        report.results[0].source = ResultSource::Unknown;
        let text = JsonReporter::render(&report);
        assert!(!text.contains("\"source\""), "unknown is omitted: {text}");

        let parsed = JsonReporter::parse(&text).unwrap();
        assert_eq!(parsed.results[0].source, ResultSource::Unknown);
        assert_eq!(parsed.cached_count(), 0);
    }

    #[test]
    fn an_unrecognized_source_value_is_tolerated_as_not_recorded() {
        let text = JsonReporter::render(&input())
            .replace("\"source\": \"live\"", "\"source\": \"from-the-future\"");
        assert!(text.contains("from-the-future"));
        let parsed = JsonReporter::parse(&text).unwrap();
        assert_eq!(parsed.results[0].source, ResultSource::Unknown);
    }

    #[test]
    fn every_skipped_entry_carries_a_standard_code_string() {
        let value = rendered_value(&input());
        let entry = &value["skipped"][0];
        assert_eq!(entry["code"], "MISSING_CAPABILITY");
        // The free-form prose is still there beside the code.
        assert!(entry["reason"].is_string());

        // No skipped entry may ever omit `code` or emit an empty string.
        let mut report = input();
        report.skipped.push(SkipSummary {
            fixture_id: "p27-xdr-1".into(),
            surface: Surface::Xdr,
            reason: "fixture targets protocol 27, this run targets protocol 28".into(),
            code: SkipCode::UnsupportedProtocol,
        });
        let value = rendered_value(&report);
        let entries = value["skipped"].as_array().expect("skipped is an array");
        assert_eq!(entries.len(), 2);
        for entry in entries {
            let code = entry["code"].as_str().expect("code is a string");
            assert!(!code.is_empty(), "code must never be empty: {entry}");
        }
        assert_eq!(entries[1]["code"], "UNSUPPORTED_PROTOCOL");
    }

    #[test]
    fn the_skip_code_survives_a_render_and_parse_round_trip() {
        let original = input();
        let parsed = JsonReporter::parse(&JsonReporter::render(&original)).unwrap();
        assert_eq!(parsed.skipped[0].code, SkipCode::MissingCapability);
        assert_eq!(parsed.skipped, original.skipped);
    }

    #[test]
    fn an_unrecognized_skip_code_falls_back_to_unknown_rather_than_empty() {
        // A code written by a newer build: tolerated, read as unknown.
        let text =
            JsonReporter::render(&input()).replace("\"MISSING_CAPABILITY\"", "\"FROM_THE_FUTURE\"");
        assert!(text.contains("FROM_THE_FUTURE"));
        let parsed = JsonReporter::parse(&text).unwrap();
        assert_eq!(parsed.skipped[0].code, SkipCode::Unknown);

        // An empty string is equally unusable, so it must fall back too —
        // never surface as an empty `code` to a consumer.
        let text = JsonReporter::render(&input()).replace("\"MISSING_CAPABILITY\"", "\"\"");
        let parsed = JsonReporter::parse(&text).unwrap();
        assert_eq!(parsed.skipped[0].code, SkipCode::Unknown);

        // And re-rendering the fallback writes a real, non-empty code.
        let rerendered = rendered_value(&parsed);
        assert_eq!(rerendered["skipped"][0]["code"], "UNKNOWN");
    }

    fn parse_duplicate(report: &ReportInput) -> (String, String) {
        match JsonReporter::parse(&JsonReporter::render(report)) {
            Err(JsonReportError::DuplicateResultIdentity { surface, id }) => (surface, id),
            other => panic!("expected DuplicateResultIdentity, got {other:?}"),
        }
    }

    #[test]
    fn rejects_a_duplicate_identity_within_skipped() {
        let mut report = input();
        let mut repeated = report.skipped[0].clone();
        // A different reason does not make it a different fixture.
        repeated.reason = "soroban checks are disabled in configuration".into();
        repeated.code = SkipCode::SurfaceDisabled;
        report.skipped.push(repeated);
        assert_eq!(
            parse_duplicate(&report),
            ("soroban".to_string(), "p28-soroban-1".to_string())
        );
    }

    #[test]
    fn rejects_an_identity_that_is_both_a_result_and_skipped() {
        let mut report = input();
        report.skipped.push(SkipSummary {
            fixture_id: "p28-xdr-1".into(),
            surface: Surface::Xdr,
            reason: "xdr checks are disabled in configuration".into(),
            code: SkipCode::SurfaceDisabled,
        });
        assert_eq!(
            parse_duplicate(&report),
            ("xdr".to_string(), "p28-xdr-1".to_string())
        );
    }

    #[test]
    fn accepts_a_skipped_id_that_repeats_only_on_another_surface() {
        let mut report = input();
        for (id, surface) in [("p28-xdr-1", Surface::Rpc), ("p28-soroban-1", Surface::Rpc)] {
            report.skipped.push(SkipSummary {
                fixture_id: id.into(),
                surface,
                reason: "rpc checks are disabled in configuration".into(),
                code: SkipCode::SurfaceDisabled,
            });
        }
        let parsed = JsonReporter::parse(&JsonReporter::render(&report)).unwrap();
        assert_eq!(parsed.skipped, report.skipped);
    }

    #[test]
    fn a_report_written_before_the_code_field_parses_as_unknown() {
        let mut value = rendered_value(&input());
        let entry = &mut value["skipped"][0];
        entry
            .as_object_mut()
            .expect("skip is an object")
            .remove("code");
        assert!(entry.get("code").is_none());

        let parsed = JsonReporter::parse(&value.to_string()).unwrap();
        assert_eq!(parsed.skipped[0].code, SkipCode::Unknown);
    }
}
