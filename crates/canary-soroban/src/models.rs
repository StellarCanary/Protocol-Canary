//! Typed projection of the authorization entries a Soroban simulation
//! reports.
//!
//! `simulateTransaction` returns a `results` array whose entries carry an
//! `auth` array of required authorization entries — the addresses whose
//! signatures the transaction will need to be accepted on-chain. This
//! module turns those raw JSON objects and base64 `SorobanAuthorizationEntry`
//! XDR strings into [`SimulationAuthEntry`] values that fixture assertions can
//! evaluate deterministically.
//!
//! Following the project's CA-01 section 4.1 rule, parsing is a *read*
//! of the raw JSON, never a rejection of it: an entry with a missing or
//! mistyped field, or a base64 string that is not a valid
//! `SorobanAuthorizationEntry`, parses into a [`SimulationAuthEntry`] with
//! those fields absent, and a fixture assertion that depends on the field
//! fails with a diagnostic naming it. Nothing here panics on any input.

use serde_json::Value as JsonValue;
use stellar_xdr::{
    Limits, ReadXdr, ScVal, SorobanAuthorizationEntry, SorobanAuthorizedFunction,
    SorobanCredentials,
};

use canary_rpc::models::SimulationResult;

/// One required authorization entry parsed from a simulation result's
/// `auth` array.
///
/// Every field is optional: parsing is lenient so that a response with a
/// missing or unexpectedly typed field degrades into an absent value
/// here rather than an engine error. A fixture assertion that depends on
/// an absent field then fails gracefully, naming the field, instead of
/// the whole check erroring out. A JSON `null` is treated the same as an
/// absent field.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SimulationAuthEntry {
    /// The `address` whose authorization the invocation requires, as the
    /// `G...`/`C...` strkey string the endpoint returned.
    pub address: Option<String>,
    /// The replay-protected `nonce` paired with the address credentials.
    pub nonce: Option<i64>,
    /// Whether the endpoint reported a non-null `signature` alongside
    /// the address credentials.
    pub has_signature: bool,
    /// The `functionName` of the entry's `rootInvocation`, when reported
    /// as a string.
    pub root_function_name: Option<String>,
    /// How many entries the entry's `rootInvocation.subInvocations`
    /// array holds; `0` when the array is absent or not an array.
    pub sub_invocation_count: usize,
}

impl SimulationAuthEntry {
    /// Parses one raw `auth` array element, keeping every field this
    /// model does not name out of the way rather than failing on it.
    ///
    /// Stellar RPC returns `auth` entries as base64-encoded
    /// `SorobanAuthorizationEntry` XDR strings by default; those are decoded
    /// here. A JSON object is also accepted for the lenient object form, and
    /// any other value (including an undecodable XDR string) degrades to an
    /// entry with every field absent.
    pub fn from_json(value: &JsonValue) -> Self {
        if let Some(encoded) = value.as_str() {
            return SorobanAuthorizationEntry::from_xdr_base64(encoded, Limits::none())
                .map(|entry| Self::from_xdr_entry(&entry))
                .unwrap_or_else(|_| Self::absent());
        }
        let root_invocation = value.get("rootInvocation");
        Self {
            address: value
                .get("address")
                .and_then(JsonValue::as_str)
                .map(str::to_string),
            nonce: value.get("nonce").and_then(JsonValue::as_i64),
            has_signature: value
                .get("signature")
                .is_some_and(|signature| !signature.is_null()),
            root_function_name: root_invocation
                .and_then(|root| root.get("functionName"))
                .and_then(JsonValue::as_str)
                .map(str::to_string),
            sub_invocation_count: root_invocation
                .and_then(|root| root.get("subInvocations"))
                .and_then(JsonValue::as_array)
                .map_or(0, Vec::len),
        }
    }

    fn absent() -> Self {
        Self {
            address: None,
            nonce: None,
            has_signature: false,
            root_function_name: None,
            sub_invocation_count: 0,
        }
    }

    fn from_xdr_entry(entry: &SorobanAuthorizationEntry) -> Self {
        let (address, nonce, has_signature) = match &entry.credentials {
            SorobanCredentials::SourceAccount => (None, None, false),
            SorobanCredentials::Address(credentials)
            | SorobanCredentials::AddressV2(credentials) => (
                Some(credentials.address.to_string()),
                Some(credentials.nonce),
                !matches!(credentials.signature, ScVal::Void),
            ),
            SorobanCredentials::AddressWithDelegates(with_delegates) => {
                let credentials = &with_delegates.address_credentials;
                (
                    Some(credentials.address.to_string()),
                    Some(credentials.nonce),
                    !matches!(credentials.signature, ScVal::Void)
                        || !with_delegates.delegates.is_empty(),
                )
            }
        };
        let root_function_name = match &entry.root_invocation.function {
            SorobanAuthorizedFunction::ContractFn(args) => Some(args.function_name.to_string()),
            SorobanAuthorizedFunction::CreateContractHostFn(_)
            | SorobanAuthorizedFunction::CreateContractV2HostFn(_) => None,
        };
        Self {
            address,
            nonce,
            has_signature,
            root_function_name,
            sub_invocation_count: entry.root_invocation.sub_invocations.len(),
        }
    }
}

/// Parses every authorization entry across a `simulateTransaction`
/// response's `results` array, flattening the entries in the order the
/// endpoint returned them.
pub fn parse_auth_results(results: &[SimulationResult]) -> Vec<SimulationAuthEntry> {
    results
        .iter()
        .flat_map(|result| result.auth.iter())
        .map(SimulationAuthEntry::from_json)
        .collect()
}
