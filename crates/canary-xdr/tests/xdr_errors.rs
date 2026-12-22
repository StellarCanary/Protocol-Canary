//! Decoder and encoder error paths (`[E-112]`).
//!
//! The decoder is the trust boundary for fixture payloads and for base64
//! XDR copied out of an RPC response, so every malformed input — not base64
//! at all, invalid padding, an empty string, a truncated buffer, a corrupt
//! discriminant, or a value followed by trailing bytes — must return the
//! typed [`XdrDecodeError`] rather than panicking or returning a partial
//! value.
//!
//! Encoder failures are covered from the other direction: `canary-xdr`
//! always encodes with `stellar_xdr::Limits::none()`, so a value produced by
//! the decoder can never fail to encode. The tests below assert that every
//! [`DecodedValue`] variant and both typed encoders are total and
//! deterministic, which is the encoder's error contract as this crate
//! exposes it.

use base64::engine::general_purpose::STANDARD;
use base64::Engine as _;

use canary_xdr::{
    decode, decode_ledger_close_meta, decode_ledger_entry, decode_ledger_header,
    decode_transaction_envelope, encode, encode_ledger_close_meta, encode_ledger_entry,
    encode_ledger_header, encode_transaction_envelope, DecodedValue, XdrDecodeError, XdrTypeName,
};
use stellar_xdr::{
    AccountEntry, Asset, ClaimableBalanceEntry, ConfigSettingEntry, ContractExecutable, DataEntry,
    Hash, LedgerCloseMeta, LedgerEntry, LedgerHeader, LedgerKey, Limits, LiquidityPoolEntry,
    MuxedAccount, OfferEntry, ReadXdr, ScVal, SignerKey, StellarValue, TransactionEnvelope,
    TrustLineEntry, TtlEntry, WriteXdr,
};

fn to_base64(bytes: &[u8]) -> String {
    STANDARD.encode(bytes)
}

fn from_base64(text: &str) -> Vec<u8> {
    STANDARD.decode(text).expect("test input is valid base64")
}

fn envelope_xdr() -> String {
    TransactionEnvelope::default()
        .to_xdr_base64(Limits::none())
        .expect("the default envelope encodes")
}

fn ledger_entry_xdr() -> String {
    LedgerEntry::default()
        .to_xdr_base64(Limits::none())
        .expect("the default ledger entry encodes")
}

fn ledger_header_xdr() -> String {
    LedgerHeader::default()
        .to_xdr_base64(Limits::none())
        .expect("the default ledger header encodes")
}

fn ledger_close_meta_xdr() -> String {
    LedgerCloseMeta::default()
        .to_xdr_base64(Limits::none())
        .expect("the default ledger close meta encodes")
}

/// A default `StellarValue`: a small XDR value whose bytes are easy to
/// truncate deterministically.
fn stellar_value_bytes() -> Vec<u8> {
    StellarValue::default()
        .to_xdr(Limits::none())
        .expect("the default StellarValue encodes")
}

fn sc_val_bytes() -> Vec<u8> {
    ScVal::Bool(true)
        .to_xdr(Limits::none())
        .expect("the ScVal encodes")
}

fn contract_executable_bytes() -> Vec<u8> {
    ContractExecutable::Wasm(Hash([2; 32]))
        .to_xdr(Limits::none())
        .expect("the ContractExecutable encodes")
}

/// `ScVal`, `StellarValue` and `ContractExecutable` are decoded through the
/// generic `decode` entry point, which surfaces `stellar_xdr::Error` rather
/// than the typed `XdrDecodeError`. Independently verify that `ReadXdr` stops
/// at the exact end of the valid payload when trailing bytes are present.
fn assert_cursor_stops_at_valid_end(type_name: XdrTypeName, valid: &[u8]) {
    let mut oversized = valid.to_vec();
    oversized.extend(std::iter::repeat_n(0u8, 4));

    let mut cursor = std::io::Cursor::new(oversized.as_slice());
    let mut limited = stellar_xdr::Limited::new(&mut cursor, Limits::none());
    let read = match type_name {
        XdrTypeName::ScVal => ScVal::read_xdr(&mut limited).map(|_| ()),
        XdrTypeName::StellarValue => StellarValue::read_xdr(&mut limited).map(|_| ()),
        XdrTypeName::ContractExecutable => ContractExecutable::read_xdr(&mut limited).map(|_| ()),
        other => panic!("no generic trailing-byte case for {other}"),
    };
    read.expect("the valid prefix must decode");
    assert_eq!(
        limited.inner.position(),
        valid.len() as u64,
        "trailing bytes must be reported at the end of the valid {type_name}"
    );
}

/// Asserts `err` is `InvalidXdr` for `expected_type_name` and returns the
/// offset it reports, checking the field and
/// [`XdrDecodeError::byte_offset`] agree.
fn assert_invalid_xdr(err: XdrDecodeError, expected_type_name: XdrTypeName) -> u64 {
    let byte_offset = err.byte_offset();
    match err {
        XdrDecodeError::InvalidXdr {
            type_name, offset, ..
        } => {
            assert_eq!(
                type_name, expected_type_name,
                "the error must name the type that was decoded"
            );
            assert_eq!(byte_offset, offset, "the offset is reported consistently");
            offset
        }
        XdrDecodeError::InvalidBase64(inner) => {
            panic!("expected InvalidXdr for {expected_type_name}, got InvalidBase64({inner})")
        }
    }
}

#[test]
fn every_supported_type_name_displays_and_parses_back() {
    for type_name in [
        XdrTypeName::StellarValue,
        XdrTypeName::ContractExecutable,
        XdrTypeName::ScVal,
        XdrTypeName::TransactionEnvelope,
        XdrTypeName::LedgerEntry,
        XdrTypeName::LedgerKey,
        XdrTypeName::LedgerHeader,
        XdrTypeName::LedgerCloseMeta,
        XdrTypeName::ConfigSettingEntry,
        XdrTypeName::TtlEntry,
        XdrTypeName::AccountEntry,
        XdrTypeName::TrustLineEntry,
        XdrTypeName::OfferEntry,
        XdrTypeName::DataEntry,
        XdrTypeName::ClaimableBalanceEntry,
        XdrTypeName::LiquidityPoolEntry,
        XdrTypeName::Asset,
        XdrTypeName::MuxedAccount,
        XdrTypeName::SignerKey,
    ] {
        let rendered = type_name.to_string();
        assert!(!rendered.is_empty());
        assert_eq!(rendered.parse::<XdrTypeName>(), Ok(type_name));
    }
}

#[test]
fn an_unknown_type_name_is_rejected_with_the_supported_list() {
    let err = "NotAType".parse::<XdrTypeName>().unwrap_err();
    assert!(err.contains("NotAType"), "{err}");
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
        assert!(err.contains(supported), "{err} should list {supported}");
    }
}

#[test]
fn non_base64_input_is_a_typed_error_with_no_byte_offset() {
    for input in [
        "not base64!",
        "AAAA AAAA!!",
        "@@@@@@@@",
        "AAAA\u{0}AAAA",
        // Standard alphabet only: URL-safe characters are not accepted.
        "AA-_AA==",
    ] {
        for err in [
            decode_transaction_envelope(input).unwrap_err(),
            decode_ledger_entry(input).unwrap_err(),
            decode_ledger_header(input).unwrap_err(),
            decode_ledger_close_meta(input).unwrap_err(),
        ] {
            assert!(
                matches!(err, XdrDecodeError::InvalidBase64(_)),
                "{input:?} must be InvalidBase64, got {err:?}"
            );
            // There are no decoded bytes, so there is no offset to report.
            assert_eq!(err.byte_offset(), 0);
            assert!(err.to_string().contains("not valid base64"), "{err}");
        }
    }
}

#[test]
fn invalid_base64_padding_is_a_typed_error() {
    // Length not a multiple of four, a stray `=` in the middle, and a
    // truncated final quantum are all padding failures, not XDR failures.
    for input in ["A", "AAAAA", "AA=A", "AB=", "AAA==="] {
        let err = decode_transaction_envelope(input).unwrap_err();
        assert!(
            matches!(err, XdrDecodeError::InvalidBase64(_)),
            "{input:?} must be InvalidBase64, got {err:?}"
        );
        let err = decode_ledger_entry(input).unwrap_err();
        assert!(
            matches!(err, XdrDecodeError::InvalidBase64(_)),
            "{input:?} must be InvalidBase64, got {err:?}"
        );
        let err = decode_ledger_header(input).unwrap_err();
        assert!(
            matches!(err, XdrDecodeError::InvalidBase64(_)),
            "{input:?} must be InvalidBase64, got {err:?}"
        );
        let err = decode_ledger_close_meta(input).unwrap_err();
        assert!(
            matches!(err, XdrDecodeError::InvalidBase64(_)),
            "{input:?} must be InvalidBase64, got {err:?}"
        );
    }
}

#[test]
fn a_zero_byte_payload_is_a_typed_error_not_a_panic() {
    // The empty string is valid base64 that decodes to zero bytes, so the
    // failure belongs to the XDR reader: it stops immediately at offset 0.
    for input in ["", "   ", "\n\t "] {
        let err = decode_transaction_envelope(input).unwrap_err();
        assert_eq!(assert_invalid_xdr(err, XdrTypeName::TransactionEnvelope), 0);

        let err = decode_ledger_entry(input).unwrap_err();
        assert_eq!(assert_invalid_xdr(err, XdrTypeName::LedgerEntry), 0);

        let err = decode_ledger_header(input).unwrap_err();
        assert_eq!(assert_invalid_xdr(err, XdrTypeName::LedgerHeader), 0);

        let err = decode_ledger_close_meta(input).unwrap_err();
        assert_eq!(assert_invalid_xdr(err, XdrTypeName::LedgerCloseMeta), 0);
    }
}

#[test]
fn a_truncated_payload_is_rejected_and_reports_where_the_reader_stopped() {
    let bytes = stellar_value_bytes();
    assert!(
        bytes.len() > 8,
        "the sample must be long enough to truncate"
    );

    // The generic decoder returns the official `stellar_xdr` error; what
    // matters is that a short buffer is an error, never a default value.
    for keep in [0, 1, bytes.len() / 2, bytes.len() - 1] {
        let truncated = &bytes[..keep];
        let err = decode(XdrTypeName::StellarValue, &to_base64(truncated));
        assert!(err.is_err(), "truncating to {keep} bytes must fail");
    }

    // The typed entry points report the byte offset they reached.
    let envelope_bytes = from_base64(&envelope_xdr());
    let truncated = &envelope_bytes[..envelope_bytes.len() - 1];
    let err = decode_transaction_envelope(&to_base64(truncated)).unwrap_err();
    let offset = assert_invalid_xdr(err, XdrTypeName::TransactionEnvelope);
    assert!(
        offset <= truncated.len() as u64,
        "offset {offset} must be inside the {} byte buffer",
        truncated.len()
    );

    let entry_bytes = from_base64(&ledger_entry_xdr());
    let truncated = &entry_bytes[..entry_bytes.len() / 2];
    let err = decode_ledger_entry(&to_base64(truncated)).unwrap_err();
    let offset = assert_invalid_xdr(err, XdrTypeName::LedgerEntry);
    assert!(
        offset <= truncated.len() as u64,
        "offset {offset} must be inside the {} byte buffer",
        truncated.len()
    );

    let header_bytes = from_base64(&ledger_header_xdr());
    let truncated = &header_bytes[..header_bytes.len() / 2];
    let err = decode_ledger_header(&to_base64(truncated)).unwrap_err();
    let offset = assert_invalid_xdr(err, XdrTypeName::LedgerHeader);
    assert!(
        offset <= truncated.len() as u64,
        "offset {offset} must be inside the {} byte buffer",
        truncated.len()
    );

    let meta_bytes = from_base64(&ledger_close_meta_xdr());
    let truncated = &meta_bytes[..meta_bytes.len() / 2];
    let err = decode_ledger_close_meta(&to_base64(truncated)).unwrap_err();
    let offset = assert_invalid_xdr(err, XdrTypeName::LedgerCloseMeta);
    assert!(
        offset <= truncated.len() as u64,
        "offset {offset} must be inside the {} byte buffer",
        truncated.len()
    );
}

#[test]
fn trailing_bytes_after_a_complete_value_are_rejected() {
    let envelope_bytes = from_base64(&envelope_xdr());
    for extra in [1usize, 4, 64] {
        let mut oversized = envelope_bytes.clone();
        oversized.extend(std::iter::repeat_n(0u8, extra));
        let err = decode_transaction_envelope(&to_base64(&oversized)).unwrap_err();
        let message = err_message(&err);
        let offset = assert_invalid_xdr(err, XdrTypeName::TransactionEnvelope);
        assert_eq!(
            offset,
            envelope_bytes.len() as u64,
            "a {extra} byte suffix must be reported at the end of the value"
        );
        assert!(
            message.contains("trailing byte(s)"),
            "the failure names the trailing bytes: {message}"
        );
    }

    let entry_bytes = from_base64(&ledger_entry_xdr());
    let mut oversized = entry_bytes.clone();
    oversized.extend(std::iter::repeat_n(0u8, 4));
    let err = decode_ledger_entry(&to_base64(&oversized)).unwrap_err();
    assert_eq!(
        assert_invalid_xdr(err, XdrTypeName::LedgerEntry),
        entry_bytes.len() as u64
    );

    let header_bytes = from_base64(&ledger_header_xdr());
    let mut oversized = header_bytes.clone();
    oversized.extend(std::iter::repeat_n(0u8, 4));
    let err = decode_ledger_header(&to_base64(&oversized)).unwrap_err();
    assert_eq!(
        assert_invalid_xdr(err, XdrTypeName::LedgerHeader),
        header_bytes.len() as u64
    );
    let generic_header_err = decode(XdrTypeName::LedgerHeader, &to_base64(&oversized));
    assert!(
        generic_header_err.is_err(),
        "generic decode of LedgerHeader with trailing bytes must fail"
    );

    let meta_bytes = from_base64(&ledger_close_meta_xdr());
    let mut oversized = meta_bytes.clone();
    oversized.extend(std::iter::repeat_n(0u8, 4));
    let err = decode_ledger_close_meta(&to_base64(&oversized)).unwrap_err();
    assert_eq!(
        assert_invalid_xdr(err, XdrTypeName::LedgerCloseMeta),
        meta_bytes.len() as u64
    );
    let generic_meta_err = decode(XdrTypeName::LedgerCloseMeta, &to_base64(&oversized));
    assert!(
        generic_meta_err.is_err(),
        "generic decode of LedgerCloseMeta with trailing bytes must fail"
    );

    // The remaining supported types have no typed entry point, so they go
    // through the generic decoder; it must reject the suffix for every one of
    // them rather than accepting the complete prefix and ignoring the rest.
    let samples = [
        (XdrTypeName::ScVal, sc_val_bytes()),
        (XdrTypeName::StellarValue, stellar_value_bytes()),
        (XdrTypeName::ContractExecutable, contract_executable_bytes()),
    ];
    for (type_name, bytes) in samples {
        for extra in [1usize, 4, 64] {
            let mut oversized = bytes.clone();
            oversized.extend(std::iter::repeat_n(0u8, extra));
            let err = match decode(type_name, &to_base64(&oversized)) {
                Ok(_) => panic!(
                    "{type_name} with {extra} trailing byte(s) must be rejected, not \
                     decoded from the complete prefix"
                ),
                Err(error) => error,
            };
            // The generic decoder returns `stellar_xdr::Error`, which carries
            // no byte offset (only the typed `XdrDecodeError` does), so these
            // three types are pinned by rejection and variant here.
            assert!(
                matches!(err, stellar_xdr::Error::Invalid),
                "{type_name} with {extra} trailing byte(s) must be rejected as \
                 invalid XDR, got {err:?}"
            );
        }
        assert_cursor_stops_at_valid_end(type_name, &bytes);
    }
}

fn err_message(err: &XdrDecodeError) -> String {
    match err {
        XdrDecodeError::InvalidXdr { message, .. } => message.clone(),
        XdrDecodeError::InvalidBase64(_) => String::new(),
    }
}

#[test]
fn corrupted_bytes_are_rejected() {
    // An envelope type discriminant that no version defines.
    let envelope_bytes = from_base64(&envelope_xdr());
    let mut corrupted = envelope_bytes.clone();
    corrupted[..4].copy_from_slice(&5u32.to_be_bytes());
    let err = decode_transaction_envelope(&to_base64(&corrupted)).unwrap_err();
    assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");

    // All-ones bytes: every discriminant and length prefix is absurd, so
    // the reader must fail rather than allocate from them.
    let ones = vec![0xff_u8; 128];
    for err in [
        decode_transaction_envelope(&to_base64(&ones)).unwrap_err(),
        decode_ledger_entry(&to_base64(&ones)).unwrap_err(),
        decode_ledger_header(&to_base64(&ones)).unwrap_err(),
        decode_ledger_close_meta(&to_base64(&ones)).unwrap_err(),
    ] {
        assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");
    }
}

#[test]
fn an_oversized_payload_is_rejected_without_panicking() {
    // 1 MiB of zeros: valid base64 whose decoded bytes are far too large to
    // be a ledger header or an envelope. The prefix happens to be a default
    // value, so the tail is reported as trailing bytes; either way the
    // result is a typed failure, not a default value and not a panic.
    let oversized = to_base64(&vec![0u8; 1024 * 1024]);
    for err in [
        decode_transaction_envelope(&oversized).unwrap_err(),
        decode_ledger_entry(&oversized).unwrap_err(),
        decode_ledger_header(&oversized).unwrap_err(),
        decode_ledger_close_meta(&oversized).unwrap_err(),
    ] {
        assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");
        assert!(err.byte_offset() > 0);
    }

    // A near-valid value with a large amount of garbage after it.
    let mut nearly_valid = from_base64(&ledger_entry_xdr());
    nearly_valid.extend(std::iter::repeat_n(0xaa_u8, 64 * 1024));
    let err = decode_ledger_entry(&to_base64(&nearly_valid)).unwrap_err();
    assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");

    let mut nearly_valid_header = from_base64(&ledger_header_xdr());
    nearly_valid_header.extend(std::iter::repeat_n(0xaa_u8, 64 * 1024));
    let err = decode_ledger_header(&to_base64(&nearly_valid_header)).unwrap_err();
    assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");

    let mut nearly_valid_meta = from_base64(&ledger_close_meta_xdr());
    nearly_valid_meta.extend(std::iter::repeat_n(0xaa_u8, 64 * 1024));
    let err = decode_ledger_close_meta(&to_base64(&nearly_valid_meta)).unwrap_err();
    assert!(matches!(err, XdrDecodeError::InvalidXdr { .. }), "{err:?}");
}

#[test]
fn the_generic_decoder_also_fails_cleanly_on_invalid_input() {
    for input in ["", "not base64!", "AAAAA"] {
        let err = decode(XdrTypeName::ScVal, input).unwrap_err();
        assert!(
            !err.to_string().is_empty(),
            "{input:?} must produce a message"
        );
    }
    let err = decode(XdrTypeName::ContractExecutable, &to_base64(&[0xff; 16])).unwrap_err();
    assert!(!err.to_string().is_empty());
    let err = decode(XdrTypeName::LedgerHeader, &to_base64(&[0xff; 16])).unwrap_err();
    assert!(!err.to_string().is_empty());
    let err = decode(XdrTypeName::LedgerCloseMeta, &to_base64(&[0xff; 16])).unwrap_err();
    assert!(!err.to_string().is_empty());
}

#[test]
fn encoding_every_decoded_variant_is_total() {
    let variants = [
        DecodedValue::StellarValue(StellarValue::default()),
        DecodedValue::ContractExecutable(ContractExecutable::Wasm(Hash([2; 32]))),
        DecodedValue::ScVal(ScVal::Bool(true)),
        DecodedValue::TransactionEnvelope(Box::default()),
        DecodedValue::LedgerEntry(Box::default()),
        DecodedValue::LedgerKey(Box::default()),
        DecodedValue::LedgerHeader(Box::default()),
        DecodedValue::LedgerCloseMeta(Box::default()),
        DecodedValue::ConfigSettingEntry(ConfigSettingEntry::default()),
        DecodedValue::TtlEntry(TtlEntry::default()),
        DecodedValue::AccountEntry(AccountEntry::default()),
        DecodedValue::TrustLineEntry(TrustLineEntry::default()),
        DecodedValue::OfferEntry(OfferEntry::default()),
        DecodedValue::DataEntry(DataEntry::default()),
        DecodedValue::ClaimableBalanceEntry(ClaimableBalanceEntry::default()),
        DecodedValue::LiquidityPoolEntry(LiquidityPoolEntry::default()),
        DecodedValue::Asset(Asset::default()),
        DecodedValue::MuxedAccount(MuxedAccount::default()),
        DecodedValue::SignerKey(SignerKey::default()),
        DecodedValue::TransactionResult(Box::default()),
        DecodedValue::TransactionMeta(Box::default()),
        DecodedValue::SorobanTransactionMeta(Box::default()),
        DecodedValue::DiagnosticEvent(stellar_xdr::DiagnosticEvent::default()),
    ];

    for value in &variants {
        let type_name = match value {
            DecodedValue::StellarValue(_) => XdrTypeName::StellarValue,
            DecodedValue::ContractExecutable(_) => XdrTypeName::ContractExecutable,
            DecodedValue::ScVal(_) => XdrTypeName::ScVal,
            DecodedValue::TransactionEnvelope(_) => XdrTypeName::TransactionEnvelope,
            DecodedValue::LedgerEntry(_) => XdrTypeName::LedgerEntry,
            DecodedValue::LedgerKey(_) => XdrTypeName::LedgerKey,
            DecodedValue::LedgerHeader(_) => XdrTypeName::LedgerHeader,
            DecodedValue::LedgerCloseMeta(_) => XdrTypeName::LedgerCloseMeta,
            DecodedValue::ConfigSettingEntry(_) => XdrTypeName::ConfigSettingEntry,
            DecodedValue::TtlEntry(_) => XdrTypeName::TtlEntry,
            DecodedValue::AccountEntry(_) => XdrTypeName::AccountEntry,
            DecodedValue::TrustLineEntry(_) => XdrTypeName::TrustLineEntry,
            DecodedValue::OfferEntry(_) => XdrTypeName::OfferEntry,
            DecodedValue::DataEntry(_) => XdrTypeName::DataEntry,
            DecodedValue::ClaimableBalanceEntry(_) => XdrTypeName::ClaimableBalanceEntry,
            DecodedValue::LiquidityPoolEntry(_) => XdrTypeName::LiquidityPoolEntry,
            DecodedValue::Asset(_) => XdrTypeName::Asset,
            DecodedValue::MuxedAccount(_) => XdrTypeName::MuxedAccount,
            DecodedValue::SignerKey(_) => XdrTypeName::SignerKey,
            DecodedValue::TransactionResult(_) => XdrTypeName::TransactionResult,
            DecodedValue::TransactionMeta(_) => XdrTypeName::TransactionMeta,
            DecodedValue::SorobanTransactionMeta(_) => XdrTypeName::SorobanTransactionMeta,
            DecodedValue::DiagnosticEvent(_) => XdrTypeName::DiagnosticEvent,
        };

        let encoded = encode(value).expect("encoding a decoded value cannot fail");
        assert!(!encoded.is_empty());

        let decoded = decode(type_name, &encoded).expect("the encoded bytes decode again");
        assert_eq!(
            encode(&decoded).expect("re-encoding cannot fail"),
            encoded,
            "encoding is deterministic"
        );
    }
}

#[test]
fn the_typed_encoders_are_total_and_deterministic() {
    let envelope = TransactionEnvelope::default();
    let first = encode_transaction_envelope(&envelope).expect("envelopes always encode");
    let second = encode_transaction_envelope(&envelope).expect("envelopes always encode");
    assert_eq!(first, second);

    let entry = LedgerEntry::default();
    let first = encode_ledger_entry(&entry).expect("ledger entries always encode");
    let second = encode_ledger_entry(&entry).expect("ledger entries always encode");
    assert_eq!(first, second);

    let key = LedgerKey::default();
    let first = canary_xdr::encode_ledger_key(&key).expect("ledger keys always encode");
    let second = canary_xdr::encode_ledger_key(&key).expect("ledger keys always encode");
    assert_eq!(first, second);

    let header = LedgerHeader::default();
    let first = encode_ledger_header(&header).expect("ledger headers always encode");
    let second = encode_ledger_header(&header).expect("ledger headers always encode");
    assert_eq!(first, second);

    let meta = LedgerCloseMeta::default();
    let first = encode_ledger_close_meta(&meta).expect("ledger close meta always encodes");
    let second = encode_ledger_close_meta(&meta).expect("ledger close meta always encodes");
    assert_eq!(first, second);

    // The generic and typed paths agree, so a caller cannot get different
    // bytes depending on which API it used.
    assert_eq!(
        encode(&DecodedValue::TransactionEnvelope(Box::new(
            envelope.clone()
        )))
        .unwrap(),
        encode_transaction_envelope(&envelope).unwrap()
    );
    assert_eq!(
        encode(&DecodedValue::LedgerEntry(Box::new(entry.clone()))).unwrap(),
        encode_ledger_entry(&entry).unwrap()
    );
    assert_eq!(
        encode(&DecodedValue::LedgerHeader(Box::new(header.clone()))).unwrap(),
        encode_ledger_header(&header).unwrap()
    );
    assert_eq!(
        encode(&DecodedValue::LedgerCloseMeta(Box::new(meta.clone()))).unwrap(),
        encode_ledger_close_meta(&meta).unwrap()
    );
}

fn run_xdr_fixture(id: &str, body_toml: &str) -> canary_core::CompatibilityResult {
    use canary_core::{
        CacheStore, ExecutionContext, GitContext, NetworkContext, NetworkName, ProjectContext,
        ProjectType, ProtocolVersion, RunOptions,
    };
    use canary_xdr::{DefaultXdrRunner, XdrFixture, XdrRunner};

    let loaded = canary_fixtures::parse_fixture_str(
        &format!(
            "id = \"{id}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"cap-83\"\ndescription = \"test\"\n{body_toml}"
        ),
        std::path::Path::new("test.toml"),
    )
    .unwrap();
    let fixture = XdrFixture::from_loaded(&loaded).unwrap();
    let context = ExecutionContext {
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
        cache: CacheStore::new(std::env::temp_dir().join("canary-xdr-errors-tests-cache")),
        options: RunOptions::default(),
    };

    DefaultXdrRunner.run(&fixture, &context).unwrap()
}

#[test]
fn default_xdr_runner_surfaces_exact_byte_offsets_on_malformed_xdr() {
    use canary_core::Status;

    // 1. Truncated StellarValue (missing the last 4 bytes): reader stops at the
    //    exact truncated buffer length.
    let sv_bytes = stellar_value_bytes();
    let truncated_len = sv_bytes.len() - 4;
    let truncated_b64 = to_base64(&sv_bytes[..truncated_len]);
    let result = run_xdr_fixture(
        "p28-xdr-truncated-sv",
        &format!("type = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"{truncated_b64}\"\n"),
    );
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("failure details must be present");
    assert!(
        details.contains(&format!("at byte offset {truncated_len}:")),
        "expected exact byte offset {truncated_len} in details: {details}"
    );

    // 2. Trailing bytes after a complete ScVal: offset points to the exact end
    //    of the decoded ScVal.
    let sc_bytes = sc_val_bytes();
    let mut sc_with_trailing = sc_bytes.clone();
    sc_with_trailing.extend_from_slice(&[0, 1, 2, 3]);
    let result = run_xdr_fixture(
        "p28-xdr-trailing-scval",
        &format!(
            "type = \"ScVal\"\nkind = \"roundtrip\"\nvalue_base64 = \"{}\"\n",
            to_base64(&sc_with_trailing)
        ),
    );
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("failure details must be present");
    assert!(
        details.contains(&format!("at byte offset {}:", sc_bytes.len())),
        "expected exact byte offset {} in details: {details}",
        sc_bytes.len()
    );
    assert!(details.contains("trailing byte(s)"), "{details}");

    // 3. Corrupt discriminant in ContractExecutable (4-byte enum discriminant
    //    is read before failing at offset 4).
    let mut bad_exec = contract_executable_bytes();
    bad_exec[..4].copy_from_slice(&99u32.to_be_bytes());
    let result = run_xdr_fixture(
        "p28-xdr-corrupt-exec",
        &format!(
            "type = \"ContractExecutable\"\nkind = \"encode-equals\"\nvalue_base64 = \"{}\"\nexpected_base64 = \"AAAA\"\n",
            to_base64(&bad_exec)
        ),
    );
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("failure details must be present");
    assert!(
        details.contains("at byte offset 4:"),
        "expected byte offset 4 in details: {details}"
    );

    // 4. Truncated LedgerCloseMeta in decode-json-equals surfaces its byte offset.
    let meta_bytes = from_base64(&ledger_close_meta_xdr());
    let meta_truncated = &meta_bytes[..meta_bytes.len() - 4];
    let result = run_xdr_fixture(
        "p28-xdr-truncated-meta",
        &format!(
            "type = \"LedgerCloseMeta\"\nkind = \"decode-json-equals\"\nvalue_base64 = \"{}\"\nexpected_json = '{{}}'\n",
            to_base64(meta_truncated)
        ),
    );
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("failure details must be present");
    let expected_offset = decode_ledger_close_meta(&to_base64(meta_truncated))
        .unwrap_err()
        .byte_offset();
    assert!(
        details.contains(&format!("at byte offset {expected_offset}:")),
        "expected exact byte offset {expected_offset} in details: {details}"
    );
}

#[test]
fn rejects_excessively_nested_scval_with_depth_limit() {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use stellar_xdr::{Limits, ScVal, ScVec, VecM, WriteXdr};

    let mut current = ScVal::Void;
    for _ in 0..80 {
        let vec = VecM::try_from(vec![current]).unwrap();
        current = ScVal::Vec(Some(ScVec(vec)));
    }
    let bytes = current.to_xdr(Limits::none()).unwrap();
    let b64 = STANDARD.encode(bytes);

    let err = canary_xdr::decode(canary_xdr::XdrTypeName::ScVal, &b64)
        .expect_err("deeply nested ScVal must fail bounded XDR decode");
    assert!(
        matches!(err, stellar_xdr::Error::DepthLimitExceeded),
        "expected DepthLimitExceeded, got {err:?}"
    );
}

#[test]
fn rejects_oversized_xdr_payload_with_length_limit() {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine as _;
    use stellar_xdr::{Limits, ScBytes, ScVal, WriteXdr};

    let oversized = vec![0u8; 1024 * 1024 + 64];
    let val = ScVal::Bytes(ScBytes(oversized.try_into().unwrap()));
    let bytes = val.to_xdr(Limits::none()).unwrap();
    let b64 = STANDARD.encode(bytes);

    let err = canary_xdr::decode(canary_xdr::XdrTypeName::ScVal, &b64)
        .expect_err("oversized ScVal must fail bounded XDR decode");
    assert!(
        matches!(err, stellar_xdr::Error::LengthLimitExceeded),
        "expected LengthLimitExceeded, got {err:?}"
    );
}

#[test]
fn encode_rejects_excessively_nested_and_oversized_scval() {
    use canary_xdr::{encode, DecodedValue};
    use stellar_xdr::{ScBytes, ScVal, ScVec, VecM};

    let mut deep = ScVal::Void;
    for _ in 0..80 {
        let vec = VecM::try_from(vec![deep]).unwrap();
        deep = ScVal::Vec(Some(ScVec(vec)));
    }
    let depth_err = encode(&DecodedValue::ScVal(deep))
        .expect_err("encode must reject excessively nested ScVal");
    assert!(
        matches!(depth_err, stellar_xdr::Error::DepthLimitExceeded),
        "expected DepthLimitExceeded, got {depth_err:?}"
    );

    let oversized = vec![0u8; canary_xdr::decoder::MAX_XDR_BYTES + 64];
    let wide = ScVal::Bytes(ScBytes(oversized.try_into().unwrap()));
    let len_err =
        encode(&DecodedValue::ScVal(wide)).expect_err("encode must reject oversized ScVal");
    assert!(
        matches!(len_err, stellar_xdr::Error::LengthLimitExceeded),
        "expected LengthLimitExceeded, got {len_err:?}"
    );
}

#[test]
fn decode_and_encode_allow_moderately_nested_scval_within_depth_limit() {
    use canary_xdr::{decode, encode, DecodedValue, XdrTypeName};
    use stellar_xdr::{ScVal, ScVec, VecM};

    // Each ScVal::Vec(Some(ScVec(VecM))) layer consumes multiple stellar-xdr
    // recursion frames, so 15 layers stays well under MAX_XDR_DEPTH (64).
    let mut within_limit = ScVal::U32(7);
    for _ in 0..15 {
        let vec = VecM::try_from(vec![within_limit]).unwrap();
        within_limit = ScVal::Vec(Some(ScVec(vec)));
    }

    let b64 = encode(&DecodedValue::ScVal(within_limit.clone()))
        .expect("moderately nested ScVal within MAX_XDR_DEPTH must encode");
    let decoded = decode(XdrTypeName::ScVal, &b64)
        .expect("moderately nested ScVal within MAX_XDR_DEPTH must decode");
    match decoded {
        DecodedValue::ScVal(val) => assert_eq!(val, within_limit),
        other => panic!("expected ScVal, got {other:?}"),
    }
}
