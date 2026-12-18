//! Turning raw detection signals into declared [`Capability`] values.

use canary_core::Capability;

use crate::manifest::ProjectManifest;
use crate::models::{CapabilityEvidence, CapabilityModel};

pub use crate::models::{CapabilityEvidence as ModelEvidence, CapabilityModel as Model};

/// Dependency names that indicate a Soroban contract project.
pub const SOROBAN_DEPENDENCIES: &[&str] = &["soroban-sdk"];

/// The verified Go SDK module path (CF-07 section 4).
pub const GO_STELLAR_SDK_DEPENDENCY: &str = "github.com/stellar/go-stellar-sdk";

/// Dependency names that indicate direct use of official Stellar SDK/XDR
/// crates without necessarily being a Soroban contract.
pub const STELLAR_SDK_DEPENDENCIES: &[&str] = &[
    "stellar-sdk",
    "stellar-xdr",
    "stellar-base",
    "stellar-strkey",
    "@stellar/stellar-sdk",
    "@stellar/stellar-base",
    GO_STELLAR_SDK_DEPENDENCY,
];

/// Dependency names that indicate the project talks to Stellar RPC.
pub const RPC_CLIENT_DEPENDENCIES: &[&str] = &[
    "stellar-rpc-client",
    "soroban-rpc",
    "@stellar/stellar-sdk", // JS SDK includes RPC client
    "soroban-client",
];

/// The raw, filesystem-level signals gathered for a project root.
#[derive(Debug, Default, Clone)]
pub struct DetectionSignals {
    /// Parsed manifests whose dependency names are used for capability detection.
    pub manifests: Vec<ProjectManifest>,
    /// Whether a `stellar.toml` file was found at the project root.
    pub has_stellar_toml: bool,
    /// Whether a `.wasm` artifact was found in known build/output locations.
    pub has_wasm_artifact: bool,
}

/// Derives the set of declared [`Capability`] values from raw signals.
pub fn detect_capabilities(signals: &DetectionSignals) -> Vec<Capability> {
    let mut capabilities = Vec::new();

    for manifest in &signals.manifests {
        if manifest.has_any_dependency(SOROBAN_DEPENDENCIES)
            && !capabilities.contains(&Capability::SorobanContract)
        {
            capabilities.push(Capability::SorobanContract);
        }
        if manifest.has_any_dependency(STELLAR_SDK_DEPENDENCIES)
            && !capabilities.contains(&Capability::StellarSdkDependency)
        {
            capabilities.push(Capability::StellarSdkDependency);
        }
        if manifest.has_any_dependency(RPC_CLIENT_DEPENDENCIES)
            && !capabilities.contains(&Capability::RpcClient)
        {
            capabilities.push(Capability::RpcClient);
        }
    }

    if signals.has_wasm_artifact {
        capabilities.push(Capability::WasmArtifact);
    }

    capabilities
}

/// The `source_file` a manifest's evidence records carry: the manifest's
/// own recorded file (e.g. `Cargo.toml`, `contracts/token/package.json`),
/// or the generic `manifest` label for a manifest constructed without one.
fn manifest_source_file(manifest: &ProjectManifest) -> &str {
    if manifest.source_file.is_empty() {
        "manifest"
    } else {
        &manifest.source_file
    }
}

/// Derives the declared [`CapabilityModel`] values with populated evidence records from raw signals.
///
/// Each dependency evidence record names the manifest it was found in
/// ([`ProjectManifest::source_file`]) when the manifest carries one, so
/// two manifests declaring the same dependency stay distinguishable;
/// identical records (same file and dependency) are deduplicated.
pub fn detect_capabilities_models(signals: &DetectionSignals) -> Vec<CapabilityModel> {
    let mut models: Vec<CapabilityModel> = Vec::new();

    for manifest in &signals.manifests {
        let source_file = manifest_source_file(manifest);
        for dep in &manifest.dependency_names {
            if SOROBAN_DEPENDENCIES.contains(&dep.as_str()) {
                add_evidence_record(
                    &mut models,
                    Capability::SorobanContract,
                    CapabilityEvidence::new(
                        source_file,
                        dep,
                        "soroban-sdk dependency declared in project manifest",
                    ),
                );
            }
            if STELLAR_SDK_DEPENDENCIES.contains(&dep.as_str()) {
                add_evidence_record(
                    &mut models,
                    Capability::StellarSdkDependency,
                    CapabilityEvidence::new(
                        source_file,
                        dep,
                        "stellar SDK dependency declared in project manifest",
                    ),
                );
            }
            if RPC_CLIENT_DEPENDENCIES.contains(&dep.as_str()) {
                add_evidence_record(
                    &mut models,
                    Capability::RpcClient,
                    CapabilityEvidence::new(
                        source_file,
                        dep,
                        "stellar RPC client dependency declared in project manifest",
                    ),
                );
            }
        }
    }

    if signals.has_wasm_artifact {
        add_evidence_record(
            &mut models,
            Capability::WasmArtifact,
            CapabilityEvidence::new(
                "artifact",
                "*.wasm",
                "compiled Soroban WASM artifact found in build output",
            ),
        );
    }

    models
}

fn add_evidence_record(
    models: &mut Vec<CapabilityModel>,
    capability: Capability,
    evidence: CapabilityEvidence,
) {
    if let Some(existing) = models.iter_mut().find(|m| m.capability == capability) {
        if !existing.evidence.contains(&evidence) {
            existing.evidence.push(evidence);
        }
    } else {
        models.push(CapabilityModel::new(capability, vec![evidence]));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn manifest(source_file: &str, dependency_names: &[&str]) -> ProjectManifest {
        ProjectManifest {
            dependency_names: dependency_names
                .iter()
                .map(|name| name.to_string())
                .collect(),
            source_file: source_file.to_string(),
        }
    }

    fn model(models: &[CapabilityModel], capability: Capability) -> &CapabilityModel {
        models
            .iter()
            .find(|model| model.capability == capability)
            .unwrap_or_else(|| panic!("expected a {capability:?} model in {models:?}"))
    }

    #[test]
    fn soroban_dependency_yields_soroban_contract_capability() {
        let signals = DetectionSignals {
            manifests: vec![manifest("Cargo.toml", &["soroban-sdk"])],
            ..Default::default()
        };
        assert!(detect_capabilities(&signals).contains(&Capability::SorobanContract));
    }

    #[test]
    fn js_stellar_sdk_dependency_yields_capabilities() {
        let signals = DetectionSignals {
            manifests: vec![manifest("package.json", &["@stellar/stellar-sdk"])],
            ..Default::default()
        };
        let caps = detect_capabilities(&signals);
        assert!(caps.contains(&Capability::StellarSdkDependency));
        assert!(caps.contains(&Capability::RpcClient));
    }

    #[test]
    fn no_signals_yield_no_capabilities() {
        assert!(detect_capabilities(&DetectionSignals::default()).is_empty());
    }

    #[test]
    fn stellar_rpc_client_dependency_yields_rpc_client_capability() {
        let signals = DetectionSignals {
            manifests: vec![manifest("Cargo.toml", &["stellar-rpc-client"])],
            ..Default::default()
        };
        assert!(detect_capabilities(&signals).contains(&Capability::RpcClient));
    }

    #[test]
    fn soroban_rpc_dependency_yields_rpc_client_capability() {
        let signals = DetectionSignals {
            manifests: vec![manifest("Cargo.toml", &["soroban-rpc"])],
            ..Default::default()
        };
        assert!(detect_capabilities(&signals).contains(&Capability::RpcClient));
    }

    #[test]
    fn wasm_artifact_signal_yields_wasm_artifact_capability() {
        let signals = DetectionSignals {
            has_wasm_artifact: true,
            ..Default::default()
        };
        assert_eq!(
            detect_capabilities(&signals),
            vec![Capability::WasmArtifact]
        );
    }

    #[test]
    fn go_stellar_sdk_dependency_yields_stellar_sdk_capability() {
        let signals = DetectionSignals {
            manifests: vec![manifest("go.mod", &[GO_STELLAR_SDK_DEPENDENCY])],
            ..Default::default()
        };
        let caps = detect_capabilities(&signals);
        assert_eq!(caps, vec![Capability::StellarSdkDependency]);
    }

    #[test]
    fn capabilities_from_multiple_manifests_are_deduplicated() {
        let signals = DetectionSignals {
            manifests: vec![
                manifest("Cargo.toml", &["soroban-sdk", "stellar-rpc-client"]),
                manifest("contracts/token/Cargo.toml", &["soroban-sdk"]),
                manifest("package.json", &["@stellar/stellar-sdk"]),
            ],
            has_wasm_artifact: true,
            ..Default::default()
        };
        let caps = detect_capabilities(&signals);
        assert_eq!(
            caps.iter()
                .filter(|cap| **cap == Capability::SorobanContract)
                .count(),
            1,
            "one SorobanContract entry however many manifests declare it: {caps:?}"
        );
        assert_eq!(
            caps.iter()
                .filter(|cap| **cap == Capability::WasmArtifact)
                .count(),
            1,
            "{caps:?}"
        );
        assert!(caps.contains(&Capability::StellarSdkDependency));
        assert!(caps.contains(&Capability::RpcClient));
    }

    #[test]
    fn no_signals_yield_no_capability_models() {
        assert!(detect_capabilities_models(&DetectionSignals::default()).is_empty());
    }

    /// Regression for #922: evidence used to hardcode `manifest` as the
    /// source file, so a reader could not tell which manifest declared a
    /// dependency. The record must name the actual manifest file.
    #[test]
    fn models_evidence_names_the_actual_manifest_file() {
        let signals = DetectionSignals {
            manifests: vec![manifest("contracts/token/Cargo.toml", &["soroban-sdk"])],
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        let soroban = model(&models, Capability::SorobanContract);
        assert_eq!(soroban.evidence.len(), 1);
        assert_eq!(
            soroban.evidence[0].source_file,
            "contracts/token/Cargo.toml"
        );
        assert_eq!(soroban.evidence[0].matched_text, "soroban-sdk");
        assert!(!soroban.evidence[0].reason.is_empty());
    }

    #[test]
    fn models_keep_distinct_evidence_per_manifest() {
        let signals = DetectionSignals {
            manifests: vec![
                manifest("Cargo.toml", &["soroban-sdk"]),
                manifest("contracts/token/Cargo.toml", &["soroban-sdk"]),
                manifest("go.mod", &[GO_STELLAR_SDK_DEPENDENCY]),
            ],
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        let soroban = model(&models, Capability::SorobanContract);
        let sources: Vec<&str> = soroban
            .evidence
            .iter()
            .map(|evidence| evidence.source_file.as_str())
            .collect();
        assert_eq!(sources, ["Cargo.toml", "contracts/token/Cargo.toml"]);

        let sdk = model(&models, Capability::StellarSdkDependency);
        assert_eq!(sdk.evidence.len(), 1);
        assert_eq!(sdk.evidence[0].source_file, "go.mod");
        assert_eq!(sdk.evidence[0].matched_text, GO_STELLAR_SDK_DEPENDENCY);
    }

    #[test]
    fn models_deduplicate_identical_evidence() {
        // The same manifest (same file, same dependency) seen twice — for
        // example a workspace scan that revisits a member — must not
        // duplicate the evidence record.
        let repeated = manifest("Cargo.toml", &["soroban-sdk", "soroban-sdk"]);
        let signals = DetectionSignals {
            manifests: vec![repeated.clone(), repeated],
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        assert_eq!(models.len(), 1, "{models:?}");
        assert_eq!(models[0].evidence.len(), 1, "{models:?}");
        assert_eq!(models[0].evidence[0].source_file, "Cargo.toml");
    }

    #[test]
    fn models_js_sdk_yields_sdk_and_rpc_evidence_from_package_json() {
        let signals = DetectionSignals {
            manifests: vec![manifest("package.json", &["@stellar/stellar-sdk"])],
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        for capability in [Capability::StellarSdkDependency, Capability::RpcClient] {
            let found = model(&models, capability);
            assert_eq!(found.evidence.len(), 1, "{found:?}");
            assert_eq!(found.evidence[0].source_file, "package.json");
            assert_eq!(found.evidence[0].matched_text, "@stellar/stellar-sdk");
        }
    }

    #[test]
    fn models_wasm_artifact_evidence_names_the_artifact() {
        let signals = DetectionSignals {
            has_wasm_artifact: true,
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        assert_eq!(models.len(), 1, "{models:?}");
        let wasm = model(&models, Capability::WasmArtifact);
        assert_eq!(wasm.evidence.len(), 1);
        assert_eq!(wasm.evidence[0].source_file, "artifact");
        assert_eq!(wasm.evidence[0].matched_text, "*.wasm");
    }

    #[test]
    fn models_unrelated_dependencies_yield_no_models() {
        let signals = DetectionSignals {
            manifests: vec![manifest("Cargo.toml", &["serde", "reqwest"])],
            ..Default::default()
        };
        assert!(detect_capabilities_models(&signals).is_empty());
        assert!(detect_capabilities(&signals).is_empty());
    }

    /// A manifest built by hand without a file (empty `source_file`) keeps
    /// the generic label rather than emitting an empty source path.
    #[test]
    fn models_without_a_source_file_fall_back_to_the_generic_label() {
        let signals = DetectionSignals {
            manifests: vec![manifest("", &["soroban-sdk"])],
            ..Default::default()
        };
        let models = detect_capabilities_models(&signals);
        let soroban = model(&models, Capability::SorobanContract);
        assert_eq!(soroban.evidence[0].source_file, "manifest");
    }
}
