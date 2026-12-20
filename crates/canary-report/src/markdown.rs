//! GitHub-friendly Markdown output, suitable for a job summary.

use std::fmt::Write as _;

use canary_core::Status;

use crate::diff::{Classification, Comparison, State, Verdict};
use crate::{surface_heading, ReportInput, SURFACE_ORDER};

fn surface_cell(results: &[&canary_core::CompatibilityResult]) -> &'static str {
    if results.iter().any(|r| r.status == Status::Error) {
        "‼️ Error"
    } else if results.iter().any(|r| r.status == Status::Fail) {
        "❌ Fail"
    } else if results.iter().any(|r| r.status == Status::Warning) {
        "⚠️ Warning"
    } else if results.iter().all(|r| r.status == Status::Skipped) {
        "⏭️ Skipped"
    } else {
        "✅ Pass"
    }
}

/// Maximum size, in bytes, of Markdown output for a GitHub Actions step
/// summary. `$GITHUB_STEP_SUMMARY` rejects files larger than 1 MiB.
pub const MARKDOWN_STEP_SUMMARY_MAX_BYTES: usize = 1024 * 1024;

/// The notice appended when output is cut to fit the size limit.
fn omitted_notice(omitted: usize) -> String {
    format!("... ({omitted} more omitted)\n")
}

/// Appends a `... (N more omitted)` notice while keeping at least `reserve`
/// bytes free under `limit`. If the notice does not fit, whole trailing
/// lines are dropped to make room, so no line is cut in half.
fn push_notice(out: &mut String, limit: usize, omitted: usize, reserve: usize) {
    if omitted == 0 {
        return;
    }
    let notice = omitted_notice(omitted);
    let budget = limit.saturating_sub(reserve);
    if out.len() + notice.len() > budget {
        let target = budget.saturating_sub(notice.len());
        let mut cut = target.min(out.len());
        while cut > 0 && !out.is_char_boundary(cut) {
            cut -= 1;
        }
        let cut = out[..cut].rfind('\n').map(|i| i + 1).unwrap_or(0);
        out.truncate(cut);
    }
    if out.len() + notice.len() + reserve <= limit {
        out.push_str(&notice);
    }
}

/// Appends a Markdown section of result entries while the output stays
/// within `limit` bytes. Lines that do not fit are counted and replaced by a
/// single `... (N more omitted)` notice, so a table or bullet list is never
/// cut in the middle of a line.
fn push_issue_section(
    out: &mut String,
    limit: usize,
    heading: &str,
    entries: &[&canary_core::CompatibilityResult],
) {
    if entries.is_empty() {
        return;
    }
    let header = format!("\n### {heading}\n");
    if out.len() + header.len() > limit {
        return;
    }
    out.push_str(&header);

    let mut omitted = 0usize;
    for entry in entries {
        let bullet = format!(
            "\n- **{}**: {}\n",
            markdown_text(&entry.test_id),
            markdown_text(&entry.summary)
        );
        if out.len() + bullet.len() > limit {
            omitted += 1;
            if let Some(details) = &entry.details {
                omitted += details.lines().count();
            }
            continue;
        }
        out.push_str(&bullet);
        if let Some(details) = &entry.details {
            for line in details.lines() {
                let line_text = format!("  - {}\n", markdown_text(line));
                if out.len() + line_text.len() > limit {
                    omitted += 1;
                } else {
                    out.push_str(&line_text);
                }
            }
        }
    }
    push_notice(out, limit, omitted, 0);
}

/// Hard-truncates `out` at a UTF-8 character boundary when an essential
/// skeleton (e.g. under a tiny configured limit) already exceeds `limit`.
fn enforce_limit(out: &mut String, limit: usize) {
    if out.len() <= limit {
        return;
    }
    let notice = "\n... (truncated)\n";
    let budget = limit.saturating_sub(notice.len());
    let mut cut = budget.min(out.len());
    while !out.is_char_boundary(cut) {
        cut -= 1;
    }
    out.truncate(cut);
    if out.len() + notice.len() <= limit {
        out.push_str(notice);
    }
}

/// Renders report-supplied text as literal Markdown text.
///
/// Result ids, summaries, diagnostic lines and skip reasons are data, not
/// formatting: Markdown syntax inside them must not turn into emphasis, a
/// link or raw HTML, and a line break must not be able to end the bullet it
/// belongs to and start a new section. Every character that can open an
/// inline construct is backslash-escaped, the three HTML-significant
/// characters become entities (a backslash does not neutralise them in
/// every renderer), and CR/LF collapse to a single space so the surrounding
/// report layout is unchanged. Pipes are backslash-escaped so report text
/// cannot break a Markdown table. Backslash is handled first, so an escape a
/// report value already carried stays literal text instead of becoming an
/// escape introducer.
fn markdown_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '`' | '*' | '_' | '[' | ']' | '~' | '|' => {
                out.push('\\');
                out.push(character);
            }
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '\n' | '\r' => out.push(' '),
            other => out.push(other),
        }
    }
    out
}

/// Renders a [`ReportInput`] as Markdown suitable for a GitHub job
/// summary.
pub struct MarkdownReporter;

impl MarkdownReporter {
    /// Renders the given [`ReportInput`] into GitHub-friendly Markdown.
    ///
    /// The generated report includes:
    /// - Header with the target protocol version.
    /// - Summary table broken down by test surface (XDR, RPC, Soroban).
    /// - Overall status determination (**PASS**, **WARNING**, **FAIL**, or **ERROR**).
    /// - Detailed section for test failures with summary and details (if present).
    /// - Count of skipped fixtures (if any).
    ///
    /// # Arguments
    ///
    /// * `input` - Reference to the [`ReportInput`] containing test outcomes and policy decision.
    ///
    /// Report-supplied strings (result ids, summaries, diagnostic lines and
    /// verbose skip reasons) are written as literal text through
    /// [`markdown_text`], so their content cannot alter the report's
    /// structure.
    ///
    /// # Returns
    ///
    /// A formatted Markdown [`String`], ready to be rendered in a GitHub job summary or terminal log.
    pub fn render(input: &ReportInput) -> String {
        Self::render_with_limit(input, MARKDOWN_STEP_SUMMARY_MAX_BYTES)
    }

    /// Renders like [`MarkdownReporter::render`], but keeps the output at or
    /// below `max_bytes` bytes.
    ///
    /// The header, surface table, verdict and cache notice are always kept.
    /// Optional sections (failures, warnings, skipped details) drop trailing
    /// entries that do not fit and end with a `... (N more omitted)` notice,
    /// so Markdown tables and lists are never cut mid-line.
    pub fn render_with_limit(input: &ReportInput, max_bytes: usize) -> String {
        let mut out = String::new();

        let _ = writeln!(out, "## Stellar Protocol Canary");
        let _ = writeln!(out);
        let _ = writeln!(out, "Protocol {} compatibility", input.target_protocol);
        let _ = writeln!(out);
        let _ = writeln!(out, "| Surface | Result |");
        let _ = writeln!(out, "|---|---|");

        for surface in SURFACE_ORDER {
            let results: Vec<_> = input.results_for(surface).collect();
            if results.is_empty() {
                continue;
            }
            let _ = writeln!(
                out,
                "| {} | {} |",
                surface_heading(surface),
                surface_cell(&results)
            );
        }
        let _ = writeln!(out);

        let _ = writeln!(
            out,
            "**Result: {}**",
            input.overall_status().as_str().to_uppercase()
        );
        if let Some(notice) = input.cache_notice() {
            let _ = writeln!(out);
            let _ = writeln!(out, "_{notice}_");
        }

        let failures: Vec<_> = input
            .results
            .iter()
            .filter(|r| matches!(r.status, Status::Fail | Status::Error))
            .collect();
        push_issue_section(&mut out, max_bytes, "Failures", &failures);

        let warnings: Vec<_> = input
            .results
            .iter()
            .filter(|r| r.status == Status::Warning)
            .collect();
        push_issue_section(&mut out, max_bytes, "Warnings", &warnings);

        if !input.skipped.is_empty() {
            let section = format!("\nSkipped {} fixture(s).\n", input.skipped.len());
            if out.len() + section.len() <= max_bytes {
                out.push_str(&section);
                if input.verbose {
                    let mut omitted = 0usize;
                    for skip in &input.skipped {
                        let line = format!(
                            "- **{}**: {}\n",
                            markdown_text(&skip.fixture_id),
                            markdown_text(&skip.reason)
                        );
                        if out.len() + line.len() <= max_bytes {
                            out.push_str(&line);
                        } else {
                            omitted += 1;
                        }
                    }
                    push_notice(&mut out, max_bytes, omitted, 0);
                }
            }
        }

        enforce_limit(&mut out, max_bytes);
        out
    }
}

/// The heading shown for one [`Verdict`]: the first line of the summary, so
/// a regression is visible before anything is expanded.
fn comparison_heading(verdict: Verdict) -> &'static str {
    match verdict {
        Verdict::Regression => "## ❌ Report comparison: Regression",
        Verdict::CoverageLost => "## ⚠️ Report comparison: Coverage lost",
        Verdict::Improved => "## ✅ Report comparison: Improved",
        Verdict::NoChange => "## ✅ Report comparison: No change",
    }
}

/// The Markdown cell for one [`Classification`] in the outcome table.
///
/// Regression counts stay prominent: a regressed cell is bolded with a cross
/// mark, improvements get a check, and neutral transitions render explaining
/// text. Cell content is passed through [`comparison_cell`] before it is
/// written, so check ids from untrusted reports cannot break the table or
/// inject markup.
fn classification_cell(classification: Classification) -> String {
    match classification {
        Classification::Unchanged => "Unchanged".to_string(),
        Classification::Degraded => "⚠️ Degraded".to_string(),
        Classification::Regressed => "**❌ Regressed**".to_string(),
        Classification::Improved => "**✅ Improved**".to_string(),
        Classification::Resolved => "**✅ Resolved**".to_string(),
        Classification::Added => "**✅ Added**".to_string(),
        Classification::AddedFailing => "**❌ Added failing**".to_string(),
        Classification::Removed => "Removed".to_string(),
        Classification::RemovedFailing => "⚠️ Removed failing".to_string(),
        Classification::Skipped => "Skipped".to_string(),
        Classification::SkippedFailing => "**❌ Skipped failing**".to_string(),
        Classification::UnchangedSkip => "Unchanged (skip)".to_string(),
    }
}

/// The lowercase state name, matching `diffVersion` 1 storage (CF-05
/// section 5).
fn state_label(state: State) -> &'static str {
    match state {
        State::Pass => "pass",
        State::Warning => "warning",
        State::Fail => "fail",
        State::Error => "error",
        State::Skipped => "skipped",
        State::Absent => "absent",
    }
}

/// Escapes report-supplied text for one GitHub table cell.
///
/// GitHub Flavored Markdown reads a raw `|` as a column division and treats
/// line breaks as the end of the row, so pipes are backslash-escaped and
/// carriage returns / line feeds collapse away. HTML-significant characters
/// become entities so raw HTML cannot be injected, and Markdown formatting
/// characters are backslash-escaped so table cells stay literal text.
/// Backslashes are escaped first, or the other escapes would double every
/// escape a report already carried.
fn comparison_cell(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for character in text.chars() {
        match character {
            '\\' => out.push_str("\\\\"),
            '|' => out.push_str("\\|"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '&' => out.push_str("&amp;"),
            '`' | '*' | '_' | '[' | ']' | '~' => {
                out.push('\\');
                out.push(character);
            }
            '\n' | '\r' => {}
            other => out.push(other),
        }
    }
    out
}

impl MarkdownReporter {
    /// Renders a report comparison (CF-05) as GitHub Flavored Markdown,
    /// suitable for a pull-request comment or a job step summary.
    ///
    /// The shape, in order: a verdict heading, a summary table whose
    /// regression row is bolded, the two reports' headers, a table of every
    /// changed check (with a collapsed `<details>` section for unchanged
    /// ones), and a missing-checks table when coverage was lost. Check ids
    /// come from untrusted report files, so every cell is passed through
    /// [`comparison_cell`]. The output is deterministic for a given
    /// [`Comparison`] — no timestamps, no paths.
    ///
    /// # Examples
    ///
    /// ```text
    /// let text = MarkdownReporter::render_comparison(&comparison);
    /// println!("{text}");
    /// ```
    pub fn render_comparison(comparison: &Comparison) -> String {
        Self::render_comparison_with_limit(comparison, MARKDOWN_STEP_SUMMARY_MAX_BYTES)
    }

    /// Renders a comparison like
    /// [`MarkdownReporter::render_comparison`], but keeps the output at or
    /// below `max_bytes` bytes.
    ///
    /// The verdict, summary tables and side metadata are always kept. Table
    /// rows that do not fit are dropped whole (never cut mid-row) and counted
    /// in a `... (N more omitted)` notice.
    pub fn render_comparison_with_limit(comparison: &Comparison, max_bytes: usize) -> String {
        let mut out = String::new();
        let summary = &comparison.summary;

        let _ = writeln!(out, "{}", comparison_heading(comparison.verdict));
        let _ = writeln!(out);

        // The summary table is the first thing a reviewer reads; the
        // regression row is bolded there so a non-zero count cannot be
        // skimmed past.
        let _ = writeln!(out, "| Outcome | Checks |");
        let _ = writeln!(out, "|---|---:|");
        if summary.regressed > 0 {
            let _ = writeln!(out, "| **Regressed** | **{}** |", summary.regressed);
        } else {
            let _ = writeln!(out, "| Regressed | 0 |");
        }
        let _ = writeln!(out, "| Resolved | {} |", summary.resolved);
        let _ = writeln!(out, "| Added | {} |", summary.added);
        let _ = writeln!(out, "| Removed | {} |", summary.removed);
        let _ = writeln!(out, "| Unchanged | {} |", summary.unchanged);
        let _ = writeln!(out, "| Coverage lost | {} |", summary.missing);
        let _ = writeln!(out);

        let _ = writeln!(out, "| | Tool version | Protocol | Status |");
        let _ = writeln!(out, "|---|---|---|---|");
        let _ = writeln!(
            out,
            "| Baseline | {} | {} | {} |",
            comparison_cell(&comparison.baseline.tool_version),
            comparison.baseline.target_protocol,
            comparison_cell(&comparison.baseline.status)
        );
        let _ = writeln!(
            out,
            "| Current | {} | {} | {} |",
            comparison_cell(&comparison.current.tool_version),
            comparison.current.target_protocol,
            comparison_cell(&comparison.current.status)
        );
        let _ = writeln!(out);

        if comparison.observed_protocol_changed {
            let _ = writeln!(
                out,
                "_The two reports observed different live protocol versions._"
            );
            let _ = writeln!(out);
        }
        if comparison.empty_baseline {
            let _ = writeln!(
                out,
                "_The baseline report is empty, so no change can be attributed to it._"
            );
            let _ = writeln!(out);
        }
        if comparison.empty_current {
            let _ = writeln!(
                out,
                "_The current report is empty, so no result can be judged against it._"
            );
            let _ = writeln!(out);
        }

        let mut changed = Vec::new();
        let mut unchanged = Vec::new();
        for entry in &comparison.entries {
            if matches!(
                entry.classification,
                Classification::Unchanged | Classification::UnchangedSkip
            ) {
                unchanged.push(entry);
            } else {
                changed.push(entry);
            }
        }

        if !changed.is_empty() {
            let header = "| Surface | Check | Was | Now | Outcome |\n|---|---|---|---|---|\n";
            if out.len() + header.len() <= max_bytes {
                out.push_str(header);
                let mut omitted = 0usize;
                for entry in &changed {
                    let row = format!(
                        "| {} | {} | {} | {} | {} |\n",
                        comparison_cell(&entry.surface),
                        comparison_cell(&entry.id),
                        state_label(entry.from),
                        state_label(entry.to),
                        classification_cell(entry.classification)
                    );
                    if out.len() + row.len() <= max_bytes {
                        out.push_str(&row);
                    } else {
                        omitted += 1;
                    }
                }
                push_notice(&mut out, max_bytes, omitted, 1);
                let _ = writeln!(out);
            } else {
                push_notice(&mut out, max_bytes, changed.len(), 0);
            }
        }

        if !unchanged.is_empty() {
            let open = format!(
                "<details>\n<summary>{} check(s) unchanged</summary>\n\n| Surface | Check | Was | Now |\n|---|---|---|---|\n",
                unchanged.len()
            );
            if out.len() + open.len() + "</details>\n\n".len() <= max_bytes {
                out.push_str(&open);
                let mut omitted = 0usize;
                let closing = "</details>\n\n";
                for entry in &unchanged {
                    let row = format!(
                        "| {} | {} | {} | {} |\n",
                        comparison_cell(&entry.surface),
                        comparison_cell(&entry.id),
                        state_label(entry.from),
                        state_label(entry.to)
                    );
                    if out.len() + row.len() + closing.len() <= max_bytes {
                        out.push_str(&row);
                    } else {
                        omitted += 1;
                    }
                }
                push_notice(&mut out, max_bytes, omitted, closing.len());
                out.push_str(closing);
            } else {
                push_notice(&mut out, max_bytes, unchanged.len(), 0);
            }
        }

        if !comparison.missing.is_empty() {
            let header = "### Lost coverage\n\nThese checks passed in the baseline and do not run in the current report:\n\n| Surface | Check |\n|---|---|\n";
            if out.len() + header.len() <= max_bytes {
                out.push_str(header);
                let mut omitted = 0usize;
                for missing in &comparison.missing {
                    let row = format!(
                        "| {} | {} |\n",
                        comparison_cell(&missing.surface),
                        comparison_cell(&missing.id)
                    );
                    if out.len() + row.len() <= max_bytes {
                        out.push_str(&row);
                    } else {
                        omitted += 1;
                    }
                }
                push_notice(&mut out, max_bytes, omitted, 1);
                let _ = writeln!(out);
            } else {
                push_notice(&mut out, max_bytes, comparison.missing.len(), 0);
            }
        }

        enforce_limit(&mut out, max_bytes);
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{ProjectSummary, ReportInput, SkipSummary};
    use canary_core::{
        CompatibilityResult, GitContext, PolicyDecision, ProjectType, ProtocolVersion, Surface,
    };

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

    fn base_input(results: Vec<CompatibilityResult>, decision: PolicyDecision) -> ReportInput {
        ReportInput {
            tool_version: "0.1.0".into(),
            target_protocol: ProtocolVersion(28),
            project: ProjectSummary {
                name: "example".into(),
                project_type: ProjectType::Soroban,
            },
            network: None,
            results,
            skipped: vec![],
            verification: vec![],
            decision,
            git: GitContext::default(),
            verbose: false,
            run: None,
        }
    }

    #[test]
    fn renders_the_documented_table_shape_on_a_clean_pass() {
        let input = base_input(
            vec![
                result("p28-xdr-1", Surface::Xdr, Status::Pass),
                result("p28-rpc-1", Surface::Rpc, Status::Pass),
                result("p28-soroban-1", Surface::Soroban, Status::Pass),
            ],
            PolicyDecision::Pass,
        );
        let text = MarkdownReporter::render(&input);
        assert!(text.starts_with("## Stellar Protocol Canary"));
        assert!(text.contains("| Surface | Result |"));
        assert!(text.contains("| XDR | ✅ Pass |"));
        assert!(text.contains("| RPC | ✅ Pass |"));
        assert!(text.contains("| Soroban | ✅ Pass |"));
        assert!(text.contains("**Result: PASS**"));
        assert!(!text.contains("### Failures"));
    }

    #[test]
    fn a_failure_produces_a_failures_section_with_details() {
        let mut failing = result("p28-xdr-1", Surface::Xdr, Status::Fail);
        failing.details = Some("decode mismatch".to_string());
        let input = base_input(vec![failing], PolicyDecision::Fail);
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("| XDR | ❌ Fail |"));
        assert!(text.contains("**Result: FAIL**"));
        assert!(text.contains("### Failures"));
        assert!(text.contains("p28-xdr-1"));
        assert!(text.contains("decode mismatch"));
    }

    #[test]
    fn a_failure_with_multiline_details_renders_as_nested_bullets() {
        let mut failing = result("p28-xdr-2", Surface::Xdr, Status::Fail);
        failing.details =
            Some("error summary\nbyte offset: 12\nexpected something else".to_string());
        let input = base_input(vec![failing], PolicyDecision::Fail);
        let text = MarkdownReporter::render(&input);
        let expected = "- **p28-xdr-2**: p28-xdr-2 summary\n  - error summary\n  - byte offset: 12\n  - expected something else\n";
        assert!(text.contains(expected));
    }

    /// Report text is data: markup inside a result id, summary or diagnostic
    /// line must stay visible as text instead of becoming emphasis, a link
    /// or raw HTML in the job summary.
    #[test]
    fn markdown_syntax_in_report_text_renders_as_literal_text() {
        let mut failing = result("p28-`xdr`-1", Surface::Xdr, Status::Fail);
        failing.summary =
            "**bold** _em_ [link](https://example.invalid) <b>html</b> & ~del~".into();
        failing.details = Some("`code` and <details>open</details>\n* second line".into());
        let input = base_input(vec![failing], PolicyDecision::Fail);
        let text = MarkdownReporter::render(&input);

        assert!(
            text.contains(
                "- **p28-\\`xdr\\`-1**: \\*\\*bold\\*\\* \\_em\\_ \\[link\\](https://example.invalid) &lt;b&gt;html&lt;/b&gt; &amp; \\~del\\~"
            ),
            "{text}"
        );
        assert!(
            text.contains("  - \\`code\\` and &lt;details&gt;open&lt;/details&gt;"),
            "{text}"
        );
        // A leading `*` would otherwise open emphasis inside the bullet.
        assert!(text.contains("  - \\* second line"), "{text}");
        assert!(
            !text.contains("<details>open"),
            "raw HTML must not survive escaping: {text}"
        );
    }

    /// A diagnostic can carry line breaks; they must not be able to end the
    /// failure bullet and start a heading or a new top-level list.
    #[test]
    fn line_breaks_in_ids_and_summaries_stay_inside_their_bullet() {
        let mut failing = result(
            "p28-xdr-1\n### Injected heading",
            Surface::Xdr,
            Status::Fail,
        );
        failing.summary = "first line\n- injected top-level bullet".into();
        let input = base_input(vec![failing], PolicyDecision::Fail);
        let text = MarkdownReporter::render(&input);

        assert!(!text.contains("\n### Injected"), "{text}");
        assert!(!text.contains("\n- injected"), "{text}");
        assert!(
            text.contains(
                "- **p28-xdr-1 ### Injected heading**: first line - injected top-level bullet\n"
            ),
            "{text}"
        );
    }

    #[test]
    fn pipes_and_table_and_html_metacharacters_are_escaped() {
        assert_eq!(
            markdown_text("a|b"),
            "a\\|b",
            "pipes in report text must not divide a table cell"
        );
        assert_eq!(
            comparison_cell("<b>*x*</b>|a`b`_c_[d]_~e~&f"),
            "&lt;b&gt;\\*x\\*&lt;/b&gt;\\|a\\`b\\`\\_c\\_\\[d\\]\\_\\~e\\~&amp;f",
            "comparison cells must neutralise HTML and Markdown metacharacters"
        );
    }

    #[test]
    fn verbose_skip_reasons_are_escaped_too() {
        let mut input = base_input(vec![], PolicyDecision::Pass);
        input.verbose = true;
        input.skipped.push(SkipSummary {
            fixture_id: "p28-soroban-<1>".into(),
            surface: Surface::Soroban,
            reason: "needs `x` & *y*\nsecond line".into(),
            code: canary_core::SkipCode::MissingCapability,
        });
        let text = MarkdownReporter::render(&input);
        assert!(
            text.contains("- **p28-soroban-&lt;1&gt;**: needs \\`x\\` &amp; \\*y\\* second line"),
            "{text}"
        );
    }

    #[test]
    fn skipped_only_surface_is_not_reported_as_pass() {
        let input = base_input(
            vec![
                result("p28-xdr-1", Surface::Xdr, Status::Pass),
                result("p28-soroban-1", Surface::Soroban, Status::Skipped),
                result("p28-soroban-2", Surface::Soroban, Status::Skipped),
            ],
            PolicyDecision::Pass,
        );
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("| XDR | ✅ Pass |"), "{text}");
        assert!(text.contains("| Soroban | ⏭️ Skipped |"), "{text}");
        assert!(!text.contains("| Soroban | ✅ Pass |"), "{text}");
    }

    #[test]
    fn warnings_render_summary_and_details_section() {
        let mut warning = result("p28-rpc-1", Surface::Rpc, Status::Warning);
        warning.summary = "deprecated method".into();
        warning.details = Some("first warning line\nsecond warning line".into());
        let input = base_input(vec![warning], PolicyDecision::Warning);
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("| RPC | ⚠️ Warning |"), "{text}");
        assert!(text.contains("### Warnings"), "{text}");
        assert!(
            text.contains("- **p28-rpc-1**: deprecated method"),
            "{text}"
        );
        assert!(text.contains("  - first warning line"), "{text}");
        assert!(text.contains("  - second warning line"), "{text}");
    }

    #[test]
    fn render_with_limit_truncates_details_and_labels_unmarked_omissions() {
        let mut failing = result("p28-xdr-1", Surface::Xdr, Status::Fail);
        failing.details = Some(
            (0..200)
                .map(|i| format!("detail line {i}"))
                .collect::<Vec<_>>()
                .join("\n"),
        );
        let input = base_input(vec![failing], PolicyDecision::Fail);
        let limit = 512;
        let text = MarkdownReporter::render_with_limit(&input, limit);
        assert!(text.len() <= limit, "{} > {limit}", text.len());
        assert!(text.starts_with("## Stellar Protocol Canary"), "{text}");
        assert!(text.contains("| XDR | ❌ Fail |"), "{text}");
        assert!(text.contains("**Result: FAIL**"), "{text}");
        assert!(text.contains("more omitted)"), "{text}");
    }

    #[test]
    fn large_report_stays_within_the_step_summary_limit() {
        let results: Vec<_> = (0..20_000)
            .map(|i| {
                let mut r = result(&format!("p28-xdr-{i}"), Surface::Xdr, Status::Fail);
                r.details = Some("x".repeat(200));
                r
            })
            .collect();
        let input = base_input(results, PolicyDecision::Fail);
        let text = MarkdownReporter::render(&input);
        assert!(text.len() <= MARKDOWN_STEP_SUMMARY_MAX_BYTES);
        assert!(text.contains("**Result: FAIL**"));
        assert!(text.contains("more omitted)"));
    }

    #[test]
    fn an_execution_error_renders_as_error_result() {
        let input = base_input(
            vec![result("p28-rpc-1", Surface::Rpc, Status::Error)],
            PolicyDecision::Pass,
        );
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("**Result: ERROR**"));
    }

    #[test]
    fn mentions_skipped_fixture_count_when_present() {
        let mut input = base_input(vec![], PolicyDecision::Pass);
        input.skipped.push(SkipSummary {
            fixture_id: "p28-soroban-1".into(),
            surface: Surface::Soroban,
            reason: "requires a capability not declared by this project".into(),
            code: canary_core::SkipCode::MissingCapability,
        });
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("Skipped 1 fixture(s)."));
        assert!(!text.contains("requires a capability"));
    }

    #[test]
    fn mentions_skipped_fixture_reasons_when_verbose() {
        let mut input = base_input(vec![], PolicyDecision::Pass);
        input.verbose = true;
        input.skipped.push(SkipSummary {
            fixture_id: "p28-soroban-1".into(),
            surface: Surface::Soroban,
            reason: "requires a capability not declared by this project".into(),
            code: canary_core::SkipCode::MissingCapability,
        });
        let text = MarkdownReporter::render(&input);
        assert!(text.contains("Skipped 1 fixture(s)."));
        assert!(text
            .contains("- **p28-soroban-1**: requires a capability not declared by this project"));
    }

    /// The mirror of the test above: `render` guards the line with
    /// `if !input.skipped.is_empty()`, and every other test in this module
    /// happens to use an empty skipped list — so the omission was only ever
    /// an accidental side effect, never asserted. A regression that printed
    /// "Skipped 0 fixture(s)." on every clean run would have passed the
    /// whole suite.
    #[test]
    fn omits_the_skipped_fixture_line_when_nothing_was_skipped() {
        let input = base_input(
            vec![result("p28-xdr-1", Surface::Xdr, Status::Pass)],
            PolicyDecision::Pass,
        );
        assert!(input.skipped.is_empty());

        let text = MarkdownReporter::render(&input);
        assert!(
            !text.contains("Skipped"),
            "a run with no skipped fixtures must not mention them at all; \
             rendered report:\n{text}"
        );
        // Sanity: the report itself still rendered.
        assert!(text.starts_with("## Stellar Protocol Canary"));
        assert!(text.contains("**Result: PASS**"));
    }

    mod comparison {
        use super::*;
        use crate::diff::{compare, CompareOptions};
        use crate::NetworkSummary;
        use canary_core::{
            CompatibilityResult, GitContext, PolicyDecision, ProjectType, ProtocolVersion, Surface,
        };

        fn result(id: &str, surface: Surface, status: Status) -> CompatibilityResult {
            CompatibilityResult {
                test_id: id.to_string(),
                protocol: ProtocolVersion(28),
                surface,
                status,
                summary: format!("{id} summary"),
                details: None,
                duration_ms: 1,
                fixture_id: Some(id.to_string()),
                source: canary_core::ResultSource::Live,
            }
        }

        fn report(results: Vec<CompatibilityResult>) -> crate::ReportInput {
            crate::ReportInput {
                tool_version: "0.2.0".into(),
                target_protocol: ProtocolVersion(28),
                project: crate::ProjectSummary {
                    name: "example".into(),
                    project_type: ProjectType::Soroban,
                },
                network: None,
                results,
                skipped: Vec::new(),
                verification: Vec::new(),
                decision: PolicyDecision::Pass,
                git: GitContext::default(),
                verbose: false,
                run: None,
            }
        }

        fn regression_comparison() -> crate::diff::Comparison {
            let baseline = report(vec![
                result("rpc-kept", Surface::Rpc, Status::Pass),
                result("rpc-broke", Surface::Rpc, Status::Pass),
                result("rpc-fixed", Surface::Rpc, Status::Fail),
            ]);
            let current = report(vec![
                result("rpc-kept", Surface::Rpc, Status::Pass),
                result("rpc-broke", Surface::Rpc, Status::Fail),
                result("rpc-fixed", Surface::Rpc, Status::Pass),
            ]);
            compare(&baseline, &current, CompareOptions::default()).unwrap()
        }

        #[test]
        fn the_verdict_heading_names_each_outcome() {
            let cases = [
                (
                    regression_comparison(),
                    "## ❌ Report comparison: Regression",
                ),
                (
                    {
                        let baseline = report(vec![result("a", Surface::Rpc, Status::Fail)]);
                        let current = report(vec![result("a", Surface::Rpc, Status::Pass)]);
                        compare(&baseline, &current, CompareOptions::default()).unwrap()
                    },
                    "## ✅ Report comparison: Improved",
                ),
            ];
            for (comparison, heading) in cases {
                let text = MarkdownReporter::render_comparison(&comparison);
                assert!(text.starts_with(heading), "{text}");
            }

            let baseline = report(vec![result("a", Surface::Rpc, Status::Pass)]);
            let current = report(vec![]);
            let lost = compare(&baseline, &current, CompareOptions::default()).unwrap();
            let text = MarkdownReporter::render_comparison(&lost);
            assert!(
                text.starts_with("## ⚠️ Report comparison: Coverage lost"),
                "{text}"
            );

            let text = MarkdownReporter::render_comparison(
                &compare(
                    &report(vec![result("a", Surface::Rpc, Status::Pass)]),
                    &report(vec![result("a", Surface::Rpc, Status::Pass)]),
                    CompareOptions::default(),
                )
                .unwrap(),
            );
            assert!(
                text.starts_with("## ✅ Report comparison: No change"),
                "{text}"
            );
        }

        #[test]
        fn the_summary_table_bolds_a_nonzero_regression_count() {
            let text = MarkdownReporter::render_comparison(&regression_comparison());
            assert!(text.contains("| **Regressed** | **1** |"), "{text}");

            let text = MarkdownReporter::render_comparison(
                &compare(
                    &report(vec![result("a", Surface::Rpc, Status::Pass)]),
                    &report(vec![result("a", Surface::Rpc, Status::Pass)]),
                    CompareOptions::default(),
                )
                .unwrap(),
            );
            assert!(text.contains("| Regressed | 0 |"), "{text}");
        }

        #[test]
        fn changed_checks_render_as_a_table_and_improvements_are_marked() {
            let text = MarkdownReporter::render_comparison(&regression_comparison());
            assert!(
                text.contains("| Surface | Check | Was | Now | Outcome |"),
                "{text}"
            );
            assert!(
                text.contains("| rpc | rpc-broke | pass | fail | **❌ Regressed** |"),
                "{text}"
            );
            assert!(
                text.contains("| rpc | rpc-fixed | fail | pass | **✅ Resolved** |"),
                "{text}"
            );
        }

        #[test]
        fn unchanged_checks_collapse_into_details() {
            let text = MarkdownReporter::render_comparison(&regression_comparison());
            assert!(text.contains("<details>"), "{text}");
            assert!(
                text.contains("<summary>1 check(s) unchanged</summary>"),
                "{text}"
            );
            assert!(text.contains("| rpc | rpc-kept | pass | pass |"), "{text}");
            assert!(text.contains("</details>"), "{text}");
        }

        #[test]
        fn coverage_lost_lists_the_missing_checks() {
            let baseline = report(vec![
                result("rpc-kept", Surface::Rpc, Status::Pass),
                result("rpc-broke", Surface::Rpc, Status::Pass),
            ]);
            let current = report(vec![result("rpc-broke", Surface::Rpc, Status::Fail)]);
            let comparison = compare(&baseline, &current, CompareOptions::default()).unwrap();
            let text = MarkdownReporter::render_comparison(&comparison);
            assert!(text.contains("### Lost coverage"), "{text}");
            assert!(text.contains("| rpc | rpc-kept |"), "{text}");
            assert!(text.contains("| **Regressed** |"), "{text}");
        }

        #[test]
        fn table_cells_escape_pipes_and_line_breaks() {
            let baseline = report(vec![result("a|pipe\nnewline", Surface::Rpc, Status::Pass)]);
            let current = report(vec![result("normal", Surface::Rpc, Status::Pass)]);
            let comparison = compare(&baseline, &current, CompareOptions::default()).unwrap();
            let text = MarkdownReporter::render_comparison(&comparison);
            // The escaped id stays inside one cell of one row: the `|` is
            // backslash-escaped and the line break collapses away, so the row
            // keeps its five columns.
            assert!(
                text.contains("| rpc | a\\|pipenewline | pass | absent | Removed |"),
                "{text}"
            );
        }

        #[test]
        fn the_sides_summary_and_observational_notes_render() {
            let mut baseline = report(vec![result("a", Surface::Rpc, Status::Pass)]);
            baseline.network = Some(NetworkSummary {
                name: canary_core::NetworkName::Testnet,
                observed_protocol: Some(ProtocolVersion(28)),
                error: None,
            });
            let mut current = report(vec![result("a", Surface::Rpc, Status::Pass)]);
            current.network = Some(NetworkSummary {
                name: canary_core::NetworkName::Testnet,
                observed_protocol: Some(ProtocolVersion(29)),
                error: None,
            });
            let comparison = compare(&baseline, &current, CompareOptions::default()).unwrap();
            let text = MarkdownReporter::render_comparison(&comparison);
            assert!(text.contains("| Baseline | 0.2.0 | 28 | pass |"), "{text}");
            assert!(text.contains("| Current | 0.2.0 | 28 | pass |"), "{text}");
            assert!(
                text.contains("_The two reports observed different live protocol versions._"),
                "{text}"
            );
        }

        #[test]
        fn empty_sides_are_noted_and_never_report_regressions() {
            let comparison =
                compare(&report(vec![]), &report(vec![]), CompareOptions::default()).unwrap();
            let text = MarkdownReporter::render_comparison(&comparison);
            assert!(text.contains("_The baseline report is empty"), "{text}");
            assert!(text.contains("_The current report is empty"), "{text}");
            assert!(text.contains("| Regressed | 0 |"), "{text}");
            assert!(!text.contains("**❌ Regressed**"), "{text}");
        }

        #[test]
        fn comparison_output_stays_within_a_byte_limit_without_broken_rows() {
            let many: Vec<_> = (0..2000)
                .map(|i| result(&format!("rpc-check-{i}"), Surface::Rpc, Status::Pass))
                .collect();
            let baseline = report(many.clone());
            let mut current_results = many;
            current_results[0].status = Status::Fail;
            let current = report(current_results);
            let comparison = compare(&baseline, &current, CompareOptions::default()).unwrap();
            let limit = 4096;
            let text = MarkdownReporter::render_comparison_with_limit(&comparison, limit);
            assert!(text.len() <= limit, "{} > {limit}", text.len());
            assert!(text.contains("Report comparison"), "{text}");
            assert!(text.contains("| **Regressed** | **1** |"), "{text}");
            assert!(text.contains("more omitted)"), "{text}");
            for line in text.lines().filter(|l| l.starts_with('|')) {
                assert!(line.ends_with('|'), "broken table row: {line}");
            }
            assert_eq!(
                text.matches("<details>").count(),
                text.matches("</details>").count()
            );
        }

        #[test]
        fn rendering_is_deterministic_for_one_comparison() {
            let comparison = regression_comparison();
            assert_eq!(
                MarkdownReporter::render_comparison(&comparison),
                MarkdownReporter::render_comparison(&comparison)
            );
        }
    }
}
