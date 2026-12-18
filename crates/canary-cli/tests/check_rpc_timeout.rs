//! Issue #923: `--rpc-timeout` must govern the initial `getNetwork`
//! probe in `check`, not only fixture execution.
//!
//! The probe client used to be built without `.with_timeout(..)`, so it
//! kept the `HttpRpcClient` default of 10 seconds no matter what the
//! flag said. Against an endpoint slower than the flag, the probe then
//! succeeded long after the deadline the operator asked for, and the
//! report claimed an observed protocol the run should never have seen.

mod support;

use std::process::{Command, Output};
use std::time::{Duration, Instant};

use support::{stderr, stdout, TempProject};
use wiremock::matchers::{method, path};
use wiremock::{Mock, MockServer, ResponseTemplate};

const TESTNET_PASSPHRASE: &str = "Test SDF Network ; September 2015";

const RPC_CONFIG: &str = r#"
version = 1
protocol = 28

[tests]
xdr = false
rpc = true
soroban = false
"#;

const RPC_FIXTURE: &str = "id = \"p28-rpc-1\"\n\
     protocol = 28\n\
     surface = \"rpc\"\n\
     category = \"network\"\n\
     description = \"test\"\n\
     method = \"get-network\"\n\
     \n\
     [[assert]]\n\
     kind = \"field-type\"\n\
     field = \"passphrase\"\n\
     expected_type = \"string\"\n";

/// How long the mock endpoint takes to answer. Deliberately well beyond
/// the 1-second `--rpc-timeout` used below, and well below the probe's
/// old hardcoded 10-second default, so the two behaviours separate.
const RESPONSE_DELAY: Duration = Duration::from_secs(5);

/// Runs the binary in `dir` with `NO_COLOR` removed from the child's
/// environment, so only the arguments under test can affect colour.
fn run_plain(dir: &std::path::Path, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_stellar-canary"))
        .args(args)
        .current_dir(dir)
        .env_remove("NO_COLOR")
        .output()
        .expect("failed to execute stellar-canary binary")
}

/// A mock RPC endpoint answering every request with a valid `getNetwork`
/// result after `delay`.
fn start_mock(delay: Duration) -> (tokio::runtime::Runtime, MockServer) {
    let rt = tokio::runtime::Runtime::new().expect("tokio runtime");
    let server = rt.block_on(async {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/"))
            .respond_with(ResponseTemplate::new(200).set_delay(delay).set_body_json(
                serde_json::json!({
                    "jsonrpc": "2.0",
                    "id": 1,
                    "result": {
                        "passphrase": TESTNET_PASSPHRASE,
                        "protocolVersion": 28
                    }
                }),
            ))
            .mount(&server)
            .await;
        server
    });
    (rt, server)
}

fn setup_project(prefix: &str) -> TempProject {
    let dir = TempProject::new(prefix);
    dir.write(".stellar-canary.toml", RPC_CONFIG);
    dir.write("fixtures/p28-rpc-1.toml", RPC_FIXTURE);
    dir
}

/// The acceptance case for #923: with `--rpc-timeout 1` against an
/// endpoint that answers after 5 seconds, the `getNetwork` probe must
/// time out at 1 second — recorded as "protocol not observed" with a
/// timeout error — instead of succeeding at 5 seconds under the old
/// hardcoded default.
#[test]
fn rpc_timeout_governs_the_get_network_probe() {
    let (_rt, server) = start_mock(RESPONSE_DELAY);
    let dir = setup_project("check-rpc-timeout-probe");

    let start = Instant::now();
    let output = run_plain(
        &dir.path,
        &[
            "check",
            "--rpc-url",
            &server.uri(),
            "--rpc-timeout",
            "1",
            "--rpc-max-retries",
            "0",
        ],
    );
    let elapsed = start.elapsed();

    assert_eq!(
        output.status.code(),
        Some(3),
        "a timed-out probe and fixture are execution errors; stdout: {} | stderr: {}",
        stdout(&output),
        stderr(&output)
    );

    let text = stdout(&output);
    assert!(
        text.contains("protocol not observed"),
        "the probe must time out rather than observe the slow endpoint: {text}"
    );
    assert!(
        text.contains("timed out calling getNetwork"),
        "the probe failure must be named as a getNetwork timeout: {text}"
    );
    assert!(
        !text.contains("observed protocol 28"),
        "a probe that ignored --rpc-timeout would have succeeded at 5s: {text}"
    );
    assert!(
        elapsed < RESPONSE_DELAY,
        "with a 1s timeout the run (probe 1s + fixture 1s) must finish \
         well before the endpoint's {RESPONSE_DELAY:?} delay, but took \
         {elapsed:?} — the probe is not honouring --rpc-timeout"
    );
}

/// Control: the same endpoint answering immediately still lets the probe
/// observe the network and the fixture pass under `--rpc-timeout 1`.
#[test]
fn a_fast_endpoint_still_passes_with_a_one_second_timeout() {
    let (_rt, server) = start_mock(Duration::ZERO);
    let dir = setup_project("check-rpc-timeout-fast");

    let output = run_plain(
        &dir.path,
        &[
            "check",
            "--rpc-url",
            &server.uri(),
            "--rpc-timeout",
            "1",
            "--rpc-max-retries",
            "0",
        ],
    );

    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} | stderr: {}",
        stdout(&output),
        stderr(&output)
    );
    let text = stdout(&output);
    assert!(
        text.contains("observed protocol 28"),
        "the probe observes the endpoint inside the timeout: {text}"
    );
    assert!(text.contains("1/1 applicable checks passed."), "{text}");
}
