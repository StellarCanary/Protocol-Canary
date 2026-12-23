//! Mock-server integration tests for `getTransactions`: the typed
//! `HttpRpcClient::get_transactions` call, and fixtures run end to end
//! through [`DefaultRpcRunner`].

use std::path::Path;

use canary_core::{
    CacheStore, CompatibilityResult, ExecutionContext, FixtureStore, GitContext, NetworkContext,
    NetworkName, ProjectContext, ProjectType, ProtocolVersion, RunOptions, Status,
};
use canary_fixtures::parse_fixture_str;
use canary_rpc::{
    DefaultRpcRunner, HttpRpcClient, RpcClient, RpcError, RpcFixture, RpcMethod, RpcRunner,
};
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
            "id": 2,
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

#[tokio::test]
async fn get_transactions_multi_page_cursor_flow() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransactions",
            "params": { "startLedger": 100, "pagination": { "limit": 1 } }
        })))
        .respond_with(success_envelope(json!({
            "latestLedger": 150,
            "transactions": [
                { "ledger": 100, "status": "SUCCESS" }
            ],
            "cursor": "100-1"
        })))
        .mount(&server)
        .await;

    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "getTransactions",
            "params": {
                "startLedger": 100,
                "pagination": { "cursor": "100-1", "limit": 1 }
            }
        })))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 2,
            "result": {
                "latestLedger": 150,
                "transactions": [
                    { "ledger": 101, "status": "FAILED" }
                ],
                "cursor": "101-1"
            }
        })))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let page1 = client
        .get_transactions(100, None, Some(1))
        .await
        .expect("page 1 succeeds");
    assert_eq!(page1.transactions.len(), 1);
    assert_eq!(page1.transactions[0].status, "SUCCESS");

    let page2 = client
        .get_transactions(100, page1.cursor.as_deref(), Some(1))
        .await
        .expect("page 2 succeeds");
    assert_eq!(page2.transactions.len(), 1);
    assert_eq!(page2.transactions[0].ledger, 101);
    assert_eq!(page2.transactions[0].status, "FAILED");
    assert_eq!(page2.cursor.as_deref(), Some("101-1"));
}

#[tokio::test]
async fn get_transactions_rejects_http_400_without_retrying() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .respond_with(ResponseTemplate::new(400))
        .mount(&server)
        .await;

    let client = HttpRpcClient::new(server.uri());
    let err = client
        .get_transactions(100, None, None)
        .await
        .expect_err("HTTP 400 must fail");
    assert!(matches!(err, RpcError::InvalidResponse { .. }), "{err:?}");

    let requests = server.received_requests().await.unwrap();
    assert_eq!(requests.len(), 1, "HTTP 400 must not be retried");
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
        fixtures: FixtureStore::default(),
        git: GitContext::default(),
        cache: CacheStore::new(
            std::env::temp_dir().join("canary-rpc-get-transactions-tests-cache"),
        ),
        options: RunOptions::default(),
    }
}

/// A `get-transactions` fixture requesting one bounded page, with `asserts`
/// as its `[[assert]]` tables.
fn paged_fixture(asserts: &str) -> RpcFixture {
    let loaded = parse_fixture_str(
        &format!(
            r#"
            id = "p28-rpc-transactions"
            protocol = 28
            surface = "rpc"
            category = "transactions"
            description = "getTransactions check"
            method = "get-transactions"

            [request]
            startLedger = 100

            [request.pagination]
            cursor = "101-1"
            limit = 2
            {asserts}
            "#
        ),
        Path::new("get_transactions.toml"),
    )
    .expect("valid fixture header");
    let fixture = RpcFixture::from_loaded(&loaded).expect("valid rpc fixture");
    assert_eq!(fixture.method, RpcMethod::GetTransactions);
    fixture
}

/// Runs a [`paged_fixture`] against a server that answers `response` only to
/// the exact `getTransactions` request the fixture describes.
async fn run_paged(asserts: &str, response: ResponseTemplate) -> CompatibilityResult {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .and(path("/"))
        .and(body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "getTransactions",
            "params": {
                "startLedger": 100,
                "pagination": { "cursor": "101-1", "limit": 2 }
            }
        })))
        .respond_with(response)
        .expect(1)
        .mount(&server)
        .await;

    DefaultRpcRunner::new(HttpRpcClient::new(server.uri()))
        .run(&paged_fixture(asserts), &context())
        .await
        .expect("the runner reports failures in the result")
}

fn page() -> serde_json::Value {
    json!({
        "latestLedger": 150,
        "latestLedgerCloseTimestamp": 1_700_000_000,
        "oldestLedger": 1,
        "oldestLedgerCloseTimestamp": 1_600_000_000,
        "transactions": [
            { "ledger": 101, "status": "SUCCESS" },
            { "ledger": 102, "status": "FAILED" }
        ],
        "cursor": "102-1"
    })
}

const NON_EMPTY_PAGE: &str = r#"
[[assert]]
kind = "field-length"
field = "transactions"
min_items = 1
max_items = 2
"#;

#[tokio::test]
async fn runner_sends_the_fixture_pagination_and_passes_matching_assertions() {
    // `oldestLedgerCloseTimestamp` is not in the typed model, so asserting on
    // it proves the runner checks the raw result.
    let asserts = format!(
        r#"{NON_EMPTY_PAGE}
        [[assert]]
        kind = "field-equals"
        field = "cursor"
        value = "102-1"

        [[assert]]
        kind = "field-equals"
        field = "transactions[1].status"
        value = "FAILED"

        [[assert]]
        kind = "field-type"
        field = "oldestLedgerCloseTimestamp"
        expected_type = "integer"
        "#
    );
    let result = run_paged(&asserts, success_envelope(page())).await;
    assert_eq!(result.status, Status::Pass, "{:?}", result.details);
}

#[tokio::test]
async fn runner_fails_a_mismatched_field_and_names_it() {
    let result = run_paged(
        r#"
        [[assert]]
        kind = "field-equals"
        field = "transactions[0].status"
        value = "FAILED"
        "#,
        success_envelope(page()),
    )
    .await;
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("a failure has details");
    assert!(details.contains("transactions[0].status"), "{details}");
    assert!(details.contains("SUCCESS"), "{details}");
}

#[tokio::test]
async fn runner_fails_an_empty_page_when_transactions_are_expected() {
    let mut empty = page();
    empty["transactions"] = json!([]);

    let result = run_paged(NON_EMPTY_PAGE, success_envelope(empty.clone())).await;
    assert_eq!(result.status, Status::Fail);
    let details = result.details.expect("a failure has details");
    assert!(details.contains("transactions"), "{details}");

    // Indexing into the empty page is a failed assertion too, not a panic.
    let result = run_paged(
        "[[assert]]\nkind = \"field-exists\"\nfield = \"transactions[0].status\"\n",
        success_envelope(empty),
    )
    .await;
    assert_eq!(result.status, Status::Fail);
}

#[tokio::test]
async fn runner_fails_missing_or_malformed_response_fields() {
    let mut missing = page();
    missing.as_object_mut().unwrap().remove("transactions");
    let mut malformed = page();
    malformed["transactions"] = json!("not an array");

    for response in [missing, malformed] {
        let result = run_paged(NON_EMPTY_PAGE, success_envelope(response)).await;
        assert_eq!(result.status, Status::Fail);
        let details = result.details.expect("a failure has details");
        assert!(details.contains("transactions"), "{details}");
    }
}

#[tokio::test]
async fn runner_reports_an_unusable_response_as_an_error() {
    let rpc_error = ResponseTemplate::new(200).set_body_json(json!({
        "jsonrpc": "2.0",
        "id": 1,
        "error": { "code": -32602, "message": "invalid parameters" }
    }));
    for (response, needle) in [
        (success_envelope(json!([])), "array"),
        (rpc_error, "-32602"),
    ] {
        let result = run_paged(NON_EMPTY_PAGE, response).await;
        assert_eq!(result.status, Status::Error);
        let details = result.details.expect("an error has details");
        assert!(details.contains(needle), "{details}");
    }
}
