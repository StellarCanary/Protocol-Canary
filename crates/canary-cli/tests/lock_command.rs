//! End-to-end tests for `stellar-canary lock`
//! (`cargo test -p canary-cli --test lock_command`), covering issue
//! #445: a `.stellar-canary.lock` at the project root whose shape
//! conforms to CF-03 (lockVersion 1, `[fixtures]` with protocol and
//! packDigest), written deterministically, and never written partially
//! when the fixture pack cannot be resolved.

mod support;

use support::{run_in, stderr, stdout, TempProject};

const LOCK_FILE: &str = ".stellar-canary.lock";

const VALID_FIXTURE: &str = r#"
id = "p28-xdr-lock-001"
protocol = 28
surface = "xdr"
category = "cap-83"
description = "lock command test fixture"

[input]
kind = "roundtrip"
value_base64 = "AAAAAA=="
"#;

fn lockfile_path(project: &TempProject) -> std::path::PathBuf {
    project.path.join(LOCK_FILE)
}

fn read_lockfile(project: &TempProject) -> String {
    std::fs::read_to_string(lockfile_path(project)).expect("lockfile must exist")
}

#[test]
fn lock_writes_a_cf03_conforming_lockfile_at_the_project_root() {
    let project = TempProject::new("lock-basic");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    let output = run_in(&project.path, &["lock"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let contents = read_lockfile(&project);
    assert!(
        contents.contains("lockVersion = 1"),
        "lockfile must set lockVersion = 1, got:\n{contents}"
    );
    assert!(
        contents.contains("[tool]")
            && contents.contains(&format!("version = \"{}\"", env!("CARGO_PKG_VERSION"))),
        "lockfile must pin the tool version in [tool].version, got:\n{contents}"
    );
    assert!(
        contents.contains("[fixtures]"),
        "lockfile must contain a [fixtures] table, got:\n{contents}"
    );
    assert!(
        contents.contains("protocol = 28"),
        "lockfile must pin the protocol, got:\n{contents}"
    );
    // registryVersion is a required CF-03 key naming the pack registry
    // format this build supports.
    assert!(
        contents.contains("registryVersion = 1"),
        "lockfile must pin the registry version, got:\n{contents}"
    );

    // packDigest is a canary-pack-v1 digest: "sha256:" followed by 64
    // hex characters.
    let digest_line = contents
        .lines()
        .find(|line| line.starts_with("packDigest"))
        .expect("lockfile must contain a packDigest");
    let digest = digest_line
        .split('"')
        .nth(1)
        .expect("packDigest must be a quoted string");
    let hex = digest
        .strip_prefix("sha256:")
        .expect("packDigest must carry the sha256: algorithm prefix");
    assert_eq!(hex.len(), 64, "packDigest must be a full SHA-256: {digest}");
    assert!(
        hex.chars().all(|c| c.is_ascii_hexdigit()),
        "packDigest must be hex: {digest}"
    );

    // The success message names the file it wrote.
    assert!(
        stdout(&output).contains("packDigest"),
        "stdout must summarize the lock, got: {}",
        stdout(&output)
    );
}

#[test]
fn the_protocol_flag_pins_the_requested_protocol() {
    let project = TempProject::new("lock-protocol-flag");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    let output = run_in(&project.path, &["lock", "--protocol", "29"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(read_lockfile(&project).contains("protocol = 29"));
}

#[test]
fn the_configured_protocol_is_pinned_without_a_flag() {
    let project = TempProject::new("lock-config-protocol");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    project.write(
        ".stellar-canary.toml",
        r#"
        version = 1
        protocol = 27

        [tests]
        xdr = true
        "#,
    );

    let output = run_in(&project.path, &["lock"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(read_lockfile(&project).contains("protocol = 27"));
}

#[test]
fn locking_twice_produces_byte_identical_output() {
    let project = TempProject::new("lock-deterministic");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    assert!(run_in(&project.path, &["lock"]).status.success());
    let first = read_lockfile(&project);
    assert!(run_in(&project.path, &["lock"]).status.success());
    let second = read_lockfile(&project);
    assert_eq!(
        first, second,
        "the deterministic serializer must produce identical bytes on re-run"
    );
}

#[test]
fn identical_pack_content_at_different_locations_pins_the_same_digest() {
    // Content addressing (CF-02): the digest is independent of the pack's
    // root location — the same relative layout checked out at two paths
    // must pin the same digest. The relative layout itself *is* part of
    // the pack identity, so two checkouts use the same layout here.
    let project_a = TempProject::new("lock-pack-a");
    let project_b = TempProject::new("lock-pack-b");
    project_a.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    project_b.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    assert!(run_in(&project_a.path, &["lock"]).status.success());
    assert!(run_in(&project_b.path, &["lock"]).status.success());

    let digest_of = |project: &TempProject| {
        read_lockfile(project)
            .lines()
            .find(|line| line.starts_with("packDigest"))
            .expect("packDigest line")
            .to_string()
    };
    assert_eq!(
        digest_of(&project_a),
        digest_of(&project_b),
        "the same pack at different root paths must produce an identical packDigest"
    );
}

#[test]
fn changing_fixture_content_changes_the_digest() {
    let project = TempProject::new("lock-pack-change");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    assert!(run_in(&project.path, &["lock"]).status.success());
    let before = read_lockfile(&project);

    let edited = VALID_FIXTURE.replace("roundtrip", "decode-failure");
    project.write("fixtures/p28-xdr-lock-001.toml", &edited);
    assert!(run_in(&project.path, &["lock"]).status.success());
    let after = read_lockfile(&project);

    assert_ne!(
        before, after,
        "an edited fixture pack must be reflected in the packDigest"
    );
}

#[test]
fn an_absent_fixtures_directory_fails_without_writing_a_lockfile() {
    let project = TempProject::new("lock-absent-dir");

    let output = run_in(&project.path, &["lock"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("does not exist") && message.contains("fixtures"),
        "error must clearly name the problem, got: {message}"
    );
    assert!(
        !lockfile_path(&project).exists(),
        "a failed lock must not leave a partial lockfile behind"
    );
}

#[test]
fn lock_failures_render_a_hint() {
    let project = TempProject::new("lock-hint");

    let output = run_in(&project.path, &["lock"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("error: ") && message.contains("Hint: "),
        "lock failure must print an error line and a hint, got: {message}"
    );
    assert!(
        message.contains("--fixtures-dir"),
        "the hint must point at --fixtures-dir, got: {message}"
    );
}

#[test]
fn an_invalid_fixture_pack_fails_without_writing_a_lockfile() {
    let project = TempProject::new("lock-invalid-pack");
    // Two fixtures with the same id: `validate` rejects the pack before
    // any digest or lockfile is produced.
    project.write("fixtures/a.toml", VALID_FIXTURE);
    // Same fixture id under a different file name.
    project.write("fixtures/b.toml", VALID_FIXTURE);

    let output = run_in(&project.path, &["lock"]);
    assert!(!output.status.success());
    let message = stderr(&output);
    assert!(
        message.contains("duplicate fixture id"),
        "error must name the duplicate id, got: {message}"
    );
    assert!(
        !lockfile_path(&project).exists(),
        "an invalid pack must not leave a partial lockfile behind"
    );
}

#[test]
fn a_zero_protocol_is_rejected_before_anything_is_written() {
    let project = TempProject::new("lock-zero-protocol");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    let output = run_in(&project.path, &["lock", "--protocol", "0"]);
    assert!(!output.status.success());
    assert!(
        stderr(&output).contains("--protocol must be a positive protocol version number"),
        "got: {}",
        stderr(&output)
    );
    assert!(!lockfile_path(&project).exists());
}

/// Issue #924: `lock` resolves `fixtures_dir` through the same cascade
/// as every other command (flag, then `.stellar-canary.toml`, then the
/// default) instead of always using a literal `fixtures` directory.
#[test]
fn lock_honours_the_configured_fixtures_dir() {
    let project = TempProject::new("lock-config-fixtures-dir");
    project.write("custom-fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    project.write(
        ".stellar-canary.toml",
        "version = 1\nprotocol = 28\nfixtures_dir = \"custom-fixtures\"\n\n[tests]\nxdr = true\n",
    );

    let output = run_in(&project.path, &["lock"]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(read_lockfile(&project).contains("protocol = 28"));
}

/// Issue #924: with `--project-root`, the configuration at that root is
/// read (including its `fixtures_dir` and `protocol`), relative paths
/// resolve against it, and the lockfile is written there — not in the
/// directory the command was run from.
#[test]
fn lock_with_project_root_honours_the_config_at_that_root() {
    let project = TempProject::new("lock-project-root");
    project.write("custom-fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    project.write(
        ".stellar-canary.toml",
        "version = 1\nprotocol = 27\nfixtures_dir = \"custom-fixtures\"\n\n[tests]\nxdr = true\n",
    );
    let elsewhere = TempProject::new("lock-project-root-cwd");
    let root_arg = project.path.to_string_lossy().into_owned();

    let output = run_in(&elsewhere.path, &["lock", "--project-root", &root_arg]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));

    let contents = read_lockfile(&project);
    assert!(
        contents.contains("protocol = 27"),
        "the configured protocol at the project root is pinned, got:\n{contents}"
    );
    assert!(
        !elsewhere.path.join(LOCK_FILE).exists(),
        "the lockfile belongs at the project root, not the working directory"
    );
}

/// Issue #924: an explicit `--fixtures-dir` still wins over the
/// configured directory, and a relative value is resolved against
/// `--project-root`.
#[test]
fn lock_fixtures_dir_flag_overrides_the_configuration() {
    let project = TempProject::new("lock-flag-overrides-config");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    // The configured directory does not exist: only the flag's directory
    // can satisfy this run.
    project.write(
        ".stellar-canary.toml",
        "version = 1\nprotocol = 28\nfixtures_dir = \"missing-fixtures\"\n\n[tests]\nxdr = true\n",
    );
    let elsewhere = TempProject::new("lock-flag-cwd");
    let root_arg = project.path.to_string_lossy().into_owned();

    let output = run_in(
        &elsewhere.path,
        &[
            "lock",
            "--project-root",
            &root_arg,
            "--fixtures-dir",
            "fixtures",
        ],
    );
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(lockfile_path(&project).exists());
}

/// Issue #924: without a flag or a configured directory, `lock` keeps
/// the built-in `fixtures` default — resolved at the project root.
#[test]
fn lock_with_project_root_defaults_to_the_fixtures_directory() {
    let project = TempProject::new("lock-project-root-default");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    let elsewhere = TempProject::new("lock-project-root-default-cwd");
    let root_arg = project.path.to_string_lossy().into_owned();

    let output = run_in(&elsewhere.path, &["lock", "--project-root", &root_arg]);
    assert!(output.status.success(), "stderr: {}", stderr(&output));
    assert!(lockfile_path(&project).exists());
    assert!(!elsewhere.path.join(LOCK_FILE).exists());
}

/// Issue #924: a `--project-root` that does not exist is a configuration
/// error (exit 2), like every other command, and writes nothing.
#[test]
fn lock_with_a_missing_project_root_fails_without_writing() {
    let project = TempProject::new("lock-missing-root");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);
    let missing = project.path.join("no-such-directory");
    let missing_arg = missing.to_string_lossy().into_owned();

    let output = run_in(&project.path, &["lock", "--project-root", &missing_arg]);
    assert_eq!(output.status.code(), Some(2), "stderr: {}", stderr(&output));
    let message = stderr(&output);
    assert!(
        message.contains("--project-root") && message.contains("does not exist"),
        "the error must name the bad root, got: {message}"
    );
    assert!(!lockfile_path(&project).exists());
}

#[cfg(unix)]
#[test]
fn lock_fails_when_destination_is_unwritable() {
    use std::process::Command;

    let project = TempProject::new("lock-unwritable-dest");
    project.write("fixtures/p28-xdr-lock-001.toml", VALID_FIXTURE);

    // Set project root to read-only (mode 0o555) so lockfile creation fails.
    let _ = Command::new("chmod")
        .args(["555", project.path.to_str().unwrap()])
        .output()
        .expect("failed to set project root to read-only");

    let lockfile = lockfile_path(&project);
    let output = run_in(&project.path, &["lock"]);

    // The command must fail with exit code 2.
    assert!(
        !output.status.success(),
        "lock must fail with exit code 2; stderr: {}",
        stderr(&output)
    );
    assert_eq!(
        output.status.code(),
        Some(2),
        "lock must exit with code 2 when destination is unwritable; stderr: {}",
        stderr(&output)
    );

    // Stderr must name the permission error and the lockfile path.
    let err_msg = stderr(&output);
    assert!(
        err_msg.contains("permission") || err_msg.contains("Permission"),
        "stderr must mention permission error; got: {err_msg}"
    );
    assert!(
        err_msg.contains(&*lockfile.to_string_lossy()),
        "stderr must name the lockfile path; got: {err_msg}"
    );

    // No orphaned .tmp file must remain.
    let tmp_file = project.path.join(".stellar-canary.lock.tmp");
    assert!(
        !tmp_file.exists(),
        "no orphaned .tmp file must remain after failed lock; tmp file exists: {}",
        tmp_file.display()
    );

    // Restore write permissions.
    let _ = Command::new("chmod")
        .args(["755", project.path.to_str().unwrap()])
        .output()
        .expect("failed to restore project root permissions");
}
