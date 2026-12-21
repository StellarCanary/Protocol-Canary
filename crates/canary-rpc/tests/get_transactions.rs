//! Mock-server integration tests for `HttpRpcClient::get_transactions`.

use canary_rpc::{HttpRpcClient, RpcClient, RpcError};
use serde_json::json;
use wiremock::matchers::{body_json, method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

fn success_envelope(result: serde_json::Value) -> ResponseTemplate {
    ResponseTemplate::new(200).set_body_json(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "result": result
    }))
}

#[tokio::test]
async fn get_transactions_sends_params_without_pagination_and_parses_result() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransactions",
            "params": { "startLedger": 100 }
        })))
        .respond_with(success_envelope(json!({
            "latestLedger": 150,
            "transactions": [
                { "ledger": 100, "status": "SUCCESS" },
                { "ledger": 101, "status": "FAILED" }
            ],
            "cursor": "101-1"
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let response = client
        .get_transactions(100, None, None)
        .await
        .expect("get_transactions succeeds");

    assert_eq!(response.latest_ledger, 150);
    assert_eq!(response.transactions.len(), 2);
    assert_eq!(response.transactions[0].ledger, 100);
    assert_eq!(response.transactions[0].status, "SUCCESS");
    assert_eq!(response.transactions[1].ledger, 101);
    assert_eq!(response.transactions[1].status, "FAILED");
    assert_eq!(response.cursor.as_deref(), Some("101-1"));
}

#[tokio::test]
async fn get_transactions_forwards_pagination_cursor_and_limit() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransactions",
            "params": {
                "startLedger": 100,
                "pagination": { "cursor": "101-1", "limit": 25 }
            }
        })))
        .respond_with(success_envelope(json!({
            "latestLedger": 150,
            "transactions": [],
            "cursor": "125-0"
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let response = client
        .get_transactions(100, Some("101-1"), Some(25))
        .await
        .expect("paginated get_transactions succeeds");

    assert!(response.transactions.is_empty());
    assert_eq!(response.cursor.as_deref(), Some("125-0"));
}

#[tokio::test]
async fn get_transactions_rejects_invalid_start_ledger_or_limit_before_sending() {
    let server = MockServer::start().await;
    let client = HttpRpcClient::new(server.uri());

    let err_ledger = client
        .get_transactions(0, None, None)
        .await
        .expect_err("startLedger 0 must fail");
    assert!(matches!(err_ledger, RpcError::InvalidArgument { .. }));

    for bad_limit in [0, 10_001] {
        let err_limit = client
            .get_transactions(1, None, Some(bad_limit))
            .await
            .expect_err("out-of-range limit must fail");
        assert!(matches!(err_limit, RpcError::InvalidArgument { .. }));
    }

    let requests = server.received_requests().await.unwrap();
    assert!(
        requests.is_empty(),
        "invalid params must not send HTTP calls"
    );
}

#[tokio::test]
async fn get_transactions_rejects_missing_required_fields_and_maps_json_rpc_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(success_envelope(json!({ "latestLedger": 150 })))
        .up_to_n_times(1)
        .mount(&server)
        .await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32601, "message": "Method not found" }
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let missing_err = client
        .get_transactions(1, None, None)
        .await
        .expect_err("missing transactions field must fail");
    assert!(matches!(missing_err, RpcError::InvalidResponse { .. }));

    let rpc_err = client
        .get_transactions(1, None, None)
        .await
        .expect_err("method not found must map to MethodNotAvailable");
    assert!(matches!(rpc_err, RpcError::MethodNotAvailable { .. }));
}
