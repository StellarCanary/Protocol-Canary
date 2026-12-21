//! Typed request/response shapes for the Stellar RPC methods this crate
//! calls: `getNetwork`, `getLatestLedger`, `getHealth`, `getVersionInfo`,
//! `getFeeStats`, `getEvents`, `getLedgers`, `getLedgerEntries`,
//! `getTransactions`, and `simulateTransaction`.
//!
//! These mirror the documented Stellar RPC JSON-RPC methods; XDR-bearing
//! fields stay as base64 strings here; the Soroban runner decodes them
//! with `canary-xdr`/`stellar-xdr` rather than this crate reimplementing
//! that.

use serde::{Deserialize, Serialize};

/// The result of `getHealth`.
///
/// Reference: <https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getHealth>
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetHealthResponse {
    /// Health status reported by the endpoint, such as `"healthy"`.
    pub status: String,
    /// Latest ledger sequence known to the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger: Option<u32>,
    /// Oldest ledger sequence retained by the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger: Option<u32>,
    /// Number of ledgers retained by the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger_retention_window: Option<u32>,
    /// Close time for `latest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger_close_time: Option<String>,
    /// Close time for `oldest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger_close_time: Option<String>,
}

/// The result of `getNetwork`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct NetworkInfo {
    /// Friendbot URL for the network, when the endpoint reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub friendbot_url: Option<String>,
    /// Network passphrase reported by the endpoint.
    pub passphrase: String,
    /// Stellar protocol version reported by the endpoint.
    pub protocol_version: u32,
}

/// The result of `getLatestLedger`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LatestLedger {
    /// Ledger identifier reported by the endpoint.
    pub id: String,
    /// Stellar protocol version for the latest ledger.
    pub protocol_version: u32,
    /// Sequence number of the latest ledger.
    pub sequence: u32,
}

/// The result of `getVersionInfo`.
///
/// Reference: <https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getVersionInfo>
///
/// `version` is the endpoint's own release string; it is not the network
/// protocol version. Use [`VersionInfoResponse::observed_protocol`] for
/// the protocol version the endpoint reports, which is the value a run
/// compares against its target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VersionInfoResponse {
    /// The Stellar RPC release version, for example `29.0.0-b2b7016`.
    pub version: String,
    /// The git commit the endpoint was built from.
    pub commit_hash: String,
    /// The endpoint build timestamp, as the endpoint reports it.
    pub build_timestamp: String,
    /// The bundled Stellar Core version, when the endpoint reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub captive_core_version: Option<String>,
    /// The Stellar protocol version the endpoint reports.
    pub protocol_version: u32,
}

impl VersionInfoResponse {
    /// The observed network protocol version.
    ///
    /// This is the integer a run compares against its target protocol; the
    /// similarly named `version` field is the RPC release string.
    pub fn observed_protocol(&self) -> u32 {
        self.protocol_version
    }
}

/// The result of `getFeeStats`.
///
/// Reference: <https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getFeeStats>
///
/// Fee amounts and transaction counts are string-encoded by the endpoint,
/// so they stay strings here rather than being parsed into integers.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeeStatsResponse {
    /// Inclusion fee distribution for Soroban transactions.
    pub soroban_inclusion_fee: FeeDistribution,
    /// Inclusion fee distribution for all transactions.
    pub inclusion_fee: FeeDistribution,
    /// Latest ledger sequence covered by the reported fee statistics.
    pub latest_ledger: u32,
}

/// One fee distribution in a `getFeeStats` response.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FeeDistribution {
    /// Maximum fee in the distribution, as a string-encoded integer.
    pub max: String,
    /// Minimum fee in the distribution, as a string-encoded integer.
    pub min: String,
    /// Mode fee in the distribution, as a string-encoded integer.
    pub mode: String,
    /// 10th percentile fee, as a string-encoded integer.
    pub p10: String,
    /// 20th percentile fee, as a string-encoded integer.
    pub p20: String,
    /// 30th percentile fee, as a string-encoded integer.
    pub p30: String,
    /// 40th percentile fee, as a string-encoded integer.
    pub p40: String,
    /// 50th percentile fee, as a string-encoded integer.
    pub p50: String,
    /// 60th percentile fee, as a string-encoded integer.
    pub p60: String,
    /// 70th percentile fee, as a string-encoded integer.
    pub p70: String,
    /// 80th percentile fee, as a string-encoded integer.
    pub p80: String,
    /// 90th percentile fee, as a string-encoded integer.
    pub p90: String,
    /// 95th percentile fee, as a string-encoded integer.
    pub p95: String,
    /// 99th percentile fee, as a string-encoded integer.
    pub p99: String,
    /// Number of transactions in the distribution, as a string-encoded integer.
    pub transaction_count: String,
    /// Number of ledgers in the distribution window.
    pub ledger_count: u32,
}

/// Resource budgeting options for `simulateTransaction`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ResourceConfig {
    /// Extra CPU instructions to allow beyond the simulated budget.
    ///
    /// The endpoint applies its own default when this is omitted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub instruction_leeway: Option<u64>,
}

/// The parameters of `simulateTransaction`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationRequest {
    /// A base64-encoded, unsigned `TransactionEnvelope` XDR.
    pub transaction: String,
    /// Optional resource budgeting options; omitted when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub resource_config: Option<ResourceConfig>,
    /// Optional authorization mode (`enforce`, `record`, or
    /// `record_allow_nonroot`); omitted when `None`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub auth_mode: Option<String>,
}

/// One filter for `getEvents`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventFilter {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_ids: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub topics: Option<Vec<Vec<String>>>,
}

/// The result of `getEvents`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EventResponse {
    /// Latest ledger sequence known to the endpoint at response time.
    pub latest_ledger: u32,
    /// Events returned for the request; empty when none matched.
    pub events: Vec<Event>,
}

/// One event in a `getEvents` response.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    /// Ledger sequence in which the event was emitted.
    pub ledger: u32,
    /// Contract ID that emitted the event, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub contract_id: Option<String>,
    /// Event type reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub r#type: Option<String>,
    /// Event topic segments as base64-encoded XDR strings.
    pub topic: Vec<String>,
    /// Event value as a base64-encoded XDR string.
    pub value: String,
}

/// The result of `getLedgers`.
///
/// Reference: <https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getLedgers>
///
/// The range bounds are optional because the endpoint may answer a range it
/// retains nothing of with only `ledgers: []`: an empty range is a valid,
/// successful answer, not a malformed one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetLedgersResponse {
    /// Ledgers in the requested range, in ascending sequence order.
    /// Defaults to an empty list when the endpoint omits the field.
    #[serde(default)]
    pub ledgers: Vec<LedgerHeaderInfo>,
    /// Latest ledger sequence known to the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger: Option<u32>,
    /// Close time for `latest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger_close_time: Option<String>,
    /// Oldest ledger sequence retained by the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger: Option<u32>,
    /// Close time for `oldest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger_close_time: Option<String>,
    /// Opaque cursor for the next page, when the endpoint provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

impl GetLedgersResponse {
    /// Whether the response carries no ledger for the requested range.
    pub fn is_empty(&self) -> bool {
        self.ledgers.is_empty()
    }
}

/// One ledger header in a `getLedgers` response.
///
/// `header_xdr` and `metadata_xdr` stay base64 strings here, like every
/// other XDR-bearing field in this crate; callers decode them with
/// `canary-xdr`/`stellar-xdr` rather than this crate reimplementing XDR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerHeaderInfo {
    /// Hex-encoded ledger hash.
    pub hash: String,
    /// The ledger's sequence number.
    pub sequence: u32,
    /// The ledger's closing time as the endpoint reports it — a
    /// string-encoded Unix timestamp, not a number.
    pub ledger_close_time: String,
    /// Base64-encoded `LedgerHeader` XDR.
    pub header_xdr: String,
    /// Base64-encoded `LedgerCloseMeta` XDR, when the endpoint includes it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub metadata_xdr: Option<String>,
}

/// The result of `getLedgerEntries`.
///
/// Reference: <https://developers.stellar.org/docs/data/apis/rpc/api-reference/methods/getLedgerEntries>
///
/// An entry the endpoint does not have is simply absent from `entries`;
/// an empty list is a successful answer, not a malformed one.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetLedgerEntriesResponse {
    /// The ledger entries found for the requested keys.
    #[serde(default)]
    pub entries: Vec<LedgerEntryResult>,
    /// The latest ledger known to the endpoint, when it reports one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger: Option<u32>,
}

impl GetLedgerEntriesResponse {
    /// Whether the endpoint returned no entry for the requested keys.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

/// One ledger entry in a `getLedgerEntries` response.
///
/// `key` and `xdr` stay base64 strings here, like every other XDR-bearing
/// field in this crate; callers decode them with `canary-xdr`/`stellar-xdr`
/// rather than this crate reimplementing XDR.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct LedgerEntryResult {
    /// Base64-encoded `LedgerKey` XDR for the entry.
    pub key: String,
    /// Base64-encoded `LedgerEntry` XDR.
    pub xdr: String,
    /// The ledger sequence in which the entry was last modified.
    pub last_modified_ledger_seq: u32,
    /// The ledger sequence after which the entry expires, when the entry
    /// is a temporary Soroban entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub live_until_ledger_seq: Option<u32>,
}

/// The result of `getTransactions`.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTransactionsResponse {
    /// Latest ledger sequence known to the endpoint at response time.
    pub latest_ledger: u32,
    /// Transactions returned for the request; empty when none matched.
    pub transactions: Vec<Transaction>,
    /// Opaque cursor for the next page, when the endpoint provides one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub cursor: Option<String>,
}

/// Transaction status values returned by Stellar RPC's `getTransaction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum TransactionStatus {
    /// The transaction was included and applied successfully.
    Success,
    /// The transaction hash is outside the node's retained history.
    NotFound,
    /// The transaction was included but failed to apply.
    Failed,
}

/// The result of `getTransaction`.
///
/// XDR fields remain base64 strings for decoding by `canary-xdr`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GetTransactionResponse {
    /// Transaction status reported by the endpoint.
    pub status: TransactionStatus,
    /// Transaction hash, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tx_hash: Option<String>,
    /// Ledger sequence containing the transaction, when available.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ledger: Option<u32>,
    /// Latest ledger sequence known to the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger: Option<u32>,
    /// Close time for `latest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger_close_time: Option<String>,
    /// Oldest ledger sequence retained by the endpoint, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger: Option<u32>,
    /// Close time for `oldest_ledger`, as reported by the endpoint, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub oldest_ledger_close_time: Option<String>,
    /// Base64-encoded transaction envelope XDR, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub envelope_xdr: Option<String>,
    /// Base64-encoded transaction result XDR, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_xdr: Option<String>,
    /// Base64-encoded transaction result meta XDR, when present.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub result_meta_xdr: Option<String>,
}

/// One transaction in a `getTransactions` response.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Transaction {
    /// Ledger sequence containing the transaction.
    pub ledger: u32,
    /// Transaction status as reported by the endpoint.
    pub status: String,
}

/// Status values returned by Stellar RPC's `sendTransaction`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum SendTransactionStatus {
    /// The transaction was accepted into the node's queue and is pending.
    Pending,
    /// The transaction hash was already submitted.
    Duplicate,
    /// The node is busy and the transaction should be retried later.
    TryAgainLater,
    /// The transaction was rejected before submission.
    Error,
}

/// The result of `sendTransaction`.
///
/// XDR fields remain base64 strings for decoding by `canary-xdr`, matching
/// the other transaction models in this crate.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SendTransactionResponse {
    /// Transaction status reported by the endpoint.
    pub status: SendTransactionStatus,
    /// Hex-encoded transaction hash.
    pub hash: String,
    /// Latest ledger sequence known to the endpoint at submission time.
    pub latest_ledger: u32,
    /// Close time for `latest_ledger`, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub latest_ledger_close_time: Option<String>,
    /// Base64-encoded transaction result XDR when submission failed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_result_xdr: Option<String>,
    /// Base64-encoded diagnostic event XDR entries, when reported.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic_events_xdr: Option<Vec<String>>,
}

#[cfg(test)]
mod send_transaction_tests {
    use super::{SendTransactionResponse, SendTransactionStatus};

    #[test]
    fn send_transaction_status_deserializes_each_variant() {
        for (status, expected) in [
            ("PENDING", SendTransactionStatus::Pending),
            ("DUPLICATE", SendTransactionStatus::Duplicate),
            ("TRY_AGAIN_LATER", SendTransactionStatus::TryAgainLater),
            ("ERROR", SendTransactionStatus::Error),
        ] {
            let decoded: SendTransactionStatus = serde_json::from_value(serde_json::json!(status))
                .expect("known sendTransaction status");
            assert_eq!(decoded, expected);
        }
    }

    #[test]
    fn send_transaction_response_round_trips_all_fields() {
        let response = SendTransactionResponse {
            status: SendTransactionStatus::Error,
            hash: "a".repeat(64),
            latest_ledger: 4519945,
            latest_ledger_close_time: Some("1700000000".to_string()),
            error_result_xdr: Some("AAAA".to_string()),
            diagnostic_events_xdr: Some(vec!["BBBB".to_string(), "CCCC".to_string()]),
        };
        let value = serde_json::to_value(&response).expect("serializes");
        assert_eq!(value["status"], "ERROR");
        assert_eq!(value["hash"], "a".repeat(64));
        assert_eq!(value["latestLedger"], 4519945);
        assert_eq!(value["latestLedgerCloseTime"], "1700000000");
        assert_eq!(value["errorResultXdr"], "AAAA");
        assert_eq!(
            value["diagnosticEventsXdr"],
            serde_json::json!(["BBBB", "CCCC"])
        );

        let round_tripped: SendTransactionResponse =
            serde_json::from_value(value).expect("round-trips");
        assert_eq!(round_tripped, response);
    }

    #[test]
    fn send_transaction_response_omits_absent_optional_fields() {
        let response = SendTransactionResponse {
            status: SendTransactionStatus::Pending,
            hash: "b".repeat(64),
            latest_ledger: 100,
            latest_ledger_close_time: None,
            error_result_xdr: None,
            diagnostic_events_xdr: None,
        };
        let value = serde_json::to_value(&response).expect("serializes");
        assert_eq!(
            value,
            serde_json::json!({
                "status": "PENDING",
                "hash": "b".repeat(64),
                "latestLedger": 100
            })
        );
    }
}

#[cfg(test)]
mod transaction_tests {
    use super::{GetTransactionResponse, TransactionStatus};

    #[test]
    fn deserializes_each_transaction_status_and_optional_xdr() {
        for (status, expected) in [
            ("SUCCESS", TransactionStatus::Success),
            ("NOT_FOUND", TransactionStatus::NotFound),
            ("FAILED", TransactionStatus::Failed),
        ] {
            let response: GetTransactionResponse = serde_json::from_value(serde_json::json!({
                "status": status,
                "resultXdr": "AAAA",
                "resultMetaXdr": "BBBB",
                "envelopeXdr": "CCCC"
            }))
            .expect("known transaction status");
            assert_eq!(response.status, expected);
            assert_eq!(response.result_xdr.as_deref(), Some("AAAA"));
            assert_eq!(response.result_meta_xdr.as_deref(), Some("BBBB"));
            assert_eq!(response.envelope_xdr.as_deref(), Some("CCCC"));
        }
    }
}

/// The result of `simulateTransaction`.
///
/// Only the fields this project's fixtures currently assert on are
/// modeled; unrecognized fields are ignored rather than rejected (see the
/// project's rule that an unrelated new optional field must not break a
/// check).
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationResponse {
    /// Latest ledger sequence known to the endpoint at simulation time.
    pub latest_ledger: u32,
    /// Simulation error message; absent or `None` when simulation succeeded.
    #[serde(default)]
    pub error: Option<String>,
    /// Base64-encoded Soroban transaction data XDR, when returned.
    #[serde(default)]
    pub transaction_data: Option<String>,
    /// Minimum resource fee reported by the endpoint, as a string-encoded integer, when present.
    #[serde(default)]
    pub min_resource_fee: Option<String>,
    /// Per-invocation simulation results; defaults to empty when omitted.
    #[serde(default)]
    pub results: Vec<SimulationResult>,
}

/// One entry of a `simulateTransaction` response's `results` array.
///
/// Models `auth` and `xdr`; any future addition is ignored rather than
/// rejected, per the rule that an unrelated new optional field must not
/// break a check.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SimulationResult {
    /// The authorization entries the simulation reports as required,
    /// exactly as the endpoint returned them, so that fields this model
    /// does not name (nonce, signature, rootInvocation, ...) stay
    /// assertable downstream (CA-01 section 4.1).
    #[serde(default)]
    pub auth: Vec<serde_json::Value>,
    /// Base64-encoded `ScVal` XDR return value for this invocation, when
    /// returned by the endpoint.
    #[serde(default)]
    pub xdr: Option<String>,
}

impl SimulationResponse {
    pub fn succeeded(&self) -> bool {
        self.error.is_none()
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    #[test]
    fn network_info_deserializes_camel_case_fields() {
        let json = r#"{"friendbotUrl":"https://friendbot.stellar.org","passphrase":"Test SDF Network ; September 2015","protocolVersion":28}"#;
        let info: NetworkInfo = serde_json::from_str(json).unwrap();
        assert_eq!(info.protocol_version, 28);
        assert_eq!(
            info.friendbot_url.as_deref(),
            Some("https://friendbot.stellar.org")
        );
    }

    #[test]
    fn network_info_tolerates_missing_optional_friendbot_url() {
        let json = r#"{"passphrase":"Public Global Stellar Network ; September 2015","protocolVersion":28}"#;
        let info: NetworkInfo = serde_json::from_str(json).unwrap();
        assert!(info.friendbot_url.is_none());
    }

    #[test]
    fn network_info_tolerates_unrecognized_extra_fields() {
        let json = r#"{"passphrase":"x","protocolVersion":28,"someNewField":true}"#;
        let info: NetworkInfo = serde_json::from_str(json).unwrap();
        assert_eq!(info.protocol_version, 28);
    }

    #[test]
    fn simulation_request_omits_absent_options() {
        let request = SimulationRequest {
            transaction: "AAAA".to_string(),
            resource_config: None,
            auth_mode: None,
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json, json!({"transaction": "AAAA"}));
    }

    #[test]
    fn simulation_request_serializes_resource_config_and_auth_mode() {
        let request = SimulationRequest {
            transaction: "AAAA".to_string(),
            resource_config: Some(ResourceConfig {
                instruction_leeway: Some(50000),
            }),
            auth_mode: Some("record".to_string()),
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(
            json,
            json!({
                "transaction": "AAAA",
                "resourceConfig": {"instructionLeeway": 50000},
                "authMode": "record"
            })
        );
    }

    #[test]
    fn simulation_request_omits_empty_resource_config_leeway() {
        let request = SimulationRequest {
            transaction: "AAAA".to_string(),
            resource_config: Some(ResourceConfig {
                instruction_leeway: None,
            }),
            auth_mode: None,
        };
        let json = serde_json::to_value(&request).unwrap();
        assert_eq!(json, json!({"transaction": "AAAA", "resourceConfig": {}}));
    }

    #[test]
    fn simulation_response_reports_failure_when_error_is_present() {
        let json = r#"{"latestLedger":100,"error":"host invocation failed"}"#;
        let resp: SimulationResponse = serde_json::from_str(json).unwrap();
        assert!(!resp.succeeded());
    }

    #[test]
    fn simulation_response_reports_success_when_error_is_absent() {
        let json = r#"{"latestLedger":100,"transactionData":"AAAA"}"#;
        let resp: SimulationResponse = serde_json::from_str(json).unwrap();
        assert!(resp.succeeded());
    }

    #[test]
    fn simulation_response_defaults_results_to_empty() {
        let json = r#"{"latestLedger":100,"transactionData":"AAAA"}"#;
        let resp: SimulationResponse = serde_json::from_str(json).unwrap();
        assert!(resp.results.is_empty());
    }

    #[test]
    fn simulation_response_parses_results_auth_entries_verbatim() {
        let json = r#"{
            "latestLedger": 100,
            "transactionData": "AAAA",
            "results": [{
                "auth": [{
                    "address": "CAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
                    "nonce": 42,
                    "signature": {"tag": "v0", "entries": []},
                    "rootInvocation": {"functionName": "hello", "subInvocations": []}
                }],
                "xdr": "AAAA"
            }]
        }"#;
        let resp: SimulationResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.results.len(), 1);
        assert_eq!(resp.results[0].auth.len(), 1);
        assert_eq!(resp.results[0].auth[0]["nonce"], serde_json::json!(42));
        assert_eq!(
            resp.results[0].auth[0]["rootInvocation"]["functionName"],
            serde_json::json!("hello")
        );
    }

    #[test]
    fn event_response_parses_with_events() {
        let json = r#"{
            "latestLedger": 1000,
            "events": [
                {
                    "ledger": 100,
                    "contractId": "AAA",
                    "type": "contract",
                    "topic": ["AAA", "BBB"],
                    "value": "CCCC"
                }
            ]
        }"#;
        let resp: EventResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.latest_ledger, 1000);
        assert_eq!(resp.events.len(), 1);
        assert_eq!(resp.events[0].ledger, 100);
        assert_eq!(resp.events[0].contract_id, Some("AAA".to_string()));
        assert_eq!(resp.events[0].r#type, Some("contract".to_string()));
        assert_eq!(
            resp.events[0].topic,
            vec!["AAA".to_string(), "BBB".to_string()]
        );
        assert_eq!(resp.events[0].value, "CCCC");
    }

    #[test]
    fn event_filter_serializes_camel_case() {
        let filter = EventFilter {
            r#type: Some("contract".to_string()),
            contract_ids: Some(vec!["AAA".to_string()]),
            topics: Some(vec![vec!["BBB".to_string()]]),
        };
        let json = serde_json::to_string(&filter).unwrap();
        assert!(json.contains("type"));
        assert!(json.contains("contractIds"));
        assert!(json.contains("topics"));
    }

    #[test]
    fn get_ledgers_response_parses_the_ledger_list_and_sequence_numbers() {
        let json = r#"{
            "ledgers": [
                {
                    "hash": "26a4b6c1",
                    "sequence": 456,
                    "ledgerCloseTime": "1722464376",
                    "headerXdr": "AAAA",
                    "metadataXdr": "BBBB"
                },
                {
                    "hash": "26a4b6c2",
                    "sequence": 457,
                    "ledgerCloseTime": "1722464377",
                    "headerXdr": "CCCC"
                }
            ],
            "latestLedger": 500,
            "latestLedgerCloseTime": "1722464400",
            "oldestLedger": 1,
            "oldestLedgerCloseTime": "1722460000",
            "cursor": "457"
        }"#;
        let response: GetLedgersResponse = serde_json::from_str(json).unwrap();
        assert!(!response.is_empty());
        assert_eq!(response.ledgers.len(), 2);
        assert_eq!(response.ledgers[0].sequence, 456);
        assert_eq!(response.ledgers[1].sequence, 457);
        assert_eq!(response.ledgers[0].ledger_close_time, "1722464376");
        assert_eq!(response.ledgers[0].header_xdr, "AAAA");
        assert_eq!(response.ledgers[0].metadata_xdr.as_deref(), Some("BBBB"));
        assert!(response.ledgers[1].metadata_xdr.is_none());
        assert_eq!(response.latest_ledger, Some(500));
        assert_eq!(response.oldest_ledger, Some(1));
        assert_eq!(response.cursor.as_deref(), Some("457"));
    }

    #[test]
    fn get_ledgers_response_tolerates_an_empty_range() {
        for json in [
            r#"{"ledgers": []}"#,
            r#"{"ledgers": [], "latestLedger": 500, "oldestLedger": 1}"#,
        ] {
            let response: GetLedgersResponse = serde_json::from_str(json).unwrap();
            assert!(response.is_empty(), "{json}");
        }
    }

    #[test]
    fn get_ledgers_response_tolerates_unrecognized_extra_fields() {
        let json = r#"{
            "ledgers": [{
                "hash": "26a4b6c1",
                "sequence": 456,
                "ledgerCloseTime": "1722464376",
                "headerXdr": "AAAA",
                "someNewField": true
            }],
            "someOtherNewField": { "nested": 1 }
        }"#;
        let response: GetLedgersResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.ledgers.len(), 1);
    }

    #[test]
    fn get_ledgers_response_requires_the_header_fields_it_asserts_on() {
        // Each case drops one field from an otherwise complete ledger entry.
        for (missing, json) in [
            (
                "sequence",
                r#"{"ledgers":[{"hash":"abc","ledgerCloseTime":"1722464376","headerXdr":"AAAA"}]}"#,
            ),
            (
                "ledgerCloseTime",
                r#"{"ledgers":[{"hash":"abc","sequence":1,"headerXdr":"AAAA"}]}"#,
            ),
            (
                "headerXdr",
                r#"{"ledgers":[{"hash":"abc","sequence":1,"ledgerCloseTime":"1722464376"}]}"#,
            ),
            (
                "hash",
                r#"{"ledgers":[{"sequence":1,"ledgerCloseTime":"1722464376","headerXdr":"AAAA"}]}"#,
            ),
        ] {
            let err = serde_json::from_str::<GetLedgersResponse>(json)
                .expect_err(&format!("missing {missing} must not deserialize"));
            assert!(err.to_string().contains(missing), "{missing}: {err}");
        }
    }

    #[test]
    fn get_ledgers_response_serializes_back_to_camel_case() {
        let json = r#"{"ledgers":[{"hash":"abc","sequence":7,"ledgerCloseTime":"1722464376","headerXdr":"AAAA"}],"latestLedger":9,"cursor":"7"}"#;
        let response: GetLedgersResponse = serde_json::from_str(json).unwrap();
        let roundtripped = serde_json::to_string(&response).unwrap();
        assert!(
            roundtripped.contains("\"ledgerCloseTime\""),
            "{roundtripped}"
        );
        assert!(roundtripped.contains("\"headerXdr\""), "{roundtripped}");
        assert!(roundtripped.contains("\"latestLedger\""), "{roundtripped}");
        let reparsed: GetLedgersResponse = serde_json::from_str(&roundtripped).unwrap();
        assert_eq!(reparsed, response);
    }

    #[test]
    fn get_transactions_response_parses_with_transactions() {
        let json = r#"{
            "latestLedger": 1000,
            "transactions": [
                {
                    "ledger": 100,
                    "status": "SUCCESS"
                }
            ],
            "cursor": "some-cursor"
        }"#;
        let resp: GetTransactionsResponse = serde_json::from_str(json).unwrap();
        assert_eq!(resp.latest_ledger, 1000);
        assert_eq!(resp.transactions.len(), 1);
        assert_eq!(resp.transactions[0].ledger, 100);
        assert_eq!(resp.transactions[0].status, "SUCCESS");
        assert_eq!(resp.cursor, Some("some-cursor".to_string()));
    }

    #[test]
    fn version_info_parses_the_observed_protocol_and_build_fields() {
        let json = r#"{
            "version": "29.0.0-b2b7016",
            "commitHash": "b2b701685c79aee17fe4eb22dbd08a5dfd11594d",
            "buildTimestamp": "2026-09-22T14:52:44",
            "captiveCoreVersion": "stellar-core 29.0.0 (b2b7016)",
            "protocolVersion": 29
        }"#;
        let info: VersionInfoResponse = serde_json::from_str(json).unwrap();
        assert_eq!(info.version, "29.0.0-b2b7016");
        assert_eq!(info.commit_hash, "b2b701685c79aee17fe4eb22dbd08a5dfd11594d");
        assert_eq!(info.build_timestamp, "2026-09-22T14:52:44");
        assert_eq!(
            info.captive_core_version.as_deref(),
            Some("stellar-core 29.0.0 (b2b7016)")
        );
        assert_eq!(info.observed_protocol(), 29);
    }

    #[test]
    fn version_info_does_not_confuse_the_release_string_with_the_protocol() {
        let json = r#"{
            "version": "29.0.0",
            "commitHash": "abc",
            "buildTimestamp": "2026-09-22T14:52:44",
            "protocolVersion": 28
        }"#;
        let info: VersionInfoResponse = serde_json::from_str(json).unwrap();
        assert_eq!(info.version, "29.0.0");
        assert_eq!(info.observed_protocol(), 28);
    }

    #[test]
    fn version_info_requires_an_integer_protocol_version() {
        let json = r#"{
            "version": "29.0.0",
            "commitHash": "abc",
            "buildTimestamp": "2026-09-22T14:52:44",
            "protocolVersion": "29"
        }"#;
        let err = serde_json::from_str::<VersionInfoResponse>(json).unwrap_err();
        assert!(err.to_string().contains("invalid type"), "{err}");
        assert!(err.to_string().contains("u32"), "{err}");
    }

    #[test]
    fn version_info_tolerates_unrecognized_extra_fields() {
        let json = r#"{
            "version": "29.0.0",
            "commitHash": "abc",
            "buildTimestamp": "2026-09-22T14:52:44",
            "protocolVersion": 29,
            "someNewField": true
        }"#;
        let info: VersionInfoResponse = serde_json::from_str(json).unwrap();
        assert_eq!(info.observed_protocol(), 29);
    }

    fn fee_distribution(multiplier: u32) -> serde_json::Value {
        json!({
            "max": format!("{}", 100 * multiplier),
            "min": format!("{multiplier}"),
            "mode": format!("{}", 10 * multiplier),
            "p10": format!("{}", 2 * multiplier),
            "p20": format!("{}", 3 * multiplier),
            "p30": format!("{}", 4 * multiplier),
            "p40": format!("{}", 5 * multiplier),
            "p50": format!("{}", 6 * multiplier),
            "p60": format!("{}", 7 * multiplier),
            "p70": format!("{}", 8 * multiplier),
            "p80": format!("{}", 9 * multiplier),
            "p90": format!("{}", 11 * multiplier),
            "p95": format!("{}", 12 * multiplier),
            "p99": format!("{}", 13 * multiplier),
            "transactionCount": format!("{}", 20 * multiplier),
            "ledgerCount": 50
        })
    }

    #[test]
    fn fee_stats_parses_both_distributions_and_counts() {
        let json = json!({
            "sorobanInclusionFee": fee_distribution(2),
            "inclusionFee": fee_distribution(1),
            "latestLedger": 4519945
        })
        .to_string();
        let stats: FeeStatsResponse = serde_json::from_str(&json).unwrap();
        assert_eq!(stats.latest_ledger, 4519945);
        assert_eq!(stats.soroban_inclusion_fee.max, "200");
        assert_eq!(stats.soroban_inclusion_fee.p99, "26");
        assert_eq!(stats.soroban_inclusion_fee.transaction_count, "40");
        assert_eq!(stats.soroban_inclusion_fee.ledger_count, 50);
        assert_eq!(stats.inclusion_fee.min, "1");
        assert_eq!(stats.inclusion_fee.p50, "6");
    }

    #[test]
    fn fee_stats_requires_both_distributions() {
        let json = json!({
            "sorobanInclusionFee": fee_distribution(1),
            "latestLedger": 4519945
        })
        .to_string();
        let err = serde_json::from_str::<FeeStatsResponse>(&json).unwrap_err();
        assert!(err.to_string().contains("inclusionFee"), "{err}");
    }

    #[test]
    fn fee_stats_rejects_a_string_where_a_numeric_field_belongs() {
        let json = json!({
            "sorobanInclusionFee": fee_distribution(1),
            "inclusionFee": fee_distribution(1),
            "latestLedger": "4519945"
        })
        .to_string();
        let err = serde_json::from_str::<FeeStatsResponse>(&json).unwrap_err();
        assert!(err.to_string().contains("invalid type"), "{err}");
        assert!(err.to_string().contains("u32"), "{err}");
    }

    #[test]
    fn fee_stats_rejects_a_string_ledger_count() {
        let mut distribution = fee_distribution(1);
        distribution["ledgerCount"] = json!("50");
        let json = json!({
            "sorobanInclusionFee": distribution.clone(),
            "inclusionFee": distribution,
            "latestLedger": 4519945
        })
        .to_string();
        let err = serde_json::from_str::<FeeStatsResponse>(&json).unwrap_err();
        assert!(err.to_string().contains("invalid type"), "{err}");
        assert!(err.to_string().contains("u32"), "{err}");
    }

    #[test]
    fn ledger_entries_parse_base64_entries_and_optional_expiry() {
        let json = r#"{
            "entries": [
                {
                    "key": "AAAAAA==",
                    "xdr": "BBBBBB==",
                    "lastModifiedLedgerSeq": 123,
                    "liveUntilLedgerSeq": 456
                },
                {
                    "key": "CCCCCC==",
                    "xdr": "DDDDDD==",
                    "lastModifiedLedgerSeq": 124
                }
            ],
            "latestLedger": 500
        }"#;
        let response: GetLedgerEntriesResponse = serde_json::from_str(json).unwrap();
        assert!(!response.is_empty());
        assert_eq!(response.latest_ledger, Some(500));
        assert_eq!(response.entries.len(), 2);
        assert_eq!(response.entries[0].key, "AAAAAA==");
        assert_eq!(response.entries[0].xdr, "BBBBBB==");
        assert_eq!(response.entries[0].last_modified_ledger_seq, 123);
        assert_eq!(response.entries[0].live_until_ledger_seq, Some(456));
        assert!(response.entries[1].live_until_ledger_seq.is_none());
    }

    #[test]
    fn ledger_entries_tolerate_an_empty_result() {
        for json in [
            r#"{"entries": []}"#,
            r#"{"entries": [], "latestLedger": 500}"#,
        ] {
            let response: GetLedgerEntriesResponse = serde_json::from_str(json).unwrap();
            assert!(response.is_empty(), "{json}");
        }
    }

    #[test]
    fn ledger_entries_require_the_entry_fields_the_model_names() {
        for (missing, json) in [
            (
                "key",
                r#"{"entries":[{"xdr":"BBBBBB==","lastModifiedLedgerSeq":123}]}"#,
            ),
            (
                "xdr",
                r#"{"entries":[{"key":"AAAAAA==","lastModifiedLedgerSeq":123}]}"#,
            ),
            (
                "lastModifiedLedgerSeq",
                r#"{"entries":[{"key":"AAAAAA==","xdr":"BBBBBB=="}]}"#,
            ),
        ] {
            let err = serde_json::from_str::<GetLedgerEntriesResponse>(json)
                .expect_err(&format!("missing {missing} must not deserialize"));
            assert!(err.to_string().contains(missing), "{missing}: {err}");
        }
    }

    #[test]
    fn ledger_entries_tolerate_unrecognized_extra_fields() {
        let json = r#"{
            "entries": [{
                "key": "AAAAAA==",
                "xdr": "BBBBBB==",
                "lastModifiedLedgerSeq": 123,
                "someNewField": true
            }],
            "someOtherNewField": 1
        }"#;
        let response: GetLedgerEntriesResponse = serde_json::from_str(json).unwrap();
        assert_eq!(response.entries.len(), 1);
    }
}
