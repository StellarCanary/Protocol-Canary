//! GitHub Actions workflow command annotations renderer.
//!
//! Emits `::error` and `::warning` workflow commands for `Fail`, `Error`, and
//! `Warning` compatibility results so CI logs surface inline annotations
//! directly from a [`ReportInput`]. `Pass` and `Skipped` results (as well as
//! planner-skipped fixtures in [`ReportInput::skipped`]) produce no annotations.
//!
//! Annotations are emitted in canonical [`SURFACE_ORDER`] (`XDR`, `RPC`,
//! `Soroban`) and preserve the result execution order within each surface.
//! Output is completely deterministic for a given [`ReportInput`].

use std::fmt::Write as _;

use canary_core::Status;

use crate::{surface_heading, ReportInput, SURFACE_ORDER};

/// Renders a [`ReportInput`] as GitHub Actions workflow command annotations.
pub struct GitHubActionsReporter;

/// Escapes workflow command message data according to GitHub Actions rules:
/// `%` -> `%25`, `\r` -> `%0D`, `\n` -> `%0A`.
///
/// Performed in a single pass so a literal `%` in the input is never
/// double-escaped by subsequent replacements, and embedded line breaks cannot
/// inject a separate workflow command line.
fn escape_data(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            other => out.push(other),
        }
    }
    out
}

/// Escapes a workflow command property value (such as `title=...`) according
/// to GitHub Actions rules: `%` -> `%25`, `\r` -> `%0D`, `\n` -> `%0A`,
/// `:` -> `%3A`, `,` -> `%2C`.
///
/// Performed in a single pass so a property value cannot inject extra
/// parameters or break out of the workflow command header.
fn escape_property(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for c in text.chars() {
        match c {
            '%' => out.push_str("%25"),
            '\r' => out.push_str("%0D"),
            '\n' => out.push_str("%0A"),
            ':' => out.push_str("%3A"),
            ',' => out.push_str("%2C"),
            other => out.push(other),
        }
    }
    out
}

/// Combines `summary` and optional non-blank `details` into the annotation
/// message body before workflow-command escaping.
fn format_message(summary: &str, details: Option<&str>) -> String {
    match details.filter(|d| !d.trim().is_empty()) {
        Some(details) if summary.is_empty() => details.to_string(),
        Some(details) => format!("{summary}\n{details}"),
        None => summary.to_string(),
    }
}

impl GitHubActionsReporter {
    /// Renders `Fail`, `Error`, and `Warning` results in `input` as GitHub
    /// Actions workflow command lines (`::error ...::...` and
    /// `::warning ...::...`).
    ///
    /// Returns an empty string when there are no failing, errored, or warning
    /// results. Otherwise each annotation is written as one `\n`-terminated line
    /// ordered by [`SURFACE_ORDER`] and then result order within each surface.
    pub fn render(input: &ReportInput) -> String {
        let mut out = String::new();

        for surface in SURFACE_ORDER {
            let heading = surface_heading(surface);
            for result in input.results_for(surface) {
                let (command, raw_title) = match result.status {
                    Status::Fail => ("error", format!("[{heading}] {}", result.test_id)),
                    Status::Error => ("error", format!("[{heading}] {} (error)", result.test_id)),
                    Status::Warning => ("warning", format!("[{heading}] {}", result.test_id)),
                    Status::Pass | Status::Skipped => continue,
                };

                let title = escape_property(&raw_title);
                let message =
                    escape_data(&format_message(&result.summary, result.details.as_deref()));
                let _ = writeln!(out, "::{command} title={title}::{message}");
            }
        }

        out
    }
}

#[cfg(test)]
mod tests {
    use canary_core::{
        CompatibilityResult, GitContext, PolicyDecision, ProjectType, ProtocolVersion, SkipCode,
        Status, Surface,
    };

    use super::*;
    use crate::{ProjectSummary, SkipSummary};

    fn result(id: &str, surface: Surface, status: Status) -> CompatibilityResult {
        CompatibilityResult {
            test_id: id.into(),
            protocol: ProtocolVersion(28),
            surface,
            status,
            summary: format!("{id} summary"),
            details: None,
            duration_ms: 1,
            fixture_id: Some(id.into()),
            source: canary_core::ResultSource::Live,
        }
    }

    fn input(results: Vec<CompatibilityResult>, skipped: Vec<SkipSummary>) -> ReportInput {
        ReportInput {
            tool_version: "0.3.0".into(),
            target_protocol: ProtocolVersion(28),
            project: ProjectSummary {
                name: "example".into(),
                project_type: ProjectType::Soroban,
            },
            network: None,
            results,
            skipped,
            verification: Vec::new(),
            decision: PolicyDecision::Pass,
            git: GitContext::default(),
            verbose: false,
            run: None,
        }
    }

    #[test]
    fn pass_skipped_and_empty_results_emit_no_annotations() {
        let report = input(
            vec![
                result("p28-xdr-pass", Surface::Xdr, Status::Pass),
                result("p28-rpc-skip", Surface::Rpc, Status::Skipped),
            ],
            vec![SkipSummary {
                fixture_id: "p28-soroban-skip".into(),
                surface: Surface::Soroban,
                reason: "offline".into(),
                code: SkipCode::Offline,
            }],
        );
        assert_eq!(GitHubActionsReporter::render(&report), "");
        assert_eq!(GitHubActionsReporter::render(&input(vec![], vec![])), "");
    }

    #[test]
    fn fail_error_and_warning_map_to_expected_workflow_commands() {
        let mut fail = result("p28-xdr-1", Surface::Xdr, Status::Fail);
        fail.summary = "roundtrip mismatch".into();

        let mut error = result("p28-rpc-1", Surface::Rpc, Status::Error);
        error.summary = "rpc timeout".into();

        let mut warning = result("p28-soroban-1", Surface::Soroban, Status::Warning);
        warning.summary = "deprecated host function".into();

        let rendered = GitHubActionsReporter::render(&input(vec![fail, error, warning], vec![]));
        assert_eq!(
            rendered,
            concat!(
                "::error title=[XDR] p28-xdr-1::roundtrip mismatch\n",
                "::error title=[RPC] p28-rpc-1 (error)::rpc timeout\n",
                "::warning title=[Soroban] p28-soroban-1::deprecated host function\n",
            )
        );
    }

    #[test]
    fn details_are_appended_with_escaped_newline_when_non_blank() {
        let mut fail = result("p28-xdr-1", Surface::Xdr, Status::Fail);
        fail.summary = "roundtrip mismatch".into();
        fail.details = Some("expected: AAAA\ngot: AAAB".into());

        let mut blank_details = result("p28-xdr-2", Surface::Xdr, Status::Fail);
        blank_details.summary = "only summary".into();
        blank_details.details = Some("  \n\t ".into());

        let mut empty_summary = result("p28-xdr-3", Surface::Xdr, Status::Warning);
        empty_summary.summary = String::new();
        empty_summary.details = Some("detail only".into());

        let rendered =
            GitHubActionsReporter::render(&input(vec![fail, blank_details, empty_summary], vec![]));
        assert_eq!(
            rendered,
            concat!(
                "::error title=[XDR] p28-xdr-1::roundtrip mismatch%0Aexpected: AAAA%0Agot: AAAB\n",
                "::error title=[XDR] p28-xdr-2::only summary\n",
                "::warning title=[XDR] p28-xdr-3::detail only\n",
            )
        );
    }

    #[test]
    fn data_escaping_encodes_percent_cr_and_lf_in_single_pass() {
        // `%0A` in the original text must stay `%250A` (a literal `%0A` after
        // GitHub unescapes), and CRLF must become `%0D%0A`.
        assert_eq!(
            escape_data("100% done\r\nnext line\nliteral %0A: ok, fine"),
            "100%25 done%0D%0Anext line%0Aliteral %250A: ok, fine"
        );
    }

    #[test]
    fn property_escaping_encodes_percent_cr_lf_colon_and_comma() {
        assert_eq!(
            escape_property("id:a,b%c\r\nd\n::error::spoof"),
            "id%3Aa%2Cb%25c%0D%0Ad%0A%3A%3Aerror%3A%3Aspoof"
        );
    }

    #[test]
    fn embedded_newlines_and_commands_cannot_inject_new_annotation_lines() {
        let mut fail = result(
            "p28-xdr,file=evil.rs:1\n::error::injected",
            Surface::Xdr,
            Status::Fail,
        );
        fail.summary = "50% failed\r\n::error::spoofed".into();
        fail.details = Some("line 1\r::warning::also-spoofed".into());

        let rendered = GitHubActionsReporter::render(&input(vec![fail], vec![]));
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines.len(),
            1,
            "must emit exactly one physical line: {rendered}"
        );
        assert!(
            !rendered.contains('\r'),
            "raw CR must never appear: {rendered}"
        );
        assert_eq!(
            lines[0],
            "::error title=[XDR] p28-xdr%2Cfile=evil.rs%3A1%0A%3A%3Aerror%3A%3Ainjected::50%25 failed%0D%0A::error::spoofed%0Aline 1%0D::warning::also-spoofed"
        );
    }

    #[test]
    fn annotations_are_ordered_by_surface_order_then_result_order() {
        let results = vec![
            result("soroban-1", Surface::Soroban, Status::Warning),
            result("rpc-1", Surface::Rpc, Status::Error),
            result("xdr-pass", Surface::Xdr, Status::Pass),
            result("xdr-1", Surface::Xdr, Status::Fail),
            result("soroban-2", Surface::Soroban, Status::Fail),
            result("xdr-2", Surface::Xdr, Status::Warning),
            result("rpc-skip", Surface::Rpc, Status::Skipped),
            result("rpc-2", Surface::Rpc, Status::Fail),
        ];

        let rendered = GitHubActionsReporter::render(&input(results, vec![]));
        let lines: Vec<&str> = rendered.lines().collect();
        assert_eq!(
            lines,
            vec![
                "::error title=[XDR] xdr-1::xdr-1 summary",
                "::warning title=[XDR] xdr-2::xdr-2 summary",
                "::error title=[RPC] rpc-1 (error)::rpc-1 summary",
                "::error title=[RPC] rpc-2::rpc-2 summary",
                "::warning title=[Soroban] soroban-1::soroban-1 summary",
                "::error title=[Soroban] soroban-2::soroban-2 summary",
            ]
        );
    }

    #[test]
    fn rendering_is_deterministic_for_the_same_input() {
        let report = input(
            vec![
                result("soroban-1", Surface::Soroban, Status::Warning),
                result("xdr-1", Surface::Xdr, Status::Fail),
                result("rpc-1", Surface::Rpc, Status::Error),
            ],
            vec![],
        );

        assert_eq!(
            GitHubActionsReporter::render(&report),
            GitHubActionsReporter::render(&report)
        );
    }
}
