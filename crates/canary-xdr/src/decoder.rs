//! Decoding XDR values by type name, using the official `stellar-xdr`
//! crate's generated types.
//!
//! The set of supported type names starts small (just what the Protocol 28
//! fixture pack needs, per the project's dependency-discipline rule) and
//! grows one match arm at a time as new fixtures require new types — it is
//! not meant to become a fully generic dispatcher.

use std::fmt;

use stellar_xdr::{
    AccountEntry, Asset, ClaimableBalanceEntry, ConfigSettingEntry, ContractExecutable, DataEntry,
    DiagnosticEvent, LedgerCloseMeta, LedgerEntry, LedgerHeader, LedgerKey, Limits,
    LiquidityPoolEntry, MuxedAccount, OfferEntry, ReadXdr, SignerKey, SorobanTransactionMeta,
    StellarValue, TransactionEnvelope, TransactionMeta, TransactionResult, TrustLineEntry,
    TtlEntry,
};

/// Maximum decoded XDR payload size in bytes (1 MiB, aligned with
/// `canary-fixtures::MAX_FILE_BYTES`).
pub const MAX_XDR_BYTES: usize = 1024 * 1024;

/// Maximum XDR recursion depth to prevent stack overflow on hostile nested
/// payloads.
pub const MAX_XDR_DEPTH: u32 = 64;

/// Bounded XDR decode/encode limits used across `canary-xdr`.
pub(crate) fn xdr_limits() -> Limits {
    Limits {
        depth: MAX_XDR_DEPTH,
        len: MAX_XDR_BYTES,
    }
}

/// A type name a fixture can name in its `type` field.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum XdrTypeName {
    StellarValue,
    ContractExecutable,
    ScVal,
    TransactionEnvelope,
    LedgerEntry,
    LedgerKey,
    LedgerHeader,
    LedgerCloseMeta,
    ConfigSettingEntry,
    TtlEntry,
    AccountEntry,
    TrustLineEntry,
    OfferEntry,
    DataEntry,
    ClaimableBalanceEntry,
    LiquidityPoolEntry,
    Asset,
    MuxedAccount,
    SignerKey,
    TransactionResult,
    TransactionMeta,
    SorobanTransactionMeta,
    DiagnosticEvent,
}

impl fmt::Display for XdrTypeName {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            XdrTypeName::StellarValue => f.write_str("StellarValue"),
            XdrTypeName::ContractExecutable => f.write_str("ContractExecutable"),
            XdrTypeName::ScVal => f.write_str("ScVal"),
            XdrTypeName::TransactionEnvelope => f.write_str("TransactionEnvelope"),
            XdrTypeName::LedgerEntry => f.write_str("LedgerEntry"),
            XdrTypeName::LedgerKey => f.write_str("LedgerKey"),
            XdrTypeName::LedgerHeader => f.write_str("LedgerHeader"),
            XdrTypeName::LedgerCloseMeta => f.write_str("LedgerCloseMeta"),
            XdrTypeName::ConfigSettingEntry => f.write_str("ConfigSettingEntry"),
            XdrTypeName::TtlEntry => f.write_str("TtlEntry"),
            XdrTypeName::AccountEntry => f.write_str("AccountEntry"),
            XdrTypeName::TrustLineEntry => f.write_str("TrustLineEntry"),
            XdrTypeName::OfferEntry => f.write_str("OfferEntry"),
            XdrTypeName::DataEntry => f.write_str("DataEntry"),
            XdrTypeName::ClaimableBalanceEntry => f.write_str("ClaimableBalanceEntry"),
            XdrTypeName::LiquidityPoolEntry => f.write_str("LiquidityPoolEntry"),
            XdrTypeName::Asset => f.write_str("Asset"),
            XdrTypeName::MuxedAccount => f.write_str("MuxedAccount"),
            XdrTypeName::SignerKey => f.write_str("SignerKey"),
            XdrTypeName::TransactionResult => f.write_str("TransactionResult"),
            XdrTypeName::TransactionMeta => f.write_str("TransactionMeta"),
            XdrTypeName::SorobanTransactionMeta => f.write_str("SorobanTransactionMeta"),
            XdrTypeName::DiagnosticEvent => f.write_str("DiagnosticEvent"),
        }
    }
}

impl std::str::FromStr for XdrTypeName {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        match s {
            "StellarValue" => Ok(XdrTypeName::StellarValue),
            "ContractExecutable" => Ok(XdrTypeName::ContractExecutable),
            "ScVal" => Ok(XdrTypeName::ScVal),
            "TransactionEnvelope" => Ok(XdrTypeName::TransactionEnvelope),
            "LedgerEntry" => Ok(XdrTypeName::LedgerEntry),
            "LedgerKey" => Ok(XdrTypeName::LedgerKey),
            "LedgerHeader" => Ok(XdrTypeName::LedgerHeader),
            "LedgerCloseMeta" => Ok(XdrTypeName::LedgerCloseMeta),
            "ConfigSettingEntry" => Ok(XdrTypeName::ConfigSettingEntry),
            "TtlEntry" => Ok(XdrTypeName::TtlEntry),
            "AccountEntry" => Ok(XdrTypeName::AccountEntry),
            "TrustLineEntry" => Ok(XdrTypeName::TrustLineEntry),
            "OfferEntry" => Ok(XdrTypeName::OfferEntry),
            "DataEntry" => Ok(XdrTypeName::DataEntry),
            "ClaimableBalanceEntry" => Ok(XdrTypeName::ClaimableBalanceEntry),
            "LiquidityPoolEntry" => Ok(XdrTypeName::LiquidityPoolEntry),
            "Asset" => Ok(XdrTypeName::Asset),
            "MuxedAccount" => Ok(XdrTypeName::MuxedAccount),
            "SignerKey" => Ok(XdrTypeName::SignerKey),
            "TransactionResult" => Ok(XdrTypeName::TransactionResult),
            "TransactionMeta" => Ok(XdrTypeName::TransactionMeta),
            "SorobanTransactionMeta" => Ok(XdrTypeName::SorobanTransactionMeta),
            "DiagnosticEvent" => Ok(XdrTypeName::DiagnosticEvent),
            other => Err(format!(
                "unsupported XDR type name {other:?}: supported types are: StellarValue, \
                 ContractExecutable, ScVal, TransactionEnvelope, LedgerEntry, \
                 LedgerKey, LedgerHeader, LedgerCloseMeta, ConfigSettingEntry, TtlEntry, \
                 AccountEntry, TrustLineEntry, OfferEntry, DataEntry, \
                 ClaimableBalanceEntry, LiquidityPoolEntry, Asset, MuxedAccount, SignerKey, \
                 TransactionResult, TransactionMeta, SorobanTransactionMeta, DiagnosticEvent"
            )),
        }
    }
}

/// A decoded XDR value, tagged by which concrete type it holds.
#[derive(Debug, Clone)]
pub enum DecodedValue {
    StellarValue(StellarValue),
    ContractExecutable(ContractExecutable),
    ScVal(stellar_xdr::ScVal),
    /// Boxed because a full `TransactionEnvelope` dwarfs the other
    /// variants; the indirection keeps `DecodedValue` small enough to move.
    TransactionEnvelope(Box<TransactionEnvelope>),
    /// Boxed because a full `LedgerEntry` (a `ContractCode` entry can carry
    /// an entire WASM module) dwarfs the other variants; the indirection
    /// keeps `DecodedValue` small enough to move.
    LedgerEntry(Box<LedgerEntry>),
    /// Boxed to keep `DecodedValue` compact and consistent with the other
    /// large ledger types.
    LedgerKey(Box<LedgerKey>),
    /// Boxed because a full `LedgerHeader` (carrying hashes, skip list, and
    /// consensus values) is significantly larger than the smaller variants;
    /// the indirection keeps `DecodedValue` compact.
    LedgerHeader(Box<LedgerHeader>),
    /// Boxed because `LedgerCloseMeta` (which holds an entire ledger's worth
    /// of transaction results, upgrades, and ledger header history) dwarfs
    /// the other variants; the indirection keeps `DecodedValue` small enough to move.
    LedgerCloseMeta(Box<LedgerCloseMeta>),
    ConfigSettingEntry(ConfigSettingEntry),
    TtlEntry(TtlEntry),
    AccountEntry(AccountEntry),
    TrustLineEntry(TrustLineEntry),
    OfferEntry(OfferEntry),
    DataEntry(DataEntry),
    ClaimableBalanceEntry(ClaimableBalanceEntry),
    LiquidityPoolEntry(LiquidityPoolEntry),
    Asset(Asset),
    MuxedAccount(MuxedAccount),
    SignerKey(SignerKey),
    TransactionResult(Box<TransactionResult>),
    TransactionMeta(Box<TransactionMeta>),
    SorobanTransactionMeta(Box<SorobanTransactionMeta>),
    DiagnosticEvent(DiagnosticEvent),
}

impl DecodedValue {
    /// The [`XdrTypeName`] of the concrete variant this value holds.
    ///
    /// `DecodedValue` is a tagged enum: whichever variant was produced by
    /// [`decode`] or one of the typed helpers (such as
    /// [`decode_transaction_envelope`] or [`decode_ledger_entry`]) — for
    /// example `StellarValue`, `LedgerEntry`, `ConfigSettingEntry`,
    /// `TtlEntry`, `AccountEntry`, `Asset`, or `SignerKey` — this reports
    /// the matching [`XdrTypeName`] without inspecting the payload. The
    /// input is simply the decoded value itself (`&self`).
    ///
    /// This is infallible: it cannot fail and never panics, because every
    /// variant maps to exactly one type name.
    ///
    /// ```
    /// use canary_xdr::{decode, XdrTypeName};
    ///
    /// // `AAAAAQ==` is the XDR encoding of `ScVal::Void`.
    /// let value = decode(XdrTypeName::ScVal, "AAAAAQ==").unwrap();
    /// assert_eq!(value.type_name(), XdrTypeName::ScVal);
    /// ```
    pub fn type_name(&self) -> XdrTypeName {
        match self {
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
        }
    }

    /// The value as JSON, in `stellar-xdr`'s own serde representation (the
    /// one the Stellar CLI prints for `xdr decode --output json`): field
    /// names in `snake_case`, union arms as single-key objects or bare
    /// strings for arms without a payload, 64-bit integers as decimal
    /// strings, opaque bytes as lowercase hex, and keys as strkeys.
    ///
    /// ```
    /// use canary_xdr::{decode, XdrTypeName};
    ///
    /// // `AAAABQAAAAAAAAAq` is the XDR encoding of `ScVal::U64(42)`.
    /// let value = decode(XdrTypeName::ScVal, "AAAABQAAAAAAAAAq").unwrap();
    /// assert_eq!(value.to_json().unwrap(), serde_json::json!({ "u64": "42" }));
    /// ```
    pub fn to_json(&self) -> Result<serde_json::Value, serde_json::Error> {
        match self {
            DecodedValue::StellarValue(value) => serde_json::to_value(value),
            DecodedValue::ContractExecutable(value) => serde_json::to_value(value),
            DecodedValue::ScVal(value) => serde_json::to_value(value),
            DecodedValue::TransactionEnvelope(value) => serde_json::to_value(value),
            DecodedValue::LedgerEntry(value) => serde_json::to_value(value),
            DecodedValue::LedgerKey(value) => serde_json::to_value(value),
            DecodedValue::LedgerHeader(value) => serde_json::to_value(value),
            DecodedValue::LedgerCloseMeta(value) => serde_json::to_value(value),
            DecodedValue::ConfigSettingEntry(value) => serde_json::to_value(value),
            DecodedValue::TtlEntry(value) => serde_json::to_value(value),
            DecodedValue::AccountEntry(value) => serde_json::to_value(value),
            DecodedValue::TrustLineEntry(value) => serde_json::to_value(value),
            DecodedValue::OfferEntry(value) => serde_json::to_value(value),
            DecodedValue::DataEntry(value) => serde_json::to_value(value),
            DecodedValue::ClaimableBalanceEntry(value) => serde_json::to_value(value),
            DecodedValue::LiquidityPoolEntry(value) => serde_json::to_value(value),
            DecodedValue::Asset(value) => serde_json::to_value(value),
            DecodedValue::MuxedAccount(value) => serde_json::to_value(value),
            DecodedValue::SignerKey(value) => serde_json::to_value(value),
            DecodedValue::TransactionResult(value) => serde_json::to_value(value),
            DecodedValue::TransactionMeta(value) => serde_json::to_value(value),
            DecodedValue::SorobanTransactionMeta(value) => serde_json::to_value(value),
            DecodedValue::DiagnosticEvent(value) => serde_json::to_value(value),
        }
    }
}

/// Why a base64 XDR value could not be decoded, with the byte offset at
/// which decoding failed.
///
/// Returned by the typed decode entry points such as
/// [`decode_transaction_envelope`] or [`decode_ledger_entry`]. Unlike a
/// bare `stellar_xdr::Error`, this separates input that is not base64 at
/// all from input whose decoded
/// bytes are not valid XDR, and it names the offset *into the decoded XDR
/// bytes* at which the parse stopped — the information needed to debug a
/// truncated or corrupt capture.
#[derive(Debug, thiserror::Error)]
pub enum XdrDecodeError {
    /// The input is not decodable base64, so no XDR bytes exist to point
    /// into; the offset is therefore always [`XdrDecodeError::byte_offset`]
    /// `0`.
    #[error("input is not valid base64: {0}")]
    InvalidBase64(#[from] base64::DecodeError),

    /// The decoded bytes are not a valid value of `type_name`: the buffer
    /// was truncated, corrupt, or carries trailing bytes after a complete
    /// value.
    #[error("failed to decode {type_name} XDR at byte offset {offset}: {message}")]
    InvalidXdr {
        type_name: XdrTypeName,
        offset: u64,
        message: String,
    },
}

impl XdrDecodeError {
    /// The offset into the decoded XDR bytes at which decoding failed.
    ///
    /// Always `0` for [`XdrDecodeError::InvalidBase64`] (there are no decoded
    /// bytes to index into), and the parser's consumed-byte count for
    /// [`XdrDecodeError::InvalidXdr`].
    pub fn byte_offset(&self) -> u64 {
        match self {
            XdrDecodeError::InvalidBase64(_) => 0,
            XdrDecodeError::InvalidXdr { offset, .. } => *offset,
        }
    }
}

/// Decodes `base64_text` as `T`, reporting the byte offset at which a
/// failure occurred.
///
/// This mirrors what `stellar_xdr`'s `from_xdr_base64` does (base64-decode,
/// then read exactly one XDR value from the bytes and require that they are
/// all consumed) but reads through a [`std::io::Cursor`] it owns, so the
/// parser's position is still available when the read fails. Internal
/// whitespace is ignored, matching `from_xdr_base64`.
fn read_xdr_from_base64<T: ReadXdr>(
    type_name: XdrTypeName,
    base64_text: &str,
) -> Result<T, XdrDecodeError> {
    use base64::Engine as _;

    let cleaned: String = base64_text.chars().filter(|c| !c.is_whitespace()).collect();
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(cleaned)
        .map_err(XdrDecodeError::InvalidBase64)?;

    let mut cursor = std::io::Cursor::new(bytes.as_slice());
    let mut limited = stellar_xdr::Limited::new(&mut cursor, xdr_limits());
    let value = T::read_xdr(&mut limited).map_err(|error| XdrDecodeError::InvalidXdr {
        type_name,
        offset: limited.inner.position(),
        message: error.to_string(),
    })?;
    let consumed = limited.inner.position();

    let total = bytes.len() as u64;
    if consumed != total {
        return Err(XdrDecodeError::InvalidXdr {
            type_name,
            offset: consumed,
            message: format!(
                "{} trailing byte(s) after a complete {type_name} value",
                total - consumed
            ),
        });
    }
    Ok(value)
}

/// Decodes base64 TransactionEnvelope XDR (V0, V1, or FeeBump).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `TransactionEnvelope`, or when
/// bytes remain after the value. Re-encoding the result with
/// [`crate::encode_transaction_envelope`] reproduces the input byte for
/// byte (see `tests/envelope_roundtrip.rs`).
pub fn decode_transaction_envelope(
    base64_text: &str,
) -> Result<TransactionEnvelope, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::TransactionEnvelope, base64_text)
}

/// Decodes base64 LedgerEntry XDR.
///
/// Covers every `LedgerEntryData` variant the engine supports — Account,
/// Trustline, ContractData, ContractCode, and the rest — because
/// `LedgerEntry` is decoded as a whole, including the entry's
/// `lastModifiedLedgerSeq` and `ext` (so a `ContractCode` entry's V1
/// extension with its cost inputs survives a roundtrip untouched).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `LedgerEntry`, or when bytes remain
/// after the value. Re-encoding the result with
/// [`crate::encode_ledger_entry`] reproduces the input byte for byte (see
/// `tests/ledger_entry_roundtrip.rs`).
pub fn decode_ledger_entry(base64_text: &str) -> Result<LedgerEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::LedgerEntry, base64_text)
}

/// Decodes base64 LedgerKey XDR (the key identifying a ledger entry).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `LedgerKey`, or when bytes remain
/// after the value. Re-encoding the result with
/// [`crate::encode_ledger_key`] reproduces the input byte for byte.
pub fn decode_ledger_key(base64_text: &str) -> Result<LedgerKey, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::LedgerKey, base64_text)
}

/// Decodes base64 LedgerHeader XDR.
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `LedgerHeader`, or when bytes remain
/// after the value. Re-encoding the result with
/// [`crate::encode_ledger_header`] reproduces the input byte for byte.
pub fn decode_ledger_header(base64_text: &str) -> Result<LedgerHeader, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::LedgerHeader, base64_text)
}

/// Decodes base64 LedgerCloseMeta XDR (V0, V1, or V2).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `LedgerCloseMeta`, or when bytes remain
/// after the value. Re-encoding the result with
/// [`crate::encode_ledger_close_meta`] reproduces the input byte for byte.
pub fn decode_ledger_close_meta(base64_text: &str) -> Result<LedgerCloseMeta, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::LedgerCloseMeta, base64_text)
}

/// Decodes base64 ConfigSettingEntry XDR (a Soroban configuration entry).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `ConfigSettingEntry`, or when bytes
/// remain after the value. Re-encoding the result with
/// [`crate::encode_config_setting_entry`] reproduces the input byte for byte.
pub fn decode_config_setting_entry(
    base64_text: &str,
) -> Result<ConfigSettingEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::ConfigSettingEntry, base64_text)
}

/// Decodes base64 TtlEntry XDR (a state-archival TTL entry).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `TtlEntry`, or when bytes remain
/// after the value. Re-encoding the result with [`crate::encode_ttl_entry`]
/// reproduces the input byte for byte.
pub fn decode_ttl_entry(base64_text: &str) -> Result<TtlEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::TtlEntry, base64_text)
}

/// Decodes base64 AccountEntry XDR (the account payload of a `LedgerEntry`).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `AccountEntry`, or when bytes remain
/// after the value. Re-encoding the result with
/// [`crate::encode_account_entry`] reproduces the input byte for byte.
pub fn decode_account_entry(base64_text: &str) -> Result<AccountEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::AccountEntry, base64_text)
}

/// Decodes base64 TrustLineEntry XDR (a trustline payload).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `TrustLineEntry`, or when bytes
/// remain after the value. Re-encoding the result with
/// [`crate::encode_trust_line_entry`] reproduces the input byte for byte.
pub fn decode_trust_line_entry(base64_text: &str) -> Result<TrustLineEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::TrustLineEntry, base64_text)
}

/// Decodes base64 OfferEntry XDR (a DEX offer payload).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `OfferEntry`, or when bytes remain
/// after the value. Re-encoding the result with [`crate::encode_offer_entry`]
/// reproduces the input byte for byte.
pub fn decode_offer_entry(base64_text: &str) -> Result<OfferEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::OfferEntry, base64_text)
}

/// Decodes base64 DataEntry XDR (an account data-entry payload).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `DataEntry`, or when bytes remain
/// after the value. Re-encoding the result with [`crate::encode_data_entry`]
/// reproduces the input byte for byte.
pub fn decode_data_entry(base64_text: &str) -> Result<DataEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::DataEntry, base64_text)
}

/// Decodes base64 ClaimableBalanceEntry XDR (a claimable-balance payload).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `ClaimableBalanceEntry`, or when
/// bytes remain after the value. Re-encoding the result with
/// [`crate::encode_claimable_balance_entry`] reproduces the input byte for
/// byte.
pub fn decode_claimable_balance_entry(
    base64_text: &str,
) -> Result<ClaimableBalanceEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::ClaimableBalanceEntry, base64_text)
}

/// Decodes base64 LiquidityPoolEntry XDR (a liquidity-pool payload).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `LiquidityPoolEntry`, or when bytes
/// remain after the value. Re-encoding the result with
/// [`crate::encode_liquidity_pool_entry`] reproduces the input byte for byte.
pub fn decode_liquidity_pool_entry(
    base64_text: &str,
) -> Result<LiquidityPoolEntry, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::LiquidityPoolEntry, base64_text)
}

/// Decodes base64 Asset XDR (native or a credit alphanumeric asset).
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `Asset`, or when bytes remain after
/// the value. Re-encoding the result with [`crate::encode_asset`]
/// reproduces the input byte for byte.
pub fn decode_asset(base64_text: &str) -> Result<Asset, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::Asset, base64_text)
}

/// Decodes base64 MuxedAccount XDR.
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `MuxedAccount`, or when bytes
/// remain after the value. Re-encoding the result with
/// [`crate::encode_muxed_account`] reproduces the input byte for byte.
pub fn decode_muxed_account(base64_text: &str) -> Result<MuxedAccount, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::MuxedAccount, base64_text)
}

/// Decodes base64 SignerKey XDR.
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `SignerKey`, or when bytes remain
/// after the value. Re-encoding the result with [`crate::encode_signer_key`]
/// reproduces the input byte for byte.
pub fn decode_signer_key(base64_text: &str) -> Result<SignerKey, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::SignerKey, base64_text)
}

/// Decodes base64 SorobanTransactionMeta XDR.
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `SorobanTransactionMeta`, or when
/// bytes remain after the value. Re-encoding the result with
/// [`crate::encode_soroban_transaction_meta`] reproduces the input byte for
/// byte.
pub fn decode_soroban_transaction_meta(
    base64_text: &str,
) -> Result<SorobanTransactionMeta, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::SorobanTransactionMeta, base64_text)
}

/// Decodes base64 DiagnosticEvent XDR.
///
/// Fails with [`XdrDecodeError`] when the input is not valid base64, when
/// the decoded bytes are not a complete `DiagnosticEvent`, or when bytes
/// remain after the value. Re-encoding the result with
/// [`crate::encode_diagnostic_event`] reproduces the input byte for byte.
pub fn decode_diagnostic_event(base64_text: &str) -> Result<DiagnosticEvent, XdrDecodeError> {
    read_xdr_from_base64(XdrTypeName::DiagnosticEvent, base64_text)
}

/// Decodes `base64` as the named XDR type.
///
/// An error here is a real decode failure, not a tool bug: it is the
/// caller's job to turn this into either a `Status::Fail` (when the
/// fixture expects success) or confirmation of an expected rejection
/// (`decode-failure` fixtures).
pub fn decode(type_name: XdrTypeName, base64: &str) -> Result<DecodedValue, stellar_xdr::Error> {
    let limits = xdr_limits();
    match type_name {
        XdrTypeName::StellarValue => {
            StellarValue::from_xdr_base64(base64, limits).map(DecodedValue::StellarValue)
        }
        XdrTypeName::ContractExecutable => ContractExecutable::from_xdr_base64(base64, limits)
            .map(DecodedValue::ContractExecutable),
        XdrTypeName::ScVal => {
            stellar_xdr::ScVal::from_xdr_base64(base64, limits).map(DecodedValue::ScVal)
        }
        XdrTypeName::TransactionEnvelope => TransactionEnvelope::from_xdr_base64(base64, limits)
            .map(|envelope| DecodedValue::TransactionEnvelope(Box::new(envelope))),
        XdrTypeName::LedgerEntry => LedgerEntry::from_xdr_base64(base64, limits)
            .map(|entry| DecodedValue::LedgerEntry(Box::new(entry))),
        XdrTypeName::LedgerKey => LedgerKey::from_xdr_base64(base64, limits)
            .map(|key| DecodedValue::LedgerKey(Box::new(key))),
        XdrTypeName::LedgerHeader => LedgerHeader::from_xdr_base64(base64, limits)
            .map(|header| DecodedValue::LedgerHeader(Box::new(header))),
        XdrTypeName::LedgerCloseMeta => LedgerCloseMeta::from_xdr_base64(base64, limits)
            .map(|meta| DecodedValue::LedgerCloseMeta(Box::new(meta))),
        XdrTypeName::ConfigSettingEntry => ConfigSettingEntry::from_xdr_base64(base64, limits)
            .map(DecodedValue::ConfigSettingEntry),
        XdrTypeName::TtlEntry => {
            TtlEntry::from_xdr_base64(base64, limits).map(DecodedValue::TtlEntry)
        }
        XdrTypeName::AccountEntry => {
            AccountEntry::from_xdr_base64(base64, limits).map(DecodedValue::AccountEntry)
        }
        XdrTypeName::TrustLineEntry => {
            TrustLineEntry::from_xdr_base64(base64, limits).map(DecodedValue::TrustLineEntry)
        }
        XdrTypeName::OfferEntry => {
            OfferEntry::from_xdr_base64(base64, limits).map(DecodedValue::OfferEntry)
        }
        XdrTypeName::DataEntry => {
            DataEntry::from_xdr_base64(base64, limits).map(DecodedValue::DataEntry)
        }
        XdrTypeName::ClaimableBalanceEntry => {
            ClaimableBalanceEntry::from_xdr_base64(base64, limits)
                .map(DecodedValue::ClaimableBalanceEntry)
        }
        XdrTypeName::LiquidityPoolEntry => LiquidityPoolEntry::from_xdr_base64(base64, limits)
            .map(DecodedValue::LiquidityPoolEntry),
        XdrTypeName::Asset => Asset::from_xdr_base64(base64, limits).map(DecodedValue::Asset),
        XdrTypeName::MuxedAccount => {
            MuxedAccount::from_xdr_base64(base64, limits).map(DecodedValue::MuxedAccount)
        }
        XdrTypeName::SignerKey => {
            SignerKey::from_xdr_base64(base64, limits).map(DecodedValue::SignerKey)
        }
        XdrTypeName::TransactionResult => TransactionResult::from_xdr_base64(base64, limits)
            .map(|res| DecodedValue::TransactionResult(Box::new(res))),
        XdrTypeName::TransactionMeta => TransactionMeta::from_xdr_base64(base64, limits)
            .map(|meta| DecodedValue::TransactionMeta(Box::new(meta))),
        XdrTypeName::SorobanTransactionMeta => {
            SorobanTransactionMeta::from_xdr_base64(base64, limits)
                .map(|meta| DecodedValue::SorobanTransactionMeta(Box::new(meta)))
        }
        XdrTypeName::DiagnosticEvent => {
            DiagnosticEvent::from_xdr_base64(base64, limits).map(DecodedValue::DiagnosticEvent)
        }
    }
}

/// Decodes `base64_text` as the named XDR type, returning [`XdrDecodeError`]
/// with the byte offset at which decoding failed.
///
/// Used by `runner.rs` so generic runner diagnostics surface the exact XDR
/// byte offset for every supported type, without changing [`decode`]'s
/// public error type.
pub(crate) fn decode_with_offset(
    type_name: XdrTypeName,
    base64_text: &str,
) -> Result<DecodedValue, XdrDecodeError> {
    match type_name {
        XdrTypeName::StellarValue => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::StellarValue)
        }
        XdrTypeName::ContractExecutable => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::ContractExecutable)
        }
        XdrTypeName::ScVal => read_xdr_from_base64(type_name, base64_text).map(DecodedValue::ScVal),
        XdrTypeName::TransactionEnvelope => read_xdr_from_base64(type_name, base64_text)
            .map(|envelope| DecodedValue::TransactionEnvelope(Box::new(envelope))),
        XdrTypeName::LedgerEntry => read_xdr_from_base64(type_name, base64_text)
            .map(|entry| DecodedValue::LedgerEntry(Box::new(entry))),
        XdrTypeName::LedgerKey => read_xdr_from_base64(type_name, base64_text)
            .map(|key| DecodedValue::LedgerKey(Box::new(key))),
        XdrTypeName::LedgerHeader => read_xdr_from_base64(type_name, base64_text)
            .map(|header| DecodedValue::LedgerHeader(Box::new(header))),
        XdrTypeName::LedgerCloseMeta => read_xdr_from_base64(type_name, base64_text)
            .map(|meta| DecodedValue::LedgerCloseMeta(Box::new(meta))),
        XdrTypeName::ConfigSettingEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::ConfigSettingEntry)
        }
        XdrTypeName::TtlEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::TtlEntry)
        }
        XdrTypeName::AccountEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::AccountEntry)
        }
        XdrTypeName::TrustLineEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::TrustLineEntry)
        }
        XdrTypeName::OfferEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::OfferEntry)
        }
        XdrTypeName::DataEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::DataEntry)
        }
        XdrTypeName::ClaimableBalanceEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::ClaimableBalanceEntry)
        }
        XdrTypeName::LiquidityPoolEntry => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::LiquidityPoolEntry)
        }
        XdrTypeName::Asset => read_xdr_from_base64(type_name, base64_text).map(DecodedValue::Asset),
        XdrTypeName::MuxedAccount => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::MuxedAccount)
        }
        XdrTypeName::SignerKey => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::SignerKey)
        }
        XdrTypeName::TransactionResult => read_xdr_from_base64(type_name, base64_text)
            .map(|res| DecodedValue::TransactionResult(Box::new(res))),
        XdrTypeName::TransactionMeta => read_xdr_from_base64(type_name, base64_text)
            .map(|meta| DecodedValue::TransactionMeta(Box::new(meta))),
        XdrTypeName::SorobanTransactionMeta => read_xdr_from_base64(type_name, base64_text)
            .map(|meta| DecodedValue::SorobanTransactionMeta(Box::new(meta))),
        XdrTypeName::DiagnosticEvent => {
            read_xdr_from_base64(type_name, base64_text).map(DecodedValue::DiagnosticEvent)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_known_type_names() {
        assert_eq!(
            "StellarValue".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::StellarValue
        );
        assert_eq!(
            "LedgerHeader".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerHeader
        );
        assert_eq!(
            "LedgerCloseMeta".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerCloseMeta
        );
    }

    #[test]
    fn rejects_unknown_type_names() {
        assert!("NotARealType".parse::<XdrTypeName>().is_err());
    }

    #[test]
    fn decode_fails_on_garbage_input() {
        let result = decode(XdrTypeName::StellarValue, "not-valid-base64-xdr!!!");
        assert!(result.is_err());
        let result = decode(XdrTypeName::LedgerHeader, "not-valid-base64-xdr!!!");
        assert!(result.is_err());
        let result = decode(XdrTypeName::LedgerCloseMeta, "not-valid-base64-xdr!!!");
        assert!(result.is_err());
    }

    #[test]
    fn parses_the_transaction_envelope_type_name() {
        assert_eq!(
            "TransactionEnvelope".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::TransactionEnvelope
        );
        assert_eq!(
            XdrTypeName::TransactionEnvelope.to_string(),
            "TransactionEnvelope"
        );
    }

    #[test]
    fn parses_the_ledger_entry_type_name() {
        assert_eq!(
            "LedgerEntry".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerEntry
        );
        assert_eq!(XdrTypeName::LedgerEntry.to_string(), "LedgerEntry");
    }

    #[test]
    fn parses_the_ledger_key_type_name() {
        assert_eq!(
            "LedgerKey".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerKey
        );
        assert_eq!(XdrTypeName::LedgerKey.to_string(), "LedgerKey");
    }

    #[test]
    fn parses_the_ledger_header_type_name() {
        assert_eq!(
            "LedgerHeader".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerHeader
        );
        assert_eq!(XdrTypeName::LedgerHeader.to_string(), "LedgerHeader");
    }

    #[test]
    fn parses_the_ledger_close_meta_type_name() {
        assert_eq!(
            "LedgerCloseMeta".parse::<XdrTypeName>().unwrap(),
            XdrTypeName::LedgerCloseMeta
        );
        assert_eq!(XdrTypeName::LedgerCloseMeta.to_string(), "LedgerCloseMeta");
    }

    #[test]
    fn parses_the_new_type_names() {
        for (name, type_name) in [
            ("ConfigSettingEntry", XdrTypeName::ConfigSettingEntry),
            ("TtlEntry", XdrTypeName::TtlEntry),
            ("AccountEntry", XdrTypeName::AccountEntry),
            ("TrustLineEntry", XdrTypeName::TrustLineEntry),
            ("OfferEntry", XdrTypeName::OfferEntry),
            ("DataEntry", XdrTypeName::DataEntry),
            ("ClaimableBalanceEntry", XdrTypeName::ClaimableBalanceEntry),
            ("LiquidityPoolEntry", XdrTypeName::LiquidityPoolEntry),
            ("Asset", XdrTypeName::Asset),
            ("MuxedAccount", XdrTypeName::MuxedAccount),
            ("SignerKey", XdrTypeName::SignerKey),
        ] {
            assert_eq!(name.parse::<XdrTypeName>().unwrap(), type_name);
            assert_eq!(type_name.to_string(), name);
        }
    }

    #[test]
    fn unknown_type_name_error_lists_the_new_supported_types() {
        let err = "NotARealType".parse::<XdrTypeName>().unwrap_err();
        for supported in [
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
    fn decode_fails_on_garbage_input_for_the_new_types() {
        for type_name in [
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
            assert!(
                decode(type_name, "not-valid-base64-xdr!!!").is_err(),
                "{type_name} must reject non-base64 input"
            );
            assert!(
                decode(type_name, "AAAA").is_err(),
                "{type_name} must reject a truncated payload"
            );
            assert!(
                decode(type_name, "").is_err(),
                "{type_name} must reject an empty payload"
            );
        }
    }

    /// Every typed helper for the new types decodes its default value,
    /// reports non-base64 input at offset 0, and rejects truncated and
    /// trailing-byte payloads as `InvalidXdr` naming the right type.
    #[test]
    fn typed_decode_helpers_for_the_new_types_decode_and_reject_bad_input() {
        use base64::Engine as _;
        use stellar_xdr::WriteXdr;

        fn check<T>(
            type_name: XdrTypeName,
            decode_fn: fn(&str) -> Result<T, XdrDecodeError>,
            value: T,
        ) where
            T: Clone + std::fmt::Debug + PartialEq + WriteXdr,
        {
            let base64 = value.to_xdr_base64(Limits::none()).unwrap();
            assert_eq!(decode_fn(&base64).unwrap(), value, "{type_name}");

            let err = decode_fn("not valid base64!!!").unwrap_err();
            assert!(
                matches!(err, XdrDecodeError::InvalidBase64(_)),
                "{type_name}: {err:?}"
            );
            assert_eq!(err.byte_offset(), 0, "{type_name}");

            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&base64)
                .unwrap();
            let truncated = &bytes[..bytes.len() / 2];
            let err = decode_fn(&base64::engine::general_purpose::STANDARD.encode(truncated))
                .unwrap_err();
            match &err {
                XdrDecodeError::InvalidXdr {
                    type_name: got,
                    offset,
                    ..
                } => {
                    assert_eq!(*got, type_name);
                    assert!(*offset <= truncated.len() as u64, "{type_name}: {offset}");
                }
                other => panic!("{type_name}: expected InvalidXdr, got {other:?}"),
            }

            let mut trailing = bytes.clone();
            trailing.extend_from_slice(&[0, 0, 0, 0]);
            let err = decode_fn(&base64::engine::general_purpose::STANDARD.encode(&trailing))
                .unwrap_err();
            match &err {
                XdrDecodeError::InvalidXdr {
                    type_name: got,
                    offset,
                    message,
                } => {
                    assert_eq!(*got, type_name);
                    assert_eq!(*offset, bytes.len() as u64, "{type_name}");
                    assert!(message.contains("trailing"), "{type_name}: {message}");
                }
                other => panic!("{type_name}: expected InvalidXdr, got {other:?}"),
            }
        }

        check(
            XdrTypeName::ConfigSettingEntry,
            decode_config_setting_entry,
            ConfigSettingEntry::default(),
        );
        check(XdrTypeName::TtlEntry, decode_ttl_entry, TtlEntry::default());
        check(
            XdrTypeName::AccountEntry,
            decode_account_entry,
            AccountEntry::default(),
        );
        check(
            XdrTypeName::TrustLineEntry,
            decode_trust_line_entry,
            TrustLineEntry::default(),
        );
        check(
            XdrTypeName::OfferEntry,
            decode_offer_entry,
            OfferEntry::default(),
        );
        check(
            XdrTypeName::DataEntry,
            decode_data_entry,
            DataEntry::default(),
        );
        check(
            XdrTypeName::ClaimableBalanceEntry,
            decode_claimable_balance_entry,
            ClaimableBalanceEntry::default(),
        );
        check(
            XdrTypeName::LiquidityPoolEntry,
            decode_liquidity_pool_entry,
            LiquidityPoolEntry::default(),
        );
        check(XdrTypeName::Asset, decode_asset, Asset::default());
        check(
            XdrTypeName::MuxedAccount,
            decode_muxed_account,
            MuxedAccount::default(),
        );
        check(
            XdrTypeName::SignerKey,
            decode_signer_key,
            SignerKey::default(),
        );
    }

    #[test]
    fn decode_transaction_envelope_decodes_a_valid_envelope() {
        use stellar_xdr::WriteXdr;

        let base64 = TransactionEnvelope::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let decoded = decode_transaction_envelope(&base64).unwrap();
        assert_eq!(decoded, TransactionEnvelope::default());
    }

    #[test]
    fn decode_ledger_entry_decodes_a_valid_entry() {
        use stellar_xdr::WriteXdr;

        let base64 = LedgerEntry::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let decoded = decode_ledger_entry(&base64).unwrap();
        assert_eq!(decoded, LedgerEntry::default());
    }

    #[test]
    fn decode_ledger_header_decodes_a_valid_header() {
        use stellar_xdr::WriteXdr;

        let base64 = LedgerHeader::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let decoded = decode_ledger_header(&base64).unwrap();
        assert_eq!(decoded, LedgerHeader::default());
    }

    #[test]
    fn decode_ledger_close_meta_decodes_a_valid_meta() {
        use stellar_xdr::WriteXdr;

        let base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let decoded = decode_ledger_close_meta(&base64).unwrap();
        assert_eq!(decoded, LedgerCloseMeta::default());
    }

    /// Input that is not base64 at all has no decoded bytes to point into,
    /// so it is a distinct variant with offset 0 — never a parse error at
    /// some fabricated position.
    #[test]
    fn corrupted_base64_is_reported_as_invalid_base64_at_offset_zero() {
        let err = decode_transaction_envelope("not valid base64!!!").unwrap_err();
        assert!(matches!(err, XdrDecodeError::InvalidBase64(_)), "{err:?}");
        assert_eq!(err.byte_offset(), 0);

        let err = decode_ledger_entry("not valid base64!!!").unwrap_err();
        assert!(matches!(err, XdrDecodeError::InvalidBase64(_)), "{err:?}");
        assert_eq!(err.byte_offset(), 0);

        let err = decode_ledger_header("not valid base64!!!").unwrap_err();
        assert!(matches!(err, XdrDecodeError::InvalidBase64(_)), "{err:?}");
        assert_eq!(err.byte_offset(), 0);

        let err = decode_ledger_close_meta("not valid base64!!!").unwrap_err();
        assert!(matches!(err, XdrDecodeError::InvalidBase64(_)), "{err:?}");
        assert_eq!(err.byte_offset(), 0);
    }

    /// A buffer that ends mid-value must fail with a byte offset inside the
    /// buffer, so a truncated capture can be diagnosed from the error alone.
    #[test]
    fn truncated_xdr_is_reported_with_a_byte_offset() {
        use base64::Engine as _;
        use stellar_xdr::WriteXdr;

        let base64 = TransactionEnvelope::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&base64)
            .unwrap();
        let truncated = &bytes[..bytes.len() - 8];
        let truncated_base64 = base64::engine::general_purpose::STANDARD.encode(truncated);

        let err = decode_transaction_envelope(&truncated_base64).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                type_name, offset, ..
            } => {
                assert_eq!(*type_name, XdrTypeName::TransactionEnvelope);
                assert!(
                    *offset > 0 && *offset <= truncated.len() as u64,
                    "offset must point into the truncated buffer, got {offset}"
                );
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }

        let header_base64 = LedgerHeader::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let header_bytes = base64::engine::general_purpose::STANDARD
            .decode(&header_base64)
            .unwrap();
        let truncated_header = &header_bytes[..header_bytes.len() - 8];
        let truncated_header_b64 =
            base64::engine::general_purpose::STANDARD.encode(truncated_header);
        let err = decode_ledger_header(&truncated_header_b64).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                type_name, offset, ..
            } => {
                assert_eq!(*type_name, XdrTypeName::LedgerHeader);
                assert!(
                    *offset > 0 && *offset <= truncated_header.len() as u64,
                    "offset must point into the truncated buffer, got {offset}"
                );
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }

        let meta_base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let meta_bytes = base64::engine::general_purpose::STANDARD
            .decode(&meta_base64)
            .unwrap();
        let truncated_meta = &meta_bytes[..meta_bytes.len() - 8];
        let truncated_meta_b64 = base64::engine::general_purpose::STANDARD.encode(truncated_meta);
        let err = decode_ledger_close_meta(&truncated_meta_b64).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                type_name, offset, ..
            } => {
                assert_eq!(*type_name, XdrTypeName::LedgerCloseMeta);
                assert!(
                    *offset > 0 && *offset <= truncated_meta.len() as u64,
                    "offset must point into the truncated buffer, got {offset}"
                );
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }
    }

    /// A complete value followed by extra bytes is rejected (the same
    /// all-bytes-consumed rule as `from_xdr_base64`), with the offset at
    /// the end of the value where the trailing bytes start.
    #[test]
    fn trailing_bytes_after_a_complete_value_are_rejected() {
        use base64::Engine as _;
        use stellar_xdr::WriteXdr;

        let base64 = TransactionEnvelope::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let mut bytes = base64::engine::general_purpose::STANDARD
            .decode(&base64)
            .unwrap();
        let value_len = bytes.len() as u64;
        bytes.extend_from_slice(&[0, 0, 0, 0]);
        let with_trailing = base64::engine::general_purpose::STANDARD.encode(bytes);

        let err = decode_transaction_envelope(&with_trailing).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                offset, message, ..
            } => {
                assert_eq!(*offset, value_len, "offset must be the end of the value");
                assert!(message.contains("trailing"), "message: {message}");
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }

        let header_base64 = LedgerHeader::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let mut header_bytes = base64::engine::general_purpose::STANDARD
            .decode(&header_base64)
            .unwrap();
        let header_len = header_bytes.len() as u64;
        header_bytes.extend_from_slice(&[0, 0, 0, 0]);
        let header_trailing = base64::engine::general_purpose::STANDARD.encode(header_bytes);

        let err = decode_ledger_header(&header_trailing).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                offset, message, ..
            } => {
                assert_eq!(*offset, header_len, "offset must be the end of the value");
                assert!(message.contains("trailing"), "message: {message}");
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }

        let meta_base64 = LedgerCloseMeta::default()
            .to_xdr_base64(Limits::none())
            .unwrap();
        let mut meta_bytes = base64::engine::general_purpose::STANDARD
            .decode(&meta_base64)
            .unwrap();
        let meta_len = meta_bytes.len() as u64;
        meta_bytes.extend_from_slice(&[0, 0, 0, 0]);
        let meta_trailing = base64::engine::general_purpose::STANDARD.encode(meta_bytes);

        let err = decode_ledger_close_meta(&meta_trailing).unwrap_err();
        match &err {
            XdrDecodeError::InvalidXdr {
                offset, message, ..
            } => {
                assert_eq!(*offset, meta_len, "offset must be the end of the value");
                assert!(message.contains("trailing"), "message: {message}");
            }
            other => panic!("expected InvalidXdr, got {other:?}"),
        }
    }
}
