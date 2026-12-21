//! Execution result categories and result-cache branches (`[E-109]`,
//! issue #503).
//!
//! Every test drives the public [`execute`] entry point against a local
//! `wiremock` server (or none, for XDR), with a fresh cache directory per
//! test, so nothing depends on the network, on test order, or on files an
//! earlier run left behind.
//!
//! A cache hit is reported as [`ResultSource::Cache`]; that is the runner's
//! "replayed" marker. What the cache may hold is decided by
//! [`CachePolicy`]: XDR results are always cacheable, RPC and Soroban
//! results only when `live_max_age` is set and only while younger than it,
//! and an [`Status::Error`] result is never stored.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::time::Duration;

use canary_core::{
    CachePolicy, CacheStore, CanaryError, Capability, CompatibilityResult, ExecutionContext,
    FixtureStore, GitContext, NetworkContext, NetworkName, ProjectContext, ProjectType,
    ProtocolVersion, ResultSource, RunOptions, Status, Surface,
};
use canary_fixtures::parse_fixture_str;
use canary_rpc::RpcFixture;
use canary_runner::execution::run_xdr_with;
use canary_runner::{execute, CompatibilityPlan};
use canary_soroban::SorobanFixture;
use canary_xdr::{XdrFixture, XdrRunner};
use serde_json::{json, Value};
use stellar_strkey::{ed25519::PublicKey as StrkeyPublicKey, Contract as StrkeyContract};
use wiremock::matchers::{body_string_contains, method};
use wiremock::{Mock, MockServer, ResponseTemplate};

// --- harness ----------------------------------------------------------------

/// A cache directory unique to one test, removed when dropped.
struct TempCache {
    root: PathBuf,
}

impl TempCache {
    fn new(label: &str) -> Self {
        static COUNTER: AtomicU64 = AtomicU64::new(0);
        // pid + nanos + counter: the timestamp alone cannot separate the
        // threads the harness runs in parallel.
        let root = std::env::temp_dir().join(format!(
            "canary-execution-cache-{label}-{}-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos(),
            COUNTER.fetch_add(1, Ordering::Relaxed),
        ));
        TempCache { root }
    }

    fn store(&self, policy: CachePolicy) -> CacheStore {
        CacheStore::new(&self.root).with_policy(policy)
    }

    /// The cache entry files currently on disk.
    fn entries(&self) -> Vec<PathBuf> {
        let Ok(dir) = std::fs::read_dir(&self.root) else {
            return Vec::new();
        };
        let mut entries: Vec<PathBuf> = dir
            .map(|entry| entry.unwrap().path())
            .filter(|path| path.extension().is_some_and(|ext| ext == "json"))
            .collect();
        entries.sort();
        entries
    }

    /// The single entry a one-fixture run wrote.
    fn only_entry(&self) -> PathBuf {
        let entries = self.entries();
        assert_eq!(entries.len(), 1, "expected one cache entry: {entries:?}");
        entries.into_iter().next().unwrap()
    }
}

impl Drop for TempCache {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

/// XDR results only: the default policy.
fn default_policy() -> CachePolicy {
    CachePolicy::default()
}

/// Live (RPC and Soroban) results may be replayed for an hour.
fn live_policy() -> CachePolicy {
    CachePolicy {
        enabled: true,
        live_max_age: Some(Duration::from_secs(3600)),
    }
}

/// `--no-cache`.
fn disabled_policy() -> CachePolicy {
    CachePolicy {
        enabled: false,
        live_max_age: Some(Duration::from_secs(3600)),
    }
}

fn context(cache: CacheStore) -> ExecutionContext {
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
            rpc_url: "http://mock.invalid".into(),
            passphrase: "Test SDF Network ; September 2015".into(),
            observed_protocol: Some(ProtocolVersion(28)),
        },
        fixtures: FixtureStore::default(),
        git: GitContext::default(),
        cache,
        // No retries and a short timeout, so the timeout test is quick and
        // every other test sends exactly one request per execution.
        options: RunOptions {
            rpc_timeout: 1,
            rpc_max_retries: 0,
            rpc_retry_delay_ms: 0,
            ..RunOptions::default()
        },
    }
}

const METADATA: &str =
    "protocol = 28\ncategory = \"test\"\ndescription = \"execution cache test\"\n";

fn xdr_fixture(id: &str, kind: &str, value_base64: &str) -> XdrFixture {
    let text = format!(
        "id = \"{id}\"\nsurface = \"xdr\"\n{METADATA}type = \"StellarValue\"\nkind = \"{kind}\"\nvalue_base64 = \"{value_base64}\"\n"
    );
    XdrFixture::from_loaded(&parse_fixture_str(&text, Path::new("xdr.toml")).unwrap()).unwrap()
}

fn rpc_fixture(id: &str) -> RpcFixture {
    let text = format!(
        "id = \"{id}\"\nsurface = \"rpc\"\n{METADATA}method = \"get-network\"\n\n[[assert]]\nkind = \"field-equals\"\nfield = \"protocolVersion\"\nvalue = 28\n"
    );
    RpcFixture::from_loaded(&parse_fixture_str(&text, Path::new("rpc.toml")).unwrap()).unwrap()
}

fn soroban_fixture(id: &str, expect: &str) -> SorobanFixture {
    let text = format!(
        "id = \"{id}\"\nsurface = \"soroban\"\n{METADATA}source_account = \"{}\"\ncontract_id = \"{}\"\nfunction = \"hello\"\nsequence_number = 1\n\n[[args]]\nkind = \"symbol\"\nvalue = \"world\"\n\n[expect]\n{expect}",
        StrkeyPublicKey([0u8; 32]),
        StrkeyContract([0u8; 32]),
    );
    SorobanFixture::from_loaded(&parse_fixture_str(&text, Path::new("soroban.toml")).unwrap())
        .unwrap()
}

const VALID_STELLAR_VALUE: &str =
    "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA";

/// Canonical base64 that is not a complete `StellarValue`, so the fixture
/// parses and then fails the decode assertion at run time.
const DECODE_FAILURE_BASE64: &str = "AAAA";

fn xdr_plan(fixture: XdrFixture) -> CompatibilityPlan {
    let mut plan = CompatibilityPlan::default();
    plan.xdr.push(fixture);
    plan
}

fn rpc_plan(fixture: RpcFixture) -> CompatibilityPlan {
    let mut plan = CompatibilityPlan::default();
    plan.rpc.push(fixture);
    plan
}

fn soroban_plan(fixture: SorobanFixture) -> CompatibilityPlan {
    let mut plan = CompatibilityPlan::default();
    plan.soroban.push(fixture);
    plan
}

/// Runs a one-fixture plan and returns its only result.
async fn run_one(
    plan: &CompatibilityPlan,
    context: &ExecutionContext,
    endpoint: &str,
) -> CompatibilityResult {
    let mut results = execute(plan, context, endpoint).await;
    assert_eq!(results.len(), 1);
    results.remove(0)
}

/// An endpoint nothing listens on; only XDR plans, which never call it,
/// use it.
const NO_ENDPOINT: &str = "http://127.0.0.1:0";

fn jsonrpc_result(
    result: Value,
) -> impl Fn(&wiremock::Request) -> ResponseTemplate + Send + Sync + 'static {
    move |request: &wiremock::Request| {
        let id = serde_json::from_slice::<Value>(&request.body)
            .ok()
            .and_then(|body| body.get("id").cloned())
            .unwrap_or(Value::Null);
        ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result.clone()
        }))
    }
}

fn jsonrpc_result_delayed(
    result: Value,
    delay: Duration,
) -> impl Fn(&wiremock::Request) -> ResponseTemplate + Send + Sync + 'static {
    let response = jsonrpc_result(result);
    move |request: &wiremock::Request| response(request).set_delay(delay)
}

async fn server_answering(result: Value) -> MockServer {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(jsonrpc_result(result))
        .mount(&server)
        .await;
    server
}

fn get_network(protocol: u32) -> Value {
    json!({ "passphrase": "Test SDF Network ; September 2015", "protocolVersion": protocol })
}

fn simulation_ok() -> Value {
    json!({ "latestLedger": 1000, "transactionData": "AAAA" })
}

fn simulation_error(message: &str) -> Value {
    json!({ "latestLedger": 1000, "error": message })
}

async fn request_count(server: &MockServer) -> usize {
    server.received_requests().await.unwrap_or_default().len()
}

/// The parts of a result a replay must reproduce: everything except
/// `source` and the timing.
fn outcome(result: &CompatibilityResult) -> (String, Surface, Status, String, Option<String>) {
    (
        result.test_id.clone(),
        result.surface,
        result.status,
        result.summary.clone(),
        result.details.clone(),
    )
}

/// Rewrites one field of a stored entry in place.
fn edit_entry(path: &Path, field: &str, value: Value) {
    let mut entry: Value = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
    entry[field] = value;
    std::fs::write(path, serde_json::to_vec(&entry).unwrap()).unwrap();
}

// --- execution error categories --------------------------------------------

#[tokio::test]
async fn rpc_assertion_mismatch_is_a_fail_with_the_reason() {
    let server = server_answering(get_network(27)).await;
    let cache = TempCache::new("rpc-fail");

    let result = run_one(
        &rpc_plan(rpc_fixture("rpc-fail")),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Fail);
    assert_eq!(result.source, ResultSource::Live);
    let details = result.details.expect("a failed assertion explains itself");
    assert!(
        details.contains("protocolVersion") && details.contains("27"),
        "{details}"
    );
}

#[tokio::test]
async fn rpc_timeout_is_an_error_not_a_fail() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(jsonrpc_result_delayed(
            get_network(28),
            Duration::from_secs(10),
        ))
        .mount(&server)
        .await;
    let cache = TempCache::new("rpc-timeout");

    let result = run_one(
        &rpc_plan(rpc_fixture("rpc-timeout")),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Error);
    assert_eq!(result.surface, Surface::Rpc);
    let details = result.details.expect("an error carries its cause");
    assert!(details.contains("timed out"), "{details}");
}

#[tokio::test]
async fn rpc_transport_failure_is_an_error() {
    let cache = TempCache::new("rpc-transport");

    let result = run_one(
        &rpc_plan(rpc_fixture("rpc-transport")),
        &context(cache.store(live_policy())),
        NO_ENDPOINT,
    )
    .await;

    assert_eq!(result.status, Status::Error);
    assert!(
        result.summary.contains("failed to call"),
        "{}",
        result.summary
    );
}

#[tokio::test]
async fn rpc_json_rpc_error_is_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32603, "message": "internal error" }
        })))
        .mount(&server)
        .await;
    let cache = TempCache::new("rpc-jsonrpc-error");

    let result = run_one(
        &rpc_plan(rpc_fixture("rpc-jsonrpc-error")),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Error);
    let details = result.details.unwrap();
    assert!(
        details.contains("-32603") && details.contains("internal error"),
        "{details}"
    );
}

#[tokio::test]
async fn rpc_method_not_available_is_skipped_not_an_error() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(ResponseTemplate::new(200).set_body_json(json!({
            "jsonrpc": "2.0",
            "id": 1,
            "error": { "code": -32601, "message": "method not found" }
        })))
        .mount(&server)
        .await;
    let cache = TempCache::new("rpc-skip");

    let result = run_one(
        &rpc_plan(rpc_fixture("rpc-skip")),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Skipped);
    assert!(result.summary.contains("-32601"), "{}", result.summary);
}

#[tokio::test]
async fn soroban_unexpected_simulation_failure_is_a_fail() {
    let server = server_answering(simulation_error("HostError: Error(Contract, #1)")).await;
    let cache = TempCache::new("soroban-fail");

    let result = run_one(
        &soroban_plan(soroban_fixture(
            "soroban-fail",
            "kind = \"simulation-success\"\n",
        )),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Fail);
    assert_eq!(result.surface, Surface::Soroban);
    assert_eq!(
        result.details.as_deref(),
        Some("HostError: Error(Contract, #1)"),
        "the simulation error is reported as the failure detail"
    );
}

#[tokio::test]
async fn soroban_expected_simulation_failure_is_a_pass() {
    let server = server_answering(simulation_error("HostError: Error(Contract, #1)")).await;
    let cache = TempCache::new("soroban-expected-error");

    let result = run_one(
        &soroban_plan(soroban_fixture(
            "soroban-expected-error",
            "kind = \"simulation-error\"\nmessage_contains = \"Contract\"\n",
        )),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Pass);
}

#[tokio::test]
async fn soroban_timeout_is_an_error_not_a_fail() {
    let server = MockServer::start().await;
    Mock::given(method("POST"))
        .respond_with(jsonrpc_result_delayed(
            simulation_ok(),
            Duration::from_secs(10),
        ))
        .mount(&server)
        .await;
    let cache = TempCache::new("soroban-timeout");

    let result = run_one(
        &soroban_plan(soroban_fixture(
            "soroban-timeout",
            "kind = \"simulation-success\"\n",
        )),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;

    assert_eq!(result.status, Status::Error);
    assert_eq!(result.summary, "failed to call simulateTransaction");
    let details = result.details.unwrap();
    assert!(details.contains("timed out"), "{details}");
}

#[tokio::test]
async fn xdr_decode_failure_is_a_fail() {
    let cache = TempCache::new("xdr-fail");

    let result = run_one(
        &xdr_plan(xdr_fixture(
            "xdr-fail",
            "decode-success",
            DECODE_FAILURE_BASE64,
        )),
        &context(cache.store(default_policy())),
        NO_ENDPOINT,
    )
    .await;

    assert_eq!(result.status, Status::Fail);
    assert_eq!(result.surface, Surface::Xdr);
}

/// An [`XdrRunner`] whose `run` always returns `Err`, the way a runner that
/// cannot evaluate a fixture (for example an unsupported XDR type name) does.
/// It counts its calls so a replay from the cache would be visible.
struct FailingXdrRunner {
    calls: AtomicUsize,
}

impl XdrRunner for FailingXdrRunner {
    fn run(
        &self,
        _fixture: &XdrFixture,
        _context: &ExecutionContext,
    ) -> Result<CompatibilityResult, CanaryError> {
        self.calls.fetch_add(1, Ordering::Relaxed);
        Err(CanaryError::Xdr(
            "unsupported XDR type name \"NoSuchType\"".into(),
        ))
    }
}

#[test]
fn an_xdr_runner_error_becomes_an_error_result_and_is_never_cached() {
    let cache = TempCache::new("xdr-runner-err");
    let runner = FailingXdrRunner {
        calls: AtomicUsize::new(0),
    };
    // A valid fixture: XDR results are cacheable under the default policy, so
    // an empty cache directory can only mean the error result was not stored.
    let fixtures = [xdr_fixture(
        "xdr-runner-err",
        "decode-success",
        VALID_STELLAR_VALUE,
    )];
    let context = context(cache.store(default_policy()));

    let mut results = run_xdr_with(&runner, &fixtures, &context);
    assert_eq!(results.len(), 1);
    let result = results.remove(0);

    assert_eq!(result.status, Status::Error);
    assert_eq!(result.surface, Surface::Xdr);
    assert_eq!(result.test_id, "xdr-runner-err");
    assert_eq!(result.fixture_id.as_deref(), Some("xdr-runner-err"));
    assert_eq!(result.source, ResultSource::Live);
    assert!(
        result.summary.contains("unsupported XDR type name")
            || result
                .details
                .as_deref()
                .is_some_and(|d| d.contains("unsupported XDR type name")),
        "the runner's message must reach the result: {result:?}"
    );
    assert!(
        cache.entries().is_empty(),
        "an XDR error result must not be stored: {:?}",
        cache.entries()
    );

    // Not cached means not replayed: the runner is consulted again.
    let again = run_xdr_with(&runner, &fixtures, &context);
    assert_eq!(again[0].status, Status::Error);
    assert_eq!(again[0].source, ResultSource::Live);
    assert_eq!(runner.calls.load(Ordering::Relaxed), 2);
    assert!(cache.entries().is_empty());
}

#[tokio::test]
async fn an_error_result_is_never_cached_and_the_next_run_executes() {
    let cache = TempCache::new("error-not-cached");
    let plan = rpc_plan(rpc_fixture("error-not-cached"));

    // First run: nothing listening, so the call fails.
    let first = run_one(&plan, &context(cache.store(live_policy())), NO_ENDPOINT).await;
    assert_eq!(first.status, Status::Error);
    assert!(
        cache.entries().is_empty(),
        "an error result must not be stored"
    );

    // Second run: a healthy endpoint is actually called.
    let server = server_answering(get_network(28)).await;
    let second = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(second.status, Status::Pass);
    assert_eq!(second.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 1);
}

// --- cache hits -------------------------------------------------------------

#[tokio::test]
async fn rpc_cache_hit_replays_without_calling_the_endpoint() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-hit");
    let plan = rpc_plan(rpc_fixture("rpc-hit"));

    let first = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(first.status, Status::Pass);
    assert_eq!(first.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 1);

    let second = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(
        second.source,
        ResultSource::Cache,
        "a hit is marked replayed"
    );
    assert_eq!(outcome(&second), outcome(&first));
    assert_eq!(second.duration_ms, first.duration_ms);
    assert_eq!(request_count(&server).await, 1, "a hit must not re-execute");
}

#[tokio::test]
async fn rpc_cached_fail_is_replayed_as_a_fail() {
    let server = server_answering(get_network(27)).await;
    let cache = TempCache::new("rpc-hit-fail");
    let plan = rpc_plan(rpc_fixture("rpc-hit-fail"));

    let first = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(first.status, Status::Fail);

    let second = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(second.source, ResultSource::Cache);
    assert_eq!(outcome(&second), outcome(&first));
    assert_eq!(request_count(&server).await, 1);
}

#[tokio::test]
async fn soroban_cache_hit_replays_without_simulating_again() {
    let server = server_answering(simulation_ok()).await;
    let cache = TempCache::new("soroban-hit");
    let plan = soroban_plan(soroban_fixture(
        "soroban-hit",
        "kind = \"simulation-success\"\n",
    ));

    let first = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(first.status, Status::Pass);
    assert_eq!(first.source, ResultSource::Live);

    let second = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(second.source, ResultSource::Cache);
    assert_eq!(outcome(&second), outcome(&first));
    assert_eq!(request_count(&server).await, 1);
}

#[tokio::test]
async fn xdr_cache_hit_is_marked_replayed() {
    let cache = TempCache::new("xdr-hit");
    let plan = xdr_plan(xdr_fixture(
        "xdr-hit",
        "decode-success",
        VALID_STELLAR_VALUE,
    ));

    let first = run_one(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(first.source, ResultSource::Live);
    let second = run_one(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(second.source, ResultSource::Cache);
    assert_eq!(outcome(&second), outcome(&first));
}

#[tokio::test]
async fn a_hit_returns_the_stored_content_not_a_fresh_evaluation() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-hit-content");
    let plan = rpc_plan(rpc_fixture("rpc-hit-content"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    let entry = cache.only_entry();
    let mut stored: Value = serde_json::from_slice(&std::fs::read(&entry).unwrap()).unwrap();
    assert_eq!(
        stored["result"]["source"], "live",
        "entries record a live run"
    );
    stored["result"]["summary"] = json!("planted marker");
    std::fs::write(&entry, serde_json::to_vec(&stored).unwrap()).unwrap();

    let replayed = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(replayed.summary, "planted marker");
    assert_eq!(replayed.source, ResultSource::Cache);
}

// --- bypass and invalidation ------------------------------------------------

#[tokio::test]
async fn live_results_are_not_cached_under_the_default_policy() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-default-policy");
    let plan = rpc_plan(rpc_fixture("rpc-default-policy"));

    for _ in 0..2 {
        let result = run_one(
            &plan,
            &context(cache.store(default_policy())),
            &server.uri(),
        )
        .await;
        assert_eq!(result.source, ResultSource::Live);
    }
    assert!(cache.entries().is_empty());
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn disabled_cache_ignores_a_valid_entry_and_executes() {
    let rpc_server = server_answering(get_network(28)).await;
    let soroban_server = server_answering(simulation_ok()).await;
    let cache = TempCache::new("disabled");
    let rpc = rpc_plan(rpc_fixture("disabled-rpc"));
    let soroban = soroban_plan(soroban_fixture(
        "disabled-soroban",
        "kind = \"simulation-success\"\n",
    ));
    let xdr = xdr_plan(xdr_fixture(
        "disabled-xdr",
        "decode-success",
        VALID_STELLAR_VALUE,
    ));

    // Populate valid entries for all three surfaces.
    let enabled = context(cache.store(live_policy()));
    run_one(&rpc, &enabled, &rpc_server.uri()).await;
    run_one(&soroban, &enabled, &soroban_server.uri()).await;
    run_one(&xdr, &enabled, NO_ENDPOINT).await;
    assert_eq!(cache.entries().len(), 3);

    let disabled = context(cache.store(disabled_policy()));
    assert_eq!(
        run_one(&rpc, &disabled, &rpc_server.uri()).await.source,
        ResultSource::Live
    );
    assert_eq!(
        run_one(&soroban, &disabled, &soroban_server.uri())
            .await
            .source,
        ResultSource::Live
    );
    assert_eq!(
        run_one(&xdr, &disabled, NO_ENDPOINT).await.source,
        ResultSource::Live
    );
    assert_eq!(request_count(&rpc_server).await, 2);
    assert_eq!(request_count(&soroban_server).await, 2);
}

#[tokio::test]
async fn a_stale_live_entry_is_not_replayed_and_is_refreshed() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-stale");
    let plan = rpc_plan(rpc_fixture("rpc-stale"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    // Backdate the entry far past the one-hour `live_max_age`.
    edit_entry(&cache.only_entry(), "created_at", json!(0));

    let stale = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(stale.source, ResultSource::Live, "a stale entry is a miss");
    assert_eq!(request_count(&server).await, 2);

    // The re-execution replaced the stale entry with a fresh one.
    let fresh = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(fresh.source, ResultSource::Cache);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn a_live_entry_stamped_in_the_future_is_not_replayed() {
    let server = server_answering(simulation_ok()).await;
    let cache = TempCache::new("soroban-future");
    let plan = soroban_plan(soroban_fixture(
        "soroban-future",
        "kind = \"simulation-success\"\n",
    ));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    let tomorrow = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs()
        + 24 * 3600;
    edit_entry(&cache.only_entry(), "created_at", json!(tomorrow));

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn a_live_entry_with_an_unrepresentable_timestamp_re_executes() {
    // `u64::MAX` seconds is past the end of `SystemTime` on every platform
    // (Windows' range is far narrower than Unix's). Reading the entry must
    // be a miss, not an overflow panic that takes the run down.
    let server = server_answering(simulation_ok()).await;
    let cache = TempCache::new("soroban-overflow");
    let plan = soroban_plan(soroban_fixture(
        "soroban-overflow",
        "kind = \"simulation-success\"\n",
    ));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    edit_entry(&cache.only_entry(), "created_at", json!(u64::MAX));

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(result.status, Status::Pass);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn an_xdr_entry_does_not_go_stale() {
    let cache = TempCache::new("xdr-old");
    let plan = xdr_plan(xdr_fixture(
        "xdr-old",
        "decode-success",
        VALID_STELLAR_VALUE,
    ));

    run_one(&plan, &context(cache.store(live_policy())), NO_ENDPOINT).await;
    edit_entry(&cache.only_entry(), "created_at", json!(0));

    let result = run_one(&plan, &context(cache.store(live_policy())), NO_ENDPOINT).await;
    assert_eq!(result.source, ResultSource::Cache);
}

#[tokio::test]
async fn a_changed_run_context_invalidates_the_entry() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-context-change");
    let plan = rpc_plan(rpc_fixture("rpc-context-change"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;

    let mut moved_network = context(cache.store(live_policy()));
    moved_network.network.observed_protocol = Some(ProtocolVersion(29));
    let result = run_one(&plan, &moved_network, &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 2);
    assert_eq!(cache.entries().len(), 2, "each context has its own entry");
}

#[tokio::test]
async fn a_cleared_cache_executes_again() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-cleared");
    let plan = rpc_plan(rpc_fixture("rpc-cleared"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    cache.store(live_policy()).clear().unwrap();

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 2);
}

// --- corrupted and unreadable entries ---------------------------------------

#[tokio::test]
async fn a_corrupted_rpc_entry_is_a_miss_and_is_rewritten() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-corrupt");
    let plan = rpc_plan(rpc_fixture("rpc-corrupt"));

    let first = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    let entry = cache.only_entry();
    std::fs::write(&entry, b"{ not json").unwrap();

    let second = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(second.source, ResultSource::Live);
    assert_eq!(outcome(&second), outcome(&first));
    assert_eq!(
        request_count(&server).await,
        2,
        "a corrupt entry re-executes"
    );

    // The re-execution wrote a valid entry over the corrupt one.
    let third = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(third.source, ResultSource::Cache);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn a_corrupted_soroban_entry_is_a_miss() {
    let server = server_answering(simulation_ok()).await;
    let cache = TempCache::new("soroban-corrupt");
    let plan = soroban_plan(soroban_fixture(
        "soroban-corrupt",
        "kind = \"simulation-success\"\n",
    ));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    std::fs::write(cache.only_entry(), b"").unwrap();

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(result.status, Status::Pass);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn a_corrupted_xdr_entry_is_a_miss() {
    let cache = TempCache::new("xdr-corrupt");
    let plan = xdr_plan(xdr_fixture(
        "xdr-corrupt",
        "decode-success",
        VALID_STELLAR_VALUE,
    ));

    run_one(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    std::fs::write(cache.only_entry(), b"\x00\xffgarbage").unwrap();

    let result = run_one(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(result.status, Status::Pass);
}

#[tokio::test]
async fn an_entry_from_another_cache_format_is_a_miss() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-old-format");
    let plan = rpc_plan(rpc_fixture("rpc-old-format"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    edit_entry(&cache.only_entry(), "format", json!(1));

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn an_entry_written_for_a_different_key_is_a_miss() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-wrong-key");
    let plan = rpc_plan(rpc_fixture("rpc-wrong-key"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    edit_entry(
        &cache.only_entry(),
        "key",
        json!("canary-cache-key/3\nsomething else\n"),
    );

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn an_unreadable_entry_is_a_miss_and_does_not_fail_the_run() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-unreadable");
    let plan = rpc_plan(rpc_fixture("rpc-unreadable"));

    run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    // A directory where the entry file should be: reading it fails, and so
    // does storing the new result over it. Neither may surface as a result.
    let entry = cache.only_entry();
    std::fs::remove_file(&entry).unwrap();
    std::fs::create_dir(&entry).unwrap();

    let result = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(result.source, ResultSource::Live);
    assert_eq!(result.status, Status::Pass);
    assert_eq!(request_count(&server).await, 2);
    assert!(entry.is_dir(), "the unreadable entry is left alone");
}

#[tokio::test]
async fn one_corrupt_entry_does_not_affect_another_fixture() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-corrupt-neighbour");
    let mut plan = CompatibilityPlan::default();
    plan.rpc.push(rpc_fixture("neighbour-a"));
    plan.rpc.push(rpc_fixture("neighbour-b"));

    execute(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    let entries = cache.entries();
    assert_eq!(entries.len(), 2);
    std::fs::write(&entries[0], b"corrupt").unwrap();

    let results = execute(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    let sources: Vec<ResultSource> = results.iter().map(|r| r.source).collect();
    assert_eq!(
        sources
            .iter()
            .filter(|s| **s == ResultSource::Cache)
            .count(),
        1,
        "{sources:?}"
    );
    assert_eq!(
        sources.iter().filter(|s| **s == ResultSource::Live).count(),
        1,
        "{sources:?}"
    );
    assert!(results.iter().all(|r| r.status == Status::Pass));
    assert_eq!(request_count(&server).await, 3);
}

// --- capacity, eviction and entry accounting --------------------------------

/// A plan of several XDR fixtures, so a run writes several cache entries
/// without needing a server. Every fixture has a distinct id, and the id is
/// part of the cache key, so no two of them share an entry.
fn xdr_plan_of(ids: &[&str]) -> CompatibilityPlan {
    let mut plan = CompatibilityPlan::default();
    for id in ids {
        plan.xdr
            .push(xdr_fixture(id, "decode-success", VALID_STELLAR_VALUE));
    }
    plan
}

fn cache_sources(results: &[CompatibilityResult]) -> Vec<ResultSource> {
    results.iter().map(|result| result.source).collect()
}

/// Removes the entry that belongs to `test_id`, the way a size-bounded cache
/// evicts an entry, and returns the path it removed.
fn evict_entry_for(cache: &TempCache, test_id: &str) -> PathBuf {
    let path = cache
        .entries()
        .into_iter()
        .find(|path| {
            std::fs::read(path)
                .ok()
                .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
                .is_some_and(|entry| entry["result"]["test_id"] == test_id)
        })
        .unwrap_or_else(|| panic!("no cache entry for {test_id}"));
    std::fs::remove_file(&path).expect("the entry is removable");
    path
}

/// CF-01 section 6 gives the cache no capacity bound: XDR entries are kept
/// until something removes them, there is no LRU or size limit, and a
/// directory holding many entries must not silently drop any of them.
/// Dropping one would turn a replay into a live execution without saying so.
#[tokio::test]
async fn every_entry_is_retained_past_a_small_entry_count_and_replays() {
    let cache = TempCache::new("xdr-many-entries");
    let ids = ["many-a", "many-b", "many-c", "many-d", "many-e", "many-f"];
    let plan = xdr_plan_of(&ids);

    let first = execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(first.len(), ids.len());
    assert_eq!(
        cache.entries().len(),
        ids.len(),
        "one entry per fixture's key is written"
    );
    assert!(
        first
            .iter()
            .all(|result| result.source == ResultSource::Live),
        "the first run executes every fixture"
    );

    // The second run, with more entries than a small bound would allow,
    // still finds every one: nothing was evicted behind the runner's back.
    let second = execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(
        cache_sources(&second),
        vec![ResultSource::Cache; ids.len()],
        "every entry remains a hit"
    );
    assert_eq!(cache.entries().len(), ids.len());
    assert_eq!(
        second.iter().map(outcome).collect::<Vec<_>>(),
        first.iter().map(outcome).collect::<Vec<_>>(),
        "a replay reproduces each recorded outcome"
    );
}

/// When an entry is gone (evicted by whatever manages the directory's size),
/// only that fixture misses and re-executes; its neighbours keep hitting.
/// The miss is a live result, and the re-execution recreates the entry.
#[tokio::test]
async fn an_evicted_entry_misses_while_its_neighbours_still_hit() {
    let cache = TempCache::new("xdr-evicted-neighbour");
    let ids = ["evict-a", "evict-b", "evict-c"];
    let plan = xdr_plan_of(&ids);

    execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(cache.entries().len(), ids.len());

    evict_entry_for(&cache, "evict-b");
    assert_eq!(cache.entries().len(), ids.len() - 1);

    let results = execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(results.len(), ids.len());

    let evicted = results
        .iter()
        .find(|result| result.test_id == "evict-b")
        .expect("the evicted fixture is still executed and reported");
    assert_eq!(
        evicted.source,
        ResultSource::Live,
        "an evicted entry must miss, not replay"
    );
    assert_eq!(evicted.status, Status::Pass);

    let survivors: Vec<&CompatibilityResult> = results
        .iter()
        .filter(|result| result.test_id != "evict-b")
        .collect();
    assert_eq!(survivors.len(), 2);
    assert!(
        survivors
            .iter()
            .all(|result| result.source == ResultSource::Cache),
        "the remaining entries still hit: {:?}",
        cache_sources(&results)
    );
    assert_eq!(
        cache.entries().len(),
        ids.len(),
        "the miss re-created the evicted fixture's entry"
    );
}

/// Explicit eviction removes every entry: the directory and its accounted
/// size go to zero, and the next run executes every fixture live instead of
/// replaying an entry that survived the clear.
#[tokio::test]
async fn clearing_a_full_cache_evicts_every_entry_and_forces_live_runs() {
    let cache = TempCache::new("xdr-clear-many");
    let ids = ["clear-a", "clear-b", "clear-c", "clear-d", "clear-e"];
    let plan = xdr_plan_of(&ids);

    execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(cache.entries().len(), ids.len());
    let size_with_entries = cache.store(default_policy()).cache_size().unwrap();
    assert!(
        size_with_entries > 0,
        "a populated cache accounts for its entries"
    );

    cache.store(default_policy()).clear().unwrap();
    assert!(
        cache.entries().is_empty(),
        "clear evicts every entry, not just the oldest"
    );
    assert_eq!(
        cache.store(default_policy()).cache_size().unwrap(),
        0,
        "an empty cache accounts for zero bytes"
    );

    let after = execute(&plan, &context(cache.store(default_policy())), NO_ENDPOINT).await;
    assert_eq!(
        cache_sources(&after),
        vec![ResultSource::Live; ids.len()],
        "after eviction every fixture is a miss"
    );
    assert_eq!(cache.entries().len(), ids.len());
}

/// The Soroban requests counted above are `simulateTransaction` calls: a
/// mock that only answers that method is enough for a passing run.
#[tokio::test]
async fn soroban_runs_call_simulate_transaction() {
    let server = MockServer::start().await;
    Mock::given(body_string_contains("simulateTransaction"))
        .respond_with(jsonrpc_result(simulation_ok()))
        .expect(1)
        .mount(&server)
        .await;
    let cache = TempCache::new("soroban-method");

    let result = run_one(
        &soroban_plan(soroban_fixture(
            "soroban-method",
            "kind = \"simulation-success\"\n",
        )),
        &context(cache.store(live_policy())),
        &server.uri(),
    )
    .await;
    assert_eq!(result.status, Status::Pass);
}

#[tokio::test]
async fn different_network_passphrases_produce_distinct_cache_keys() {
    let server = server_answering(get_network(28)).await;
    let cache = TempCache::new("rpc-passphrase");
    let plan = rpc_plan(rpc_fixture("rpc-passphrase"));

    let first = run_one(&plan, &context(cache.store(live_policy())), &server.uri()).await;
    assert_eq!(first.source, ResultSource::Live);

    let mut other = context(cache.store(live_policy()));
    other.network.passphrase = "Other Network ; 2026".into();
    let second = run_one(&plan, &other, &server.uri()).await;
    assert_eq!(
        second.source,
        ResultSource::Live,
        "a different passphrase with the same URL must not reuse the entry"
    );
    assert_eq!(cache.entries().len(), 2, "each passphrase has its own key");
    assert_eq!(request_count(&server).await, 2);
}

#[tokio::test]
async fn duplicate_capabilities_produce_the_same_fingerprint() {
    let cache = TempCache::new("duplicate-capabilities");
    let plan = xdr_plan(xdr_fixture(
        "duplicate-capabilities",
        "decode-success",
        VALID_STELLAR_VALUE,
    ));

    let mut duplicated = context(cache.store(default_policy()));
    duplicated.project.capabilities =
        vec![Capability::SorobanContract, Capability::SorobanContract];
    let first = run_one(&plan, &duplicated, NO_ENDPOINT).await;
    assert_eq!(first.source, ResultSource::Live);

    let mut single = context(cache.store(default_policy()));
    single.project.capabilities = vec![Capability::SorobanContract];
    let second = run_one(&plan, &single, NO_ENDPOINT).await;
    assert_eq!(
        second.source,
        ResultSource::Cache,
        "duplicate capability entries must fingerprint like the deduplicated set"
    );
    assert_eq!(cache.entries().len(), 1);
}
