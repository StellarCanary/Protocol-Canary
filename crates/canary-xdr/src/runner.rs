//! The XDR compatibility runner: turns a [`XdrFixture`] into a
//! [`CompatibilityResult`] by decoding/encoding it with the official
//! `stellar-xdr` crate and comparing against the fixture's declared
//! expectation.

use std::time::Instant;

use base64::Engine as _;

use canary_core::{CanaryError, CompatibilityResult, ExecutionContext, FixtureMetadata, Surface};
use canary_fixtures::LoadedFixture;

use crate::decoder::{decode_with_offset, XdrTypeName};
use crate::encoder::encode;
use crate::json::{compare_json, format_differences};

/// Errors raised while turning a [`LoadedFixture`] into an [`XdrFixture`].
///
/// One failure mode today: the fixture body is structurally valid YAML/JSON
/// but does not describe a usable XDR assertion — e.g. a required field is
/// missing or has the wrong type. The error names the offending fixture
/// (`source_path`) and carries a human-readable `reason`, and converts into
/// `CanaryError::Xdr` so it propagates through the shared error type without
/// ever failing a run as an unhandled panic.
#[derive(Debug, thiserror::Error)]
pub enum XdrError {
    #[error("invalid xdr fixture body in {source_path}: {reason}")]
    InvalidFixtureBody {
        source_path: std::path::PathBuf,
        reason: String,
    },
}

impl From<XdrError> for CanaryError {
    fn from(error: XdrError) -> Self {
        CanaryError::Xdr(error.to_string())
    }
}

/// The assertion an [`XdrFixture`] makes about a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum XdrAssertion {
    /// The value must decode successfully as `type_name`.
    DecodeSuccess { value_base64: String },
    /// The value must fail to decode as `type_name`.
    DecodeFailure { value_base64: String },
    /// Decoding then re-encoding the value must reproduce the same bytes.
    Roundtrip { value_base64: String },
    /// Decoding then re-encoding the value must produce `expected_base64`,
    /// which may differ from the input when the fixture is specifically
    /// testing canonicalization.
    EncodeEquals {
        value_base64: String,
        expected_base64: String,
    },
    /// The value must decode, and its JSON form (see
    /// [`crate::DecodedValue::to_json`]) must equal `expected_json`
    /// structurally: object key order is ignored, everything else is
    /// compared exactly (see [`crate::json`]).
    DecodeJsonEquals {
        value_base64: String,
        expected_json: serde_json::Value,
    },
}

/// A fully parsed XDR compatibility fixture.
#[derive(Debug, Clone)]
pub struct XdrFixture {
    pub metadata: FixtureMetadata,
    pub type_name: XdrTypeName,
    pub assertion: XdrAssertion,
}

/// Rejects a base64 payload that is not canonical standard-alphabet base64,
/// returning the payload with ASCII whitespace stripped.
///
/// Multiline TOML strings (`'''...'''`) may wrap base64 payloads across lines
/// with ASCII whitespace, which is stripped before decoding and canonical
/// comparison. The stripped payload must still decode with the standard engine
/// and re-encode to the exact same text, so non-canonical trailing bits and
/// missing padding are refused rather than silently normalized.
fn validate_base64(value: &str, field: &str) -> Result<String, String> {
    let cleaned: String = value.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    let engine = base64::engine::general_purpose::STANDARD;
    let bytes = engine
        .decode(&cleaned)
        .map_err(|_| format!("field {field:?} is not valid base64"))?;
    if engine.encode(bytes) != cleaned {
        return Err(format!("field {field:?} is not canonical base64"));
    }
    Ok(cleaned)
}

impl XdrFixture {
    /// Parses an [`XdrFixture`] out of a generic [`LoadedFixture`].
    ///
    /// Expected body shape:
    ///
    /// ```toml
    /// type = "StellarValue"
    /// kind = "decode-success" # | "decode-failure" | "roundtrip" | "encode-equals" | "decode-json-equals"
    /// value_base64 = "..."
    /// expected_base64 = "..." # only for "encode-equals"
    /// expected_json = '''{ "tx_set_hash": "..." }''' # only for "decode-json-equals"
    /// ```
    ///
    /// `expected_json` is JSON text, not a TOML table, because the decoded
    /// JSON can contain `null`, which TOML cannot express. It is parsed
    /// here, so malformed JSON is an invalid fixture rather than a failed
    /// check.
    pub fn from_loaded(loaded: &LoadedFixture) -> Result<XdrFixture, XdrError> {
        let invalid = |reason: String| XdrError::InvalidFixtureBody {
            source_path: loaded.source_path.clone(),
            reason,
        };

        let table = loaded
            .body
            .as_table()
            .ok_or_else(|| invalid("fixture body must be a table".to_string()))?;

        let kind_for_keys = table.get("kind").and_then(toml::Value::as_str);
        let allowed: &[&str] = match kind_for_keys {
            Some("encode-equals") => &["type", "kind", "value_base64", "expected_base64"],
            Some("decode-json-equals") => &["type", "kind", "value_base64", "expected_json"],
            _ => &["type", "kind", "value_base64"],
        };
        if let Some(message) = canary_fixtures::unknown_body_keys(table, allowed) {
            return Err(invalid(message));
        }

        let type_name: XdrTypeName = table
            .get("type")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| invalid("missing required string field \"type\"".to_string()))?
            .parse()
            .map_err(invalid)?;

        let kind = table
            .get("kind")
            .and_then(toml::Value::as_str)
            .ok_or_else(|| invalid("missing required string field \"kind\"".to_string()))?;

        let string_field = |name: &str| -> Result<String, XdrError> {
            table
                .get(name)
                .and_then(toml::Value::as_str)
                .map(str::to_string)
                .ok_or_else(|| invalid(format!("missing required string field {name:?}")))
        };
        let base64_field = |name: &str| -> Result<String, XdrError> {
            let value = string_field(name)?;
            validate_base64(&value, name).map_err(invalid)
        };

        let assertion = match kind {
            "decode-success" => XdrAssertion::DecodeSuccess {
                value_base64: base64_field("value_base64")?,
            },
            "decode-failure" => XdrAssertion::DecodeFailure {
                value_base64: base64_field("value_base64")?,
            },
            "roundtrip" => XdrAssertion::Roundtrip {
                value_base64: base64_field("value_base64")?,
            },
            "encode-equals" => XdrAssertion::EncodeEquals {
                value_base64: base64_field("value_base64")?,
                expected_base64: base64_field("expected_base64")?,
            },
            "decode-json-equals" => {
                let text = string_field("expected_json")?;
                let expected_json = serde_json::from_str(&text).map_err(|e| {
                    invalid(format!(
                        "\"expected_json\" is not valid JSON: {e} (counted from the start of the expected_json text)"
                    ))
                })?;
                XdrAssertion::DecodeJsonEquals {
                    value_base64: base64_field("value_base64")?,
                    expected_json,
                }
            }
            other => {
                return Err(invalid(format!(
                    "unsupported assertion kind {other:?}: expected one of \"decode-success\", \
                     \"decode-failure\", \"roundtrip\", \"encode-equals\", \"decode-json-equals\""
                )))
            }
        };

        Ok(XdrFixture {
            metadata: loaded.metadata.clone(),
            type_name,
            assertion,
        })
    }
}

/// Runs a single [`XdrFixture`] and produces its [`CompatibilityResult`].
pub trait XdrRunner {
    fn run(
        &self,
        fixture: &XdrFixture,
        context: &ExecutionContext,
    ) -> Result<CompatibilityResult, CanaryError>;
}

/// The runner used in production: decodes/encodes with `stellar-xdr`.
#[derive(Debug, Default, Clone, Copy)]
pub struct DefaultXdrRunner;

impl XdrRunner for DefaultXdrRunner {
    fn run(
        &self,
        fixture: &XdrFixture,
        _context: &ExecutionContext,
    ) -> Result<CompatibilityResult, CanaryError> {
        let start = Instant::now();
        let (status, summary, details) = evaluate(fixture);
        let duration_ms = u64::try_from(start.elapsed().as_millis()).unwrap_or(u64::MAX);

        Ok(CompatibilityResult {
            test_id: fixture.metadata.id.clone(),
            protocol: fixture.metadata.protocol,
            surface: Surface::Xdr,
            status,
            summary,
            details,
            duration_ms,
            fixture_id: Some(fixture.metadata.id.clone()),
            source: canary_core::ResultSource::Live,
        })
    }
}

fn evaluate(fixture: &XdrFixture) -> (canary_core::Status, String, Option<String>) {
    use canary_core::Status;

    match &fixture.assertion {
        XdrAssertion::DecodeSuccess { value_base64 } => {
            match decode_with_offset(fixture.type_name, value_base64) {
                Ok(_) => (
                    Status::Pass,
                    format!("decoded {} successfully", fixture.type_name),
                    None,
                ),
                Err(e) => (
                    Status::Fail,
                    format!("failed to decode {}", fixture.type_name),
                    Some(e.to_string()),
                ),
            }
        }
        XdrAssertion::DecodeFailure { value_base64 } => {
            match decode_with_offset(fixture.type_name, value_base64) {
                Ok(_) => (
                    Status::Fail,
                    format!(
                        "expected decoding {} to fail, but it succeeded",
                        fixture.type_name
                    ),
                    None,
                ),
                Err(e) => (
                    Status::Pass,
                    format!("{} was correctly rejected", fixture.type_name),
                    Some(e.to_string()),
                ),
            }
        }
        XdrAssertion::Roundtrip { value_base64 } => {
            match decode_with_offset(fixture.type_name, value_base64) {
                Err(e) => (
                    Status::Fail,
                    format!("failed to decode {} for roundtrip", fixture.type_name),
                    Some(e.to_string()),
                ),
                Ok(decoded) => match encode(&decoded) {
                    Err(e) => (
                        Status::Error,
                        "failed to re-encode a successfully decoded value".to_string(),
                        Some(e.to_string()),
                    ),
                    Ok(re_encoded) if &re_encoded == value_base64 => (
                        Status::Pass,
                        format!("{} round-tripped byte-for-byte", fixture.type_name),
                        None,
                    ),
                    Ok(re_encoded) => (
                        Status::Fail,
                        format!("{} did not round-trip byte-for-byte", fixture.type_name),
                        Some(format!("input:  {value_base64}\noutput: {re_encoded}")),
                    ),
                },
            }
        }
        XdrAssertion::EncodeEquals {
            value_base64,
            expected_base64,
        } => match decode_with_offset(fixture.type_name, value_base64) {
            Err(e) => (
                Status::Fail,
                format!("failed to decode {} input", fixture.type_name),
                Some(e.to_string()),
            ),
            Ok(decoded) => match encode(&decoded) {
                Err(e) => (
                    Status::Error,
                    "failed to re-encode a successfully decoded value".to_string(),
                    Some(e.to_string()),
                ),
                Ok(actual) if &actual == expected_base64 => (
                    Status::Pass,
                    format!("{} encoded to the expected bytes", fixture.type_name),
                    None,
                ),
                Ok(actual) => (
                    Status::Fail,
                    format!("{} did not encode to the expected bytes", fixture.type_name),
                    Some(format!("expected: {expected_base64}\nactual:   {actual}")),
                ),
            },
        },
        XdrAssertion::DecodeJsonEquals {
            value_base64,
            expected_json,
        } => match decode_with_offset(fixture.type_name, value_base64) {
            Err(e) => (
                Status::Fail,
                format!("failed to decode {}", fixture.type_name),
                Some(e.to_string()),
            ),
            Ok(decoded) => match decoded.to_json() {
                // The value decoded, so this is a tool problem, not evidence
                // about the value.
                Err(e) => (
                    Status::Error,
                    format!("failed to convert decoded {} to JSON", fixture.type_name),
                    Some(e.to_string()),
                ),
                Ok(actual) => {
                    let differences = compare_json(expected_json, &actual);
                    if differences.is_empty() {
                        (
                            Status::Pass,
                            format!("decoded {} matched the expected JSON", fixture.type_name),
                            None,
                        )
                    } else {
                        (
                            Status::Fail,
                            format!(
                                "decoded {} did not match the expected JSON ({} difference(s))",
                                fixture.type_name,
                                differences.len()
                            ),
                            Some(format_differences(&differences)),
                        )
                    }
                }
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canary_core::{
        CacheStore, GitContext, NetworkContext, NetworkName, ProjectContext, ProjectType,
        ProtocolVersion, RunOptions,
    };
    use stellar_xdr::{
        ContractExecutable, Hash, LedgerCloseMeta, LedgerEntry, LedgerHeader, Limits, ScVal,
        StellarValue, TransactionEnvelope, WriteXdr,
    };

    fn valid_stellar_value_base64() -> String {
        StellarValue::default()
            .to_xdr_base64(Limits::none())
            .unwrap()
    }

    fn loaded_fixture(id: &str, body_toml: &str) -> LoadedFixture {
        canary_fixtures::parse_fixture_str(
            &format!(
                "id = \"{id}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"cap-83\"\ndescription = \"test\"\n{body_toml}"
            ),
            std::path::Path::new("test.toml"),
        )
        .unwrap()
    }

    fn context() -> ExecutionContext {
        ExecutionContext {
            protocol: ProtocolVersion(28),
            project: ProjectContext {
                root: ".".into(),
                name: "test".into(),
                project_type: ProjectType::Unknown,
                capabilities: vec![],
            },
            network: NetworkContext {
                name: NetworkName::Testnet,
                rpc_url: "https://example.invalid".into(),
                passphrase: "Test SDF Network ; September 2015".into(),
                observed_protocol: None,
            },
            fixtures: canary_core::FixtureStore::default(),
            git: GitContext::default(),
            cache: CacheStore::new(std::env::temp_dir().join("canary-xdr-runner-tests-cache")),
            options: RunOptions::default(),
        }
    }

    #[test]
    fn decode_success_fixture_passes_on_valid_input() {
        let body = format!(
            "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"{}\"\n",
            valid_stellar_value_base64()
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-1", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
    }

    #[test]
    fn decode_success_fixture_passes_on_valid_contract_executable() {
        let base64 = ContractExecutable::Wasm(Hash([7; 32]))
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"ContractExecutable\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-contract-exec", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::ContractExecutable);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded ContractExecutable successfully");
    }

    #[test]
    fn decode_success_fixture_passes_on_valid_scval() {
        let base64 = ScVal::U32(42).to_xdr_base64(Limits::none()).unwrap();
        let body =
            format!("type = \"ScVal\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n");
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-scval", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::ScVal);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded ScVal successfully");
    }

    #[test]
    fn decode_success_fixture_fails_on_valid_base64_that_is_not_xdr() {
        // `AAAA` is canonical base64, but the three bytes it decodes to are
        // not a valid StellarValue, so the fixture parses and the assertion
        // fails at run time rather than at load time.
        let body = "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"AAAA\"\n";
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-2", body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Fail);
    }

    #[test]
    fn decode_failure_fixture_passes_when_input_is_correctly_rejected() {
        let body = "type = \"StellarValue\"\nkind = \"decode-failure\"\nvalue_base64 = \"AAAA\"\n";
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-3", body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
    }

    #[test]
    fn rejects_a_payload_that_is_not_base64() {
        let body =
            "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"not base64!\"\n";
        let err = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-bad-b64", body)).unwrap_err();
        match err {
            XdrError::InvalidFixtureBody { reason, .. } => {
                assert!(reason.contains("value_base64"), "{reason}");
                assert!(reason.contains("not valid base64"), "{reason}");
            }
        }
    }

    #[test]
    fn rejects_a_non_canonical_base64_payload() {
        let body = "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"AAA\"\n";
        let err =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-bad-b64-pad", body)).unwrap_err();
        match err {
            XdrError::InvalidFixtureBody { reason, .. } => {
                assert!(reason.contains("value_base64"), "{reason}");
                assert!(reason.contains("base64"), "{reason}");
            }
        }
    }

    #[test]
    fn decode_failure_fixture_fails_when_input_unexpectedly_decodes() {
        let body = format!(
            "type = \"StellarValue\"\nkind = \"decode-failure\"\nvalue_base64 = \"{}\"\n",
            valid_stellar_value_base64()
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-4", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Fail);
    }

    #[test]
    fn roundtrip_fixture_passes_for_canonical_input() {
        let body = format!(
            "type = \"StellarValue\"\nkind = \"roundtrip\"\nvalue_base64 = \"{}\"\n",
            valid_stellar_value_base64()
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-5", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
    }

    #[test]
    fn encode_equals_fixture_passes_when_output_matches_expectation() {
        let base64 = valid_stellar_value_base64();
        let body = format!(
            "type = \"StellarValue\"\nkind = \"encode-equals\"\nvalue_base64 = \"{base64}\"\nexpected_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-6", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
    }

    #[test]
    fn encode_equals_fixture_fails_when_output_does_not_match_expectation() {
        let base64 = valid_stellar_value_base64();
        let body = format!(
            "type = \"StellarValue\"\nkind = \"encode-equals\"\nvalue_base64 = \"{base64}\"\nexpected_base64 = \"AAAA\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-7", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Fail);
    }

    #[test]
    fn rejects_a_malformed_expected_base64_at_parse_time() {
        let base64 = valid_stellar_value_base64();
        let body = format!(
            "type = \"StellarValue\"\nkind = \"encode-equals\"\nvalue_base64 = \"{base64}\"\nexpected_base64 = \"not valid base64!!!\"\n"
        );
        let err = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-10", &body)).unwrap_err();
        match err {
            XdrError::InvalidFixtureBody { reason, .. } => {
                assert!(reason.contains("expected_base64"), "{reason}");
                assert!(reason.contains("not valid base64"), "{reason}");
            }
        }
    }

    #[test]
    fn rejects_a_fixture_body_missing_the_type_field() {
        let body = "kind = \"decode-success\"\nvalue_base64 = \"AAAA\"\n";
        let err = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-8", body)).unwrap_err();
        assert!(matches!(err, XdrError::InvalidFixtureBody { .. }));
    }

    #[test]
    fn rejects_an_unsupported_assertion_kind() {
        let body = "type = \"StellarValue\"\nkind = \"not-a-kind\"\nvalue_base64 = \"AAAA\"\n";
        let err = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-9", body)).unwrap_err();
        assert!(matches!(err, XdrError::InvalidFixtureBody { .. }));
    }

    /// `Transaction` is a real XDR type name — just not one of the ones this
    /// tool supports. The rejection must surface through fixture parsing
    /// with `XdrTypeName::from_str`'s supported-types list intact, so a
    /// fixture author can self-correct from the error alone.
    #[test]
    fn rejects_a_well_formed_but_unsupported_xdr_type_name_and_lists_the_supported_ones() {
        let body = "type = \"Transaction\"\nkind = \"decode-success\"\nvalue_base64 = \"AAAA\"\n";
        let err = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-10", body)).unwrap_err();
        match err {
            XdrError::InvalidFixtureBody { reason, .. } => {
                assert!(reason.contains("Transaction"), "reason: {reason}");
                for supported in [
                    "StellarValue",
                    "ContractExecutable",
                    "ScVal",
                    "TransactionEnvelope",
                    "LedgerEntry",
                    "LedgerKey",
                    "LedgerHeader",
                    "LedgerCloseMeta",
                    "ConfigSettingEntry",
                    "TtlEntry",
                    "AccountEntry",
                    "TrustLineEntry",
                    "OfferEntry",
                    "DataEntry",
                    "ClaimableBalanceEntry",
                    "LiquidityPoolEntry",
                    "Asset",
                    "MuxedAccount",
                    "SignerKey",
                ] {
                    assert!(
                        reason.contains(supported),
                        "reason must list supported type {supported:?}: {reason}"
                    );
                }
            }
        }
    }

    #[test]
    fn roundtrip_fixture_passes_for_a_transaction_envelope() {
        let base64 = TransactionEnvelope::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"TransactionEnvelope\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-envelope-1", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::TransactionEnvelope);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(
            result.summary,
            "TransactionEnvelope round-tripped byte-for-byte"
        );
    }

    #[test]
    fn decode_success_fixture_passes_for_a_transaction_envelope() {
        let base64 = TransactionEnvelope::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"TransactionEnvelope\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-envelope-2", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded TransactionEnvelope successfully");
    }

    #[test]
    fn roundtrip_fixture_passes_for_a_ledger_entry() {
        let base64 = LedgerEntry::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body =
            format!("type = \"LedgerEntry\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n");
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-ledger-1", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::LedgerEntry);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "LedgerEntry round-tripped byte-for-byte");
    }

    #[test]
    fn decode_success_fixture_passes_for_a_ledger_entry() {
        let base64 = LedgerEntry::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"LedgerEntry\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p28-xdr-ledger-2", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded LedgerEntry successfully");
    }

    #[test]
    fn roundtrip_fixture_passes_for_a_ledger_header() {
        let base64 = LedgerHeader::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body =
            format!("type = \"LedgerHeader\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n");
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-header-1", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::LedgerHeader);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "LedgerHeader round-tripped byte-for-byte");
    }

    #[test]
    fn decode_success_fixture_passes_for_a_ledger_header() {
        let base64 = LedgerHeader::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"LedgerHeader\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-header-2", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded LedgerHeader successfully");
    }

    #[test]
    fn roundtrip_fixture_passes_for_a_ledger_close_meta() {
        let base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"roundtrip\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-meta-1", &body)).unwrap();
        assert_eq!(fixture.type_name, XdrTypeName::LedgerCloseMeta);
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(
            result.summary,
            "LedgerCloseMeta round-tripped byte-for-byte"
        );
    }

    #[test]
    fn decode_success_fixture_passes_for_a_ledger_close_meta() {
        let base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"decode-success\"\nvalue_base64 = \"{base64}\"\n"
        );
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-meta-2", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "decoded LedgerCloseMeta successfully");
    }

    #[test]
    fn decode_failure_fixture_passes_for_a_ledger_close_meta() {
        // "AAAA" is valid base64 that represents malformed/truncated XDR for a LedgerCloseMeta.
        let body =
            "type = \"LedgerCloseMeta\"\nkind = \"decode-failure\"\nvalue_base64 = \"AAAA\"\n";
        let fixture = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-meta-fail", body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(result.summary, "LedgerCloseMeta was correctly rejected");
    }

    #[test]
    fn encode_equals_fixture_passes_for_a_ledger_close_meta() {
        let base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"encode-equals\"\nvalue_base64 = \"{base64}\"\nexpected_base64 = \"{base64}\"\n"
        );
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p30-xdr-meta-encode-eq", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Pass);
        assert_eq!(
            result.summary,
            "LedgerCloseMeta encoded to the expected bytes"
        );
    }

    #[test]
    fn roundtrip_fixture_fails_on_valid_base64_that_is_not_xdr() {
        let body = "type = \"StellarValue\"\nkind = \"roundtrip\"\nvalue_base64 = \"AAAA\"\n";
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-roundtrip-garbage", body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Fail);
        assert_eq!(
            result.summary,
            "failed to decode StellarValue for roundtrip"
        );
    }

    #[test]
    fn encode_equals_fixture_fails_on_valid_base64_that_is_not_xdr() {
        let body = "type = \"StellarValue\"\nkind = \"encode-equals\"\nvalue_base64 = \"AAAA\"\nexpected_base64 = \"AAAA\"\n";
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-encode-equals-garbage", body))
                .unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();
        assert_eq!(result.status, canary_core::Status::Fail);
        assert_eq!(result.summary, "failed to decode StellarValue input");
    }

    #[test]
    fn test_roundtrip_fixture_fails_for_non_canonical_input() {
        // A non-canonical boolean in ScVal: ScVal::B(true) encoded with non-canonical 2 instead of 1.
        let input_base64 = "AAAAAAAAAAI=";
        let expected_output = "AAAAAAAAAAA=";

        let body =
            format!("type = \"ScVal\"\nkind = \"roundtrip\"\nvalue_base64 = \"{input_base64}\"\n");
        let fixture =
            XdrFixture::from_loaded(&loaded_fixture("p28-xdr-roundtrip-fail", &body)).unwrap();
        let result = DefaultXdrRunner.run(&fixture, &context()).unwrap();

        assert_eq!(result.status, canary_core::Status::Fail);
        let details = result.details.expect("details should be present");
        assert!(details.contains(input_base64));
        assert!(details.contains(expected_output));
    }

    fn wrap_base64(base64: &str, width: usize) -> String {
        base64
            .as_bytes()
            .chunks(width)
            .map(|chunk| std::str::from_utf8(chunk).unwrap())
            .collect::<Vec<_>>()
            .join("\n  ")
    }

    #[test]
    fn multiline_base64_ledger_close_meta_fixtures_pass_validation_and_run() {
        let base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let multiline = wrap_base64(&base64, 16);

        let decode_body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"decode-success\"\nvalue_base64 = '''\n  {multiline}\n'''\n"
        );
        let decode_fixture = XdrFixture::from_loaded(&loaded_fixture(
            "p30-xdr-meta-multiline-decode",
            &decode_body,
        ))
        .unwrap();
        let decode_result = DefaultXdrRunner.run(&decode_fixture, &context()).unwrap();
        assert_eq!(decode_result.status, canary_core::Status::Pass);

        let roundtrip_body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"roundtrip\"\nvalue_base64 = '''\n  {multiline}\r\n'''\n"
        );
        let roundtrip_fixture = XdrFixture::from_loaded(&loaded_fixture(
            "p30-xdr-meta-multiline-roundtrip",
            &roundtrip_body,
        ))
        .unwrap();
        let roundtrip_result = DefaultXdrRunner
            .run(&roundtrip_fixture, &context())
            .unwrap();
        assert_eq!(
            roundtrip_result.status,
            canary_core::Status::Pass,
            "{:?}",
            roundtrip_result.details
        );

        let encode_equals_body = format!(
            "type = \"LedgerCloseMeta\"\nkind = \"encode-equals\"\nvalue_base64 = '''\n  {multiline}\n'''\nexpected_base64 = '''\n  {multiline}\n'''\n"
        );
        let encode_equals_fixture = XdrFixture::from_loaded(&loaded_fixture(
            "p30-xdr-meta-multiline-encode-eq",
            &encode_equals_body,
        ))
        .unwrap();
        let encode_equals_result = DefaultXdrRunner
            .run(&encode_equals_fixture, &context())
            .unwrap();
        assert_eq!(
            encode_equals_result.status,
            canary_core::Status::Pass,
            "{:?}",
            encode_equals_result.details
        );
    }

    #[test]
    fn multiline_base64_still_rejects_non_canonical_trailing_bits_and_bad_padding() {
        // `AB==` has non-zero unused trailing bits (canonical encoding of [0] is `AA==`).
        for invalid_b64 in ["  AB==\n", "AA\nA", "AA==\nAAAA"] {
            let body = format!(
                "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = '''\n{invalid_b64}'''\n"
            );
            let err = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-multiline-invalid", &body))
                .unwrap_err();
            assert!(
                matches!(err, XdrError::InvalidFixtureBody { .. }),
                "{invalid_b64:?} must be rejected: {err}"
            );
        }

        // Non-ASCII whitespace (NBSP) is not accepted by base64 normalization.
        let body =
            "type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"AA\u{00A0}==\"\n";
        let err = XdrFixture::from_loaded(&loaded_fixture("p30-xdr-nbsp", body)).unwrap_err();
        assert!(matches!(err, XdrError::InvalidFixtureBody { .. }));
    }
}
