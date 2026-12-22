//! Mock-server integration tests for `HttpRpcClient::get_transaction`.

use canary_rpc::{HttpRpcClient, RpcClient, RpcError, TransactionStatus};
use serde_json::json;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const VALID_HASH: &str = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

fn success_envelope(result: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": result
    }))
}

#[tokio::test]
async fn get_transaction_sends_hash_and_parses_success_response() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransaction",
            "params": { "hash": VALID_HASH }
        })))
        .respond_with(success_envelope(json!({
            "status": "SUCCESS",
            "txHash": VALID_HASH,
            "ledger": 420,
            "latestLedger": 500,
            "latestLedgerCloseTime": "1722464400",
            "oldestLedger": 1,
            "oldestLedgerCloseTime": "1722460000",
            "envelopeXdr": "AAAA",
            "resultXdr": "BBBB",
            "resultMetaXdr": "CCCC"
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let response = client
        .get_transaction(VALID_HASH)
        .await
        .expect("get_transaction succeeds");

    assert_eq!(response.status, TransactionStatus::Success);
    assert_eq!(response.tx_hash.as_deref(), Some(VALID_HASH));
    assert_eq!(response.ledger, Some(420));
    assert_eq!(response.latest_ledger, Some(500));
    assert_eq!(response.envelope_xdr.as_deref(), Some("AAAA"));
    assert_eq!(response.result_xdr.as_deref(), Some("BBBB"));
    assert_eq!(response.result_meta_xdr.as_deref(), Some("CCCC"));
}

#[tokio::test]
async fn get_transaction_parses_not_found_and_failed_statuses() {
    for (status_str, expected) in [
        ("NOT_FOUND", TransactionStatus::NotFound),
        ("FAILED", TransactionStatus::Failed),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(success_envelope(json!({
                "status": status_str,
                "latestLedger": 500
            })))
            .mount(&server)
            .await;

        let client = HttpRpcClient::new(server.uri());
        let response = client
            .get_transaction(VALID_HASH)
            .await
            .expect("get_transaction parses status");

        assert_eq!(response.status, expected);
        assert_eq!(response.latest_ledger, Some(500));
        assert!(response.envelope_xdr.is_none());
    }
}

#[tokio::test]
async fn get_transaction_rejects_invalid_hash_without_sending_request() {
    let server = MockServer::start().await;
    let client = HttpRpcClient::new(server.uri());

    for bad in [
        "",
        "abc",
        "zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz",
    ] {
        let err = client
            .get_transaction(bad)
            .await
            .expect_err("invalid hash must fail");
        assert!(
            matches!(err, RpcError::InvalidArgument { .. }),
            "{bad:?}: {err:?}"
        );
    }

    let requests = server.received_requests().await.unwrap();
    assert!(requests.is_empty(), "invalid hash must not send HTTP calls");
}

#[tokio::test]
async fn get_transaction_rejects_invalid_status_or_missing_fields() {
    for payload in [
        json!({ "status": "PENDING" }),
        json!({ "latestLedger": 500 }),
    ] {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(success_envelope(payload))
            .mount(&server)
            .await;

        let client = HttpRpcClient::new(server.uri());
        let err = client
            .get_transaction(VALID_HASH)
            .await
            .expect_err("malformed response must fail");
        assert!(matches!(err, RpcError::InvalidResponse { .. }), "{err:?}");
    }
}

#[tokio::test]
async fn get_transaction_maps_json_rpc_error_payloads() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32602, "message": "invalid params" }
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let err = client
        .get_transaction(VALID_HASH)
        .await
        .expect_err("JSON-RPC error must fail");
    assert!(matches!(err, RpcError::JsonRpcError { code: -32602, .. }));
}

#[tokio::test]
async fn get_transaction_parses_populated_failed_response() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransaction",
            "params": { "hash": VALID_HASH }
        })))
        .respond_with(success_envelope(json!({
            "status": "FAILED",
            "txHash": VALID_HASH,
            "ledger": 421,
            "latestLedger": 500,
            "envelopeXdr": "AAAA",
            "resultXdr": "BBBB",
            "resultMetaXdr": "CCCC"
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let response = client
        .get_transaction(VALID_HASH)
        .await
        .expect("populated FAILED response succeeds");

    assert_eq!(response.status, TransactionStatus::Failed);
    assert_eq!(response.tx_hash.as_deref(), Some(VALID_HASH));
    assert_eq!(response.ledger, Some(421));
    assert_eq!(response.latest_ledger, Some(500));
    assert_eq!(response.envelope_xdr.as_deref(), Some("AAAA"));
    assert_eq!(response.result_xdr.as_deref(), Some("BBBB"));
    assert_eq!(response.result_meta_xdr.as_deref(), Some("CCCC"));
}

#[tokio::test]
async fn get_transaction_rejects_malformed_json_body() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_string("{not-json"))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let err = client
        .get_transaction(VALID_HASH)
        .await
        .expect_err("non-JSON body must fail");
    assert!(matches!(err, RpcError::InvalidJson { .. }), "{err:?}");
}
