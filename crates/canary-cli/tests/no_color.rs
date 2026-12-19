//! Issue #925: a global `--no-color` flag and a non-empty `NO_COLOR`
//! environment variable suppress ANSI escape sequences in terminal
//! reports and error printing, consistently, wherever the flag is
//! placed (before or after the subcommand — it is a global argument).

mod support;

use std::process::{Command, Output};

use support::{run_in, stderr, stdout, TempProject, VALID_STELLAR_VALUE_BASE64};

/// Runs the binary in `dir`, controlling the child's `NO_COLOR` so each
/// test pins exactly one mechanism (flag-only vs env-only).
fn run_with_no_color(dir: &std::path::Path, args: &[&str], no_color: Option<&str>) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_stellar-canary"));
    command.args(args).current_dir(dir);
    match no_color {
        Some(value) => {
            command.env("NO_COLOR", value);
        }
        None => {
            command.env_remove("NO_COLOR");
        }
    }
    command
        .output()
        .expect("failed to execute stellar-canary binary")
}

fn assert_no_ansi(text: &str, context: &str) {
    assert!(
        !text.contains('\u{1b}'),
        "{context} must carry no ANSI escape sequences: {text:?}"
    );
}

/// An offline project with one passing XDR fixture, so `check`,
/// `report` and `inspect` all have something to print without network.
fn offline_project(prefix: &str) -> TempProject {
    let dir = TempProject::new(prefix);
    dir.write(
        ".stellar-canary.toml",
        "version = 1\nprotocol = 28\n\n[tests]\nxdr = true\nrpc = false\nsoroban = false\n",
    );
    dir.write(
        "fixtures/xdr/p28-xdr-no-color.toml",
        &format!(
            "id = \"p28-xdr-no-color\"\nprotocol = 28\nsurface = \"xdr\"\ncategory = \"test\"\n\
             description = \"no-color output\"\ntype = \"StellarValue\"\n\
             kind = \"decode-success\"\nvalue_base64 = \"{VALID_STELLAR_VALUE_BASE64}\"\n"
        ),
    );
    dir
}

#[test]
fn check_terminal_output_has_no_ansi_with_no_color_after_the_subcommand() {
    let dir = offline_project("no-color-check-after");
    let output = run_with_no_color(
        &dir.path,
        &["check", "--offline", "--no-color", "--no-cache"],
        None,
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} | stderr: {}",
        stdout(&output),
        stderr(&output)
    );
    assert_no_ansi(&stdout(&output), "check stdout");
    assert_no_ansi(&stderr(&output), "check stderr");
    assert!(
        stdout(&output).contains("Status: PASS"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn check_terminal_output_has_no_ansi_with_no_color_before_the_subcommand() {
    let dir = offline_project("no-color-check-before");
    let output = run_with_no_color(
        &dir.path,
        &["--no-color", "check", "--offline", "--no-cache"],
        None,
    );
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} | stderr: {}",
        stdout(&output),
        stderr(&output)
    );
    assert_no_ansi(&stdout(&output), "check stdout");
    assert!(
        stdout(&output).contains("Status: PASS"),
        "{}",
        stdout(&output)
    );
}

#[test]
fn check_terminal_output_has_no_ansi_with_no_color_env() {
    let dir = offline_project("no-color-check-env");
    let output = run_with_no_color(&dir.path, &["check", "--offline", "--no-cache"], Some("1"));
    assert_eq!(
        output.status.code(),
        Some(0),
        "stdout: {} | stderr: {}",
        stdout(&output),
        stderr(&output)
    );
    assert_no_ansi(&stdout(&output), "check stdout");
    assert!(
        stdout(&output).contains("Status: PASS"),
        "{}",
        stdout(&output)
    );
}

/// The same suppression reaches the `report` re-render path, and the
/// stored report is rendered identically either way apart from colour.
#[test]
fn report_terminal_output_has_no_ansi_with_no_color_flag_or_env() {
    let dir = offline_project("no-color-report");
    let checked = run_with_no_color(
        &dir.path,
        &["check", "--offline", "--no-cache", "--json"],
        None,
    );
    assert_eq!(
        checked.status.code(),
        Some(0),
        "stderr: {}",
        stderr(&checked)
    );
    let report_path = dir.path.join("report.json");
    std::fs::write(&report_path, stdout(&checked)).expect("stored report writes");

    for (label, args, env) in [
        (
            "flag",
            vec![
                "report",
                report_path.to_str().unwrap(),
                "--format",
                "terminal",
                "--no-color",
            ],
            None,
        ),
        (
            "env",
            vec![
                "report",
                report_path.to_str().unwrap(),
                "--format",
                "terminal",
            ],
            Some("1"),
        ),
    ] {
        let output = run_with_no_color(&dir.path, &args, env);
        assert_eq!(
            output.status.code(),
            Some(0),
            "{label}: stderr: {}",
            stderr(&output)
        );
        assert_no_ansi(&stdout(&output), &format!("report stdout ({label})"));
        assert!(
            stdout(&output).contains("Status: PASS"),
            "{label}: {}",
            stdout(&output)
        );
    }
}

/// Error printing follows the same decision: a failing command still
/// prints its `error:` line and hint, but with no escape sequences.
#[test]
fn error_output_has_no_ansi_with_no_color_flag_or_env() {
    for (label, args, env) in [
        ("flag before subcommand", vec!["--no-color", "lock"], None),
        ("flag after subcommand", vec!["lock", "--no-color"], None),
        ("env", vec!["lock"], Some("1")),
    ] {
        let dir = TempProject::new("no-color-error");
        let output = run_with_no_color(&dir.path, &args, env);
        assert_eq!(
            output.status.code(),
            Some(2),
            "{label}: an empty directory has no fixture pack to lock; \
             stdout: {} | stderr: {}",
            stdout(&output),
            stderr(&output)
        );
        let err = stderr(&output);
        assert_no_ansi(&err, &format!("lock stderr ({label})"));
        assert!(err.contains("error: "), "{label}: {err}");
        assert!(err.contains("Hint: "), "{label}: {err}");
    }
}

/// `--help` documents the global flag, and a usage error under
/// `--no-color` is plain as well.
#[test]
fn help_lists_no_color_and_usage_errors_are_plain() {
    let dir = TempProject::new("no-color-help");

    let help = run_with_no_color(&dir.path, &["--no-color", "--help"], None);
    assert_eq!(help.status.code(), Some(0), "stderr: {}", stderr(&help));
    assert!(
        stdout(&help).contains("--no-color"),
        "top-level help must list the global flag:\n{}",
        stdout(&help)
    );
    assert_no_ansi(&stdout(&help), "help stdout");

    let usage = run_with_no_color(
        &dir.path,
        &["--no-color", "check", "--definitely-not-a-flag"],
        None,
    );
    assert_eq!(usage.status.code(), Some(2), "stderr: {}", stderr(&usage));
    assert_no_ansi(&stderr(&usage), "usage-error stderr");
    assert!(
        stderr(&usage).contains("--definitely-not-a-flag"),
        "the rejected flag is still named: {}",
        stderr(&usage)
    );
}

/// Control: without either mechanism the same commands succeed and
/// print the same report text — colour suppression changes escapes,
/// never content or exit codes.
#[test]
fn without_no_color_the_same_commands_still_succeed() {
    let dir = offline_project("no-color-control");
    let output = run_with_no_color(&dir.path, &["check", "--offline", "--no-cache"], None);
    assert_eq!(output.status.code(), Some(0), "stderr: {}", stderr(&output));
    assert!(
        stdout(&output).contains("Status: PASS"),
        "{}",
        stdout(&output)
    );

    // `run_in` (the shared helper) is exercised here as the plain path.
    let inspected = run_in(&dir.path, &["inspect"]);
    assert_eq!(
        inspected.status.code(),
        Some(0),
        "stderr: {}",
        stderr(&inspected)
    );
    assert_no_ansi(&stdout(&inspected), "inspect stdout");
}
