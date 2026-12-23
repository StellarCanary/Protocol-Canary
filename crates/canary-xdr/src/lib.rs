//! XDR compatibility runner for Stellar Protocol Canary.
//!
//! Decoding and encoding are delegated entirely to the official
//! `stellar-xdr` crate; this crate only adapts fixtures to it and turns the
//! outcome into a [`canary_core::CompatibilityResult`].

pub mod decoder;
pub mod encoder;
pub mod json;
pub mod runner;

pub use decoder::{
    decode, decode_account_entry, decode_asset, decode_claimable_balance_entry,
    decode_config_setting_entry, decode_data_entry, decode_diagnostic_event,
    decode_ledger_close_meta, decode_ledger_entry, decode_ledger_header, decode_ledger_key,
    decode_liquidity_pool_entry, decode_muxed_account, decode_offer_entry, decode_signer_key,
    decode_soroban_transaction_meta, decode_transaction_envelope, decode_trust_line_entry,
    decode_ttl_entry, DecodedValue, XdrDecodeError, XdrTypeName,
};
pub use encoder::{
    encode, encode_account_entry, encode_asset, encode_claimable_balance_entry,
    encode_config_setting_entry, encode_data_entry, encode_diagnostic_event,
    encode_ledger_close_meta, encode_ledger_entry, encode_ledger_header, encode_ledger_key,
    encode_liquidity_pool_entry, encode_muxed_account, encode_offer_entry, encode_signer_key,
    encode_soroban_transaction_meta, encode_transaction_envelope, encode_trust_line_entry,
    encode_ttl_entry,
};
pub use json::{compare_json, format_differences, JsonDifference, JsonDifferenceKind};
pub use runner::{DefaultXdrRunner, XdrAssertion, XdrError, XdrFixture, XdrRunner};
