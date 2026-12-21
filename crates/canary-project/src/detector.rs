//! Project type detection.

use std::path::{Path, PathBuf};

use canary_core::{Capability, ProjectContext, ProjectType};

use crate::capabilities::{
    detect_capabilities, DetectionSignals, RPC_CLIENT_DEPENDENCIES, SOROBAN_DEPENDENCIES,
    STELLAR_SDK_DEPENDENCIES,
};
use crate::manifest::{
    parse_cargo_dependencies_from_value, parse_go_mod_dependencies,
    parse_package_json_dependencies_from_value, parse_pyproject_dependencies,
    parse_requirements_dependencies, project_manifest_from_deps, ProjectManifest,
};
use crate::workspace::{
    scan_cargo_workspace_detailed_from_value, scan_npm_workspace_detailed_from_value,
    scan_pnpm_workspace_detailed_with_limit, MAX_WORKSPACE_MEMBERS,
};

pub use crate::capabilities::GO_STELLAR_SDK_DEPENDENCY;

/// Directories that are never worth descending into while looking for a
/// checked-in or built WASM artifact.
const SKIP_DIRS: &[&str] = &[".git", "node_modules"];

/// Common Soroban build output locations, checked directly rather than by
/// a full recursive walk of `target/`, which can be very large.
const KNOWN_WASM_OUTPUT_DIRS: &[&str] = &[
    "target/wasm32-unknown-unknown/release",
    "target/wasm32-unknown-unknown/debug",
    "target/wasm32v1-none/release",
    "target/wasm32v1-none/debug",
];

/// One piece of evidence supporting a detected capability (CF-07 section 6, CA-04).
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectionEvidence {
    /// Root-relative path to the manifest or artifact with `/` separators.
    pub manifest: String,
    /// `cargo`, `npm`, `go`, or `wasm`.
    pub ecosystem: String,
    /// The matching dependency name, or `None` for artifact evidence.
    pub dependency: Option<String>,
    /// The manifest section (e.g. `dependencies`), or `None` for artifact evidence.
    pub section: Option<String>,
    /// Normalized root-relative path to the manifest or artifact file.
    pub source_file: String,
    /// The matched dependency, string, or artifact identifier.
    pub matched_text: String,
    /// The reason or manifest section explaining why this evidence produces the capability.
    pub reason: String,
}

impl DetectionEvidence {
    /// Converts this detection evidence into a [`crate::models::CapabilityEvidence`] record.
    pub fn to_capability_evidence(&self) -> crate::models::CapabilityEvidence {
        crate::models::CapabilityEvidence {
            source_file: self.source_file.clone(),
            matched_text: self.matched_text.clone(),
            reason: self.reason.clone(),
        }
    }
}

/// A detected capability together with the evidence records that produced it.
#[derive(Debug, Clone, PartialEq, Eq, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CapabilityEvidence {
    /// Capability produced by the associated detection evidence.
    pub capability: Capability,
    /// Evidence records supporting detection of `capability`.
    pub evidence: Vec<DetectionEvidence>,
}

impl CapabilityEvidence {
    /// Converts this detected capability into a [`crate::models::CapabilityModel`].
    pub fn to_model(&self) -> crate::models::CapabilityModel {
        crate::models::CapabilityModel {
            capability: self.capability.clone(),
            evidence: self
                .evidence
                .iter()
                .map(|e| e.to_capability_evidence())
                .collect(),
        }
    }
}

/// The complete detection outcome, including context, evidence, workspace members,
/// and diagnostics per CF-07 and CA-03.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DetailedDetection {
    /// Final project context returned by detection (after any caller-applied override).
    pub context: ProjectContext,
    /// Auto-detected project type before any configuration override is applied.
    pub detected_type: ProjectType,
    /// Root-relative manifest/artifact paths inspected during detection.
    pub inspected: Vec<String>,
    /// Root-relative workspace member paths discovered during scanning.
    pub workspace_members: Vec<String>,
    /// Diagnostics collected while scanning manifests/workspace members.
    pub diagnostics: Vec<crate::workspace::Diagnostic>,
    /// Detected capabilities with the evidence records that produced them.
    pub capability_evidence: Vec<CapabilityEvidence>,
}

impl DetailedDetection {
    /// Returns the detected capabilities and their evidence as [`crate::models::CapabilityModel`] records.
    pub fn capability_models(&self) -> Vec<crate::models::CapabilityModel> {
        self.capability_evidence
            .iter()
            .map(|ce| ce.to_model())
            .collect()
    }
}

/// Detects the [`ProjectContext`] for the project rooted at `root`.
///
/// `Unknown` is a valid, non-error outcome: it means the project has no
/// recognizable Stellar surface and needs explicit configuration.
pub fn detect(root: &Path) -> ProjectContext {
    detect_details(root).context
}

/// Runs full detection on `root` and applies an optional explicit configured project type.
///
/// If `configured_type` is `Some(configured)` and differs from the auto-detected project type,
/// an [`crate::workspace::DiagnosticCode::OverrideNotice`] diagnostic is appended to `diagnostics`
/// with a message including both types, and the context's `project_type` is set to `configured`.
///
/// The original auto-detected project type is preserved in `detected_type`.
pub fn detect_project(root: &Path, configured_type: Option<ProjectType>) -> DetailedDetection {
    let mut details = detect_details(root);
    if let Some(configured) = configured_type {
        let detected = details.detected_type;
        if detected != ProjectType::Unknown && configured != detected {
            details.diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::OverrideNotice,
                detail: format!(
                    "configured project type '{configured}' overrides detected type '{detected}'"
                ),
            });
        }
        details.context.project_type = configured;
    }
    details
}

/// Runs full detection on `root`, returning the project context along with
/// capability evidence, inspected manifests, workspace members, and diagnostics.
pub fn detect_details(root: &Path) -> DetailedDetection {
    let mut manifests = Vec::new();
    let mut inspected = Vec::new();
    let mut all_evidence = Vec::new();
    let mut diagnostics = Vec::new();

    // 1. Root Cargo.toml (read and parsed once; reused for Cargo workspace scan)
    let root_cargo = root.join("Cargo.toml");
    let mut root_cargo_value = None;
    if let Ok(meta) = std::fs::symlink_metadata(&root_cargo) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "Cargo.toml is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_file() {
            if meta.len() > crate::workspace::MAX_MANIFEST_BYTES {
                diagnostics.push(crate::workspace::Diagnostic {
                    code: crate::workspace::DiagnosticCode::ManifestTooLarge,
                    detail: format!(
                        "Cargo.toml is larger than {} bytes",
                        crate::workspace::MAX_MANIFEST_BYTES
                    ),
                });
            } else if let Ok(raw) = std::fs::read_to_string(&root_cargo) {
                inspected.push("Cargo.toml".to_string());
                if let Ok(value) = toml::from_str::<toml::Value>(&raw) {
                    let deps = parse_cargo_dependencies_from_value(&value);
                    manifests.push(project_manifest_from_deps(&deps, "Cargo.toml"));
                    for dep in deps {
                        record_dep_evidence(
                            &dep.name,
                            &dep.section,
                            "Cargo.toml",
                            "cargo",
                            &mut all_evidence,
                        );
                    }
                    root_cargo_value = Some(value);
                }
            }
        }
    }

    // 2. Cargo workspace members (reuses parsed member manifests and dependencies)
    let workspace_scan = scan_cargo_workspace_detailed_from_value(root, root_cargo_value.as_ref());
    let cargo_member_count = workspace_scan.members.len();
    diagnostics.extend(workspace_scan.diagnostics);
    let mut workspace_members = Vec::new();
    for member in workspace_scan.members {
        workspace_members.push(member.path);
        let member_rel = member.manifest.source_file.clone();
        inspected.push(member_rel.clone());
        for dep in member.dependencies {
            record_dep_evidence(
                &dep.name,
                &dep.section,
                &member_rel,
                "cargo",
                &mut all_evidence,
            );
        }
        manifests.push(member.manifest);
    }

    // 2b. pnpm workspace members (reuses parsed member manifests and dependencies)
    let mut discovered_js_members = std::collections::BTreeSet::new();
    let pnpm_workspace_scan = scan_pnpm_workspace_detailed_with_limit(
        root,
        MAX_WORKSPACE_MEMBERS.saturating_sub(cargo_member_count),
        &mut discovered_js_members,
    );
    let pnpm_member_count = pnpm_workspace_scan.members.len();
    diagnostics.extend(pnpm_workspace_scan.diagnostics);
    if std::fs::symlink_metadata(root.join("pnpm-workspace.yaml"))
        .is_ok_and(|meta| meta.is_file() && !meta.file_type().is_symlink())
    {
        inspected.push("pnpm-workspace.yaml".to_string());
    }
    for member in pnpm_workspace_scan.members {
        workspace_members.push(member.path);
        let member_rel = member.manifest.source_file.clone();
        inspected.push(member_rel.clone());
        for dep in member.dependencies {
            record_dep_evidence(
                &dep.name,
                &dep.section,
                &member_rel,
                "npm",
                &mut all_evidence,
            );
        }
        manifests.push(member.manifest);
    }

    // 2c & 3. Root package.json and npm workspace members (read and parsed once)
    let root_pkg = root.join("package.json");
    let npm_member_limit =
        MAX_WORKSPACE_MEMBERS.saturating_sub(cargo_member_count + pnpm_member_count);
    let mut root_pkg_value: Option<serde_json::Value> = None;
    if let Ok(meta) = std::fs::symlink_metadata(&root_pkg) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "package.json is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_file() {
            if meta.len() > crate::workspace::MAX_MANIFEST_BYTES {
                diagnostics.push(crate::workspace::Diagnostic {
                    code: crate::workspace::DiagnosticCode::ManifestTooLarge,
                    detail: format!(
                        "package.json is larger than {} bytes",
                        crate::workspace::MAX_MANIFEST_BYTES
                    ),
                });
            } else {
                match std::fs::read_to_string(&root_pkg) {
                    Ok(raw) => {
                        inspected.push("package.json".to_string());
                        match serde_json::from_str::<serde_json::Value>(&raw) {
                            Ok(value) => {
                                let npm_workspace_scan = scan_npm_workspace_detailed_from_value(
                                    root,
                                    npm_member_limit,
                                    &value,
                                    &discovered_js_members,
                                );
                                diagnostics.extend(npm_workspace_scan.diagnostics);
                                for member in npm_workspace_scan.members {
                                    workspace_members.push(member.path);
                                    let member_rel = member.manifest.source_file.clone();
                                    inspected.push(member_rel.clone());
                                    for dep in member.dependencies {
                                        record_dep_evidence(
                                            &dep.name,
                                            &dep.section,
                                            &member_rel,
                                            "npm",
                                            &mut all_evidence,
                                        );
                                    }
                                    manifests.push(member.manifest);
                                }
                                root_pkg_value = Some(value);
                            }
                            Err(_) => {
                                diagnostics.push(crate::workspace::Diagnostic {
                                    code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                                    detail: "package.json is not valid JSON".to_string(),
                                });
                            }
                        }
                    }
                    Err(error) => {
                        diagnostics.push(crate::workspace::Diagnostic {
                            code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                            detail: format!("package.json could not be read: {error}"),
                        });
                    }
                }
            }
        }
    }
    if let Some(value) = root_pkg_value {
        let deps = parse_package_json_dependencies_from_value(&value);
        manifests.push(project_manifest_from_deps(&deps, "package.json"));
        for dep in deps {
            record_dep_evidence(
                &dep.name,
                &dep.section,
                "package.json",
                "npm",
                &mut all_evidence,
            );
        }
    }
    workspace_members.sort();
    workspace_members.dedup();

    // 4. go.mod
    let root_go = root.join("go.mod");
    if let Ok(meta) = std::fs::symlink_metadata(&root_go) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "go.mod is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_file() {
            inspected.push("go.mod".to_string());
            if meta.len() > crate::workspace::MAX_MANIFEST_BYTES {
                diagnostics.push(crate::workspace::Diagnostic {
                    code: crate::workspace::DiagnosticCode::ManifestTooLarge,
                    detail: format!(
                        "go.mod is larger than {} bytes",
                        crate::workspace::MAX_MANIFEST_BYTES
                    ),
                });
            } else {
                match std::fs::read_to_string(&root_go) {
                    Ok(raw) => match parse_go_mod_dependencies(&raw) {
                        Ok(deps) => {
                            let mut dep_names = Vec::new();
                            for dep in deps {
                                dep_names.push(dep.name.clone());
                                record_dep_evidence(
                                    &dep.name,
                                    &dep.section,
                                    "go.mod",
                                    "go",
                                    &mut all_evidence,
                                );
                            }
                            dep_names.sort();
                            dep_names.dedup();
                            manifests.push(ProjectManifest {
                                dependency_names: dep_names,
                                source_file: "go.mod".to_string(),
                            });
                        }
                        Err(err) => {
                            diagnostics.push(crate::workspace::Diagnostic {
                                code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                                detail: format!("go.mod: {err}"),
                            });
                        }
                    },
                    Err(e) => {
                        diagnostics.push(crate::workspace::Diagnostic {
                            code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                            detail: format!("go.mod could not be read: {e}"),
                        });
                    }
                }
            }
        }
    }

    // 4b. pyproject.toml
    let root_pyproject = root.join("pyproject.toml");
    if let Ok(meta) = std::fs::symlink_metadata(&root_pyproject) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "pyproject.toml is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_file() {
            if meta.len() > crate::workspace::MAX_MANIFEST_BYTES {
                diagnostics.push(crate::workspace::Diagnostic {
                    code: crate::workspace::DiagnosticCode::ManifestTooLarge,
                    detail: format!(
                        "pyproject.toml is larger than {} bytes",
                        crate::workspace::MAX_MANIFEST_BYTES
                    ),
                });
            } else {
                match std::fs::read_to_string(&root_pyproject) {
                    Ok(raw) => {
                        inspected.push("pyproject.toml".to_string());
                        match parse_pyproject_dependencies(&raw) {
                            Ok(deps) => {
                                let mut dep_names = Vec::new();
                                for dep in deps {
                                    record_dep_evidence(
                                        &dep.name,
                                        &dep.section,
                                        "pyproject.toml",
                                        "python",
                                        &mut all_evidence,
                                    );
                                    dep_names.push(dep.name);
                                }
                                dep_names.sort();
                                dep_names.dedup();
                                manifests.push(ProjectManifest {
                                    dependency_names: dep_names,
                                    source_file: "pyproject.toml".to_string(),
                                });
                            }
                            Err(err) => {
                                diagnostics.push(crate::workspace::Diagnostic {
                                    code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                                    detail: format!("pyproject.toml is not valid TOML: {err}"),
                                });
                            }
                        }
                    }
                    Err(err) => {
                        diagnostics.push(crate::workspace::Diagnostic {
                            code: crate::workspace::DiagnosticCode::ManifestUnparseable,
                            detail: format!("pyproject.toml could not be read: {err}"),
                        });
                    }
                }
            }
        }
    }

    // 5. requirements.txt and requirements/*.txt
    for req_rel in find_requirements_manifest_paths(root, &mut diagnostics) {
        let req_path = root.join(&req_rel);
        if let Ok(meta) = std::fs::symlink_metadata(&req_path) {
            if meta.file_type().is_symlink() {
                diagnostics.push(crate::workspace::Diagnostic {
                    code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                    detail: format!("{req_rel} is a symbolic link and was not followed"),
                });
            } else if meta.is_file() {
                if meta.len() > crate::workspace::MAX_MANIFEST_BYTES {
                    diagnostics.push(crate::workspace::Diagnostic {
                        code: crate::workspace::DiagnosticCode::ManifestTooLarge,
                        detail: format!(
                            "{req_rel} is larger than {} bytes",
                            crate::workspace::MAX_MANIFEST_BYTES
                        ),
                    });
                } else if let Ok(raw) = std::fs::read_to_string(&req_path) {
                    inspected.push(req_rel.clone());
                    let deps = parse_requirements_dependencies(&raw);
                    let mut dep_names = Vec::new();
                    for dep in deps {
                        record_dep_evidence(
                            &dep.name,
                            &dep.section,
                            &req_rel,
                            "python",
                            &mut all_evidence,
                        );
                        dep_names.push(dep.name);
                    }
                    dep_names.sort();
                    dep_names.dedup();
                    manifests.push(ProjectManifest {
                        dependency_names: dep_names,
                        source_file: req_rel.clone(),
                    });
                }
            }
        }
    }

    // 6. stellar.toml
    let root_stellar = root.join("stellar.toml");
    let mut has_stellar_toml = false;
    if let Ok(meta) = std::fs::symlink_metadata(&root_stellar) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "stellar.toml is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_file() {
            has_stellar_toml = true;
            inspected.push("stellar.toml".to_string());
        }
    }

    inspected.sort();
    inspected.dedup();

    let wasm_artifacts = find_wasm_artifacts(root);
    let has_wasm_artifact = !wasm_artifacts.is_empty();

    if has_wasm_artifact {
        for wasm_path in &wasm_artifacts {
            let rel_str = relative_slash_path(root, wasm_path);
            let matched_name = wasm_path
                .file_name()
                .map(|f| f.to_string_lossy().into_owned())
                .unwrap_or_else(|| "*.wasm".to_string());
            all_evidence.push((
                Capability::WasmArtifact,
                DetectionEvidence {
                    manifest: rel_str.clone(),
                    ecosystem: "wasm".to_string(),
                    dependency: None,
                    section: None,
                    source_file: rel_str,
                    matched_text: matched_name,
                    reason: "compiled Soroban WASM artifact found in build output".to_string(),
                },
            ));
        }
    }

    let signals = DetectionSignals {
        manifests,
        has_stellar_toml,
        has_wasm_artifact,
    };
    let capabilities = detect_capabilities(&signals);
    let project_type = classify(&capabilities, has_stellar_toml);

    let name = root
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "project".to_string());

    let mut capability_evidence = Vec::new();
    for cap in &capabilities {
        let mut evidence: Vec<DetectionEvidence> = all_evidence
            .iter()
            .filter(|(c, _)| c == cap)
            .map(|(_, ev)| ev.clone())
            .collect();
        evidence.sort_by(|a, b| {
            a.manifest
                .cmp(&b.manifest)
                .then_with(|| a.dependency.cmp(&b.dependency))
        });
        evidence.dedup();
        capability_evidence.push(CapabilityEvidence {
            capability: cap.clone(),
            evidence,
        });
    }

    let context = ProjectContext {
        root: root.to_path_buf(),
        name,
        project_type,
        capabilities,
    };

    DetailedDetection {
        context,
        detected_type: project_type,
        inspected,
        workspace_members,
        diagnostics,
        capability_evidence,
    }
}

pub(crate) fn find_requirements_manifest_paths(
    root: &Path,
    diagnostics: &mut Vec<crate::workspace::Diagnostic>,
) -> Vec<String> {
    let mut files = Vec::new();

    // 1. Root requirements*.txt
    if let Ok(entries) = std::fs::read_dir(root) {
        for entry in entries.filter_map(Result::ok) {
            let file_name = entry.file_name();
            let name = file_name.to_string_lossy();
            if name.starts_with("requirements") && name.ends_with(".txt") {
                if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
                    if meta.file_type().is_symlink() || meta.is_file() {
                        files.push(name.into_owned());
                    }
                }
            }
        }
    }

    // 2. <root>/requirements/*.txt
    let req_dir = root.join("requirements");
    if let Ok(meta) = std::fs::symlink_metadata(&req_dir) {
        if meta.file_type().is_symlink() {
            diagnostics.push(crate::workspace::Diagnostic {
                code: crate::workspace::DiagnosticCode::SymlinkSkipped,
                detail: "requirements is a symbolic link and was not followed".to_string(),
            });
        } else if meta.is_dir() {
            if let Ok(entries) = std::fs::read_dir(&req_dir) {
                for entry in entries.filter_map(Result::ok) {
                    let file_name = entry.file_name();
                    let name = file_name.to_string_lossy();
                    if name.ends_with(".txt") {
                        if let Ok(meta) = std::fs::symlink_metadata(entry.path()) {
                            if meta.file_type().is_symlink() || meta.is_file() {
                                files.push(format!("requirements/{name}"));
                            }
                        }
                    }
                }
            }
        }
    }

    files.sort();
    files.dedup();
    files
}

fn record_dep_evidence(
    name: &str,
    section: &str,
    manifest: &str,
    ecosystem: &str,
    all_evidence: &mut Vec<(Capability, DetectionEvidence)>,
) {
    let source_file = manifest.to_string();
    let matched_text = name.to_string();
    let reason = format!("{ecosystem} {section} declares {name}");
    if SOROBAN_DEPENDENCIES.contains(&name) {
        all_evidence.push((
            Capability::SorobanContract,
            DetectionEvidence {
                manifest: manifest.to_string(),
                ecosystem: ecosystem.to_string(),
                dependency: Some(name.to_string()),
                section: Some(section.to_string()),
                source_file: source_file.clone(),
                matched_text: matched_text.clone(),
                reason: reason.clone(),
            },
        ));
    }
    if STELLAR_SDK_DEPENDENCIES.contains(&name) {
        all_evidence.push((
            Capability::StellarSdkDependency,
            DetectionEvidence {
                manifest: manifest.to_string(),
                ecosystem: ecosystem.to_string(),
                dependency: Some(name.to_string()),
                section: Some(section.to_string()),
                source_file: source_file.clone(),
                matched_text: matched_text.clone(),
                reason: reason.clone(),
            },
        ));
    }
    if RPC_CLIENT_DEPENDENCIES.contains(&name) {
        all_evidence.push((
            Capability::RpcClient,
            DetectionEvidence {
                manifest: manifest.to_string(),
                ecosystem: ecosystem.to_string(),
                dependency: Some(name.to_string()),
                section: Some(section.to_string()),
                source_file,
                matched_text,
                reason,
            },
        ));
    }
}

fn relative_slash_path(root: &Path, path: &Path) -> String {
    let rel = path.strip_prefix(root).unwrap_or(path);
    let mut parts = Vec::new();
    for component in rel.components() {
        if let std::path::Component::Normal(part) = component {
            parts.push(part.to_string_lossy().into_owned());
        }
    }
    parts.join("/")
}

/// Applies an explicit `[project].type` configuration override, if any, on
/// top of auto-detection. Explicit configuration always wins.
pub fn resolve_project_type(detected: ProjectType, explicit: Option<ProjectType>) -> ProjectType {
    explicit.unwrap_or(detected)
}

fn classify(capabilities: &[canary_core::Capability], has_stellar_toml: bool) -> ProjectType {
    use canary_core::Capability;

    if capabilities.contains(&Capability::SorobanContract) {
        ProjectType::Soroban
    } else if capabilities.contains(&Capability::RpcClient) {
        ProjectType::RpcConsumer
    } else if capabilities.contains(&Capability::StellarSdkDependency) {
        ProjectType::StellarSdk
    } else if has_stellar_toml || capabilities.contains(&Capability::WasmArtifact) {
        ProjectType::GenericStellar
    } else {
        ProjectType::Unknown
    }
}

/// The WASM artifacts the detector sees at `root`: files with a `.wasm`
/// extension in the known Cargo output directories or up to two
/// directories below the root, skipping `.git`, `node_modules` and
/// `target`.
///
/// Paths are absolute and in no particular order; callers that need a
/// deterministic, root-relative form (e.g. the CA-04 fingerprint) sort
/// and normalize them themselves.
pub fn find_wasm_artifacts(root: &Path) -> Vec<PathBuf> {
    let mut found = Vec::new();
    for known in KNOWN_WASM_OUTPUT_DIRS {
        collect_wasm_in_dir(&root.join(known), &mut found);
    }
    collect_wasm_shallow(root, 2, &mut found);
    found
}

fn collect_wasm_in_dir(dir: &Path, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        if path.extension().is_some_and(|ext| ext == "wasm") {
            found.push(path);
        }
    }
}

fn collect_wasm_shallow(dir: &Path, remaining_depth: u32, found: &mut Vec<PathBuf>) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.filter_map(Result::ok) {
        let path = entry.path();
        let file_name = entry.file_name();
        let file_name = file_name.to_string_lossy();

        if path.is_dir() {
            if SKIP_DIRS.contains(&file_name.as_ref()) || file_name == "target" {
                continue;
            }
            if remaining_depth > 0 {
                collect_wasm_shallow(&path, remaining_depth - 1, found);
            }
        } else if path.extension().is_some_and(|ext| ext == "wasm") {
            found.push(path);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn soroban_manifest_classifies_as_soroban() {
        let dir = crate::test_support::temp_dir("detect-soroban");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::Soroban);
        assert!(ctx
            .capabilities
            .contains(&canary_core::Capability::SorobanContract));
    }

    #[test]
    fn stellar_toml_alone_classifies_as_generic_stellar() {
        let dir = crate::test_support::temp_dir("detect-generic");
        std::fs::write(dir.path.join("stellar.toml"), "").unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::GenericStellar);
    }

    #[test]
    fn stellar_toml_is_recorded_in_inspected() {
        let dir = crate::test_support::temp_dir("detect-stellar-toml-inspected");
        std::fs::write(dir.path.join("stellar.toml"), "").unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::GenericStellar);
        assert_eq!(details.inspected, vec!["stellar.toml".to_string()]);
        assert!(details.diagnostics.is_empty());

        // Also remains sorted in `inspected` alongside other manifests.
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();
        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert_eq!(
            details.inspected,
            vec!["Cargo.toml".to_string(), "stellar.toml".to_string()]
        );
        assert!(details.diagnostics.is_empty());
    }

    #[test]
    fn directory_named_stellar_toml_is_ignored_without_diagnostics() {
        let dir = crate::test_support::temp_dir("detect-stellar-toml-dir");
        std::fs::create_dir_all(dir.path.join("stellar.toml")).unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"stellar.toml".to_string()));
        assert!(
            details.diagnostics.is_empty(),
            "expected no diagnostics when stellar.toml is a directory, got: {:?}",
            details.diagnostics
        );
    }

    fn try_symlink_file(target: &Path, link: &Path) -> bool {
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(target, link).is_ok()
        }
        #[cfg(windows)]
        {
            std::os::windows::fs::symlink_file(target, link).is_ok()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (target, link);
            false
        }
    }

    #[test]
    fn symlinked_stellar_toml_is_skipped_with_diagnostic() {
        let dir = crate::test_support::temp_dir("detect-stellar-toml-symlink");
        let outside = crate::test_support::temp_dir("detect-stellar-toml-symlink-target");
        let target = outside.path.join("stellar.toml");
        std::fs::write(&target, "").unwrap();

        let link = dir.path.join("stellar.toml");
        if !try_symlink_file(&target, &link) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"stellar.toml".to_string()));
        let diag = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::SymlinkSkipped)
            .expect("expected SymlinkSkipped diagnostic");
        assert!(diag.detail.contains("stellar.toml"));
    }

    #[test]
    fn empty_directory_classifies_as_unknown() {
        let dir = crate::test_support::temp_dir("detect-unknown");
        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::Unknown);
        assert!(ctx.capabilities.is_empty());
    }

    #[test]
    fn explicit_override_always_wins_over_detection() {
        assert_eq!(
            resolve_project_type(ProjectType::Unknown, Some(ProjectType::Soroban)),
            ProjectType::Soroban
        );
        assert_eq!(
            resolve_project_type(ProjectType::Soroban, None),
            ProjectType::Soroban
        );
    }

    #[test]
    fn wasm_artifact_in_known_build_output_dir_is_detected() {
        let dir = crate::test_support::temp_dir("detect-wasm");
        let wasm_dir = dir.path.join("target/wasm32-unknown-unknown/release");
        std::fs::create_dir_all(&wasm_dir).unwrap();
        std::fs::write(wasm_dir.join("contract.wasm"), b"\0asm").unwrap();

        let ctx = detect(&dir.path);
        assert!(ctx
            .capabilities
            .contains(&canary_core::Capability::WasmArtifact));
    }

    #[test]
    fn a_wasm_file_outside_known_output_dirs_is_found_by_the_fallback_scan() {
        let dir = crate::test_support::temp_dir("detect-wasm-fallback");
        std::fs::write(dir.path.join("contract.wasm"), b"\0asm").unwrap();

        let ctx = detect(&dir.path);
        assert!(ctx
            .capabilities
            .contains(&canary_core::Capability::WasmArtifact));
    }

    #[test]
    fn wasm_files_inside_skipped_directories_are_not_detected() {
        let dir = crate::test_support::temp_dir("detect-wasm-skip");
        for skipped in [".git", "node_modules"] {
            std::fs::create_dir_all(dir.path.join(skipped)).unwrap();
            std::fs::write(dir.path.join(skipped).join("contract.wasm"), b"\0asm").unwrap();
        }

        let ctx = detect(&dir.path);
        assert!(!ctx
            .capabilities
            .contains(&canary_core::Capability::WasmArtifact));
    }

    #[test]
    fn a_wasm_file_deeper_than_the_scan_depth_limit_is_not_detected() {
        // shallow_scan_for_wasm starts with a remaining depth of 2, so a
        // .wasm file up to two directories below the root is still found...
        let shallow = crate::test_support::temp_dir("detect-wasm-shallow");
        std::fs::create_dir_all(shallow.path.join("a/b")).unwrap();
        std::fs::write(shallow.path.join("a/b/contract.wasm"), b"\0asm").unwrap();
        assert!(detect(&shallow.path)
            .capabilities
            .contains(&canary_core::Capability::WasmArtifact));

        // ...but three directories below it is beyond the limit.
        let deep = crate::test_support::temp_dir("detect-wasm-deep");
        std::fs::create_dir_all(deep.path.join("a/b/c")).unwrap();
        std::fs::write(deep.path.join("a/b/c/contract.wasm"), b"\0asm").unwrap();
        assert!(!detect(&deep.path)
            .capabilities
            .contains(&canary_core::Capability::WasmArtifact));
    }

    #[test]
    fn soroban_contract_outranks_rpc_client() {
        use canary_core::Capability;
        assert_eq!(
            classify(&[Capability::RpcClient, Capability::SorobanContract], false),
            ProjectType::Soroban
        );
    }

    #[test]
    fn rpc_client_outranks_stellar_sdk_dependency() {
        use canary_core::Capability;
        assert_eq!(
            classify(
                &[Capability::StellarSdkDependency, Capability::RpcClient],
                false
            ),
            ProjectType::RpcConsumer
        );
    }

    #[test]
    fn stellar_sdk_dependency_outranks_stellar_toml() {
        use canary_core::Capability;
        assert_eq!(
            classify(&[Capability::StellarSdkDependency], true),
            ProjectType::StellarSdk
        );
    }

    #[test]
    fn detect_details_gathers_evidence_inspected_and_workspace() {
        let dir = crate::test_support::temp_dir("detect-details-ws");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[workspace]\nmembers = [\"contracts/*\"]\n",
        )
        .unwrap();

        let contract_dir = dir.path.join("contracts/token");
        std::fs::create_dir_all(&contract_dir).unwrap();
        std::fs::write(
            contract_dir.join("Cargo.toml"),
            "[package]\nname = \"token\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert_eq!(details.workspace_members, vec!["contracts/token"]);
        assert!(details.inspected.contains(&"Cargo.toml".to_string()));
        assert!(details
            .inspected
            .contains(&"contracts/token/Cargo.toml".to_string()));

        let soroban_ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::SorobanContract)
            .expect("soroban evidence");
        assert_eq!(soroban_ev.evidence.len(), 1);
        assert_eq!(
            soroban_ev.evidence[0].manifest,
            "contracts/token/Cargo.toml"
        );
        assert_eq!(soroban_ev.evidence[0].ecosystem, "cargo");
        assert_eq!(
            soroban_ev.evidence[0].dependency.as_deref(),
            Some("soroban-sdk")
        );
        assert_eq!(
            soroban_ev.evidence[0].section.as_deref(),
            Some("dependencies")
        );
        assert_eq!(
            soroban_ev.evidence[0].source_file,
            "contracts/token/Cargo.toml"
        );
        assert_eq!(soroban_ev.evidence[0].matched_text, "soroban-sdk");
        assert!(soroban_ev.evidence[0].reason.contains("soroban-sdk"));
    }

    #[test]
    fn every_detected_capability_has_at_least_one_evidence_record_with_normalized_path() {
        let dir = crate::test_support::temp_dir("evidence-normalized-paths");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"demo\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\nstellar-rpc-client = \"0.1\"\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.capability_evidence.len(), 2);

        for cap_ev in &details.capability_evidence {
            assert!(
                !cap_ev.evidence.is_empty(),
                "each detected capability must have at least one evidence record"
            );
            for ev in &cap_ev.evidence {
                assert!(!ev.source_file.is_empty());
                assert!(
                    !ev.source_file.starts_with('/') && !ev.source_file.starts_with("./"),
                    "source_file must be a normalized relative path: {}",
                    ev.source_file
                );
                assert!(!ev.matched_text.is_empty());
                assert!(!ev.reason.is_empty());
            }
        }

        let models = details.capability_models();
        assert_eq!(models.len(), 2);
        for m in &models {
            assert!(m.has_evidence());
            assert_eq!(m.evidence[0].source_file, "Cargo.toml");
        }
    }

    #[test]
    fn negative_empty_project_root_produces_empty_capabilities_and_zero_evidence() {
        let dir = crate::test_support::temp_dir("evidence-negative-empty");
        let details = detect_details(&dir.path);
        assert!(details.context.capabilities.is_empty());
        assert!(details.capability_evidence.is_empty());
        assert!(details.capability_models().is_empty());
    }

    #[test]
    fn detects_go_stellar_sdk_dependency_single_line() {
        let dir = crate::test_support::temp_dir("detect-go-single");
        std::fs::write(
            dir.path.join("go.mod"),
            "module example.com/my-service\n\ngo 1.22\n\nrequire github.com/stellar/go-stellar-sdk v1.0.0\n",
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::StellarSdk);
        assert_eq!(ctx.capabilities, vec![Capability::StellarSdkDependency]);

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details.inspected.contains(&"go.mod".to_string()));
        assert!(details.diagnostics.is_empty());

        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::StellarSdkDependency)
            .expect("stellar sdk evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(ev.evidence[0].manifest, "go.mod");
        assert_eq!(ev.evidence[0].ecosystem, "go");
        assert_eq!(
            ev.evidence[0].dependency.as_deref(),
            Some("github.com/stellar/go-stellar-sdk")
        );
        assert_eq!(ev.evidence[0].section.as_deref(), Some("require"));
    }

    #[test]
    fn detects_go_stellar_sdk_dependency_block() {
        let dir = crate::test_support::temp_dir("detect-go-block");
        std::fs::write(
            dir.path.join("go.mod"),
            "module example.com/my-service\n\ngo 1.22\n\nrequire (\n    github.com/stellar/go-stellar-sdk v1.0.0\n    github.com/stretchr/testify v1.8.4\n)\n",
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::StellarSdk);
        assert!(ctx.capabilities.contains(&Capability::StellarSdkDependency));

        let details = detect_details(&dir.path);
        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::StellarSdkDependency)
            .expect("stellar sdk evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(
            ev.evidence[0].dependency.as_deref(),
            Some("github.com/stellar/go-stellar-sdk")
        );
    }

    #[test]
    fn unrelated_go_module_does_not_emit_stellar_sdk_capability() {
        let dir = crate::test_support::temp_dir("detect-go-unrelated");
        std::fs::write(
            dir.path.join("go.mod"),
            "module example.com/my-service\n\ngo 1.22\n\nrequire (\n    github.com/stretchr/testify v1.8.4\n    golang.org/x/sync v0.6.0\n)\n",
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::Unknown);
        assert!(!ctx.capabilities.contains(&Capability::StellarSdkDependency));

        let details = detect_details(&dir.path);
        assert!(details.capability_evidence.is_empty());
        assert!(details.diagnostics.is_empty());
    }

    #[test]
    fn unapproved_legacy_go_path_does_not_emit_capability() {
        let dir = crate::test_support::temp_dir("detect-go-legacy");
        std::fs::write(
            dir.path.join("go.mod"),
            "module example.com/my-service\n\ngo 1.22\n\nrequire github.com/stellar/go v0.0.0\n",
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::Unknown);
        assert!(!ctx.capabilities.contains(&Capability::StellarSdkDependency));

        let details = detect_details(&dir.path);
        assert!(details.capability_evidence.is_empty());
    }

    #[test]
    fn replace_and_exclude_directives_are_not_followed() {
        let dir = crate::test_support::temp_dir("detect-go-replace-exclude");
        std::fs::write(
            dir.path.join("go.mod"),
            r#"
            module example.com/my-service

            go 1.22

            require github.com/other/pkg v1.0.0

            replace github.com/other/pkg => github.com/stellar/go-stellar-sdk v1.0.0

            exclude github.com/stellar/go-stellar-sdk v0.9.0
            "#,
        )
        .unwrap();

        let ctx = detect(&dir.path);
        assert_eq!(ctx.project_type, ProjectType::Unknown);
        assert!(!ctx.capabilities.contains(&Capability::StellarSdkDependency));

        let details = detect_details(&dir.path);
        assert!(details.capability_evidence.is_empty());
    }

    #[test]
    fn malformed_go_mod_records_diagnostic_without_panicking() {
        // Case 1: unclosed require block
        let dir1 = crate::test_support::temp_dir("detect-go-unclosed");
        std::fs::write(
            dir1.path.join("go.mod"),
            "module example.com/my-service\n\nrequire (\n    github.com/stellar/go-stellar-sdk v1.0.0\n",
        )
        .unwrap();

        let ctx1 = detect(&dir1.path);
        assert!(!ctx1
            .capabilities
            .contains(&Capability::StellarSdkDependency));

        let details1 = detect_details(&dir1.path);
        assert!(details1.diagnostics.iter().any(|d| d.code
            == crate::workspace::DiagnosticCode::ManifestUnparseable
            && d.detail.contains("go.mod")));

        // Case 2: invalid syntax (missing args)
        let dir2 = crate::test_support::temp_dir("detect-go-invalid-syntax");
        std::fs::write(
            dir2.path.join("go.mod"),
            "module example.com/my-service\nrequire\n",
        )
        .unwrap();

        let ctx2 = detect(&dir2.path);
        assert!(!ctx2
            .capabilities
            .contains(&Capability::StellarSdkDependency));

        let details2 = detect_details(&dir2.path);
        assert!(details2
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::ManifestUnparseable));

        // Case 3: garbage / non-go.mod content
        let dir3 = crate::test_support::temp_dir("detect-go-garbage");
        std::fs::write(
            dir3.path.join("go.mod"),
            "??? this is definitely not go.mod ???\n",
        )
        .unwrap();

        let ctx3 = detect(&dir3.path);
        assert!(!ctx3
            .capabilities
            .contains(&Capability::StellarSdkDependency));

        let details3 = detect_details(&dir3.path);
        assert!(details3
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::ManifestUnparseable));
    }

    #[test]
    fn go_mod_is_not_mutated_by_detector() {
        let dir = crate::test_support::temp_dir("detect-go-immutable");
        let path = dir.path.join("go.mod");
        let content = "module example.com/my-service\n\ngo 1.22\n\nrequire github.com/stellar/go-stellar-sdk v1.0.0\n";
        std::fs::write(&path, content).unwrap();

        let before = std::fs::read_to_string(&path).unwrap();
        let _ = detect_details(&dir.path);
        let after = std::fs::read_to_string(&path).unwrap();

        assert_eq!(before, after);
    }

    #[test]
    fn detects_python_stellar_sdk_in_requirements_txt() {
        let dir = crate::test_support::temp_dir("detect-requirements");
        std::fs::write(
            dir.path.join("requirements.txt"),
            "stellar-sdk>=9.0.0\nrequests>=2.28.0\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));
        assert!(details
            .context
            .capabilities
            .contains(&Capability::StellarSdkDependency));
        assert!(details.inspected.contains(&"requirements.txt".to_string()));

        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::PythonSdk)
            .expect("PythonSdk capability evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(ev.evidence[0].manifest, "requirements.txt");
        assert_eq!(ev.evidence[0].ecosystem, "python");
        assert_eq!(ev.evidence[0].dependency.as_deref(), Some("stellar-sdk"));
        assert_eq!(ev.evidence[0].section.as_deref(), Some("dependencies"));
    }

    #[test]
    fn detects_python_stellar_sdk_in_requirements_dir() {
        let dir = crate::test_support::temp_dir("detect-requirements-dir");
        let req_dir = dir.path.join("requirements");
        std::fs::create_dir_all(&req_dir).unwrap();
        std::fs::write(req_dir.join("prod.txt"), "stellar_sdk==9.0.0\n").unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));
        assert!(details
            .inspected
            .contains(&"requirements/prod.txt".to_string()));

        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::PythonSdk)
            .expect("PythonSdk capability evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(ev.evidence[0].manifest, "requirements/prod.txt");
        assert_eq!(ev.evidence[0].ecosystem, "python");
        assert_eq!(ev.evidence[0].dependency.as_deref(), Some("stellar-sdk"));
    }

    #[test]
    fn negative_commented_out_stellar_sdk_in_requirements_does_not_trigger_capability() {
        let dir = crate::test_support::temp_dir("detect-requirements-comment");
        std::fs::write(
            dir.path.join("requirements.txt"),
            "# stellar-sdk==9.0.0\n# stellar_sdk\nfastapi>=0.100.0\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));
        assert!(!details
            .context
            .capabilities
            .contains(&Capability::StellarSdkDependency));
        assert!(details.capability_evidence.is_empty());
        assert!(details.inspected.contains(&"requirements.txt".to_string()));
    }

    #[test]
    fn detects_stellar_sdk_in_pep621_pyproject() {
        let dir = crate::test_support::temp_dir("detect-pyproject-pep621");
        std::fs::write(
            dir.path.join("pyproject.toml"),
            "[project]\nname = \"pep621-py\"\nversion = \"0.1.0\"\ndependencies = [\"stellar-sdk>=9.0\"]\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));

        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::PythonSdk)
            .expect("PythonSdk capability evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(ev.evidence[0].manifest, "pyproject.toml");
        assert_eq!(ev.evidence[0].ecosystem, "python");
        assert_eq!(ev.evidence[0].dependency.as_deref(), Some("stellar-sdk"));
        assert_eq!(
            ev.evidence[0].section.as_deref(),
            Some("project.dependencies")
        );
    }

    #[test]
    fn detects_stellar_sdk_in_poetry_pyproject() {
        let dir = crate::test_support::temp_dir("detect-pyproject-poetry");
        std::fs::write(
            dir.path.join("pyproject.toml"),
            "[tool.poetry]\nname = \"poetry-py\"\nversion = \"0.1.0\"\n\n[tool.poetry.dependencies]\npython = \"^3.10\"\nstellar-sdk = \"^9.0\"\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));

        let ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::PythonSdk)
            .expect("PythonSdk capability evidence");
        assert_eq!(ev.evidence.len(), 1);
        assert_eq!(ev.evidence[0].manifest, "pyproject.toml");
        assert_eq!(ev.evidence[0].ecosystem, "python");
        assert_eq!(ev.evidence[0].dependency.as_deref(), Some("stellar-sdk"));
        assert_eq!(
            ev.evidence[0].section.as_deref(),
            Some("tool.poetry.dependencies")
        );
    }

    #[test]
    fn unrelated_pyproject_does_not_trigger_stellar_capability() {
        let dir = crate::test_support::temp_dir("detect-pyproject-unrelated");
        std::fs::write(
            dir.path.join("pyproject.toml"),
            "[project]\nname = \"unrelated\"\nversion = \"0.1.0\"\ndependencies = [\"fastapi>=0.100\", \"requests>=2.0\"]\n",
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));
        assert!(details.capability_evidence.is_empty());
        assert!(details.inspected.contains(&"pyproject.toml".to_string()));
    }

    #[test]
    fn invalid_toml_pyproject_produces_warning_diagnostic_without_halting() {
        let dir = crate::test_support::temp_dir("detect-pyproject-invalid");
        std::fs::write(dir.path.join("pyproject.toml"), "broken toml [[[ = = =").unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(details.inspected.contains(&"pyproject.toml".to_string()));
        let unparseable = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::ManifestUnparseable);
        assert!(
            unparseable.is_some(),
            "expected manifest-unparseable diagnostic"
        );
        assert!(unparseable.unwrap().detail.contains("pyproject.toml"));
    }

    #[test]
    fn directory_named_pyproject_toml_is_skipped_without_diagnostics() {
        let dir = crate::test_support::temp_dir("detect-pyproject-dir");
        std::fs::create_dir_all(dir.path.join("pyproject.toml")).unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(details.context.capabilities.is_empty());
        assert!(!details.inspected.contains(&"pyproject.toml".to_string()));
        assert!(
            details.diagnostics.is_empty(),
            "expected no diagnostics when pyproject.toml is a directory, got: {:?}",
            details.diagnostics
        );
    }

    #[test]
    fn directories_named_requirements_manifests_are_skipped_without_diagnostics() {
        let dir = crate::test_support::temp_dir("detect-requirements-non-file");
        std::fs::create_dir_all(dir.path.join("requirements.txt")).unwrap();
        std::fs::create_dir_all(dir.path.join("requirements-dev.txt")).unwrap();
        std::fs::create_dir_all(dir.path.join("requirements/sub.txt")).unwrap();

        let mut diags = Vec::new();
        assert!(find_requirements_manifest_paths(&dir.path, &mut diags).is_empty());
        assert!(diags.is_empty());

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(details.inspected.is_empty());
        assert!(
            details.diagnostics.is_empty(),
            "expected no diagnostics for requirement directories, got: {:?}",
            details.diagnostics
        );

        // Real requirements files alongside directories are still detected cleanly.
        std::fs::write(
            dir.path.join("requirements/prod.txt"),
            "stellar-sdk==9.0.0\n",
        )
        .unwrap();
        let found = find_requirements_manifest_paths(&dir.path, &mut diags);
        assert_eq!(found, vec!["requirements/prod.txt".to_string()]);
        assert!(diags.is_empty());

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert!(details
            .context
            .capabilities
            .contains(&Capability::PythonSdk));
        assert_eq!(details.inspected, vec!["requirements/prod.txt".to_string()]);
        assert!(details.diagnostics.is_empty());
    }

    #[test]
    fn detect_project_emits_override_notice_when_configured_differs_from_detected() {
        let dir = crate::test_support::temp_dir("detect-override-differs");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let details = detect_project(&dir.path, Some(ProjectType::RpcConsumer));
        assert_eq!(details.context.project_type, ProjectType::RpcConsumer);
        assert_eq!(details.detected_type, ProjectType::Soroban);

        let notice = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::OverrideNotice)
            .expect("expected OverrideNotice diagnostic");
        assert!(notice.detail.contains("rpc-consumer"));
        assert!(notice.detail.contains("soroban"));
    }

    #[test]
    fn detect_project_no_notice_when_configured_matches_detected() {
        let dir = crate::test_support::temp_dir("detect-override-matches");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let details = detect_project(&dir.path, Some(ProjectType::Soroban));
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert!(!details
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::OverrideNotice));
    }

    #[test]
    fn detect_project_no_notice_when_unconfigured() {
        let dir = crate::test_support::temp_dir("detect-override-unconfigured");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let details = detect_project(&dir.path, None);
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert!(!details
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::OverrideNotice));
    }

    #[test]
    fn detect_project_no_notice_when_nothing_detected() {
        let dir = crate::test_support::temp_dir("detect-override-nothing-detected");
        let details = detect_project(&dir.path, Some(ProjectType::Soroban));
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert!(!details
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::OverrideNotice));
    }

    #[test]
    fn detect_details_reuses_parsed_root_and_workspace_manifests_with_full_evidence() {
        let dir = crate::test_support::temp_dir("detect-details-single-pass-polyglot");
        std::fs::write(
            dir.path.join("Cargo.toml"),
            "[workspace]\nmembers = [\"crates/*\"]\n\n[workspace.dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        let crate_dir = dir.path.join("crates/token");
        std::fs::create_dir_all(&crate_dir).unwrap();
        std::fs::write(
            crate_dir.join("Cargo.toml"),
            "[package]\nname = \"token\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = { workspace = true }\n\n[dev-dependencies]\nstellar-rpc-client = \"0.1\"\n",
        )
        .unwrap();

        std::fs::write(
            dir.path.join("package.json"),
            r#"{"name":"root","workspaces":["packages/*"],"peerDependencies":{"@stellar/stellar-sdk":"^12.0.0"}}"#,
        )
        .unwrap();

        let npm_member = dir.path.join("packages/web");
        std::fs::create_dir_all(&npm_member).unwrap();
        std::fs::write(
            npm_member.join("package.json"),
            r#"{"name":"web","devDependencies":{"@stellar/stellar-sdk":"^12.0.0"}}"#,
        )
        .unwrap();

        std::fs::write(
            dir.path.join("pnpm-workspace.yaml"),
            "packages:\n  - apps/*\n",
        )
        .unwrap();
        let pnpm_member = dir.path.join("apps/api");
        std::fs::create_dir_all(&pnpm_member).unwrap();
        std::fs::write(
            pnpm_member.join("package.json"),
            r#"{"name":"api","dependencies":{"stellar-sdk":"^11.0.0"}}"#,
        )
        .unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Soroban);
        assert!(details.diagnostics.is_empty(), "{:?}", details.diagnostics);
        assert_eq!(
            details.workspace_members,
            vec!["apps/api", "crates/token", "packages/web"]
        );
        assert_eq!(
            details.inspected,
            vec![
                "Cargo.toml",
                "apps/api/package.json",
                "crates/token/Cargo.toml",
                "package.json",
                "packages/web/package.json",
                "pnpm-workspace.yaml",
            ]
        );

        let soroban_ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::SorobanContract)
            .expect("soroban evidence");
        assert!(soroban_ev.evidence.iter().any(|ev| {
            ev.manifest == "Cargo.toml"
                && ev.dependency.as_deref() == Some("soroban-sdk")
                && ev.section.as_deref() == Some("workspace.dependencies")
        }));
        assert!(soroban_ev.evidence.iter().any(|ev| {
            ev.manifest == "crates/token/Cargo.toml"
                && ev.dependency.as_deref() == Some("soroban-sdk")
                && ev.section.as_deref() == Some("dependencies")
        }));

        let rpc_ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::RpcClient)
            .expect("rpc evidence");
        assert!(rpc_ev.evidence.iter().any(|ev| {
            ev.manifest == "crates/token/Cargo.toml"
                && ev.dependency.as_deref() == Some("stellar-rpc-client")
                && ev.section.as_deref() == Some("dev-dependencies")
        }));

        let sdk_ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::StellarSdkDependency)
            .expect("sdk evidence");
        assert!(sdk_ev.evidence.iter().any(|ev| {
            ev.manifest == "package.json"
                && ev.dependency.as_deref() == Some("@stellar/stellar-sdk")
                && ev.section.as_deref() == Some("peerDependencies")
        }));
        assert!(sdk_ev.evidence.iter().any(|ev| {
            ev.manifest == "packages/web/package.json"
                && ev.dependency.as_deref() == Some("@stellar/stellar-sdk")
                && ev.section.as_deref() == Some("devDependencies")
        }));
        assert!(sdk_ev.evidence.iter().any(|ev| {
            ev.manifest == "apps/api/package.json"
                && ev.dependency.as_deref() == Some("stellar-sdk")
                && ev.section.as_deref() == Some("dependencies")
        }));
    }

    #[test]
    fn detect_details_handles_invalid_root_cargo_and_package_json_cleanly() {
        let dir = crate::test_support::temp_dir("detect-details-invalid-roots");
        std::fs::write(dir.path.join("Cargo.toml"), "not valid toml [[[").unwrap();
        std::fs::write(dir.path.join("package.json"), "{ not valid json").unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(details.context.capabilities.is_empty());
        assert_eq!(details.inspected, vec!["Cargo.toml", "package.json"]);
        let unparseable: Vec<_> = details
            .diagnostics
            .iter()
            .filter(|d| d.code == crate::workspace::DiagnosticCode::ManifestUnparseable)
            .collect();
        assert_eq!(unparseable.len(), 1);
        assert!(unparseable[0].detail.contains("package.json"));
    }

    #[test]
    fn oversized_root_cargo_manifest_emits_diagnostic_and_is_not_inspected() {
        let dir = crate::test_support::temp_dir("detect-root-cargo-oversized");
        let mut text = String::from("[package]\nname = \"c\"\nversion = \"0.1.0\"\n# ");
        text.push_str(&"x".repeat(crate::workspace::MAX_MANIFEST_BYTES as usize));
        std::fs::write(dir.path.join("Cargo.toml"), text).unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"Cargo.toml".to_string()));
        let diag = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::ManifestTooLarge)
            .expect("expected ManifestTooLarge diagnostic");
        assert!(diag.detail.contains("Cargo.toml"));
    }

    #[test]
    fn oversized_root_package_json_emits_diagnostic_and_is_not_inspected() {
        let dir = crate::test_support::temp_dir("detect-root-pkg-oversized");
        let text = format!(
            "{{\"name\":\"root\",\"description\":\"{}\"}}",
            "x".repeat(crate::workspace::MAX_MANIFEST_BYTES as usize)
        );
        std::fs::write(dir.path.join("package.json"), text).unwrap();

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"package.json".to_string()));
        let diag = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::ManifestTooLarge)
            .expect("expected ManifestTooLarge diagnostic");
        assert!(diag.detail.contains("package.json"));
    }

    #[test]
    fn symlinked_root_cargo_manifest_is_skipped_with_diagnostic() {
        let dir = crate::test_support::temp_dir("detect-root-cargo-symlink");
        let outside = crate::test_support::temp_dir("detect-root-cargo-symlink-target");
        let target = outside.path.join("Cargo.toml");
        std::fs::write(
            &target,
            "[package]\nname = \"c\"\nversion = \"0.1.0\"\n\n[dependencies]\nsoroban-sdk = \"22\"\n",
        )
        .unwrap();

        if !try_symlink_file(&target, &dir.path.join("Cargo.toml")) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"Cargo.toml".to_string()));
        let diag = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::SymlinkSkipped)
            .expect("expected SymlinkSkipped diagnostic");
        assert!(diag.detail.contains("Cargo.toml"));
    }

    #[test]
    fn symlinked_root_package_json_is_skipped_with_diagnostic() {
        let dir = crate::test_support::temp_dir("detect-root-pkg-symlink");
        let outside = crate::test_support::temp_dir("detect-root-pkg-symlink-target");
        let target = outside.path.join("package.json");
        std::fs::write(
            &target,
            r#"{"dependencies":{"@stellar/stellar-sdk":"^13"}}"#,
        )
        .unwrap();

        if !try_symlink_file(&target, &dir.path.join("package.json")) {
            eprintln!("skipping: this platform cannot create symbolic links");
            return;
        }

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::Unknown);
        assert!(!details.inspected.contains(&"package.json".to_string()));
        let diag = details
            .diagnostics
            .iter()
            .find(|d| d.code == crate::workspace::DiagnosticCode::SymlinkSkipped)
            .expect("expected SymlinkSkipped diagnostic");
        assert!(diag.detail.contains("package.json"));
    }

    #[test]
    fn overlapping_pnpm_and_npm_workspaces_do_not_duplicate_manifests_or_double_count_limit() {
        let dir = crate::test_support::temp_dir("detect-js-ws-dedup-overlap");
        std::fs::write(
            dir.path.join("pnpm-workspace.yaml"),
            "packages:\n  - 'packages/*'\n",
        )
        .unwrap();
        let root_pkg_raw = r#"{"name":"root","workspaces":["packages/*"]}"#;
        std::fs::write(dir.path.join("package.json"), root_pkg_raw).unwrap();

        // 40 packages: 40 + 40 = 80 > MAX_WORKSPACE_MEMBERS (64) if double-counted.
        for i in 0..40 {
            let pkg_dir = dir.path.join(format!("packages/p{i:02}"));
            std::fs::create_dir_all(&pkg_dir).unwrap();
            let body = if i == 0 {
                r#"{"dependencies":{"@stellar/stellar-sdk":"^13.0.0"}}"#
            } else {
                "{}"
            };
            std::fs::write(pkg_dir.join("package.json"), body).unwrap();
        }

        // Verify directly that the npm scan emits no duplicate members after pnpm.
        let mut discovered = std::collections::BTreeSet::new();
        let pnpm_scan = scan_pnpm_workspace_detailed_with_limit(
            &dir.path,
            MAX_WORKSPACE_MEMBERS,
            &mut discovered,
        );
        assert_eq!(pnpm_scan.members.len(), 40);
        assert_eq!(discovered.len(), 40);
        let root_pkg_val: serde_json::Value = serde_json::from_str(root_pkg_raw).unwrap();
        let npm_scan = scan_npm_workspace_detailed_from_value(
            &dir.path,
            MAX_WORKSPACE_MEMBERS.saturating_sub(pnpm_scan.members.len()),
            &root_pkg_val,
            &discovered,
        );
        assert!(
            npm_scan.members.is_empty(),
            "expected no duplicate npm members, got: {:?}",
            npm_scan
                .members
                .iter()
                .map(|m| m.path.as_str())
                .collect::<Vec<_>>()
        );
        assert!(
            npm_scan.diagnostics.is_empty(),
            "expected no false scan-bound diagnostic, got: {:?}",
            npm_scan.diagnostics
        );

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::RpcConsumer);
        assert_eq!(details.workspace_members.len(), 40);
        assert!(
            details.diagnostics.is_empty(),
            "expected no diagnostics when 40 unique members overlap across pnpm and npm, got: {:?}",
            details.diagnostics
        );
        let sdk_ev = details
            .capability_evidence
            .iter()
            .find(|c| c.capability == Capability::StellarSdkDependency)
            .expect("stellar sdk evidence");
        assert_eq!(sdk_ev.evidence.len(), 1);
        assert_eq!(sdk_ev.evidence[0].manifest, "packages/p00/package.json");
    }

    #[test]
    fn partially_overlapping_pnpm_and_npm_workspaces_scan_unique_npm_members_without_duplication() {
        let dir = crate::test_support::temp_dir("detect-js-ws-dedup-partial");
        std::fs::write(
            dir.path.join("pnpm-workspace.yaml"),
            "packages:\n  - 'packages/*'\n",
        )
        .unwrap();
        std::fs::write(
            dir.path.join("package.json"),
            r#"{"name":"root","workspaces":["packages/*","apps/*"]}"#,
        )
        .unwrap();

        // 40 overlapping packages + 10 unique apps = 50 total (within MAX_WORKSPACE_MEMBERS = 64).
        for i in 0..40 {
            let pkg_dir = dir.path.join(format!("packages/p{i:02}"));
            std::fs::create_dir_all(&pkg_dir).unwrap();
            std::fs::write(pkg_dir.join("package.json"), "{}").unwrap();
        }
        // Include an invalid overlapping member to ensure its diagnostic is not duplicated.
        let broken_dir = dir.path.join("packages/z_broken");
        std::fs::create_dir_all(&broken_dir).unwrap();
        std::fs::write(broken_dir.join("package.json"), "{ invalid json").unwrap();

        for i in 0..10 {
            let app_dir = dir.path.join(format!("apps/a{i:02}"));
            std::fs::create_dir_all(&app_dir).unwrap();
            let body = if i == 0 {
                r#"{"dependencies":{"stellar-sdk":"^12.0.0"}}"#
            } else {
                "{}"
            };
            std::fs::write(app_dir.join("package.json"), body).unwrap();
        }

        let details = detect_details(&dir.path);
        assert_eq!(details.context.project_type, ProjectType::StellarSdk);
        assert_eq!(details.workspace_members.len(), 50);
        assert!(details
            .inspected
            .contains(&"apps/a00/package.json".to_string()));
        assert!(!details
            .diagnostics
            .iter()
            .any(|d| d.code == crate::workspace::DiagnosticCode::ScanBoundReached));
        let unparseable_count = details
            .diagnostics
            .iter()
            .filter(|d| {
                d.code == crate::workspace::DiagnosticCode::ManifestUnparseable
                    && d.detail.contains("packages/z_broken/package.json")
            })
            .count();
        assert_eq!(
            unparseable_count, 1,
            "overlapping invalid member should only be diagnosed once: {:?}",
            details.diagnostics
        );
    }
}
