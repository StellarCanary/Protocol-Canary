//! SARIF 2.1.0 output for GitHub Code Scanning.
//!
//! Findings are rendered as a single SARIF `run` whose driver is Stellar
//! Protocol Canary. `Fail` and `Error` results map to SARIF `error` level,
//! `Warning` results map to `warning`; passing and skipped results are not
//! findings and are left out. Rules and results are sorted so two identical
//! reports always render byte-identical SARIF.

use std::collections::BTreeMap;

use canary_core::{CompatibilityResult, Status};
use serde_json::{json, Value};

use crate::{ReportInput, SURFACE_ORDER};

/// The SARIF schema URI for version 2.1.0.
pub const SARIF_SCHEMA: &str = "https://json.schemastore.org/sarif-2.1.0.json";

/// The SARIF specification version emitted by this reporter.
pub const SARIF_VERSION: &str = "2.1.0";

/// Renders a [`ReportInput`] as a SARIF 2.1.0 JSON document.
pub struct SarifReporter;

fn sarif_level(status: Status) -> Option<&'static str> {
    match status {
        Status::Fail | Status::Error => Some("error"),
        Status::Warning => Some("warning"),
        Status::Pass | Status::Skipped => None,
    }
}

fn status_label(status: Status) -> &'static str {
    match status {
        Status::Pass => "pass",
        Status::Fail => "fail",
        Status::Warning => "warning",
        Status::Error => "error",
        Status::Skipped => "skipped",
    }
}

fn surface_rank(result: &CompatibilityResult) -> usize {
    SURFACE_ORDER
        .iter()
        .position(|surface| *surface == result.surface)
        .unwrap_or(SURFACE_ORDER.len())
}

fn result_message(result: &CompatibilityResult) -> String {
    match &result.details {
        Some(details) if !details.is_empty() => format!("{}\n{details}", result.summary),
        _ => result.summary.clone(),
    }
}

impl SarifReporter {
    /// Renders the report as a deterministic SARIF 2.1.0 JSON string.
    ///
    /// The document contains one run whose `results` hold every `Fail`,
    /// `Error` and `Warning` result. Results are ordered by surface (XDR,
    /// RPC, Soroban), then test id, then status, so input order does not
    /// change the output. Each finding points at the fixture file when the
    /// result carries a fixture id, otherwise at the test id.
    pub fn render(input: &ReportInput) -> String {
        let mut findings: Vec<&CompatibilityResult> = input
            .results
            .iter()
            .filter(|r| sarif_level(r.status).is_some())
            .collect();
        findings.sort_by(|a, b| {
            (
                surface_rank(a),
                a.test_id.as_str(),
                status_label(a.status),
                a.summary.as_str(),
            )
                .cmp(&(
                    surface_rank(b),
                    b.test_id.as_str(),
                    status_label(b.status),
                    b.summary.as_str(),
                ))
        });

        let mut rules: BTreeMap<&str, Value> = BTreeMap::new();
        let mut results = Vec::with_capacity(findings.len());
        for finding in &findings {
            let rule_id = finding.test_id.as_str();
            rules.entry(rule_id).or_insert_with(|| {
                json!({
                    "id": rule_id,
                    "name": rule_id,
                    "shortDescription": { "text": finding.summary },
                })
            });

            let uri = finding
                .fixture_id
                .as_deref()
                .filter(|id| !id.is_empty())
                .unwrap_or(rule_id);
            let level = sarif_level(finding.status).unwrap_or("none");
            results.push(json!({
                "ruleId": rule_id,
                "level": level,
                "message": { "text": result_message(finding) },
                "locations": [{
                    "physicalLocation": {
                        "artifactLocation": { "uri": uri }
                    }
                }],
                "properties": {
                    "surface": finding.surface.to_string(),
                    "status": status_label(finding.status),
                    "protocol": finding.protocol.0,
                }
            }));
        }

        let driver = json!({
            "name": "Stellar Protocol Canary",
            "version": input.tool_version,
            "informationUri": "https://github.com/StellarCanary/Protocol-Canary",
            "rules": rules.into_values().collect::<Vec<_>>(),
        });

        let document = json!({
            "$schema": SARIF_SCHEMA,
            "version": SARIF_VERSION,
            "runs": [{
                "tool": { "driver": driver },
                "results": results,
            }]
        });

        serde_json::to_string_pretty(&document).unwrap_or_else(|_| "{}".to_string())
    }
}
