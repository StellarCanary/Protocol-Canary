//! Calling `simulateTransaction` for a built envelope.

use canary_rpc::{ResourceConfig, RpcClient, RpcError, SimulationRequest, SimulationResponse};

/// Optional parameters forwarded to `simulateTransaction`.
///
/// The default value leaves both options unset, so the endpoint applies its
/// own defaults and the request matches the original `transaction`-only shape.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SimulationOptions {
    /// Optional resource budgeting configuration, such as instruction leeway.
    pub resource_config: Option<ResourceConfig>,
    /// Optional authorization mode (`enforce`, `record`, or
    /// `record_allow_nonroot`).
    pub auth_mode: Option<String>,
}

/// Simulates `envelope_base64` (an unsigned `TransactionEnvelope`) against
/// `client`. This never signs or submits anything.
///
/// This is equivalent to [`simulate_with_options`] with default options.
pub async fn simulate(
    client: &impl RpcClient,
    envelope_base64: String,
) -> Result<SimulationResponse, RpcError> {
    simulate_with_options(client, envelope_base64, SimulationOptions::default()).await
}

/// Simulates `envelope_base64` against `client`, forwarding the optional
/// `resourceConfig` and `authMode` parameters from `options`.
///
/// This never signs or submits anything.
pub async fn simulate_with_options(
    client: &impl RpcClient,
    envelope_base64: String,
    options: SimulationOptions,
) -> Result<SimulationResponse, RpcError> {
    client
        .simulate_transaction(SimulationRequest {
            transaction: envelope_base64,
            resource_config: options.resource_config,
            auth_mode: options.auth_mode,
        })
        .await
}

#[cfg(test)]
mod tests {
    use canary_rpc::HttpRpcClient;
    use serde_json::{json, Value};
    use wiremock::matchers::{method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    use super::{simulate, simulate_with_options, SimulationOptions};

    async fn server() -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "jsonrpc": "2.0",
                "id": 1,
                "result": { "latestLedger": 1000 }
            })))
            .mount(&server)
            .await;
        server
    }

    async fn sent_params(server: &MockServer) -> Value {
        let requests = server.received_requests().await.expect("requests");
        assert_eq!(requests.len(), 1);
        let body: Value = serde_json::from_slice(&requests[0].body).expect("request body is JSON");
        assert_eq!(body["method"], json!("simulateTransaction"));
        body["params"].clone()
    }

    #[tokio::test]
    async fn simulate_keeps_the_transaction_only_request_shape() {
        let server = server().await;
        let client = HttpRpcClient::new(server.uri());

        simulate(&client, "AAAA".to_string())
            .await
            .expect("simulation succeeds");

        let params = sent_params(&server).await;
        assert_eq!(params, json!({ "transaction": "AAAA" }));
    }

    #[tokio::test]
    async fn simulate_with_options_forwards_resource_config_and_auth_mode() {
        let server = server().await;
        let client = HttpRpcClient::new(server.uri());

        simulate_with_options(
            &client,
            "AAAA".to_string(),
            SimulationOptions {
                resource_config: Some(canary_rpc::ResourceConfig {
                    instruction_leeway: Some(50000),
                }),
                auth_mode: Some("record".to_string()),
            },
        )
        .await
        .expect("simulation succeeds");

        let params = sent_params(&server).await;
        assert_eq!(
            params,
            json!({
                "transaction": "AAAA",
                "resourceConfig": { "instructionLeeway": 50000 },
                "authMode": "record"
            })
        );
    }

    #[tokio::test]
    async fn simulate_with_options_omits_unset_options() {
        let server = server().await;
        let client = HttpRpcClient::new(server.uri());

        simulate_with_options(
            &client,
            "BBBB".to_string(),
            SimulationOptions {
                resource_config: None,
                auth_mode: Some("enforce".to_string()),
            },
        )
        .await
        .expect("simulation succeeds");

        let params = sent_params(&server).await;
        assert_eq!(
            params,
            json!({ "transaction": "BBBB", "authMode": "enforce" })
        );
        assert!(params.get("resourceConfig").is_none());
    }
}
