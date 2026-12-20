//! Parsing a single fixture file's common metadata.
//!
//! A fixture file is TOML with a fixed set of metadata keys (mirroring
//! [`canary_core::FixtureMetadata`]) plus an arbitrary surface-specific
//! remainder (e.g. `[input]` / `[expect]` tables) that this crate does not
//! interpret — that is the job of the surface crate that consumes the
//! fixture (`canary-xdr`, `canary-rpc`, `canary-soroban`).

use std::path::{Path, PathBuf};

use serde::Deserialize;

use canary_core::{Capability, FixtureMetadata, ProtocolVersion, Surface};

use crate::loader::FixtureError;

#[derive(Debug, Deserialize)]
struct RawFixtureFile {
    id: String,
    protocol: u32,
    surface: Surface,
    category: String,
    description: String,
    #[serde(default)]
    source_reference: Option<String>,
    #[serde(default)]
    required_capabilities: Vec<Capability>,
    #[serde(default)]
    input_file: Option<String>,
    #[serde(default)]
    expected_file: Option<String>,
    /// The CF-04 verification evidence table. Declared here so it is
    /// lifted out of the surface-specific `body`: a surface runner never
    /// sees it (and so never rejects it as an unknown body key).
    #[serde(default)]
    verification: Option<toml::Value>,
    #[serde(flatten)]
    body: toml::Value,
}

/// A fixture file, parsed and resolved relative to its own directory.
#[derive(Debug, Clone)]
pub struct LoadedFixture {
    pub metadata: FixtureMetadata,
    /// The fixture file's own path, for error messages.
    pub source_path: PathBuf,
    /// Resolved, not-yet-checked path to an externally referenced input
    /// file, if `input_file` was set.
    pub input_file: Option<PathBuf>,
    /// Resolved, not-yet-checked path to an externally referenced expected
    /// output file, if `expected_file` was set.
    pub expected_file: Option<PathBuf>,
    /// Everything in the fixture file other than the common metadata keys,
    /// for the surface-specific runner to interpret.
    pub body: toml::Value,
    /// The fixture's CF-04 verification evidence record, if it has one.
    /// A fixture without a record is unverified, which is the unknown
    /// state.
    pub verification: Option<crate::verification::VerificationRecord>,
}

/// Parses one fixture file at `path`.
pub fn parse_fixture_file(path: &Path) -> Result<LoadedFixture, FixtureError> {
    let raw_text = std::fs::read_to_string(path).map_err(|source| FixtureError::Read {
        path: path.to_path_buf(),
        source,
    })?;
    parse_fixture_str(&raw_text, path)
}

/// Checks that every key of a fixture body table is one the surface reads.
///
/// Surface bodies are carried as raw TOML, so without this a misspelled key
/// (`[[asert]]` for `[[assert]]`, `expected_base64x`) is dropped silently and
/// the fixture can pass while checking nothing. Returns a message naming the
/// unknown keys and the accepted ones.
pub fn unknown_body_keys(table: &toml::value::Table, allowed: &[&str]) -> Option<String> {
    let mut unknown: Vec<&str> = table
        .keys()
        .map(String::as_str)
        .filter(|key| !allowed.contains(key))
        .collect();
    if unknown.is_empty() {
        return None;
    }
    unknown.sort_unstable();
    let mut accepted = allowed.to_vec();
    accepted.sort_unstable();
    Some(format!(
        "unknown key(s) {}; this surface accepts {}",
        unknown
            .iter()
            .map(|k| format!("{k:?}"))
            .collect::<Vec<_>>()
            .join(", "),
        accepted
            .iter()
            .map(|k| format!("{k:?}"))
            .collect::<Vec<_>>()
            .join(", ")
    ))
}

/// Digest of everything that defines a fixture's behavior: its file and the
/// payload files it references.
///
/// Raw bytes are hashed with no newline or encoding normalization, so any
/// edit changes the digest. A referenced payload that is missing, unreadable
/// or a symbolic link is hashed as "unavailable", which differs from an empty
/// file; validation reports the underlying problem separately. Paths are not
/// part of the digest, so it is the same in any checkout location.
pub fn content_digest(
    fixture_bytes: &[u8],
    input_file: Option<&Path>,
    expected_file: Option<&Path>,
) -> String {
    let input = payload_part(input_file);
    let expected = payload_part(expected_file);
    canary_core::sha256_hex(&[b"canary-fixture/1", fixture_bytes, &input, &expected])
}

/// Frames one optional payload: `0` absent, `1` unavailable, `2` + bytes.
fn payload_part(path: Option<&Path>) -> Vec<u8> {
    let Some(path) = path else {
        return vec![0];
    };
    let is_plain_file = std::fs::symlink_metadata(path)
        .map(|meta| meta.file_type().is_file())
        .unwrap_or(false);
    match is_plain_file.then(|| std::fs::read(path).ok()).flatten() {
        Some(bytes) => {
            let mut part = vec![2];
            part.extend(bytes);
            part
        }
        None => vec![1],
    }
}

/// Checks that `reference` is a plain relative path and joins it to `dir`.
///
/// The rules are lexical, so they behave the same on every platform and do
/// not depend on what exists on disk: a reference may not be empty, absolute,
/// rooted, drive-qualified, contain a backslash or NUL, or have an empty,
/// `.` or `..` segment. The accepted separator is `/`.
fn resolve_reference(
    source_path: &Path,
    dir: &Path,
    field: &'static str,
    reference: Option<String>,
) -> Result<Option<PathBuf>, FixtureError> {
    let Some(reference) = reference else {
        return Ok(None);
    };
    if let Some(reason) = unsafe_reference_reason(&reference) {
        return Err(FixtureError::UnsafeReference {
            source_path: source_path.to_path_buf(),
            field,
            reference,
            reason,
        });
    }
    Ok(Some(
        reference
            .split('/')
            .fold(dir.to_path_buf(), |p, seg| p.join(seg)),
    ))
}

fn unsafe_reference_reason(reference: &str) -> Option<&'static str> {
    if reference.is_empty() {
        return Some("the path is empty");
    }
    if reference.contains('\0') {
        return Some("the path contains a NUL character");
    }
    if reference.contains('\\') {
        return Some("the path contains a backslash; use '/' as the separator");
    }
    if reference.starts_with('/') {
        return Some("the path is absolute");
    }
    let mut segments = reference.split('/');
    let first = segments.clone().next().unwrap_or("");
    let bytes = first.as_bytes();
    if bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':' {
        return Some("the path has a drive prefix");
    }
    for segment in segments.by_ref() {
        match segment {
            "" => return Some("the path has an empty segment"),
            "." => return Some("the path has a '.' segment"),
            ".." => return Some("the path escapes the fixture directory with '..'"),
            _ => {}
        }
    }
    None
}

/// Parses fixture TOML already in memory, as if it had come from `path`
/// (used to resolve `input_file`/`expected_file` and for error messages).
///
/// This is split out from [`parse_fixture_file`] so surface-runner crates
/// can build a [`LoadedFixture`] in tests without touching the filesystem.
pub fn parse_fixture_str(raw_text: &str, path: &Path) -> Result<LoadedFixture, FixtureError> {
    // A leading UTF-8 BOM is an encoding marker, not part of the TOML text.
    // The raw bytes still go into `content_digest` unchanged.
    let parsable = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let raw: RawFixtureFile = toml::from_str(parsable).map_err(|source| FixtureError::Parse {
        path: path.to_path_buf(),
        source: Box::new(source),
    })?;

    // An empty or whitespace-only id cannot be told apart from another one in
    // reports and caches, so it is refused instead of becoming a fixture.
    if raw.id.trim().is_empty() {
        return Err(FixtureError::EmptyId {
            path: path.to_path_buf(),
        });
    }
    if raw.category.trim().is_empty() {
        return Err(FixtureError::EmptyCategory {
            path: path.to_path_buf(),
        });
    }
    if raw.description.trim().is_empty() {
        return Err(FixtureError::EmptyDescription {
            path: path.to_path_buf(),
        });
    }

    let dir = path.parent().unwrap_or_else(|| Path::new("."));

    let input_file = resolve_reference(path, dir, "input_file", raw.input_file)?;
    let expected_file = resolve_reference(path, dir, "expected_file", raw.expected_file)?;
    let content_digest = content_digest(
        raw_text.as_bytes(),
        input_file.as_deref(),
        expected_file.as_deref(),
    );
    let verification = match raw.verification {
        None => None,
        Some(table) => Some(parse_verification(table, &raw.id, path)?),
    };

    Ok(LoadedFixture {
        metadata: FixtureMetadata {
            id: raw.id,
            protocol: ProtocolVersion(raw.protocol),
            surface: raw.surface,
            category: raw.category,
            description: raw.description,
            source_reference: raw.source_reference,
            required_capabilities: raw.required_capabilities,
            content_digest,
        },
        source_path: path.to_path_buf(),
        input_file,
        expected_file,
        body: raw.body,
        verification,
    })
}

/// Parses the optional `[verification]` table into a CF-04 record.
///
/// The table is read strictly — an unknown key, a missing required key or
/// a value that breaks a CF-04 section 3 rule is an invalid fixture
/// (exit 4), never a silently dropped verification claim.
fn parse_verification(
    table: toml::Value,
    fixture_id: &str,
    source_path: &Path,
) -> Result<crate::verification::VerificationRecord, FixtureError> {
    let invalid = |reason: String| FixtureError::InvalidVerification {
        source_path: source_path.to_path_buf(),
        reason,
    };
    let record: crate::verification::VerificationRecord = table
        .try_into()
        .map_err(|err: toml::de::Error| invalid(err.to_string()))?;
    record
        .check(fixture_id)
        .map_err(|reason| invalid(reason.to_string()))?;
    Ok(record)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(dir: &Path, name: &str, contents: &str) -> PathBuf {
        let path = dir.join(name);
        std::fs::write(&path, contents).unwrap();
        path
    }

    #[test]
    fn parses_common_metadata_and_keeps_the_remainder_as_body() {
        let dir = crate::test_support::temp_dir("manifest-parse");
        let path = write(
            &dir.path,
            "fixture.toml",
            r#"
            id = "p28-xdr-cap83-001"
            protocol = 28
            surface = "xdr"
            category = "cap-83"
            description = "StellarValue roundtrip"
            source_reference = "CAP-0083"

            [input]
            kind = "roundtrip"
            value_base64 = "AAAAAA=="
            "#,
        );

        let loaded = parse_fixture_file(&path).expect("parses");
        assert_eq!(loaded.metadata.id, "p28-xdr-cap83-001");
        assert_eq!(loaded.metadata.protocol, ProtocolVersion(28));
        assert_eq!(loaded.metadata.surface, Surface::Xdr);
        assert_eq!(
            loaded.metadata.source_reference.as_deref(),
            Some("CAP-0083")
        );
        assert!(loaded.body.get("input").is_some());
    }

    #[test]
    fn resolves_referenced_files_relative_to_the_fixture_directory() {
        let dir = crate::test_support::temp_dir("manifest-refs");
        let path = write(
            &dir.path,
            "fixture.toml",
            r#"
            id = "p28-xdr-cap83-002"
            protocol = 28
            surface = "xdr"
            category = "cap-83"
            description = "large payload"
            input_file = "input.xdr.b64"
            expected_file = "expected.xdr.b64"
            "#,
        );
        let loaded = parse_fixture_file(&path).expect("parses");
        assert_eq!(loaded.input_file, Some(dir.path.join("input.xdr.b64")));
        assert_eq!(
            loaded.expected_file,
            Some(dir.path.join("expected.xdr.b64"))
        );
    }

    /// A minimal valid fixture whose `id` line is `id_line` verbatim.
    fn fixture_text_with_id_line(id_line: &str) -> String {
        format!(
            "{id_line}\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"cap-83\"\ndescription = \"id handling\"\n"
        )
    }

    #[test]
    fn rejects_an_empty_fixture_id() {
        let text = fixture_text_with_id_line(r#"id = """#);
        let err = parse_fixture_str(&text, Path::new("empty-id.toml")).unwrap_err();
        assert!(
            matches!(&err, FixtureError::EmptyId { path } if path == Path::new("empty-id.toml")),
            "expected EmptyId naming the file, got: {err:?}"
        );
    }

    #[test]
    fn rejects_a_whitespace_only_fixture_id() {
        for id_line in [
            r#"id = "   ""#,
            r#"id = " ""#,
            r#"id = "\t""#,
            r#"id = "\n""#,
            r#"id = " \t \n ""#,
        ] {
            let text = fixture_text_with_id_line(id_line);
            let err = parse_fixture_str(&text, Path::new("blank-id.toml")).unwrap_err();
            assert!(
                matches!(err, FixtureError::EmptyId { .. }),
                "{id_line} should be rejected as an empty id, got: {err:?}"
            );
        }
    }

    #[test]
    fn the_empty_id_message_names_the_file_and_the_rule() {
        let text = fixture_text_with_id_line(r#"id = "  ""#);
        let err = parse_fixture_str(&text, Path::new("packs/blank.toml")).unwrap_err();
        let message = err.to_string();
        assert!(message.contains("packs/blank.toml"), "{message}");
        assert!(message.contains("empty id"), "{message}");
    }

    #[test]
    fn accepts_alphanumeric_and_hyphenated_fixture_ids() {
        for id in [
            "a",
            "p28-xdr-cap83-001",
            "P28-RPC-7",
            "fixture_1",
            "x-1-y-2",
        ] {
            let text = fixture_text_with_id_line(&format!("id = \"{id}\""));
            let loaded = parse_fixture_str(&text, Path::new("ok.toml"))
                .unwrap_or_else(|err| panic!("{id:?} should be accepted: {err:?}"));
            assert_eq!(loaded.metadata.id, id);
        }
    }

    #[test]
    fn an_id_with_surrounding_whitespace_is_kept_exactly_as_written() {
        // Only a blank id is refused; a non-blank id is not rewritten.
        let text = fixture_text_with_id_line(r#"id = " padded ""#);
        let loaded = parse_fixture_str(&text, Path::new("padded.toml")).expect("parses");
        assert_eq!(loaded.metadata.id, " padded ");
    }

    #[test]
    fn parses_a_fixture_with_a_utf8_bom() {
        let text = format!("\u{feff}{}", fixture_text_with_id_line(r#"id = "p28-bom""#));
        let loaded = parse_fixture_str(&text, Path::new("bom.toml")).expect("BOM is stripped");
        assert_eq!(loaded.metadata.id, "p28-bom");
    }

    #[test]
    fn parses_a_fixture_with_crlf_line_endings() {
        let text = fixture_text_with_id_line(r#"id = "p28-crlf""#).replace('\n', "\r\n");
        let loaded = parse_fixture_str(&text, Path::new("crlf.toml")).expect("CRLF parses");
        assert_eq!(loaded.metadata.id, "p28-crlf");
    }

    #[test]
    fn rejects_malformed_toml() {
        let dir = crate::test_support::temp_dir("manifest-malformed");
        let path = write(&dir.path, "fixture.toml", "not valid [[[ toml");
        let err = parse_fixture_file(&path).unwrap_err();
        assert!(matches!(err, FixtureError::Parse { .. }));
    }

    #[test]
    fn rejects_unsupported_surface_name() {
        let dir = crate::test_support::temp_dir("manifest-bad-surface");
        let path = write(
            &dir.path,
            "fixture.toml",
            r#"
            id = "bad"
            protocol = 28
            surface = "not-a-surface"
            category = "x"
            description = "x"
            "#,
        );
        let err = parse_fixture_file(&path).unwrap_err();
        assert!(matches!(err, FixtureError::Parse { .. }));
    }

    const VERIFICATION_TOML: &str = r#"
        [verification]
        verificationVersion = 1
        fixtureId = "p28-verify"
        method = "live-read-only"
        checkedAt = "2026-09-28T07:20:00Z"
        outcome = "matched"

        [verification.network]
        name = "testnet"
        passphrase = "Test SDF Network ; September 2015"
        observedProtocol = 28
        "#;

    fn verified_fixture(extra: &str) -> String {
        format!(
            "id = \"p28-verify\"\nprotocol = 28\nsurface = \"rpc\"\ncategory = \"test\"\ndescription = \"test\"\nmethod = \"get-network\"\n{VERIFICATION_TOML}\n{extra}\n"
        )
    }

    #[test]
    fn parses_a_verification_table_into_a_record() {
        let dir = crate::test_support::temp_dir("manifest-verification");
        let path = write(&dir.path, "fixture.toml", &verified_fixture(""));

        let loaded = parse_fixture_file(&path).expect("parses");
        let record = loaded.verification.expect("a verification record");
        assert_eq!(
            record.method,
            crate::verification::VerificationMethod::LiveReadOnly
        );
        assert_eq!(
            record.outcome,
            crate::verification::VerificationOutcome::Matched
        );
        assert_eq!(record.checked_at, "2026-09-28T07:20:00Z");
        assert_eq!(record.fixture_id, "p28-verify");
        assert_eq!(
            record.network.as_ref().map(|n| n.observed_protocol),
            Some(28)
        );
    }

    #[test]
    fn the_verification_table_is_lifted_out_of_the_surface_body() {
        // A surface runner must never see `[verification]`: it would
        // reject it as an unknown body key.
        let dir = crate::test_support::temp_dir("manifest-verification-body");
        let path = write(&dir.path, "fixture.toml", &verified_fixture(""));
        let loaded = parse_fixture_file(&path).expect("parses");
        assert!(loaded
            .body
            .as_table()
            .unwrap()
            .get("verification")
            .is_none());
        assert!(loaded.body.get("method").is_some());
    }

    #[test]
    fn a_fixture_without_a_verification_table_is_unverified() {
        let dir = crate::test_support::temp_dir("manifest-verification-none");
        let path = write(
            &dir.path,
            "fixture.toml",
            "id = \"p28-plain\"\nprotocol = 28\nsurface = \"rpc\"\ncategory = \"test\"\ndescription = \"test\"\nmethod = \"get-network\"\n",
        );
        let loaded = parse_fixture_file(&path).expect("parses");
        assert!(loaded.verification.is_none());
    }

    #[test]
    fn a_verification_table_for_another_fixture_id_is_rejected() {
        let dir = crate::test_support::temp_dir("manifest-verification-mismatch");
        let body = verified_fixture("").replace("p28-verify\"\nprotocol", "p28-other\"\nprotocol");
        let path = write(&dir.path, "fixture.toml", &body);
        let err = parse_fixture_file(&path).unwrap_err();
        assert!(matches!(err, FixtureError::InvalidVerification { .. }));
        assert!(
            err.to_string().contains("fixtureId does not match"),
            "{err}"
        );
    }

    #[test]
    fn a_live_verification_record_without_a_network_is_rejected() {
        let dir = crate::test_support::temp_dir("manifest-verification-live");
        let body = verified_fixture("").replace(
            "name = \"testnet\"\npassphrase",
            "name = \"testnetx\"\npassphrase",
        );
        // Drop the whole network table instead of renaming it.
        let body = &body[..body.find("[verification.network]").unwrap()];
        let path = write(&dir.path, "fixture.toml", body);
        let err = parse_fixture_file(&path).unwrap_err();
        assert!(err.to_string().contains("network is required"), "{err}");
    }

    #[test]
    fn an_unknown_key_in_the_verification_table_is_rejected() {
        let dir = crate::test_support::temp_dir("manifest-verification-unknown");
        let path = write(
            &dir.path,
            "fixture.toml",
            &verified_fixture("[verification]\nmethodx = \"typo\""),
        );
        // The second `[verification]` header re-opens the table, adding
        // the typo key to the one above.
        let err = parse_fixture_file(&path).unwrap_err();
        assert!(err.to_string().contains("verification"), "{err}");
    }

    const DIGEST_FIXTURE: &str = "id = \"p28-xdr-1\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"test\"\ndescription = \"test\"\ninput_file = \"in.bin\"\n";

    fn digest_of(dir: &Path, text: &str) -> String {
        parse_fixture_str(text, &dir.join("fixture.toml"))
            .unwrap()
            .metadata
            .content_digest
    }

    #[test]
    fn digest_changes_when_the_fixture_text_changes() {
        let dir = crate::test_support::temp_dir("digest-text");
        std::fs::write(dir.path.join("in.bin"), "payload").unwrap();
        let a = digest_of(&dir.path, DIGEST_FIXTURE);
        let b = digest_of(
            &dir.path,
            &DIGEST_FIXTURE.replace(
                "\"test\"\ndescription = \"test\"",
                "\"test\"\ndescription = \"edited\"",
            ),
        );
        assert_eq!(a.len(), 64);
        assert_ne!(a, b);
        assert_eq!(
            a,
            digest_of(&dir.path, DIGEST_FIXTURE),
            "stable for equal input"
        );
    }

    #[test]
    fn digest_changes_when_a_referenced_payload_changes() {
        let dir = crate::test_support::temp_dir("digest-payload");
        std::fs::write(dir.path.join("in.bin"), "payload one").unwrap();
        let before = digest_of(&dir.path, DIGEST_FIXTURE);
        std::fs::write(dir.path.join("in.bin"), "payload two").unwrap();
        assert_ne!(before, digest_of(&dir.path, DIGEST_FIXTURE));
    }

    #[test]
    fn digest_does_not_depend_on_where_the_fixture_lives() {
        let one = crate::test_support::temp_dir("digest-path-one");
        let two = crate::test_support::temp_dir("digest-path-two");
        for dir in [&one, &two] {
            std::fs::write(dir.path.join("in.bin"), "same bytes").unwrap();
        }
        assert_eq!(
            digest_of(&one.path, DIGEST_FIXTURE),
            digest_of(&two.path, DIGEST_FIXTURE)
        );
    }

    #[test]
    fn a_missing_payload_does_not_digest_like_an_empty_one() {
        let dir = crate::test_support::temp_dir("digest-missing");
        let missing = digest_of(&dir.path, DIGEST_FIXTURE);
        std::fs::write(dir.path.join("in.bin"), "").unwrap();
        assert_ne!(missing, digest_of(&dir.path, DIGEST_FIXTURE));
    }

    #[test]
    fn rejects_empty_or_whitespace_only_category_and_description() {
        for blank in ["", " ", "   "] {
            let text = format!(
                "id = \"p28-xdr-blank\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"{blank}\"\ndescription = \"d\"\n"
            );
            let err = parse_fixture_str(&text, Path::new("blank-category.toml")).unwrap_err();
            assert!(
                matches!(err, FixtureError::EmptyCategory { .. }),
                "category {blank:?} should be rejected, got: {err:?}"
            );
            assert!(err.to_string().contains("empty category"), "{err}");

            let text = format!(
                "id = \"p28-xdr-blank\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"c\"\ndescription = \"{blank}\"\n"
            );
            let err = parse_fixture_str(&text, Path::new("blank-description.toml")).unwrap_err();
            assert!(
                matches!(err, FixtureError::EmptyDescription { .. }),
                "description {blank:?} should be rejected, got: {err:?}"
            );
            assert!(err.to_string().contains("empty description"), "{err}");
        }
    }

    #[test]
    fn a_payload_in_the_wrong_slot_changes_the_digest() {
        // The same bytes as an input and as an expected file are different
        // fixtures.
        let dir = crate::test_support::temp_dir("digest-slot");
        std::fs::write(dir.path.join("in.bin"), "x").unwrap();
        let as_input = digest_of(&dir.path, DIGEST_FIXTURE);
        let as_expected = digest_of(
            &dir.path,
            &DIGEST_FIXTURE.replace("input_file", "expected_file"),
        );
        assert_ne!(as_input, as_expected);
    }
}
