//! End-to-end coverage for `stellar-canary check --output <PATH>`.
//!
//! These run the real binary against the same offline (XDR-only)
//! configuration and fixture shape `check_offline.rs` uses, so nothing
//! here touches the network.

mod support;

use support::{
    run_in, stderr, stdout, TempProject, DECODE_FAILURE_BASE64, VALID_STELLAR_VALUE_BASE64,
};

const OFFLINE_CONFIG: &str = r#"
version = 1
protocol = 28

[tests]
xdr = true
rpc = false
soroban = false
"#;

fn xdr_fixture(id: &str, value_base64: &str) -> String {
    format!(
        "id = \"{id}\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"test\"\ndescription = \"test\"\ntype = \"StellarValue\"\nkind = \"decode-success\"\nvalue_base64 = \"{value_base64}\"\n"
    )
}

/// A project directory with the offline configuration and a single
/// passing XDR fixture, plus the absolute path to hand to `--output`.
fn passing_offline_project(prefix: &str) -> TempProject {
    let dir = TempProject::new(prefix);
    dir.write(".stellar-canary.toml", OFFLINE_CONFIG);
    dir.write(
        "fixtures/p28-xdr-1.toml",
        &xdr_fixture("p28-xdr-1", VALID_STELLAR_VALUE_BASE64),
    );
    dir
}

#[test]
fn output_writes_the_same_report_that_goes_to_stdout() {
    let dir = passing_offline_project("check-output-terminal");
    let report = dir.path.join("result.txt");

    let output = run_in(&dir.path, &["check", "--output", report.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(0));
    let printed = stdout(&output);
    let written = std::fs::read_to_string(&report).expect("--output must create the file");
    assert_eq!(
        written, printed,
        "the file must hold exactly what stdout received"
    );
    assert!(written.contains("1/1 applicable checks passed."));
}

#[test]
fn output_with_json_writes_a_parseable_report_matching_stdout() {
    let dir = passing_offline_project("check-output-json");
    let report = dir.path.join("result.json");

    let output = run_in(
        &dir.path,
        &["check", "--json", "--output", report.to_str().unwrap()],
    );

    assert_eq!(output.status.code(), Some(0));
    let written = std::fs::read_to_string(&report).expect("--output must create the file");
    assert_eq!(written, stdout(&output));

    let value: serde_json::Value = serde_json::from_str(&written).expect("valid json");
    assert_eq!(value["schemaVersion"], 1);
    assert_eq!(value["targetProtocol"], 28);
    assert_eq!(value["counts"]["passed"], 1);
}

/// The contract in one test: `--output` is additive. Stdout still carries
/// the full report, and exit codes are untouched by the flag.
#[test]
fn output_is_additive_to_stdout_and_does_not_change_the_exit_code_on_failure() {
    let dir = TempProject::new("check-output-fail");
    dir.write(".stellar-canary.toml", OFFLINE_CONFIG);
    dir.write(
        "fixtures/p28-xdr-1.toml",
        &xdr_fixture("p28-xdr-1", DECODE_FAILURE_BASE64),
    );
    let report = dir.path.join("result.txt");

    let output = run_in(&dir.path, &["check", "--output", report.to_str().unwrap()]);

    assert_eq!(
        output.status.code(),
        Some(1),
        "a compatibility failure must still exit 1 with --output set"
    );
    let written = std::fs::read_to_string(&report).expect("a failing run still writes its report");
    assert_eq!(written, stdout(&output));
    assert!(written.contains("Status: NOT READY"));
}

#[test]
fn output_in_quiet_mode_writes_the_single_status_line() {
    let dir = passing_offline_project("check-output-quiet");
    let report = dir.path.join("result.txt");

    let output = run_in(
        &dir.path,
        &["check", "--quiet", "--output", report.to_str().unwrap()],
    );

    assert_eq!(output.status.code(), Some(0));
    let written = std::fs::read_to_string(&report).expect("--output must create the file");
    assert_eq!(written, stdout(&output));
    assert_eq!(written.trim(), "Status: PASS");
}

#[test]
fn output_truncates_an_existing_file() {
    let dir = passing_offline_project("check-output-truncate");
    let report = dir.path.join("result.txt");
    dir.write("result.txt", "stale contents from an earlier run\n");

    let output = run_in(&dir.path, &["check", "--output", report.to_str().unwrap()]);

    assert_eq!(output.status.code(), Some(0));
    let written = std::fs::read_to_string(&report).expect("--output must write the file");
    assert!(!written.contains("stale contents"));
    assert_eq!(written, stdout(&output));
}

#[test]
fn an_unwritable_output_path_is_a_configuration_error() {
    let dir = passing_offline_project("check-output-unwritable");
    // `std::fs::write` does not create parent directories, so this path
    // cannot be written without one existing first.
    let report = dir.path.join("no-such-directory").join("result.txt");

    let output = run_in(&dir.path, &["check", "--output", report.to_str().unwrap()]);

    assert_eq!(
        output.status.code(),
        Some(2),
        "an unusable --output path is a configuration error, not a compatibility result"
    );
    assert!(
        stdout(&output).is_empty(),
        "nothing can be printed for a run whose report was not written"
    );
    let err = stderr(&output);
    assert!(err.contains("failed to write report to"), "stderr: {err}");
    assert!(err.contains("result.txt"), "stderr: {err}");
}

/// On Unix, a destination directory whose mode forbids writing (`0555`)
/// rejects both the report and the sibling `.tmp` file the atomic write
/// stages it in. That is an I/O permission error, and it must surface as
/// the same clean configuration error as any other unusable `--output`
/// path: exit code 2, a message naming the path and the OS cause, and no
/// unhandled panic (a stack trace is not a diagnostic).
#[cfg(unix)]
#[test]
fn a_read_only_output_directory_is_a_clean_configuration_error() {
    use std::os::unix::fs::PermissionsExt;

    let dir = passing_offline_project("check-output-readonly-dir");
    let read_only = dir.path.join("read-only");
    std::fs::create_dir(&read_only).expect("create the destination directory");
    std::fs::set_permissions(&read_only, std::fs::Permissions::from_mode(0o555))
        .expect("make the destination directory read-only");

    /// Restores owner write permission on drop so `TempProject`'s cleanup
    /// can remove the tree; a directory left at `0555` would leak one
    /// scratch directory per run.
    struct RestoreWritable<'a>(&'a std::path::Path);

    impl Drop for RestoreWritable<'_> {
        fn drop(&mut self) {
            let _ = std::fs::set_permissions(self.0, std::fs::Permissions::from_mode(0o755));
        }
    }
    let _restore = RestoreWritable(&read_only);

    // Root (some containers and CI shells run as uid 0) bypasses file mode
    // bits, so `0555` would not actually be unwritable. Probe the mode
    // before asserting anything: on such hosts the permission this test is
    // about cannot be simulated, and there is no failure to observe.
    let probe = read_only.join("probe");
    if std::fs::write(&probe, "probe").is_ok() {
        let _ = std::fs::remove_file(&probe);
        return;
    }

    let report = read_only.join("result.txt");
    let output = run_in(&dir.path, &["check", "--output", report.to_str().unwrap()]);

    assert_eq!(
        output.status.code(),
        Some(2),
        "a destination directory that denies writes is a configuration error, not a compatibility result; stderr: {}",
        stderr(&output)
    );
    assert!(
        stdout(&output).is_empty(),
        "nothing can be printed for a run whose report was not written"
    );
    assert!(
        !report.exists(),
        "no report may appear in a directory that denies writes"
    );

    let leftovers: Vec<_> = std::fs::read_dir(&read_only)
        .expect("read the destination directory")
        .map(|entry| entry.expect("read a directory entry").file_name())
        .collect();
    assert!(
        leftovers.is_empty(),
        "a failed atomic write must not leave its .tmp sibling behind: {leftovers:?}"
    );

    let err = stderr(&output);
    assert!(
        err.contains("failed to write report to"),
        "the error must name the failed write; stderr: {err}"
    );
    assert!(
        err.contains("result.txt"),
        "the error must name the path the user asked for; stderr: {err}"
    );
    assert!(
        err.contains("Permission denied"),
        "the OS cause must survive into the message; stderr: {err}"
    );
    assert!(
        err.contains("Hint:") && err.contains("file mode"),
        "a permission failure must carry the actionable file-mode hint; stderr: {err}"
    );
    assert!(
        !err.contains("panicked at") && !err.contains("stack backtrace"),
        "a permission error must be reported, never unwrapped into a panic; stderr: {err}"
    );
}

// -- `check --offline --quiet`: one status line per outcome ----------------

#[test]
fn quiet_offline_prints_only_pass_and_exits_zero_for_a_passing_fixture() {
    let dir = passing_offline_project("check-quiet-pass");

    let output = run_in(&dir.path, &["check", "--offline", "--quiet"]);

    assert_eq!(output.status.code(), Some(0), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim_end(), "Status: PASS");
}

#[test]
fn quiet_offline_prints_not_ready_and_exits_one_for_a_failing_fixture() {
    let dir = TempProject::new("check-quiet-fail");
    dir.write(".stellar-canary.toml", OFFLINE_CONFIG);
    dir.write(
        "fixtures/p28-xdr-1.toml",
        &xdr_fixture("p28-xdr-1", DECODE_FAILURE_BASE64),
    );

    let output = run_in(&dir.path, &["check", "--offline", "--quiet"]);

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim_end(), "Status: NOT READY");
}

/// `--offline` cannot reach `Status::Error` (an unusable XDR fixture is
/// rejected while loading, exit 4, before any status line exists), so the
/// `ERROR` arm is driven by an RPC fixture against a port nothing listens on.
#[test]
fn quiet_prints_error_when_a_fixture_cannot_be_executed() {
    let dir = TempProject::new("check-quiet-error");
    dir.write(
        ".stellar-canary.toml",
        "version = 1\nprotocol = 28\n\n[tests]\nxdr = false\nrpc = true\nsoroban = false\n",
    );
    dir.write(
        "fixtures/p28-rpc-1.toml",
        "id = \"p28-rpc-1\"\nprotocol = 28\nsurface = \"rpc\"\ncategory = \"test\"\ndescription = \"test\"\nmethod = \"get-network\"\n\n[[assert]]\nkind = \"field-exists\"\nfield = \"passphrase\"\n",
    );

    let output = run_in(
        &dir.path,
        &["check", "--quiet", "--rpc-url", "http://127.0.0.1:1"],
    );

    assert_eq!(
        stdout(&output).trim_end(),
        "Status: ERROR",
        "{}",
        stderr(&output)
    );
    assert_eq!(output.status.code(), Some(3), "{}", stderr(&output));
}

#[test]
fn quiet_offline_rejects_an_unsupported_xdr_type_before_printing_any_status() {
    let dir = TempProject::new("check-quiet-bad-fixture");
    dir.write(".stellar-canary.toml", OFFLINE_CONFIG);
    dir.write(
        "fixtures/p28-xdr-1.toml",
        &xdr_fixture("p28-xdr-1", VALID_STELLAR_VALUE_BASE64)
            .replace("StellarValue", "NoSuchXdrType"),
    );

    let output = run_in(&dir.path, &["check", "--offline", "--quiet"]);

    assert_eq!(output.status.code(), Some(4), "{}", stderr(&output));
    assert!(
        stdout(&output).trim().is_empty(),
        "no status line for a run that never started: {}",
        stdout(&output)
    );
    assert!(stderr(&output).contains("unsupported XDR type name"));
}

#[test]
fn quiet_offline_with_a_pass_and_a_fail_reports_not_ready() {
    let dir = TempProject::new("check-quiet-mixed");
    dir.write(".stellar-canary.toml", OFFLINE_CONFIG);
    dir.write(
        "fixtures/p28-xdr-good.toml",
        &xdr_fixture("p28-xdr-good", VALID_STELLAR_VALUE_BASE64),
    );
    dir.write(
        "fixtures/p28-xdr-bad.toml",
        &xdr_fixture("p28-xdr-bad", DECODE_FAILURE_BASE64),
    );

    let output = run_in(&dir.path, &["check", "--offline", "--quiet"]);

    assert_eq!(output.status.code(), Some(1), "{}", stderr(&output));
    assert_eq!(stdout(&output).trim_end(), "Status: NOT READY");
}
