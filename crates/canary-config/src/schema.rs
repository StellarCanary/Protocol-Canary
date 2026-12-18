//! Typed representation of `.stellar-canary.toml`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use canary_core::ProjectType;

/// The only configuration schema version this build understands.
///
/// Bump this, and add explicit migration/rejection logic, before changing
/// the shape of [`ConfigFile`] in a way that would silently misread an
/// older file.
///
/// The current rejection logic lives in `crate::loader::validate`, which
/// returns [`ConfigError::UnsupportedVersion`](crate::loader::ConfigError::UnsupportedVersion)
/// for any other version. A version bump needs to extend that check.
pub const SUPPORTED_CONFIG_VERSION: u32 = 1;

/// The default target protocol used when a project does not pin one.
pub const DEFAULT_PROTOCOL: u32 = 28;

/// The parsed, typed contents of `.stellar-canary.toml`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigFile {
    /// `version` — the configuration schema version this file is written
    /// against. Required. Must equal [`SUPPORTED_CONFIG_VERSION`]: the loader
    /// rejects any other value with
    /// [`ConfigError::UnsupportedVersion`](crate::loader::ConfigError::UnsupportedVersion)
    /// instead of guessing a migration. [`ConfigFile::default`] uses the
    /// supported version.
    pub version: u32,
    /// `protocol` — the target Stellar protocol version for this project.
    /// Required and positive: the loader rejects `0` as an invalid
    /// configuration. This value is the fallback when `--protocol` is not
    /// passed, and an explicit `--protocol` overrides it.
    /// [`ConfigFile::default`] uses [`DEFAULT_PROTOCOL`] (`28`).
    pub protocol: u32,
    /// `network` — the network to run live checks against (`testnet`,
    /// `mainnet`, `futurenet`, or a custom name). Optional: absent means
    /// the CLI decides (its `--network`, else the built-in `testnet`
    /// default; see `crate::loader::resolve_settings`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub network: Option<String>,
    /// `rpc_url` — the Stellar RPC endpoint for live checks. Optional:
    /// absent means the CLI decides (its `--rpc-url`, else the network's
    /// built-in default, if any).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rpc_url: Option<String>,
    /// `fixtures_dir` — the directory containing fixture files, relative to
    /// the project root. Optional: absent means the CLI decides (its
    /// `--fixtures-dir`, else the built-in `fixtures` default).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fixtures_dir: Option<PathBuf>,
    /// `[project]` — how to classify the project under test. Optional and
    /// defaulted: an absent table means `[project] type = "auto"`. See
    /// [`ProjectSection`].
    #[serde(default)]
    pub project: ProjectSection,
    /// `[tests]` — which compatibility surfaces are enabled. Optional;
    /// every surface defaults to `true`, and the loader rejects a table that
    /// turns all three off. See [`TestsSection`].
    #[serde(default)]
    pub tests: TestsSection,
    /// `[policy]` — how results are turned into the overall pass/warn/fail
    /// decision. Optional; every member defaults to `false`. See
    /// [`PolicySection`].
    #[serde(default)]
    pub policy: PolicySection,
}

impl Default for ConfigFile {
    fn default() -> Self {
        ConfigFile {
            version: SUPPORTED_CONFIG_VERSION,
            protocol: DEFAULT_PROTOCOL,
            network: None,
            rpc_url: None,
            fixtures_dir: None,
            project: ProjectSection::default(),
            tests: TestsSection::default(),
            policy: PolicySection::default(),
        }
    }
}

/// `[project]` — how to classify the project under test.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProjectSection {
    /// `type` — how the project is classified. One of `"auto"` (run the
    /// built-in detection), `"soroban"`, `"rpc-consumer"`, `"stellar-sdk"`,
    /// `"generic-stellar"` or `"unknown"` (the five [`ProjectType`] names,
    /// used as a user-declared override). Defaults to `"auto"`; any other
    /// string is rejected at parse time.
    ///
    /// Matching is exact and case-sensitive: every value is a lowercase
    /// string, so `"Soroban"`, `"AUTO"` and `"Rpc-Consumer"` are rejected,
    /// and so is a value with surrounding whitespace.
    #[serde(rename = "type", default)]
    pub project_type: ProjectTypeSetting,
}

/// Either `"auto"` (run detection) or an explicit, user-declared project
/// type that overrides detection.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum ProjectTypeSetting {
    #[default]
    Auto,
    Explicit(ProjectType),
}

impl ProjectTypeSetting {
    fn as_str(&self) -> &'static str {
        match self {
            ProjectTypeSetting::Auto => "auto",
            ProjectTypeSetting::Explicit(ProjectType::Soroban) => "soroban",
            ProjectTypeSetting::Explicit(ProjectType::RpcConsumer) => "rpc-consumer",
            ProjectTypeSetting::Explicit(ProjectType::StellarSdk) => "stellar-sdk",
            ProjectTypeSetting::Explicit(ProjectType::GenericStellar) => "generic-stellar",
            ProjectTypeSetting::Explicit(ProjectType::Unknown) => "unknown",
        }
    }

    fn from_str(value: &str) -> Option<Self> {
        Some(match value {
            "auto" => ProjectTypeSetting::Auto,
            "soroban" => ProjectTypeSetting::Explicit(ProjectType::Soroban),
            "rpc-consumer" => ProjectTypeSetting::Explicit(ProjectType::RpcConsumer),
            "stellar-sdk" => ProjectTypeSetting::Explicit(ProjectType::StellarSdk),
            "generic-stellar" => ProjectTypeSetting::Explicit(ProjectType::GenericStellar),
            "unknown" => ProjectTypeSetting::Explicit(ProjectType::Unknown),
            _ => return None,
        })
    }
}

impl Serialize for ProjectTypeSetting {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: serde::Serializer,
    {
        serializer.serialize_str(self.as_str())
    }
}

impl<'de> Deserialize<'de> for ProjectTypeSetting {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        let raw = String::deserialize(deserializer)?;
        ProjectTypeSetting::from_str(&raw).ok_or_else(|| {
            serde::de::Error::custom(format!(
                "invalid project type {raw:?}: expected one of \"auto\", \"soroban\", \
                 \"rpc-consumer\", \"stellar-sdk\", \"generic-stellar\", \"unknown\""
            ))
        })
    }
}

/// `[tests]` — which surfaces are enabled for this project.
///
/// At least one surface must stay enabled: the loader rejects a configuration
/// that turns all three off, because a run that executes nothing cannot claim
/// to have checked anything.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TestsSection {
    /// `xdr` — enable the offline XDR surface. Defaults to `true`.
    #[serde(default = "default_true")]
    pub xdr: bool,
    /// `rpc` — enable the live RPC surface. Defaults to `true`.
    #[serde(default = "default_true")]
    pub rpc: bool,
    /// `soroban` — enable the Soroban simulation surface. Defaults to
    /// `true`.
    #[serde(default = "default_true")]
    pub soroban: bool,
}

fn default_true() -> bool {
    true
}

impl Default for TestsSection {
    fn default() -> Self {
        TestsSection {
            xdr: true,
            rpc: true,
            soroban: true,
        }
    }
}

/// `[policy]` — how results are turned into a pass/warn/fail decision.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PolicySection {
    /// `warnings_are_failures` — treat warning results as failures in the
    /// overall decision and exit code. Defaults to `false`. The CLI's
    /// `--fail-on-warning` flag enables the same promotion for one run, so
    /// either source is enough.
    #[serde(default)]
    pub warnings_are_failures: bool,
}

/// The only `.stellar-canary.lock` version this build understands
/// (CF-03 section 3, rule 1).
pub const SUPPORTED_LOCK_VERSION: u32 = 1;

/// The only fixture registry version this build can verify a pack against
/// (CF-03 section 3, rule 5; the registry format is defined by CF-02).
pub const SUPPORTED_REGISTRY_VERSION: u32 = 1;

/// The largest lockfile that is read, in bytes: 64 KiB (CF-03 section 2).
pub const MAX_LOCK_FILE_BYTES: u64 = 64 * 1024;

/// The parsed, typed contents of `.stellar-canary.lock` (CF-03).
///
/// A lock pins what a run is checked against: the fixture pack and the
/// protocol. Unknown keys and tables are rejected rather than ignored,
/// because an ignored key could silently drop a pin.
///
/// This type has no `Serialize` implementation on purpose. The file format
/// is defined byte for byte (key order, quoting, newlines), so writing goes
/// through [`crate::loader::serialize_lock`] and nothing else.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockFile {
    /// Always [`SUPPORTED_LOCK_VERSION`] in a value that passed validation.
    #[serde(rename = "lockVersion")]
    pub lock_version: u32,
    /// `[tool]`: the engine version the lock was written with. Optional.
    #[serde(default)]
    pub tool: Option<LockTool>,
    /// `[fixtures]`: the pinned fixture pack. Required.
    pub fixtures: LockFixtures,
}

/// `[tool]` in a lockfile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockTool {
    /// `MAJOR.MINOR.PATCH`, with no leading `v`.
    pub version: String,
}

/// `[fixtures]` in a lockfile.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LockFixtures {
    /// The protocol the pack was pinned for. Zero is allowed: the contract
    /// asks for a non-negative integer.
    pub protocol: u32,
    /// `sha256:` followed by 64 lowercase hex digits (CF-02).
    #[serde(rename = "packDigest")]
    pub pack_digest: String,
    /// The registry format version of the pinned pack.
    #[serde(rename = "registryVersion")]
    pub registry_version: u32,
    /// Where the pack came from. Informational.
    #[serde(default)]
    pub source: Option<LockSource>,
    /// The pack's revision. Informational only, never compared.
    #[serde(default)]
    pub revision: Option<String>,
}

/// `fixtures.source` in a lockfile.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum LockSource {
    Directory,
    Release,
}

impl LockSource {
    /// The spelling used in the file.
    pub fn as_str(self) -> &'static str {
        match self {
            LockSource::Directory => "directory",
            LockSource::Release => "release",
        }
    }
}

impl LockFile {
    /// Checks the rules a well-typed value can still break (CF-03 section 3,
    /// rules 1, 4, 5 and 6). Returns the first violation as a message.
    ///
    /// Parsing runs this, and so does serialization, so a lock that would
    /// not be accepted on read is never written.
    pub fn validate(&self) -> Result<(), String> {
        if self.lock_version != SUPPORTED_LOCK_VERSION {
            return Err(format!(
                "lockVersion {} is not supported: this build supports version {SUPPORTED_LOCK_VERSION}",
                self.lock_version
            ));
        }
        if !is_pack_digest(&self.fixtures.pack_digest) {
            return Err(format!(
                "fixtures.packDigest {:?} is invalid: expected \"sha256:\" followed by 64 lowercase hex digits",
                self.fixtures.pack_digest
            ));
        }
        if self.fixtures.registry_version != SUPPORTED_REGISTRY_VERSION {
            return Err(format!(
                "fixtures.registryVersion {} is not supported: this build supports version {SUPPORTED_REGISTRY_VERSION}",
                self.fixtures.registry_version
            ));
        }
        if let Some(tool) = &self.tool {
            if !is_release_version(&tool.version) {
                return Err(format!(
                    "tool.version {:?} is invalid: expected MAJOR.MINOR.PATCH with no leading \"v\"",
                    tool.version
                ));
            }
        }
        Ok(())
    }
}

/// `^sha256:[0-9a-f]{64}$`, without a regular-expression dependency.
fn is_pack_digest(value: &str) -> bool {
    value.strip_prefix("sha256:").is_some_and(|hex| {
        hex.len() == 64 && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
    })
}

/// `MAJOR.MINOR.PATCH`: three dot-separated decimal numbers, no leading
/// zeros, no `v` prefix, no pre-release or build suffix.
fn is_release_version(value: &str) -> bool {
    let mut parts = value.split('.');
    let numeric = |part: Option<&str>| {
        part.is_some_and(|p| {
            !p.is_empty()
                && p.bytes().all(|b| b.is_ascii_digit())
                && (p == "0" || !p.starts_with('0'))
        })
    };
    numeric(parts.next())
        && numeric(parts.next())
        && numeric(parts.next())
        && parts.next().is_none()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_config_matches_the_documented_mvp_example() {
        let config = ConfigFile::default();
        assert_eq!(config.version, 1);
        assert_eq!(config.protocol, 28);
        assert_eq!(config.project.project_type, ProjectTypeSetting::Auto);
        assert!(config.tests.xdr && config.tests.rpc && config.tests.soroban);
        assert!(!config.policy.warnings_are_failures);
        // The run settings are optional and unset by default so the CLI can
        // cascade over them (issue #474).
        assert_eq!(config.network, None);
        assert_eq!(config.rpc_url, None);
        assert_eq!(config.fixtures_dir, None);
    }

    #[test]
    fn project_type_setting_round_trips_through_strings() {
        for setting in [
            ProjectTypeSetting::Auto,
            ProjectTypeSetting::Explicit(ProjectType::Soroban),
            ProjectTypeSetting::Explicit(ProjectType::RpcConsumer),
            ProjectTypeSetting::Explicit(ProjectType::StellarSdk),
            ProjectTypeSetting::Explicit(ProjectType::GenericStellar),
            ProjectTypeSetting::Explicit(ProjectType::Unknown),
        ] {
            let json = serde_json::to_string(&setting).unwrap();
            let parsed: ProjectTypeSetting = serde_json::from_str(&json).unwrap();
            assert_eq!(setting, parsed);
        }
    }

    #[test]
    fn explicit_unknown_project_type_uses_its_own_wire_string() {
        // The round trip above cannot catch `Unknown` and `Auto` being
        // cross-wired to the same string, since both mappings would agree.
        let json =
            serde_json::to_string(&ProjectTypeSetting::Explicit(ProjectType::Unknown)).unwrap();
        assert_eq!(json, "\"unknown\"");
        assert_eq!(
            serde_json::from_str::<ProjectTypeSetting>("\"unknown\"").unwrap(),
            ProjectTypeSetting::Explicit(ProjectType::Unknown)
        );
    }

    #[test]
    fn unknown_project_type_string_is_rejected() {
        let result: Result<ProjectTypeSetting, _> = serde_json::from_str("\"not-a-type\"");
        assert!(result.is_err());
    }

    fn digest(hex: &str) -> String {
        format!("sha256:{hex}")
    }

    fn valid_lock() -> LockFile {
        LockFile {
            lock_version: SUPPORTED_LOCK_VERSION,
            tool: Some(LockTool {
                version: "0.3.0".to_string(),
            }),
            fixtures: LockFixtures {
                protocol: 28,
                pack_digest: digest(&"0123456789abcdef".repeat(4)),
                registry_version: SUPPORTED_REGISTRY_VERSION,
                source: Some(LockSource::Release),
                revision: Some("v1.0.0".to_string()),
            },
        }
    }

    #[test]
    fn a_valid_lock_file_passes_with_and_without_its_optional_fields() {
        let full = valid_lock();
        assert_eq!(full.validate(), Ok(()));

        let mut minimal = full;
        minimal.tool = None;
        minimal.fixtures.source = None;
        minimal.fixtures.revision = None;
        minimal.fixtures.protocol = 0;
        assert_eq!(minimal.validate(), Ok(()));
    }

    #[test]
    fn unsupported_lock_versions_are_rejected() {
        for version in [0, SUPPORTED_LOCK_VERSION + 1, u32::MAX] {
            let mut lock = valid_lock();
            lock.lock_version = version;
            let message = lock.validate().unwrap_err();
            assert!(
                message.starts_with(&format!("lockVersion {version} is not supported")),
                "{message}"
            );
        }
    }

    #[test]
    fn unsupported_registry_versions_are_rejected() {
        for version in [SUPPORTED_REGISTRY_VERSION + 1, u32::MAX] {
            let mut lock = valid_lock();
            lock.fixtures.registry_version = version;
            let message = lock.validate().unwrap_err();
            assert!(
                message.starts_with(&format!(
                    "fixtures.registryVersion {version} is not supported"
                )),
                "{message}"
            );
        }
    }

    #[test]
    fn an_invalid_pack_digest_or_tool_version_is_named_in_the_error() {
        let mut lock = valid_lock();
        lock.fixtures.pack_digest = digest(&"A".repeat(64));
        let message = lock.validate().unwrap_err();
        assert!(message.starts_with("fixtures.packDigest"), "{message}");

        let mut lock = valid_lock();
        lock.tool = Some(LockTool {
            version: "v0.3.0".to_string(),
        });
        let message = lock.validate().unwrap_err();
        assert!(
            message.starts_with("tool.version \"v0.3.0\" is invalid"),
            "{message}"
        );
    }

    #[test]
    fn validate_reports_the_first_violation_only() {
        let mut lock = valid_lock();
        lock.lock_version = SUPPORTED_LOCK_VERSION + 1;
        lock.fixtures.pack_digest = String::new();
        lock.fixtures.registry_version = SUPPORTED_REGISTRY_VERSION + 1;
        assert!(lock.validate().unwrap_err().starts_with("lockVersion"));

        lock.lock_version = SUPPORTED_LOCK_VERSION;
        assert!(lock
            .validate()
            .unwrap_err()
            .starts_with("fixtures.packDigest"));
    }

    #[test]
    fn pack_digests_need_the_prefix_and_64_lowercase_hex_digits() {
        for valid in ["0".repeat(64), "f".repeat(64), "0123456789abcdef".repeat(4)] {
            assert!(is_pack_digest(&digest(&valid)), "{valid}");
        }
        for invalid in [
            String::new(),
            digest(""),
            "a".repeat(64),
            digest(&"a".repeat(63)),
            digest(&"a".repeat(65)),
            digest(&"A".repeat(64)),
            digest(&format!("{}F", "a".repeat(63))),
            digest(&format!("{}g", "a".repeat(63))),
            // 64 bytes, but not 64 hex digits.
            digest(&format!("{}\u{e9}", "a".repeat(62))),
            format!("SHA256:{}", "a".repeat(64)),
            format!("sha512:{}", "a".repeat(64)),
            format!(" sha256:{}", "a".repeat(64)),
            format!("sha256:{}\n", "a".repeat(64)),
        ] {
            assert!(!is_pack_digest(&invalid), "{invalid:?}");
        }
    }

    #[test]
    fn release_versions_are_three_plain_decimal_numbers() {
        for valid in ["0.0.0", "0.3.0", "1.0.0", "10.20.30", "1.91.0"] {
            assert!(is_release_version(valid), "{valid}");
        }
        for invalid in [
            "",
            "1",
            "1.0",
            "1.0.0.0",
            "1..0",
            ".1.0",
            "1.0.",
            "01.0.0",
            "1.00.0",
            "1.0.01",
            "v1.0.0",
            "V1.0.0",
            "1.0.0-rc.1",
            "1.0.0+build",
            "+1.0.0",
            "-1.0.0",
            "1.0.x",
            " 1.0.0",
            "1.0.0 ",
            "1.0.0\n",
            "\u{661}.0.0",
        ] {
            assert!(!is_release_version(invalid), "{invalid:?}");
        }
    }

    #[test]
    fn project_type_values_are_case_sensitive_lowercase() {
        for rejected in [
            "Soroban",
            "SOROBAN",
            "AUTO",
            "Auto",
            "Rpc-Consumer",
            "Stellar-SDK",
            "Generic-Stellar",
            "UNKNOWN",
            " soroban",
            "soroban ",
            "",
        ] {
            assert_eq!(
                ProjectTypeSetting::from_str(rejected),
                None,
                "{rejected:?} must be rejected"
            );
        }
        assert_eq!(
            ProjectTypeSetting::from_str("soroban"),
            Some(ProjectTypeSetting::Explicit(ProjectType::Soroban))
        );
        assert_eq!(
            ProjectTypeSetting::from_str("auto"),
            Some(ProjectTypeSetting::Auto)
        );
    }

    #[test]
    fn a_capitalized_project_type_in_toml_is_rejected_with_the_expected_values() {
        for raw in ["Soroban", "AUTO"] {
            let toml_text = format!("type = \"{raw}\"\n");
            let error = toml::from_str::<ProjectSection>(&toml_text).unwrap_err();
            let message = error.to_string();
            assert!(message.contains("invalid project type"), "{message}");
            assert!(message.contains(raw), "{message}");
            assert!(message.contains("\"soroban\""), "{message}");
        }
        let accepted = toml::from_str::<ProjectSection>("type = \"soroban\"\n").unwrap();
        assert_eq!(
            accepted.project_type,
            ProjectTypeSetting::Explicit(ProjectType::Soroban)
        );
    }

    const DIGEST: &str = "sha256:0000000000000000000000000000000000000000000000000000000000000000";

    fn assert_unknown_field<T: std::fmt::Debug + serde::de::DeserializeOwned>(
        valid: &str,
        key: &str,
    ) {
        toml::from_str::<T>(valid).unwrap_or_else(|e| panic!("control input must parse: {e}"));
        let with_unknown = format!("{valid}\n{key} = 1\n");
        let error = toml::from_str::<T>(&with_unknown)
            .expect_err("an unknown key must be rejected, not ignored");
        let message = error.to_string();
        assert!(
            message.contains("unknown field") && message.contains(key),
            "{message}"
        );
    }

    #[test]
    fn config_file_rejects_unknown_keys() {
        assert_unknown_field::<ConfigFile>("version = 1\nprotocol = 28", "bogus");
        // A misspelling of a real key is an unknown key, not a silent default.
        assert_unknown_field::<ConfigFile>("version = 1\nprotocol = 28", "rpc_urls");
    }

    #[test]
    fn project_section_rejects_unknown_keys() {
        assert_unknown_field::<ProjectSection>("type = \"auto\"", "bogus");
    }

    #[test]
    fn tests_section_rejects_unknown_keys() {
        assert_unknown_field::<TestsSection>("xdr = true", "bogus");
        assert_unknown_field::<TestsSection>("rpc = false", "sorobann");
    }

    #[test]
    fn policy_section_rejects_unknown_keys() {
        assert_unknown_field::<PolicySection>("warnings_are_failures = true", "bogus");
        assert_unknown_field::<PolicySection>("", "warnings_are_failure");
    }

    #[test]
    fn unknown_keys_inside_nested_config_tables_are_rejected_too() {
        for table in ["project", "tests", "policy"] {
            let text = format!("version = 1\nprotocol = 28\n\n[{table}]\nbogus = 1\n");
            let error = toml::from_str::<ConfigFile>(&text).unwrap_err().to_string();
            assert!(
                error.contains("unknown field `bogus`"),
                "[{table}]: {error}"
            );
        }
    }

    #[test]
    fn lock_file_rejects_unknown_keys() {
        let valid = format!(
            "lockVersion = 1\n\n[fixtures]\nprotocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1\n"
        );
        toml::from_str::<LockFile>(&valid).expect("control lockfile must parse");
        // An unknown top-level key must be placed before the first table.
        let top_level = format!("bogus = 1\n{valid}");
        let error = toml::from_str::<LockFile>(&top_level)
            .unwrap_err()
            .to_string();
        assert!(error.contains("unknown field `bogus`"), "{error}");
    }

    #[test]
    fn lock_tool_rejects_unknown_keys() {
        assert_unknown_field::<LockTool>("version = \"1.2.3\"", "bogus");
    }

    #[test]
    fn lock_fixtures_rejects_unknown_keys() {
        let valid = format!("protocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1");
        assert_unknown_field::<LockFixtures>(&valid, "bogus");
        assert_unknown_field::<LockFixtures>(&valid, "packdigest");
    }

    #[test]
    fn unknown_keys_inside_lock_tables_are_rejected_through_the_lock_file() {
        let tool = format!(
            "lockVersion = 1\n\n[tool]\nversion = \"1.0.0\"\nbogus = 1\n\n[fixtures]\nprotocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1\n"
        );
        let fixtures = format!(
            "lockVersion = 1\n\n[fixtures]\nprotocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1\nbogus = 1\n"
        );
        for text in [tool, fixtures] {
            let error = toml::from_str::<LockFile>(&text).unwrap_err().to_string();
            assert!(error.contains("unknown field `bogus`"), "{error}");
        }
    }

    #[test]
    fn lock_source_as_str_is_the_spelling_used_in_the_file() {
        assert_eq!(LockSource::Directory.as_str(), "directory");
        assert_eq!(LockSource::Release.as_str(), "release");
    }

    #[test]
    fn lock_source_as_str_matches_what_the_parser_accepts() {
        for source in [LockSource::Directory, LockSource::Release] {
            let text = format!(
                "protocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1\nsource = \"{}\"\n",
                source.as_str()
            );
            let fixtures: LockFixtures = toml::from_str(&text).unwrap();
            assert_eq!(fixtures.source, Some(source));
        }
        let wrong_case = format!(
            "protocol = 28\npackDigest = \"{DIGEST}\"\nregistryVersion = 1\nsource = \"Directory\"\n"
        );
        assert!(toml::from_str::<LockFixtures>(&wrong_case).is_err());
    }
}
