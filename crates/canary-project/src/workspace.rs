//! Cargo workspace member discovery (contract CF-07, unit C).
//!
//! A virtual workspace root has no dependencies of its own: the
//! `soroban-sdk` or `stellar-sdk` dependency lives in the member crates. This
//! module reads `[workspace] members` and `exclude` from the root
//! `Cargo.toml`, resolves the member paths, and reads each member's
//! `Cargo.toml` for its declared dependency names.
//!
//! The scan is pure: it runs no process, never calls `cargo`, never follows
//! a symbolic link and never leaves the project root. Every bound of CF-07
//! section 5 that is reached is reported as a [`Diagnostic`]; it never turns
//! into a silent "nothing found".

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::manifest::{
    parse_cargo_dependencies, parse_npm_workspace_patterns_from_value,
    parse_pnpm_workspace_patterns, parse_workspace_package_json_dependencies,
    project_manifest_from_deps, ManifestDep, NpmWorkspaceParseError, PnpmWorkspaceParseError,
    ProjectManifest,
};

/// Most workspace members that are scanned (decision D-06).
pub const MAX_WORKSPACE_MEMBERS: usize = 64;
/// Deepest member path, in segments below the root (CF-07 section 5).
pub const MAX_WORKSPACE_DEPTH: usize = 4;
/// Most directories visited while expanding member globs.
pub const MAX_DIRECTORIES_VISITED: usize = 2_000;
/// Most directory entries read while expanding member globs.
pub const MAX_ENTRIES_READ: usize = 10_000;
/// Largest manifest that is read (1 MiB).
pub const MAX_MANIFEST_BYTES: u64 = 1024 * 1024;

/// Directory names that are never scanned, anywhere (CF-07 section 5).
const EXCLUDED_DIR_NAMES: &[&str] = &[
    ".git",
    "node_modules",
    "target",
    "vendor",
    "dist",
    "build",
    ".venv",
    "venv",
    "__pycache__",
    ".gradle",
    ".cache",
];

/// What a [`Diagnostic`] is about. The spellings are CF-07 section 6 codes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DiagnosticCode {
    ManifestUnparseable,
    ManifestTooLarge,
    ScanBoundReached,
    SymlinkSkipped,
    UnsupportedSyntax,
    WorkspaceMemberMissing,
    PathOutsideRoot,
    OverrideNotice,
}

impl DiagnosticCode {
    /// The kebab-case code used in evidence output.
    pub fn as_str(self) -> &'static str {
        match self {
            DiagnosticCode::ManifestUnparseable => "manifest-unparseable",
            DiagnosticCode::ManifestTooLarge => "manifest-too-large",
            DiagnosticCode::ScanBoundReached => "scan-bound-reached",
            DiagnosticCode::SymlinkSkipped => "symlink-skipped",
            DiagnosticCode::UnsupportedSyntax => "unsupported-syntax",
            DiagnosticCode::WorkspaceMemberMissing => "workspace-member-missing",
            DiagnosticCode::PathOutsideRoot => "path-outside-root",
            DiagnosticCode::OverrideNotice => "override-notice",
        }
    }
}

/// Something the scan skipped or could not do, with a root-relative detail.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diagnostic {
    pub code: DiagnosticCode,
    pub detail: String,
}

/// One workspace member whose manifest was read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkspaceMember {
    /// Root-relative directory, `/`-separated, no leading `./`.
    pub path: String,
    /// The dependency names the member's `Cargo.toml` declares.
    pub manifest: ProjectManifest,
}

/// The outcome of scanning a Cargo workspace.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WorkspaceScan {
    /// Members in UTF-8 byte order of their path, at most
    /// [`MAX_WORKSPACE_MEMBERS`].
    pub members: Vec<WorkspaceMember>,
    pub diagnostics: Vec<Diagnostic>,
}

impl WorkspaceScan {
    /// The union of every member's dependency names, sorted and unique.
    pub fn dependency_names(&self) -> Vec<String> {
        let mut names: Vec<String> = self
            .members
            .iter()
            .flat_map(|member| member.manifest.dependency_names.iter().cloned())
            .collect();
        names.sort();
        names.dedup();
        names
    }

    /// Whether any member declares the dependency `name`.
    pub fn has_dependency(&self, name: &str) -> bool {
        self.members
            .iter()
            .any(|member| member.manifest.has_dependency(name))
    }
}

/// Crate-internal workspace member retaining the parsed [`ManifestDep`] entries
/// so `detect_details` can emit capability evidence without re-reading or
/// re-parsing each member manifest.
pub(crate) struct DetailedWorkspaceMember {
    pub(crate) path: String,
    pub(crate) manifest: ProjectManifest,
    pub(crate) dependencies: Vec<ManifestDep>,
}

/// Crate-internal counterpart to [`WorkspaceScan`] carrying per-section
/// dependency details for each discovered member.
#[derive(Default)]
pub(crate) struct DetailedWorkspaceScan {
    pub(crate) members: Vec<DetailedWorkspaceMember>,
    pub(crate) diagnostics: Vec<Diagnostic>,
}

impl DetailedWorkspaceScan {
    fn into_workspace_scan(self) -> WorkspaceScan {
        WorkspaceScan {
            members: self
                .members
                .into_iter()
                .map(|member| WorkspaceMember {
                    path: member.path,
                    manifest: member.manifest,
                })
                .collect(),
            diagnostics: self.diagnostics,
        }
    }
}

/// Discovers the members of the Cargo workspace rooted at `root`.
///
/// Returns an empty scan, with no diagnostic, when `root` has no
/// `Cargo.toml` or its manifest is a directory. A symlinked, unreadable,
/// oversized, or unparseable root `Cargo.toml` returns an empty scan with a
/// [`Diagnostic`].
pub fn scan_cargo_workspace(root: &Path) -> WorkspaceScan {
    let mut scan = DetailedWorkspaceScan::default();
    let manifest_path = root.join("Cargo.toml");
    let metadata = match std::fs::symlink_metadata(&manifest_path) {
        Ok(metadata) => metadata,
        Err(_) => return scan.into_workspace_scan(),
    };
    if metadata.file_type().is_symlink() {
        push(
            &mut scan.diagnostics,
            DiagnosticCode::SymlinkSkipped,
            "Cargo.toml is a symbolic link and was not followed",
        );
        return scan.into_workspace_scan();
    }
    if !metadata.is_file() {
        return scan.into_workspace_scan();
    }
    let text = match read_limited(&manifest_path) {
        Ok(Some(text)) => text,
        Ok(None) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestTooLarge,
                format!("Cargo.toml is larger than {MAX_MANIFEST_BYTES} bytes"),
            );
            return scan.into_workspace_scan();
        }
        Err(error) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                format!("Cargo.toml could not be read: {error}"),
            );
            return scan.into_workspace_scan();
        }
    };
    let value = match toml::from_str::<toml::Value>(&text) {
        Ok(value) => value,
        Err(_) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                "Cargo.toml is not valid TOML",
            );
            return scan.into_workspace_scan();
        }
    };
    scan_cargo_workspace_detailed_from_value(root, Some(&value)).into_workspace_scan()
}

/// Scans a Cargo workspace using an already-parsed root `Cargo.toml` value so
/// callers that already read and parsed the root manifest do not repeat that
/// work.
pub(crate) fn scan_cargo_workspace_detailed_from_value(
    root: &Path,
    value: Option<&toml::Value>,
) -> DetailedWorkspaceScan {
    let mut scan = DetailedWorkspaceScan::default();
    let Some(workspace) = value.and_then(|v| v.get("workspace")) else {
        return scan;
    };
    let patterns = string_list(workspace.get("members"));
    let excludes = string_list(workspace.get("exclude"));
    if patterns.is_empty() {
        return scan;
    }

    let mut budget = Budget::default();
    let mut found: BTreeSet<String> = BTreeSet::new();
    for pattern in &patterns {
        expand_pattern(
            root,
            pattern,
            &mut found,
            &mut scan.diagnostics,
            &mut budget,
            true,
        );
    }

    let exclude_patterns: Vec<Vec<&str>> =
        excludes.iter().map(|p| p.split('/').collect()).collect();
    found.retain(|member| {
        let segments: Vec<&str> = member.split('/').collect();
        !exclude_patterns
            .iter()
            .any(|pattern| match_path(pattern, &segments))
    });

    let total = found.len();
    for member in found.into_iter().take(MAX_WORKSPACE_MEMBERS) {
        read_member(root, &member, &mut scan);
    }
    if total > MAX_WORKSPACE_MEMBERS {
        scan.diagnostics.push(Diagnostic {
            code: DiagnosticCode::ScanBoundReached,
            detail: format!(
                "workspace members limit {MAX_WORKSPACE_MEMBERS} ({total} found); the rest were not scanned"
            ),
        });
    }
    scan
}

/// Discovers pnpm workspace members from `pnpm-workspace.yaml` using CF-07 bounds.
pub fn scan_pnpm_workspace(root: &Path) -> WorkspaceScan {
    let mut discovered = BTreeSet::new();
    scan_pnpm_workspace_detailed_with_limit(root, MAX_WORKSPACE_MEMBERS, &mut discovered)
        .into_workspace_scan()
}

/// Scans `pnpm-workspace.yaml` at `root`, reading at most `member_limit`
/// member manifests and preserving parsed per-section dependency entries.
///
/// This is the limit-aware form used by detection to split the shared
/// [`MAX_WORKSPACE_MEMBERS`] budget across Cargo, pnpm and npm scans while
/// avoiding duplicate scanning of JS workspace members also matched by
/// `package.json` `workspaces`.
/// `member_limit` caps only how many of the discovered member directories get
/// their `package.json` read and appended to [`DetailedWorkspaceScan::members`]:
/// patterns are still expanded, and the other CF-07 scan bounds still apply.
/// Passing `0` therefore reads no member manifests (but can still report
/// diagnostics about the root manifest and patterns).
///
/// Candidate members are the union of the non-negated `packages` patterns
/// minus the negated (`!`-prefixed) ones, deduplicated and ordered by their
/// root-relative path. When there are more than `member_limit` candidates,
/// the first `member_limit` are read and one
/// [`DiagnosticCode::ScanBoundReached`] is appended to
/// [`DetailedWorkspaceScan::diagnostics`] saying how many were found and that the
/// rest were not scanned. Truncation is reported only through that
/// diagnostic; there is no separate truncated flag. Other diagnostics (for
/// example symlinks, unreadable or oversized manifests, unsupported syntax
/// and exhausted scan budgets) are returned in the same [`DetailedWorkspaceScan`].
pub(crate) fn scan_pnpm_workspace_detailed_with_limit(
    root: &Path,
    member_limit: usize,
    discovered: &mut BTreeSet<String>,
) -> DetailedWorkspaceScan {
    let mut scan = DetailedWorkspaceScan::default();
    let manifest_path = root.join("pnpm-workspace.yaml");
    let metadata = match std::fs::symlink_metadata(&manifest_path) {
        Ok(metadata) => metadata,
        Err(_) => return scan,
    };
    if metadata.file_type().is_symlink() {
        push(
            &mut scan.diagnostics,
            DiagnosticCode::SymlinkSkipped,
            "pnpm-workspace.yaml is a symbolic link and was not followed",
        );
        return scan;
    }
    if !metadata.is_file() {
        return scan;
    }
    let raw = match read_limited(&manifest_path) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestTooLarge,
                format!("pnpm-workspace.yaml is larger than {MAX_MANIFEST_BYTES} bytes"),
            );
            return scan;
        }
        Err(error) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                format!("pnpm-workspace.yaml could not be read: {error}"),
            );
            return scan;
        }
    };
    let patterns = match parse_pnpm_workspace_patterns(&raw) {
        Ok(patterns) => patterns,
        Err(PnpmWorkspaceParseError::InvalidYaml) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                "pnpm-workspace.yaml is not valid YAML",
            );
            return scan;
        }
        Err(PnpmWorkspaceParseError::Unsupported) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::UnsupportedSyntax,
                "pnpm-workspace.yaml must contain only a top-level packages list of strings",
            );
            return scan;
        }
    };

    let mut budget = Budget::default();
    let mut included = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for pattern in &patterns {
        if let Some(pattern) = pattern.strip_prefix('!') {
            if pattern.is_empty() {
                push(
                    &mut scan.diagnostics,
                    DiagnosticCode::UnsupportedSyntax,
                    "pnpm workspace exclusion pattern cannot be empty",
                );
                continue;
            }
            expand_pattern(
                root,
                pattern,
                &mut excluded,
                &mut scan.diagnostics,
                &mut budget,
                false,
            );
        } else {
            expand_pattern(
                root,
                pattern,
                &mut included,
                &mut scan.diagnostics,
                &mut budget,
                true,
            );
        }
    }
    included.retain(|member| !excluded.contains(member));
    discovered.extend(included.iter().cloned());
    let total = included.len();
    for member in included.into_iter().take(member_limit) {
        read_package_member(root, &member, &mut scan);
    }
    if total > member_limit {
        scan.diagnostics.push(Diagnostic {
            code: DiagnosticCode::ScanBoundReached,
            detail: format!(
                "workspace members limit {member_limit} ({total} found); the rest were not scanned"
            ),
        });
    }
    scan
}

/// Discovers npm workspace members from the root `package.json` `workspaces`
/// field, using the same CF-07 bounds as the other scanners.
///
/// The `workspaces` field may be an array of glob strings or an object with
/// a `packages` array; anything else is reported as [`DiagnosticCode::UnsupportedSyntax`].
/// `!`-prefixed patterns exclude matching members (Yarn/Bun monorepos), the
/// same way pnpm workspace patterns do; an empty `!` pattern is reported as
/// [`DiagnosticCode::UnsupportedSyntax`]. A root without `package.json`, or
/// without a `workspaces` field, is an empty scan rather than an error — like
/// the other scanners.
pub fn scan_npm_workspace(root: &Path) -> WorkspaceScan {
    let already_discovered = BTreeSet::new();
    scan_npm_workspace_detailed_with_limit(root, MAX_WORKSPACE_MEMBERS, &already_discovered)
        .into_workspace_scan()
}

/// Scans the root `package.json` `workspaces` field at `root`, reading at
/// most `member_limit` member manifests and skipping any member paths in
/// `already_discovered`.
fn scan_npm_workspace_detailed_with_limit(
    root: &Path,
    member_limit: usize,
    already_discovered: &BTreeSet<String>,
) -> DetailedWorkspaceScan {
    let mut scan = DetailedWorkspaceScan::default();
    let manifest_path = root.join("package.json");
    let metadata = match std::fs::symlink_metadata(&manifest_path) {
        Ok(metadata) => metadata,
        Err(_) => return scan,
    };
    if metadata.file_type().is_symlink() {
        push(
            &mut scan.diagnostics,
            DiagnosticCode::SymlinkSkipped,
            "package.json is a symbolic link and was not followed",
        );
        return scan;
    }
    if !metadata.is_file() {
        return scan;
    }
    let raw = match read_limited(&manifest_path) {
        Ok(Some(raw)) => raw,
        Ok(None) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestTooLarge,
                format!("package.json is larger than {MAX_MANIFEST_BYTES} bytes"),
            );
            return scan;
        }
        Err(error) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                format!("package.json could not be read: {error}"),
            );
            return scan;
        }
    };
    let value: serde_json::Value = match serde_json::from_str(&raw) {
        Ok(value) => value,
        Err(_) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                "package.json is not valid JSON",
            );
            return scan;
        }
    };
    scan_npm_workspace_detailed_from_value(root, member_limit, &value, already_discovered)
}

/// Scans npm workspace members from an already-parsed root `package.json`
/// [`serde_json::Value`], reading at most `member_limit` member manifests,
/// skipping any member paths in `already_discovered` (such as members already
/// scanned from `pnpm-workspace.yaml`), and preserving parsed per-section
/// dependency entries.
///
/// This is the npm counterpart of [`scan_pnpm_workspace_detailed_with_limit`]
/// and uses the same limit semantics: detection passes it the remainder of the
/// shared [`MAX_WORKSPACE_MEMBERS`] budget after the Cargo and pnpm scans.
pub(crate) fn scan_npm_workspace_detailed_from_value(
    root: &Path,
    member_limit: usize,
    value: &serde_json::Value,
    already_discovered: &BTreeSet<String>,
) -> DetailedWorkspaceScan {
    let mut scan = DetailedWorkspaceScan::default();
    let patterns = match parse_npm_workspace_patterns_from_value(value) {
        Ok(patterns) => patterns,
        Err(NpmWorkspaceParseError::Unsupported) => {
            push(
                &mut scan.diagnostics,
                DiagnosticCode::UnsupportedSyntax,
                "package.json workspaces must be an array of strings or an object with a packages array of strings",
            );
            return scan;
        }
        #[cfg(test)]
        Err(NpmWorkspaceParseError::InvalidJson) => unreachable!(
            "parse_npm_workspace_patterns_from_value receives an already-parsed JSON value"
        ),
    };
    if patterns.is_empty() {
        return scan;
    }

    let mut budget = Budget::default();
    let mut included = BTreeSet::new();
    let mut excluded = BTreeSet::new();
    for pattern in &patterns {
        if let Some(pattern) = pattern.strip_prefix('!') {
            if pattern.is_empty() {
                push(
                    &mut scan.diagnostics,
                    DiagnosticCode::UnsupportedSyntax,
                    "npm workspace exclusion pattern cannot be empty",
                );
                continue;
            }
            expand_pattern(
                root,
                pattern,
                &mut excluded,
                &mut scan.diagnostics,
                &mut budget,
                false,
            );
        } else {
            expand_pattern(
                root,
                pattern,
                &mut included,
                &mut scan.diagnostics,
                &mut budget,
                true,
            );
        }
    }
    included.retain(|member| !excluded.contains(member));
    included.retain(|member| !already_discovered.contains(member));
    let total = included.len();
    for member in included.into_iter().take(member_limit) {
        read_package_member(root, &member, &mut scan);
    }
    if total > member_limit {
        scan.diagnostics.push(Diagnostic {
            code: DiagnosticCode::ScanBoundReached,
            detail: format!(
                "workspace members limit {member_limit} ({total} found); the rest were not scanned"
            ),
        });
    }
    scan
}

#[derive(Default)]
struct Budget {
    directories: usize,
    entries: usize,
    reported: bool,
}

impl Budget {
    fn exhausted(&mut self, diagnostics: &mut Vec<Diagnostic>) -> bool {
        let over = self.directories > MAX_DIRECTORIES_VISITED || self.entries > MAX_ENTRIES_READ;
        if over && !self.reported {
            self.reported = true;
            diagnostics.push(Diagnostic {
                code: DiagnosticCode::ScanBoundReached,
                detail: format!(
                    "directories visited limit {MAX_DIRECTORIES_VISITED} or entries read limit {MAX_ENTRIES_READ}"
                ),
            });
        }
        over
    }
}

fn string_list(value: Option<&toml::Value>) -> Vec<String> {
    value
        .and_then(toml::Value::as_array)
        .map(|items| {
            items
                .iter()
                .filter_map(toml::Value::as_str)
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default()
}

fn has_wildcard(segment: &str) -> bool {
    segment.contains('*') || segment.contains('?')
}

/// Matches one path segment against a pattern of literals, `*` and `?`.
///
/// Works on UTF-8 byte offsets into the two string slices, so each call
/// makes no heap allocation and `?` still matches exactly one Unicode
/// scalar value.
fn match_segment(pattern: &str, text: &str) -> bool {
    let (mut p, mut t) = (0usize, 0usize);
    // Byte offset just after the last `*` in the pattern, and the byte
    // offset in `text` from which that `*` started matching.
    let mut star: Option<(usize, usize)> = None;
    while t < text.len() {
        let text_char = text[t..].chars().next().expect("t is a char boundary");
        match pattern[p..].chars().next() {
            Some('*') => {
                star = Some((p + 1, t));
                p += 1;
            }
            Some(pattern_char) if pattern_char == '?' || pattern_char == text_char => {
                p += pattern_char.len_utf8();
                t += text_char.len_utf8();
            }
            _ => match star {
                Some((star_pattern, star_text)) => {
                    let skipped = text[star_text..]
                        .chars()
                        .next()
                        .expect("star_text <= t < text.len()");
                    let next_text = star_text + skipped.len_utf8();
                    star = Some((star_pattern, next_text));
                    p = star_pattern;
                    t = next_text;
                }
                None => return false,
            },
        }
    }
    while p < pattern.len() && pattern[p..].starts_with('*') {
        p += 1;
    }
    p == pattern.len()
}

/// Matches a whole root-relative path against an `exclude` pattern.
fn match_path(pattern: &[&str], path: &[&str]) -> bool {
    pattern.len() == path.len()
        && pattern
            .iter()
            .zip(path)
            .all(|(pattern, segment)| match_segment(pattern, segment))
}

fn push(diagnostics: &mut Vec<Diagnostic>, code: DiagnosticCode, detail: impl Into<String>) {
    diagnostics.push(Diagnostic {
        code,
        detail: detail.into(),
    });
}

/// Expands one `members` entry into root-relative directories.
fn expand_pattern(
    root: &Path,
    pattern: &str,
    found: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut Budget,
    report_missing: bool,
) {
    if pattern.is_empty()
        || pattern.starts_with('/')
        || pattern.contains('\\')
        || pattern.split('/').any(|s| s == "..")
        || pattern.as_bytes().get(1) == Some(&b':')
    {
        push(
            diagnostics,
            DiagnosticCode::PathOutsideRoot,
            format!("workspace member pattern {pattern:?} is not a relative path inside the root"),
        );
        return;
    }
    let pattern = pattern.strip_prefix("./").unwrap_or(pattern);
    if pattern == "." || pattern.is_empty() {
        return; // The root itself is read separately.
    }
    if pattern.contains('[') || pattern.contains('{') || pattern.contains("**") {
        push(
            diagnostics,
            DiagnosticCode::UnsupportedSyntax,
            format!("workspace member pattern {pattern:?} uses glob syntax other than * and ?"),
        );
        return;
    }
    let segments: Vec<&str> = pattern.trim_end_matches('/').split('/').collect();
    if segments.iter().any(|s| s.is_empty() || *s == ".") {
        push(
            diagnostics,
            DiagnosticCode::UnsupportedSyntax,
            format!("workspace member pattern {pattern:?} has an empty or '.' segment"),
        );
        return;
    }
    if segments.len() > MAX_WORKSPACE_DEPTH {
        push(
            diagnostics,
            DiagnosticCode::ScanBoundReached,
            format!(
                "workspace member pattern {pattern:?} is deeper than {MAX_WORKSPACE_DEPTH} levels"
            ),
        );
        return;
    }
    let before = found.len();
    expand_segments(root, "", &segments, found, diagnostics, budget);
    let literal = !segments.iter().any(|s| has_wildcard(s));
    if report_missing && literal && found.len() == before && !budget.reported {
        // Reported only when the pattern's own directory is missing or
        // unusable — not when it matched but was already found by an
        // earlier pattern, and not when a symlink diagnostic already
        // explains the empty result.
        match directory_kind(root, &segments.join("/")) {
            DirKind::Directory | DirKind::Link => {}
            DirKind::Other => {
                let already = diagnostics.iter().any(|d| d.detail.contains(pattern));
                if !already {
                    push(
                        diagnostics,
                        DiagnosticCode::WorkspaceMemberMissing,
                        format!("workspace member {pattern:?} is not a directory"),
                    );
                }
            }
        }
    }
}

fn expand_segments(
    root: &Path,
    base: &str,
    segments: &[&str],
    found: &mut BTreeSet<String>,
    diagnostics: &mut Vec<Diagnostic>,
    budget: &mut Budget,
) {
    let Some((segment, rest)) = segments.split_first() else {
        found.insert(base.to_string());
        return;
    };
    if EXCLUDED_DIR_NAMES.contains(segment) {
        return;
    }
    let join = |name: &str| {
        if base.is_empty() {
            name.to_string()
        } else {
            format!("{base}/{name}")
        }
    };
    if !has_wildcard(segment) {
        let relative = join(segment);
        match directory_kind(root, &relative) {
            DirKind::Directory => {
                expand_segments(root, &relative, rest, found, diagnostics, budget)
            }
            DirKind::Link => push(
                diagnostics,
                DiagnosticCode::SymlinkSkipped,
                format!("{relative} is a symbolic link and was not followed"),
            ),
            DirKind::Other => {}
        }
        return;
    }

    budget.directories += 1;
    if budget.exhausted(diagnostics) {
        return;
    }
    let directory = to_path(root, base);
    let Ok(entries) = std::fs::read_dir(&directory) else {
        return;
    };
    let mut names: Vec<String> = Vec::new();
    for entry in entries.filter_map(Result::ok) {
        budget.entries += 1;
        if budget.exhausted(diagnostics) {
            return;
        }
        if let Some(name) = entry.file_name().to_str() {
            names.push(name.to_string());
        }
    }
    names.sort();
    for name in names {
        if EXCLUDED_DIR_NAMES.contains(&name.as_str()) || !match_segment(segment, &name) {
            continue;
        }
        let relative = join(&name);
        match directory_kind(root, &relative) {
            DirKind::Directory => {
                expand_segments(root, &relative, rest, found, diagnostics, budget)
            }
            DirKind::Link => push(
                diagnostics,
                DiagnosticCode::SymlinkSkipped,
                format!("{relative} is a symbolic link and was not followed"),
            ),
            DirKind::Other => {}
        }
    }
}

enum DirKind {
    Directory,
    Link,
    Other,
}

fn to_path(root: &Path, relative: &str) -> PathBuf {
    relative
        .split('/')
        .filter(|s| !s.is_empty())
        .fold(root.to_path_buf(), |path, segment| path.join(segment))
}

fn directory_kind(root: &Path, relative: &str) -> DirKind {
    match std::fs::symlink_metadata(to_path(root, relative)) {
        Ok(meta) if meta.file_type().is_symlink() => DirKind::Link,
        Ok(meta) if meta.is_dir() => DirKind::Directory,
        _ => DirKind::Other,
    }
}

/// Reads a file of at most [`MAX_MANIFEST_BYTES`]. `Ok(None)` means too large.
fn read_limited(path: &Path) -> Result<Option<String>, std::io::Error> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.file_type().is_symlink() || !meta.is_file() {
        return Err(std::io::Error::from(std::io::ErrorKind::NotFound));
    }
    if meta.len() > MAX_MANIFEST_BYTES {
        return Ok(None);
    }
    std::fs::read_to_string(path).map(Some)
}

fn read_member(root: &Path, member: &str, scan: &mut DetailedWorkspaceScan) {
    let manifest_relative = format!("{member}/Cargo.toml");
    let manifest_path = to_path(root, &manifest_relative);
    match read_limited(&manifest_path) {
        Err(_) => push(
            &mut scan.diagnostics,
            DiagnosticCode::WorkspaceMemberMissing,
            format!("workspace member {member:?} has no readable Cargo.toml"),
        ),
        Ok(None) => push(
            &mut scan.diagnostics,
            DiagnosticCode::ManifestTooLarge,
            format!("{manifest_relative} is larger than {MAX_MANIFEST_BYTES} bytes"),
        ),
        Ok(Some(text)) => match parse_cargo_dependencies(&text) {
            Some(dependencies) => {
                let manifest = project_manifest_from_deps(&dependencies, manifest_relative);
                scan.members.push(DetailedWorkspaceMember {
                    path: member.to_string(),
                    manifest,
                    dependencies,
                })
            }
            None => push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                format!("{manifest_relative} is not valid TOML"),
            ),
        },
    }
}

fn read_package_member(root: &Path, member: &str, scan: &mut DetailedWorkspaceScan) {
    let manifest_relative = format!("{member}/package.json");
    let manifest_path = to_path(root, &manifest_relative);
    match read_limited(&manifest_path) {
        Err(_) => push(
            &mut scan.diagnostics,
            DiagnosticCode::WorkspaceMemberMissing,
            format!("workspace member {member:?} has no readable package.json"),
        ),
        Ok(None) => push(
            &mut scan.diagnostics,
            DiagnosticCode::ManifestTooLarge,
            format!("{manifest_relative} is larger than {MAX_MANIFEST_BYTES} bytes"),
        ),
        Ok(Some(text)) => match parse_workspace_package_json_dependencies(&text) {
            Some(dependencies) => {
                let manifest = project_manifest_from_deps(&dependencies, manifest_relative);
                scan.members.push(DetailedWorkspaceMember {
                    path: member.to_string(),
                    manifest,
                    dependencies,
                });
            }
            None => push(
                &mut scan.diagnostics,
                DiagnosticCode::ManifestUnparseable,
                format!("{manifest_relative} is not valid JSON"),
            ),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn segment_globs_support_star_and_question_mark_only() {
        assert!(match_segment("*", "anything"));
        assert!(match_segment("c*", "contracts"));
        assert!(match_segment("*s", "contracts"));
        assert!(match_segment("a?c", "abc"));
        assert!(!match_segment("a?c", "ac"));
        assert!(!match_segment("a*c", "abd"));
        assert!(match_segment("a*b*c", "aXXbYYc"));
        assert!(match_segment("", ""));
        assert!(!match_segment("", "a"));
    }

    #[test]
    fn pnpm_yaml_parser_ignores_comments_and_requires_a_packages_list() {
        assert_eq!(
            parse_pnpm_workspace_patterns(
                "packages:\n  - 'packages/*' # package sources\n  - '!packages/ignored'\n"
            ),
            Ok(vec![
                "packages/*".to_string(),
                "!packages/ignored".to_string()
            ])
        );
        assert_eq!(
            parse_pnpm_workspace_patterns("packages: packages/*\n"),
            Err(PnpmWorkspaceParseError::Unsupported)
        );
        assert_eq!(
            parse_pnpm_workspace_patterns("packages: [\n"),
            Err(PnpmWorkspaceParseError::InvalidYaml)
        );
    }

    #[test]
    fn npm_json_parser_accepts_both_workspaces_spellings() {
        use crate::manifest::parse_npm_workspace_patterns;
        assert_eq!(
            parse_npm_workspace_patterns(r#"{"workspaces": ["packages/*", "apps/*"]}"#),
            Ok(vec!["packages/*".to_string(), "apps/*".to_string()])
        );
        assert_eq!(
            parse_npm_workspace_patterns(
                r#"{"private": true, "workspaces": {"packages": ["contracts/*"], "nohoist": ["x"]}}"#
            ),
            Ok(vec!["contracts/*".to_string()])
        );
        // No workspaces field is an empty scan, not an error.
        assert_eq!(
            parse_npm_workspace_patterns(r#"{"name": "root", "version": "1.0.0"}"#),
            Ok(Vec::new())
        );
        // Unsupported shapes.
        assert_eq!(
            parse_npm_workspace_patterns(r#"{"workspaces": "packages/*"}"#),
            Err(NpmWorkspaceParseError::Unsupported)
        );
        assert_eq!(
            parse_npm_workspace_patterns(r#"{"workspaces": {"nohoist": ["x"]}}"#),
            Err(NpmWorkspaceParseError::Unsupported)
        );
        assert_eq!(
            parse_npm_workspace_patterns(r#"{"workspaces": [1, 2]}"#),
            Err(NpmWorkspaceParseError::Unsupported)
        );
        assert_eq!(
            parse_npm_workspace_patterns("{"),
            Err(NpmWorkspaceParseError::InvalidJson)
        );
    }

    #[test]
    fn a_star_never_crosses_a_path_separator() {
        assert!(match_path(&["crates", "*"], &["crates", "a"]));
        assert!(!match_path(&["crates", "*"], &["crates", "a", "b"]));
        assert!(!match_path(&["*"], &["crates", "a"]));
    }
}
