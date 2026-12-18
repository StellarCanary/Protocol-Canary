//! Command implementations.

use std::io::Write;
use std::path::{Path, PathBuf};

use canary_core::{
    CachePolicy, CacheStore, CanaryError, DefaultPolicyEvaluator, ExecutionContext, ExitCode,
    NetworkContext, Policy, PolicyEvaluator, ProtocolVersion, RunOptions, Surface,
};

use crate::cli::FixturePackArgs;
use canary_git::{collect_git_context, CliGitRepository};
use canary_report::{
    diff, JUnitReporter, JsonReporter, MarkdownReporter, NetworkSummary, ProjectSummary,
    ReportInput, TerminalReporter,
};
use canary_rpc::{validate_network_info, HttpRpcClient, RetryPolicy, RpcClient, RpcError};
use canary_runner::{EnabledSurfaces, NetworkMode};
use clap::CommandFactory;

use crate::cli::{
    CacheClearArgs, CheckArgs, Cli, CompletionsArgs, ConfigValidateArgs, DiffArgs, FixturesArgs,
    FixturesFormat, InspectArgs, InspectFormat, LockArgs, LockVerifyArgs, OutputFormat, ReportArgs,
};
use crate::error::{hint_for, no_color_from_env, print_error, strip_ansi_sequences};
use crate::fixtures_json;
use crate::inspect_json;
use crate::network::{default_rpc_url, parse_network_name, resolve_passphrase};

use canary_config::LockError;

const CACHE_DIR_NAME: &str = ".stellar-canary-cache";

/// Drops ANSI escape sequences from `text` when colour is off for this
/// run — a non-empty `NO_COLOR`, which `main` also sets when `--no-color`
/// was given (issue #925). Applied to terminal-format reports and to
/// hand-printed error lines; JSON/Markdown/JUnit output is data and is
/// never rewritten.
fn plain_if_no_color(text: String) -> String {
    if no_color_from_env() {
        strip_ansi_sequences(&text)
    } else {
        text
    }
}

/// The Git commit this binary was built from, captured by `build.rs`, or
/// `None` when the build had no usable Git history.
///
/// The value is validated here as well as in `build.rs`: the compile-time
/// variable is the only input, and anything that is not a full lowercase hex
/// object name is treated as unknown rather than copied into a report.
fn build_commit() -> Option<String> {
    normalized_commit(option_env!("CANARY_BUILD_COMMIT").unwrap_or(""))
}

fn normalized_commit(raw: &str) -> Option<String> {
    let commit = raw.trim();
    let full_length = commit.len() == 40 || commit.len() == 64;
    let lower_hex = commit
        .bytes()
        .all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    (full_length && lower_hex).then(|| commit.to_string())
}

/// Rejects `--protocol 0` the same way the config loader rejects
/// `protocol = 0`, so the flag can't bypass that validation.
fn validated_protocol_flag(protocol: Option<u32>) -> Result<Option<u32>, CanaryError> {
    match protocol {
        Some(0) => Err(CanaryError::Configuration(
            "--protocol must be a positive protocol version number".to_string(),
        )),
        other => Ok(other),
    }
}

/// The directory a command operates on (CF-07 section 2).
///
/// It is the current directory unless `--project-root` is given, and it is
/// never found by searching parent directories (D-08): a monorepo member is
/// selected by naming it, so the engine can never silently check a different
/// project than the one the caller pointed at.
struct ProjectRoot {
    path: PathBuf,
    /// `true` when the root came from `--project-root`. Relative input paths
    /// are then resolved against it instead of the caller's working
    /// directory; without the flag they are left exactly as given, which is
    /// the same file because the root is the working directory.
    explicit: bool,
}

impl ProjectRoot {
    fn resolve(flag: Option<&Path>) -> Result<ProjectRoot, CanaryError> {
        let Some(requested) = flag else {
            let path = std::env::current_dir().map_err(|e| {
                CanaryError::Internal(format!("failed to read current directory: {e}"))
            })?;
            return Ok(ProjectRoot {
                path,
                explicit: false,
            });
        };

        let metadata = std::fs::metadata(requested).map_err(|e| {
            let reason = if e.kind() == std::io::ErrorKind::NotFound {
                "does not exist".to_string()
            } else {
                format!("cannot be read: {e}")
            };
            CanaryError::Configuration(format!("--project-root {} {reason}", requested.display()))
        })?;
        if !metadata.is_dir() {
            return Err(CanaryError::Configuration(format!(
                "--project-root {} is not a directory",
                requested.display()
            )));
        }

        // Resolved once, here, so every later join and the reported project
        // name agree on one absolute location.
        let canonical = std::fs::canonicalize(requested).map_err(|e| {
            CanaryError::Configuration(format!(
                "--project-root {} could not be resolved: {e}",
                requested.display()
            ))
        })?;
        Ok(ProjectRoot {
            path: without_verbatim_prefix(canonical),
            explicit: true,
        })
    }

    /// Resolves a caller-supplied input path (`--config`, `--fixtures-dir`,
    /// `--output`) against the project root when one was given explicitly.
    fn resolve_input(&self, path: &Path) -> PathBuf {
        if self.explicit && path.is_relative() {
            self.path.join(path)
        } else {
            path.to_path_buf()
        }
    }
}

/// `std::fs::canonicalize` returns `\\?\C:\...` on Windows. That form is
/// valid but is shown to users in `inspect` and is not what they typed, so
/// plain drive paths are converted back.
fn without_verbatim_prefix(path: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        if let Some(rest) = path.to_str().and_then(|s| s.strip_prefix(r"\\?\")) {
            if rest.as_bytes().get(1) == Some(&b':') {
                return PathBuf::from(rest);
            }
        }
    }
    path
}

/// The directory `check` reads and writes cached results under.
///
/// `--cache-dir` replaces the default `.stellar-canary-cache` in the project
/// root; like every other caller-supplied path it is resolved against
/// `--project-root` when one was given. The directory is created here, before
/// any fixture runs, so a location that cannot be created (a read-only mount,
/// or a path that runs through a regular file) is reported as a configuration
/// error naming the flag instead of surfacing later as an opaque per-fixture
/// cache-write failure. With `--no-cache` nothing is created, matching a run
/// that never touches the cache.
fn resolve_cache_dir(
    args: &CheckArgs,
    project_root: &ProjectRoot,
    root: &Path,
) -> Result<PathBuf, CanaryError> {
    let Some(requested) = &args.cache_dir else {
        return Ok(root.join(CACHE_DIR_NAME));
    };
    let dir = project_root.resolve_input(requested);
    if !args.no_cache {
        std::fs::create_dir_all(&dir).map_err(|e| {
            CanaryError::Configuration(format!(
                "--cache-dir {} could not be created: {e}",
                dir.display()
            ))
        })?;
    }
    Ok(dir)
}

/// The error `check` and `inspect` both raise when their fixture filters
/// select nothing, so a non-matching filter reads the same in both.
fn no_matching_fixtures(fixture: Option<&str>, surface: Option<Surface>) -> CanaryError {
    let mut filters = Vec::new();
    if let Some(fixture) = fixture {
        filters.push(format!("--fixture {fixture:?}"));
    }
    if let Some(surface) = surface {
        filters.push(format!("--surface {surface}"));
    }
    CanaryError::Configuration(format!(
        "no matching fixtures found for {}",
        filters.join(" and ")
    ))
}

/// Runs `stellar-canary check`, the only command that executes fixtures.
///
/// `args` holds the parsed `check` flags. [`CheckArgs::protocol`],
/// [`CheckArgs::config`], [`CheckArgs::project_root`],
/// [`CheckArgs::fixtures_dir`], [`CheckArgs::network`] and
/// [`CheckArgs::rpc_url`] select the target, project, pack and endpoint
/// (flags override the matching configuration setting);
/// [`CheckArgs::fixture`] and [`CheckArgs::surface`] narrow the plan.
/// [`CheckArgs::offline`], [`CheckArgs::locked`], [`CheckArgs::allow_empty`],
/// the cache flags and the policy flags qualify how the run proceeds, and
/// [`CheckArgs::format`], [`CheckArgs::json`], [`CheckArgs::quiet`] and
/// [`CheckArgs::output`] choose what is rendered.
///
/// The rendered report goes to stdout (terminal by default, or JSON,
/// Markdown and JUnit on request); [`CheckArgs::output`] also writes those
/// bytes to a file. A live run probes the RPC endpoint and may execute
/// RPC/Soroban fixtures, while `--offline` opens no socket; no run submits
/// a transaction. The cache directory is created unless `--no-cache` is
/// given. Errors, the empty-plan and mismatch warnings, and a final
/// connection hint go to stderr.
///
/// The returned [`ExitCode`] is the outcome of the run: [`ExitCode::Pass`]
/// for a pass or an unpromoted warning, [`ExitCode::CompatibilityFailure`]
/// for a failing policy decision, [`ExitCode::ExecutionError`] if any
/// fixture could not execute (even when others passed),
/// [`ExitCode::ConfigurationError`] for a bad invocation, configuration,
/// empty plan without `--allow-empty` or stale `--locked` pin, and
/// [`ExitCode::InvalidFixture`] for an unreadable or invalid fixture.
/// Internal failures return [`ExitCode::InternalError`]. This is the code
/// the binary passes to the operating system.
pub async fn run_check(args: CheckArgs) -> ExitCode {
    match run_check_inner(args).await {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

async fn run_check_inner(args: CheckArgs) -> Result<ExitCode, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();

    let config = match &args.config {
        Some(path) => canary_config::load(&project_root.resolve_input(path))?,
        None => canary_config::load_from_root(&root)?.unwrap_or_default(),
    };

    // Cascade per key: an explicitly passed CLI flag beats the matching
    // `.stellar-canary.toml` setting, which beats the built-in default
    // (issue #474).
    let settings = canary_config::resolve_settings(
        &config,
        canary_config::CliOverrides {
            network: args.network.clone(),
            rpc_url: args.rpc_url.clone(),
            fixtures_dir: args.fixtures_dir.clone(),
        },
    );
    let fixtures_dir = project_root.resolve_input(&settings.fixtures_dir);

    // `--locked` is verified before any fixture loads or runs: a missing
    // or stale pin must fail the whole run with exit code 2, not surface
    // after fixtures have already executed (issue #446).
    if args.locked {
        verify_locked(&root, &fixtures_dir)?;
    }

    let target_protocol =
        ProtocolVersion(validated_protocol_flag(args.protocol)?.unwrap_or(config.protocol));

    let project = canary_project::detect(&root);
    let explicit_type = match config.project.project_type {
        canary_config::ProjectTypeSetting::Auto => None,
        canary_config::ProjectTypeSetting::Explicit(t) => Some(t),
    };
    let mut project = project;
    project.project_type =
        canary_project::resolve_project_type(project.project_type, explicit_type);

    // `--offline` never touches the network: no endpoint resolution, no
    // `getNetwork` probe, and (see below) no RPC/Soroban fixtures in the
    // plan — so an air-gapped run performs zero socket connections.
    let network_mode = if args.offline {
        NetworkMode::Offline
    } else {
        NetworkMode::Live
    };

    let discovered_fixtures = if fixtures_dir.is_dir() {
        canary_fixtures::load_directory(&fixtures_dir)?
    } else {
        Vec::new()
    };
    let loaded_fixtures: Vec<_> = canary_runner::filter_fixtures(
        &discovered_fixtures,
        args.fixture.as_deref(),
        args.surface.map(Into::into),
    )
    .into_iter()
    .cloned()
    .collect();

    if loaded_fixtures.is_empty() && (args.fixture.is_some() || args.surface.is_some()) {
        return Err(no_matching_fixtures(
            args.fixture.as_deref(),
            args.surface.map(Into::into),
        ));
    }

    let fixture_store = canary_fixtures::validate(&loaded_fixtures)?;
    let enabled = EnabledSurfaces {
        xdr: config.tests.xdr,
        rpc: config.tests.rpc,
        soroban: config.tests.soroban,
    };
    let plan = canary_runner::build_plan_with(
        &loaded_fixtures,
        target_protocol,
        enabled,
        &project,
        network_mode,
    )?;

    let has_explicit_filter = args.fixture.is_some() || args.surface.is_some();
    let planned_network_checks = !plan.rpc.is_empty() || !plan.soroban.is_empty();
    let configured_network_checks = config.tests.rpc || config.tests.soroban;
    let live_checks_needed = (if has_explicit_filter {
        planned_network_checks
    } else {
        configured_network_checks
    }) && network_mode == NetworkMode::Live;
    let network_name = parse_network_name(&settings.network);
    let (network_context, network_summary) = if live_checks_needed {
        let rpc_url = settings
            .rpc_url
            .clone()
            .or_else(|| default_rpc_url(&network_name).map(str::to_string))
            .ok_or_else(|| {
                CanaryError::Configuration(format!(
                    "no RPC URL for network {network_name}: pass --rpc-url or set rpc_url in .stellar-canary.toml (no built-in default)"
                ))
            })?;
        let passphrase = resolve_passphrase(&network_name, args.network_passphrase.as_deref());

        // Fetch the endpoint's network identity and compare it against
        // what this run assumed (see `canary_rpc::validate_network_info`,
        // the constructor of RpcError::NetworkMismatch/ProtocolMismatch):
        //
        // - A transport-level failure leaves `observed_protocol` as `None`
        //   (rendered as "protocol not observed"); it does not block the
        //   run — individual RPC/Soroban fixtures still report the outage
        //   as execution errors.
        // - A passphrase mismatch means `--network` (or an explicit
        //   `--network-passphrase`) and `--rpc-url` refer to different
        //   networks: abort as a configuration error rather
        //   than attribute results to the wrong network.
        // - A protocol mismatch is a warning, not a failure: running a
        //   target-protocol run against a not-yet-upgraded network is a
        //   core upgrade-rehearsal use case, but it must be visible
        //   rather than only an annotation in the report.
        // In --verbose mode every attempt of this probe (and, through
        // `RunOptions`, of every fixture call) is logged to stderr with
        // its attempt number and duration; the endpoint URL is scrubbed
        // inside the client, so credentials never reach the log.
        let client = HttpRpcClient::new(rpc_url.clone())
            .with_timeout(std::time::Duration::from_secs(args.rpc_timeout))
            .with_verbose(args.verbose)
            .with_retry_policy(RetryPolicy::from_retries(
                args.rpc_max_retries,
                std::time::Duration::from_millis(args.rpc_retry_delay_ms),
            ));
        let (observed_protocol, network_error) = match client.get_network().await {
            Ok(info) => {
                if let Err(err) = validate_network_info(&info, &passphrase, target_protocol.0) {
                    match err {
                        RpcError::NetworkMismatch { .. } => {
                            return Err(CanaryError::Configuration(err.to_string()));
                        }
                        RpcError::ProtocolMismatch { .. } => {
                            eprintln!("warning: {err}");
                        }
                        other => return Err(other.into()),
                    }
                }
                (Some(ProtocolVersion(info.protocol_version)), None)
            }
            // A transport failure does not abort the run — each fixture
            // still reports the outage as an execution error — and the
            // matching `Hint:` is printed once at the end of the run, when
            // (and only when) that outage is the run's outcome.
            Err(e) => (None, Some(e.to_string())),
        };

        let context = NetworkContext {
            name: network_name.clone(),
            rpc_url,
            passphrase,
            observed_protocol,
        };
        let summary = NetworkSummary {
            name: network_name,
            observed_protocol,
            error: network_error,
        };
        (context, Some(summary))
    } else {
        (
            NetworkContext {
                name: network_name,
                rpc_url: String::new(),
                passphrase: String::new(),
                observed_protocol: None,
            },
            None,
        )
    };

    // Preserve the established diagnostic order for unfiltered runs by
    // checking empty plans after the normal live-network probe.
    if plan.applicable_count() == 0 {
        let explanation = canary_runner::explain_empty_plan(
            &plan,
            &loaded_fixtures,
            target_protocol,
            &fixtures_dir,
        );
        if !args.allow_empty {
            return Err(CanaryError::Configuration(format!(
                "{explanation} Executing nothing is not evidence of compatibility; pass --allow-empty if an empty run is intended."
            )));
        }
        eprintln!("warning: {explanation} Continuing because --allow-empty was given; this result is not evidence of compatibility.");
    }

    let git = collect_git_context(&CliGitRepository::new(&root));

    let cache_dir = resolve_cache_dir(&args, &project_root, &root)?;
    let context = ExecutionContext {
        protocol: target_protocol,
        project: project.clone(),
        network: network_context,
        fixtures: fixture_store,
        git: git.clone(),
        cache: CacheStore::new(cache_dir).with_policy(CachePolicy {
            enabled: !args.no_cache,
            live_max_age: args.live_cache_ttl.map(std::time::Duration::from_secs),
        }),
        options: RunOptions {
            verbose: args.verbose,
            quiet: args.quiet,
            max_concurrency: args.max_concurrency,
            rpc_timeout: args.rpc_timeout,
            rpc_max_retries: args.rpc_max_retries,
            rpc_retry_delay_ms: args.rpc_retry_delay_ms,
        },
    };

    let results = canary_runner::execute(&plan, &context, &context.network.rpc_url).await;

    let has_warnings = canary_runner::summarize(&results).has_warnings();
    // The report describes the run's own outcome, so `--fail-on-warning` does
    // not rewrite it: a run whose only problems are warnings still reports
    // `status: "warning"`. The flag is a CI gate, so it only promotes the
    // decision used for the exit code (see `policy.rs` in `canary-core`). A
    // configured `warnings_are_failures` remains a policy decision and does
    // promote the report status to `fail`, as before.
    let policy = Policy {
        warnings_are_failures: config.policy.warnings_are_failures,
    };
    let decision = DefaultPolicyEvaluator.evaluate(&results, &policy);
    let gate = if args.fail_on_warning && has_warnings {
        canary_core::PolicyDecision::Fail
    } else {
        decision
    };
    let exit_code = canary_core::exit_code_for_run(&results, gate);

    // The fixtures' own CF-04 evidence, so the terminal report can show
    // which results are backed by a verification record. A fixture with
    // no record is simply absent here, which reporters render as
    // `[unverified]`.
    let verification: Vec<canary_report::VerificationSummary> = loaded_fixtures
        .iter()
        .filter_map(|fixture| {
            fixture
                .verification
                .as_ref()
                .map(|record| canary_report::VerificationSummary {
                    fixture_id: fixture.metadata.id.clone(),
                    method: record.method.as_str().to_string(),
                    outcome: record.outcome.as_str().to_string(),
                    checked_at: record.checked_at.clone(),
                })
        })
        .collect();

    let report_input = ReportInput {
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        target_protocol,
        project: ProjectSummary {
            name: project.name.clone(),
            project_type: project.project_type,
        },
        network: network_summary,
        results,
        skipped: plan
            .skipped
            .iter()
            .map(|s| canary_report::SkipSummary {
                fixture_id: s.fixture_id.clone(),
                surface: s.surface,
                reason: s.reason.clone(),
                code: s.cause.code(),
            })
            .collect(),
        verification,
        decision,
        git,
        verbose: args.verbose,
        run: Some(canary_report::RunSummary {
            tool_build_commit: build_commit(),
        }),
    };

    let format = if args.json {
        OutputFormat::Json
    } else {
        args.format
    };
    let rendered = if format == OutputFormat::Terminal && args.quiet {
        format!(
            "Status: {}",
            match report_input.overall_status() {
                canary_report::ReportStatus::Pass => "PASS",
                canary_report::ReportStatus::Warning => "WARNING",
                canary_report::ReportStatus::Fail => "NOT READY",
                canary_report::ReportStatus::Error => "ERROR",
            }
        )
    } else {
        match format {
            OutputFormat::Terminal => TerminalReporter::render(&report_input),
            OutputFormat::Json => JsonReporter::render(&report_input),
            OutputFormat::Markdown => MarkdownReporter::render(&report_input),
            OutputFormat::JUnit => JUnitReporter::render(&report_input),
        }
    };
    // `--no-color` / `NO_COLOR`: terminal output carries no ANSI escapes.
    let rendered = if format == OutputFormat::Terminal {
        plain_if_no_color(rendered)
    } else {
        rendered
    };

    // `--output` writes the report *as well as* printing it, so shell
    // redirection keeps working for existing callers. The file is written
    // before anything reaches stdout: a path that cannot be written fails
    // loudly rather than after a report has already been printed.
    if let Some(path) = &args.output {
        write_report_file(&project_root.resolve_input(path), &rendered)?;
    }
    println!("{rendered}");

    // A transport failure surfaces as execution errors in the report
    // (exit 3), not as an `error:` line, so this is where its hint
    // belongs: after the report, and only when the unreachable endpoint
    // is the run's outcome. A different headline — an empty plan, a
    // configuration error — already says enough about itself.
    if exit_code == ExitCode::ExecutionError {
        if let Some(hint) = report_input
            .network
            .as_ref()
            .and_then(|summary| summary.error.as_deref())
            .and_then(hint_for)
        {
            eprintln!("Hint: {hint}");
        }
    }

    Ok(exit_code)
}

/// Writes the rendered report to `path` with exactly the bytes
/// `println!` puts on stdout — trailing newline included — so `--output`
/// and shell redirection produce identical files.
///
/// The write is atomic ([`canary_report::atomic_write_report`]): the bytes
/// go to a `.tmp` sibling that is renamed over `path`, so a crash or a
/// full disk can never leave a truncated report behind, and an existing
/// file's permissions are preserved.
///
/// An unwritable path is a configuration error (the same exit code as any
/// other unusable caller-supplied path, e.g. a missing `--config` file),
/// not a compatibility result. The underlying error already names the
/// path, so it is passed through unchanged.
fn write_report_file(path: &Path, rendered: &str) -> Result<(), CanaryError> {
    canary_report::atomic_write_report(path, &format!("{rendered}\n"))
        .map_err(|err| CanaryError::Configuration(err.to_string()))
}

/// Prints offline project diagnostics and the planned fixture run.
///
/// Inspects the project in the current working directory, printing detected
/// project capabilities, active configuration settings, and an offline
/// compatibility plan for the target protocol to stdout:
/// - Project root and resolved project type (highlighting configuration overrides).
/// - Detected capabilities (Stellar SDK/XDR dependencies, Soroban contracts,
///   RPC client usage, and WASM artifacts).
/// - Configured and target protocol versions.
/// - Status of compatibility surfaces (XDR, RPC, Soroban).
/// - Planned fixtures loaded from [`InspectArgs::fixtures_dir`], showing which
///   fixtures would run on each surface and which would be skipped (with reasons).
///
/// Like [`run_report`], this command operates entirely offline: it performs no
/// network requests and does not execute any test fixtures. An absent fixture
/// directory is tolerated and simply yields an empty plan rather than failing.
///
/// Returns [`ExitCode::Pass`] when inspection completes successfully.
///
/// # Errors
///
/// This function returns an [`ExitCode`] rather than a `Result`. Any error
/// encountered during inspection is printed to stderr with an `error:` prefix
/// and mapped to an appropriate exit code:
/// - [`ExitCode::ConfigurationError`] if `--protocol 0` is supplied, an
///   explicit configuration file cannot be read, or configuration is malformed.
/// - [`ExitCode::InvalidFixture`] if a fixture file is unreadable, contains
///   malformed TOML, has duplicate IDs, or references missing companion files.
/// - [`ExitCode::InternalError`] if the current working directory cannot be
///   read.
///
/// # Examples
///
/// ```text
/// # Inspect the current project using default configuration.
/// stellar-canary inspect
///
/// # Inspect against an explicit target protocol version.
/// stellar-canary inspect --protocol 28
///
/// # Inspect with an explicit configuration file and custom fixture directory.
/// stellar-canary inspect --config .custom-canary.toml --fixtures-dir ./fixtures
/// ```
pub fn run_inspect(args: InspectArgs) -> ExitCode {
    match run_inspect_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

/// Everything `inspect` resolves before choosing a renderer, so the
/// terminal and JSON paths agree on one set of facts.
struct InspectSetup {
    root: std::path::PathBuf,
    root_selected_by: &'static str,
    config: canary_config::ConfigFile,
    /// The configuration file that was read, if any. Decides
    /// `config.found`, `config.path` and `target.source` in the JSON
    /// document, so "no file found" stays `None` rather than being
    /// collapsed into a default config.
    config_file: Option<std::path::PathBuf>,
    /// The fixture directory after the `--fixtures-dir` / configuration
    /// cascade (issue #474), resolved against `--project-root` when one
    /// was given (CF-07).
    fixtures_dir: std::path::PathBuf,
    detected: canary_core::ProjectContext,
    /// [`InspectSetup::detected`] with the resolved (effective) type.
    project: canary_core::ProjectContext,
    details: canary_project::DetailedDetection,
    explicit_type: Option<canary_core::ProjectType>,
    target_protocol: ProtocolVersion,
    /// `flag`, `config` or `default` (CA-03).
    target_source: &'static str,
    /// `--fixture`: the ID pattern that narrows the plan, as in `check`.
    fixture: Option<String>,
}

fn inspect_setup(args: &InspectArgs) -> Result<InspectSetup, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();
    let root_selected_by = if project_root.explicit {
        "flag"
    } else {
        "current-directory"
    };

    let (config, config_file) = match &args.config {
        Some(path) => {
            let resolved = project_root.resolve_input(path);
            (canary_config::load(&resolved)?, Some(resolved))
        }
        None => match canary_config::load_from_root(&root)? {
            Some(config) => (config, Some(root.join(canary_config::CONFIG_FILE_NAME))),
            None => (canary_config::ConfigFile::default(), None),
        },
    };

    // `--fixtures-dir` overrides the configured `fixtures_dir`, which
    // overrides the built-in default (issue #474).
    let settings = canary_config::resolve_settings(
        &config,
        canary_config::CliOverrides {
            fixtures_dir: args.fixtures_dir.clone(),
            ..canary_config::CliOverrides::default()
        },
    );
    let fixtures_dir = project_root.resolve_input(&settings.fixtures_dir);

    let explicit_type = match config.project.project_type {
        canary_config::ProjectTypeSetting::Auto => None,
        canary_config::ProjectTypeSetting::Explicit(t) => Some(t),
    };
    let details = canary_project::detect_project(&root, explicit_type);
    let project = details.context.clone();
    let mut detected = project.clone();
    detected.project_type = details.detected_type;

    let target_source = if args.protocol.is_some() {
        "flag"
    } else if config_file.is_some() {
        "config"
    } else {
        "default"
    };
    let target_protocol =
        ProtocolVersion(validated_protocol_flag(args.protocol)?.unwrap_or(config.protocol));

    // A `--fixture` pattern that selects nothing fails before any output,
    // with the error and exit code `check` gives for the same pattern.
    if let Some(pattern) = args.fixture.as_deref() {
        let discovered = if fixtures_dir.is_dir() {
            canary_fixtures::load_directory(&fixtures_dir)?
        } else {
            Vec::new()
        };
        if canary_runner::filter_fixtures(&discovered, Some(pattern), None).is_empty() {
            return Err(no_matching_fixtures(Some(pattern), None));
        }
    }

    Ok(InspectSetup {
        root,
        root_selected_by,
        config,
        config_file,
        fixtures_dir,
        detected,
        project,
        details,
        explicit_type,
        target_protocol,
        target_source,
        fixture: args.fixture.clone(),
    })
}

fn run_inspect_inner(args: InspectArgs) -> Result<ExitCode, CanaryError> {
    let setup = inspect_setup(&args)?;

    let format = if args.json {
        InspectFormat::Json
    } else {
        args.format
    };
    match format {
        InspectFormat::Terminal => run_inspect_terminal(setup)?,
        InspectFormat::Json => run_inspect_json(setup)?,
    }

    Ok(ExitCode::Pass)
}

/// Loads the fixture directory and builds the plan, the one step both
/// renderers share.
fn inspect_plan(
    setup: &InspectSetup,
) -> Result<
    (
        Vec<canary_fixtures::LoadedFixture>,
        canary_runner::CompatibilityPlan,
    ),
    CanaryError,
> {
    let discovered_fixtures = if setup.fixtures_dir.is_dir() {
        canary_fixtures::load_directory(&setup.fixtures_dir)?
    } else {
        Vec::new()
    };
    let loaded_fixtures: Vec<_> =
        canary_runner::filter_fixtures(&discovered_fixtures, setup.fixture.as_deref(), None)
            .into_iter()
            .cloned()
            .collect();
    let _fixture_store = canary_fixtures::validate(&loaded_fixtures)?;
    let enabled = EnabledSurfaces {
        xdr: setup.config.tests.xdr,
        rpc: setup.config.tests.rpc,
        soroban: setup.config.tests.soroban,
    };
    let plan = canary_runner::build_plan(
        &loaded_fixtures,
        setup.target_protocol,
        enabled,
        &setup.project,
    )?;
    Ok((loaded_fixtures, plan))
}

/// The original human-readable output, unchanged byte for byte
/// (CA-03 section 2 makes `terminal` the documented default).
fn run_inspect_terminal(setup: InspectSetup) -> Result<(), CanaryError> {
    let InspectSetup {
        root,
        config,
        detected,
        explicit_type,
        target_protocol,
        ..
    } = &setup;
    let resolved_type = setup.project.project_type;

    println!("Project root: {}", root.display());
    println!("Project type: {resolved_type}");
    if explicit_type.is_some() && resolved_type != detected.project_type {
        println!(
            "  (detected as {} by auto-detection; overridden by configuration)",
            detected.project_type
        );
    }
    println!();

    println!(
        "Detected Stellar SDK/XDR dependency: {}",
        detected.has_capability(&canary_core::Capability::StellarSdkDependency)
    );
    println!(
        "Detected Soroban contract usage: {}",
        detected.has_capability(&canary_core::Capability::SorobanContract)
    );
    println!(
        "Detected RPC client dependency: {}",
        detected.has_capability(&canary_core::Capability::RpcClient)
    );
    println!(
        "Detected WASM artifact: {}",
        detected.has_capability(&canary_core::Capability::WasmArtifact)
    );
    println!();

    println!("Configured protocol: {}", config.protocol);
    println!("Target protocol for fixture plan: {target_protocol}");
    println!("Available compatibility surfaces:");
    println!(
        "  xdr:     {}",
        if config.tests.xdr {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "  rpc:     {}",
        if config.tests.rpc {
            "enabled"
        } else {
            "disabled"
        }
    );
    println!(
        "  soroban: {}",
        if config.tests.soroban {
            "enabled"
        } else {
            "disabled"
        }
    );

    let (_loaded_fixtures, plan) = inspect_plan(&setup)?;

    println!();
    println!("Fixture compatibility plan (offline):");
    println!("  Directory: {}", setup.fixtures_dir.display());
    println!("  Loaded fixtures that would run:");
    if plan.applicable_count() == 0 {
        println!("    (none)");
    } else {
        for fixture in &plan.xdr {
            println!("    xdr: {}", fixture.metadata.id);
        }
        for fixture in &plan.rpc {
            println!("    rpc: {}", fixture.metadata.id);
        }
        for fixture in &plan.soroban {
            println!("    soroban: {}", fixture.metadata.id);
        }
    }
    println!("  Skipped fixtures:");
    if plan.skipped.is_empty() {
        println!("    (none)");
    } else {
        for skipped in &plan.skipped {
            println!(
                "    {} [{}]: {}",
                skipped.fixture_id, skipped.surface, skipped.reason
            );
        }
    }

    Ok(())
}

/// Prints the CA-03 document to stdout and nothing else.
fn run_inspect_json(setup: InspectSetup) -> Result<(), CanaryError> {
    let (loaded_fixtures, plan) = inspect_plan(&setup)?;

    let check_would_refuse = plan.applicable_count() == 0;
    let refusal = check_would_refuse.then(|| {
        canary_runner::explain_empty_plan(
            &plan,
            &loaded_fixtures,
            setup.target_protocol,
            &setup.fixtures_dir,
        )
    });

    // Execution order is XDR, then RPC, then Soroban, each in planned
    // order (see `canary_runner::execute`); `wouldRun` mirrors it so a
    // consumer can compare it against a report's `results`.
    let would_run = plan
        .xdr
        .iter()
        .map(|fixture| inspect_json::PlannedFixture {
            id: fixture.metadata.id.clone(),
            surface: canary_core::Surface::Xdr.to_string(),
        })
        .chain(plan.rpc.iter().map(|fixture| inspect_json::PlannedFixture {
            id: fixture.metadata.id.clone(),
            surface: canary_core::Surface::Rpc.to_string(),
        }))
        .chain(
            plan.soroban
                .iter()
                .map(|fixture| inspect_json::PlannedFixture {
                    id: fixture.metadata.id.clone(),
                    surface: canary_core::Surface::Soroban.to_string(),
                }),
        )
        .collect();

    let skipped = plan
        .skipped
        .iter()
        .map(|skipped| inspect_json::PlannedSkip {
            id: skipped.fixture_id.clone(),
            surface: skipped.surface.to_string(),
            code: skipped.cause.code().to_string(),
            reason: skipped.reason.clone(),
        })
        .collect();

    let mut capabilities: Vec<String> = setup
        .detected
        .capabilities
        .iter()
        .map(|capability| inspect_json::capability_name(capability).to_string())
        .collect();
    capabilities.sort();

    let fingerprint = canary_project::compute_fingerprint(
        &setup.root,
        setup.detected.project_type,
        &setup.detected.capabilities,
        setup.explicit_type,
    );

    let capability_evidence: Vec<inspect_json::InspectCapabilityEvidence> = setup
        .details
        .capability_evidence
        .iter()
        .map(|cap_ev| inspect_json::InspectCapabilityEvidence {
            capability: inspect_json::capability_name(&cap_ev.capability).to_string(),
            evidence: cap_ev
                .evidence
                .iter()
                .map(|item| inspect_json::InspectEvidenceItem {
                    manifest: item.manifest.clone(),
                    ecosystem: item.ecosystem.clone(),
                    dependency: item.dependency.clone(),
                    section: item.section.clone(),
                    source_file: Some(item.source_file.clone()),
                    matched_text: Some(item.matched_text.clone()),
                    reason: Some(item.reason.clone()),
                })
                .collect(),
        })
        .collect();

    let diagnostics: Vec<inspect_json::InspectDiagnostic> = setup
        .details
        .diagnostics
        .iter()
        .map(|d| inspect_json::InspectDiagnostic {
            code: d.code.as_str().to_string(),
            detail: d.detail.clone(),
        })
        .collect();

    let project_type_evidence = inspect_json::InspectProjectTypeEvidence {
        value: setup.project.project_type.to_string(),
        source: if setup.explicit_type.is_some() {
            "config"
        } else {
            "detected"
        }
        .to_string(),
        detected_value: if setup.explicit_type.is_some()
            && setup.project.project_type != setup.detected.project_type
        {
            Some(setup.detected.project_type.to_string())
        } else {
            None
        },
    };

    let detection = inspect_json::InspectDetection {
        evidence_version: 1,
        root: ".".to_string(),
        capabilities: capability_evidence,
        inspected: setup.details.inspected.clone(),
        diagnostics,
        project_type: project_type_evidence,
    };

    let workspace = inspect_json::InspectWorkspace {
        members: setup.details.workspace_members.clone(),
    };

    let inspect_fingerprint = inspect_json::InspectFingerprint {
        fingerprint_version: canary_project::FINGERPRINT_VERSION,
        detector: canary_project::DETECTOR_REVISION,
        digest: fingerprint.digest().to_string(),
        inputs: fingerprint.inputs(),
    };

    let document = inspect_json::InspectDocument {
        inspect_version: inspect_json::INSPECT_VERSION,
        tool_version: env!("CARGO_PKG_VERSION").to_string(),
        offline: true,
        project: inspect_json::InspectProject {
            // The command inspects the directory it was started in, so
            // the root is `.` relative to where a consumer stands.
            root: ".".to_string(),
            root_selected_by: setup.root_selected_by.to_string(),
            project_type: setup.project.project_type.to_string(),
            type_source: if setup.explicit_type.is_some() {
                "config"
            } else {
                "detected"
            }
            .to_string(),
            detected_type: setup.detected.project_type.to_string(),
            capabilities,
            workspace: workspace.clone(),
            detection,
        },
        config: inspect_json::InspectConfig {
            found: setup.config_file.is_some(),
            path: setup
                .config_file
                .as_deref()
                .and_then(|path| relative_to_root(&setup.root, path)),
            version: setup.config.version,
            protocol: setup.config.protocol,
            project_type: match setup.config.project.project_type {
                canary_config::ProjectTypeSetting::Auto => "auto".to_string(),
                canary_config::ProjectTypeSetting::Explicit(t) => t.to_string(),
            },
            tests: inspect_json::InspectTests {
                xdr: setup.config.tests.xdr,
                rpc: setup.config.tests.rpc,
                soroban: setup.config.tests.soroban,
            },
            policy: inspect_json::InspectPolicy {
                warnings_are_failures: setup.config.policy.warnings_are_failures,
            },
        },
        target: inspect_json::InspectTarget {
            protocol: setup.target_protocol.0,
            source: setup.target_source.to_string(),
        },
        fixtures: inspect_json::InspectFixtures {
            directory_found: setup.fixtures_dir.is_dir(),
            loaded: loaded_fixtures.len(),
        },
        plan: inspect_json::InspectPlan {
            would_run,
            skipped,
            check_would_refuse,
            refusal,
        },
        workspace,
        fingerprint: inspect_fingerprint,
    };

    print!("{}", inspect_json::render(&document));
    Ok(())
}

/// Renders `path` relative to `root` with `/` separators, or `None`
/// when it lies outside the root (the location is not disclosed, CA-03
/// section 3).
fn relative_to_root(root: &Path, path: &Path) -> Option<String> {
    let absolute = if path.is_absolute() {
        path.to_path_buf()
    } else {
        root.join(path)
    };
    // Both sides are normalized first, so `sub/../file` is recognized as inside
    // the root and `../file` as outside it.
    let absolute = normalize_lexically(&absolute);
    let relative = absolute.strip_prefix(normalize_lexically(root)).ok()?;
    let mut parts = Vec::new();
    for component in relative.components() {
        match component {
            std::path::Component::Normal(part) => parts.push(part.to_str()?.to_string()),
            _ => return None,
        }
    }
    Some(parts.join("/"))
}

/// Resolves `.` and `..` in `path` without reading the file system. A `..`
/// directly under a file system root is dropped, as the OS does; one at the
/// start of a relative path is kept, because nothing is there to cancel it.
fn normalize_lexically(path: &Path) -> PathBuf {
    use std::path::Component;

    let mut normalized = PathBuf::new();
    for component in path.components() {
        match component {
            Component::CurDir => {}
            Component::ParentDir => match normalized.components().next_back() {
                Some(Component::Normal(_)) => {
                    normalized.pop();
                }
                Some(Component::RootDir | Component::Prefix(_)) => {}
                _ => normalized.push(component),
            },
            _ => normalized.push(component),
        }
    }
    normalized
}

/// Lists available compatibility fixtures for a protocol version.
///
/// Discovers and validates fixtures in [`FixturesArgs::fixtures_dir`], filters
/// them by the target protocol version, and prints matching fixture IDs grouped
/// by surface (XDR assertions, RPC responses, and Soroban invocations) to
/// stdout.
///
/// The target protocol is determined from [`FixturesArgs::protocol`], falling
/// back to the configured protocol in [`FixturesArgs::config`] (or
/// `.stellar-canary.toml`), and defaulting to version 28 if no configuration
/// exists. If the fixture directory does not exist or contains no fixtures for
/// the requested protocol, the command reports `(no fixtures found in <path>)`
/// and returns [`ExitCode::Pass`] without failing the run.
///
/// Unlike [`run_check`], this command is entirely offline: it does not contact
/// any RPC endpoint or execute tests.
///
/// # Errors
///
/// This function returns an [`ExitCode`] rather than a `Result`. Any error
/// encountered while reading configuration or loading fixtures is printed to
/// stderr with an `error:` prefix and mapped to an appropriate exit code:
/// - [`ExitCode::ConfigurationError`] if `--protocol 0` is supplied, an
///   explicit configuration file cannot be read, or configuration is malformed.
/// - [`ExitCode::InvalidFixture`] if a fixture file is unreadable, contains
///   malformed TOML, has duplicate IDs, or references missing companion files.
/// - [`ExitCode::InternalError`] if the current working directory cannot be
///   read.
///
/// # Examples
///
/// ```text
/// # List fixtures for the default or configured protocol.
/// stellar-canary fixtures
///
/// # List fixtures targeting an explicit protocol.
/// stellar-canary fixtures --protocol 28
///
/// # Inspect fixtures in a custom directory.
/// stellar-canary fixtures --fixtures-dir ./custom-fixtures --protocol 28
/// ```
pub fn run_fixtures(args: FixturesArgs) -> ExitCode {
    match run_fixtures_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

fn run_fixtures_inner(args: FixturesArgs) -> Result<ExitCode, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();

    let config = match &args.config {
        Some(path) => canary_config::load(&project_root.resolve_input(path))?,
        None => canary_config::load_from_root(&root)?.unwrap_or_default(),
    };

    // `--fixtures-dir` overrides the configured `fixtures_dir`, which
    // overrides the built-in default (issue #474). The configuration file
    // is read even when `--protocol` is passed so the cascade always has
    // the file to fall back to.
    let settings = canary_config::resolve_settings(
        &config,
        canary_config::CliOverrides {
            fixtures_dir: args.fixtures_dir.clone(),
            ..canary_config::CliOverrides::default()
        },
    );
    let fixtures_dir = project_root.resolve_input(&settings.fixtures_dir);

    let protocol = validated_protocol_flag(args.protocol)?.unwrap_or(config.protocol);

    let loaded_fixtures = if fixtures_dir.is_dir() {
        canary_fixtures::load_directory(&fixtures_dir)?
    } else {
        Vec::new()
    };
    let _store = canary_fixtures::validate(&loaded_fixtures)?;

    let surface_filter: Option<Surface> = args.surface.map(Into::into);
    let category_filter = args.category.as_deref();
    let filtered_fixtures =
        canary_fixtures::filter_fixtures(&loaded_fixtures, surface_filter, category_filter);

    let format = if args.json {
        FixturesFormat::Json
    } else {
        args.format
    };
    match format {
        FixturesFormat::Terminal => {
            println!("Protocol {protocol} fixtures");
            println!();

            let target = canary_core::ProtocolVersion(protocol);
            let mut any = false;
            for surface in canary_report::SURFACE_ORDER {
                if let Some(expected) = surface_filter {
                    if surface != expected {
                        continue;
                    }
                }
                let ids: Vec<&str> = filtered_fixtures
                    .iter()
                    .filter(|f| f.metadata.protocol == target && f.metadata.surface == surface)
                    .map(|f| f.metadata.id.as_str())
                    .collect();
                if ids.is_empty() {
                    continue;
                }
                any = true;
                println!("{}", canary_report::surface_heading(surface));
                for id in ids {
                    println!("  {id}");
                }
                println!();
            }

            if !any {
                println!("(no fixtures found in {})", fixtures_dir.display());
            }
        }
        FixturesFormat::Json => {
            let inventory = fixtures_json::build(
                protocol,
                fixtures_dir.is_dir(),
                &fixtures_dir,
                &filtered_fixtures,
            );
            print!("{}", fixtures_json::render(&inventory));
        }
    }

    Ok(ExitCode::Pass)
}

/// Renders a previously stored JSON report to the console.
///
/// Reads the report file named by [`ReportArgs::path`] — the JSON written by
/// `stellar-canary check --json`, as described in
/// `docs/json-report-contract.md` — re-renders it in [`ReportArgs::format`],
/// and prints the result to stdout. When the path is `"-"`, the report is
/// read from standard input until EOF instead, which chains it onto another
/// command without touching disk:
/// `stellar-canary check --format json | stellar-canary report -`.
/// Standard input is capped at 10 MiB (D-06); a larger stream is rejected
/// rather than truncated. Unlike [`run_check`], it never touches the
/// network or re-runs any fixture, so it is safe to call offline, on CI, or
/// against a report produced by another machine.
///
/// Returns the [`ExitCode`] implied by the stored run, matching what
/// `check --json` would have returned for the same run:
/// [`ExitCode::ExecutionError`] if any stored result recorded an execution
/// error, otherwise [`ExitCode::CompatibilityFailure`] when the stored
/// decision is a failure, and [`ExitCode::Pass`] for a pass or warning.
///
/// # Errors
///
/// This function returns an [`ExitCode`] rather than a `Result`. A report
/// file that is missing or cannot be read, and a file that is not valid JSON
/// in the expected report shape, are both reported on stderr and mapped to
/// [`ExitCode::ConfigurationError`].
///
/// # Examples
///
/// ```text
/// # Render a stored report as Markdown (the default format).
/// stellar-canary report results.json
///
/// # Re-render the same report for a terminal or as JSON.
/// stellar-canary report results.json --format terminal
/// stellar-canary report results.json --format json
///
/// # Read the report from standard input instead of a file.
/// stellar-canary check --format json | stellar-canary report -
/// ```
pub fn run_report(args: ReportArgs) -> ExitCode {
    match run_report_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

fn run_report_inner(args: ReportArgs) -> Result<ExitCode, CanaryError> {
    // `report -` reads the report from standard input until EOF (E-053),
    // so a report can be piped straight through without a temporary file.
    let from_stdin = args.path == Path::new("-");
    let json_text = if from_stdin {
        let text = canary_report::read_report_json(std::io::stdin()).map_err(|e| {
            CanaryError::Configuration(format!("failed to read report from standard input: {e}"))
        })?;
        // An empty pipeline (or one that only wrote whitespace) is not a
        // report. Saying so names the actual problem instead of leaving
        // serde's "EOF while parsing a value" as the whole explanation.
        if text.trim().is_empty() {
            return Err(CanaryError::Configuration(
                "failed to read report from standard input: the input contains no report data"
                    .to_string(),
            ));
        }
        text
    } else {
        std::fs::read_to_string(&args.path).map_err(|e| {
            CanaryError::Configuration(format!(
                "failed to read report file {}: {e}",
                args.path.display()
            ))
        })?
    };
    let report_input = canary_report::JsonReporter::parse(&json_text).map_err(|e| {
        // Name the stream the broken JSON came from, so a truncated pipe is
        // told apart from a bad file without guessing.
        let message = if from_stdin {
            format!("invalid report file: failed to parse report from standard input: {e}")
        } else {
            format!("invalid report file: {e}")
        };
        CanaryError::Configuration(message)
    })?;

    let rendered = match args.format {
        OutputFormat::Terminal => TerminalReporter::render(&report_input),
        OutputFormat::Json => JsonReporter::render(&report_input),
        OutputFormat::Markdown => MarkdownReporter::render(&report_input),
        OutputFormat::JUnit => JUnitReporter::render(&report_input),
    };
    let rendered = if args.format == OutputFormat::Terminal {
        plain_if_no_color(rendered)
    } else {
        rendered
    };
    if let Some(path) = &args.output {
        write_report_file(path, &rendered)?;
    }
    println!("{rendered}");

    let exit_code = canary_core::exit_code_for_run(&report_input.results, report_input.decision);
    Ok(exit_code)
}

/// Exit codes for `stellar-canary diff` (CF-05 section 5).
///
/// `diff` gates CI on the same numeric contract as every other command —
/// CF-05 states its codes "mirror the existing meanings of `1` and `2`"
/// — read through the comparison's lens: [`ExitCode::Pass`] (0) for
/// verdict `no-change` or `improved`, [`ExitCode::CompatibilityFailure`]
/// (1) for verdict `regression` or `coverage-lost`, and
/// [`ExitCode::ConfigurationError`] (2) when the two reports are not
/// comparable or an input file is missing or invalid. Callers of `diff`
/// must be able to rely on *those* numbers.
struct DiffCommandError {
    exit_code: ExitCode,
    message: String,
}

impl DiffCommandError {
    fn new(exit_code: ExitCode, message: impl Into<String>) -> Self {
        DiffCommandError {
            exit_code,
            message: message.into(),
        }
    }
}

/// Compares two stored reports (CF-05) and returns the process exit code
/// through the shared [`ExitCode`] contract.
pub fn run_diff(args: DiffArgs) -> ExitCode {
    match run_diff_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            let rendered = match hint_for(&err.message) {
                Some(hint) => format!("error: {}\nHint: {hint}", err.message),
                None => format!("error: {}", err.message),
            };
            eprintln!("{}", plain_if_no_color(rendered));
            err.exit_code
        }
    }
}

fn run_diff_inner(args: DiffArgs) -> Result<ExitCode, DiffCommandError> {
    // Reads one report without ever holding more than `MAX_REPORT_BYTES + 1`
    // bytes: the file's length is checked first, and the read itself is
    // capped, so a huge (or growing) file is refused before it is buffered.
    let read = |path: &Path, side: diff::Side| -> Result<String, DiffCommandError> {
        use std::io::Read;

        let read_failed = |e: std::io::Error| {
            DiffCommandError::new(
                ExitCode::ConfigurationError,
                format!("failed to read report file {}: {e}", path.display()),
            )
        };
        let too_large = |size: u64| {
            DiffCommandError::new(
                ExitCode::ConfigurationError,
                diff::Ineligible::TooLarge {
                    side,
                    size: usize::try_from(size).unwrap_or(usize::MAX),
                }
                .to_string(),
            )
        };

        let file = std::fs::File::open(path).map_err(read_failed)?;
        let declared = file.metadata().map_err(read_failed)?.len();
        if declared > diff::MAX_REPORT_BYTES as u64 {
            return Err(too_large(declared));
        }

        let mut text = String::new();
        file.take(diff::MAX_REPORT_BYTES as u64 + 1)
            .read_to_string(&mut text)
            .map_err(read_failed)?;
        if text.len() > diff::MAX_REPORT_BYTES {
            return Err(too_large(text.len() as u64));
        }
        Ok(text)
    };

    let current = read(&args.current_report, diff::Side::Current)?;
    let baseline = read(&args.baseline_report, diff::Side::Baseline)?;

    // Eligibility (a supported schemaVersion on both sides, the same
    // targetProtocol, no duplicate identities) is checked here and
    // refuses with exit code 2 — never a bogus "diff" full of
    // cross-protocol noise.
    let comparison = diff::compare_json(&baseline, &current, diff::CompareOptions::default())
        .map_err(|err| DiffCommandError::new(ExitCode::ConfigurationError, err.to_string()))?;

    // The diffVersion 1 JSON goes to stdout regardless of the verdict,
    // mirroring `check --json`: CI consumes stdout, gating on the exit
    // code. `--output` also writes the same bytes to a file, atomically.
    let rendered = comparison.to_json();
    if let Some(path) = &args.output {
        write_report_file(path, &rendered)
            .map_err(|err| DiffCommandError::new(ExitCode::ConfigurationError, err.to_string()))?;
    }
    println!("{rendered}");

    Ok(match comparison.verdict {
        diff::Verdict::Regression | diff::Verdict::CoverageLost => ExitCode::CompatibilityFailure,
        diff::Verdict::Improved | diff::Verdict::NoChange => ExitCode::Pass,
    })
}

/// Writes the `.stellar-canary.lock` fixture-pack pin for `stellar-canary lock`.
///
/// `args` holds the parsed `lock` flags. [`LockArgs::command`] must be
/// `None`: `lock verify` is dispatched to [`run_lock_verify`] instead.
/// [`LockArgs::protocol`] overrides the protocol in [`LockArgs::config`]
/// (or `.stellar-canary.toml` in the project root), and
/// [`LockArgs::fixtures_dir`] is the fixture pack whose canonical digest is
/// pinned, resolved through the same cascade as every other command
/// (flag, then configured `fixtures_dir`, then the default) against
/// [`LockArgs::project_root`] when one is given.
///
/// The command is local: it loads and validates the fixture pack, computes
/// its `canary-pack-v1` digest, and writes a lockfile at the project root
/// recording that digest, the protocol and the tool version. It
/// prints the path, lock version, protocol and digest to stdout, but runs no
/// fixture, writes no report and opens no network socket.
///
/// The returned [`ExitCode`] is [`ExitCode::Pass`] once the pin is written.
/// A missing fixture directory, unreadable configuration, invalid protocol,
/// failed digest or unwritable lockfile returns
/// [`ExitCode::ConfigurationError`], an invalid fixture returns
/// [`ExitCode::InvalidFixture`], and an internal failure returns
/// [`ExitCode::InternalError`]; the diagnostic is printed to stderr with an
/// `error:` prefix.
pub fn run_lock(args: LockArgs) -> ExitCode {
    match run_lock_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

fn run_lock_inner(args: LockArgs) -> Result<ExitCode, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();

    let config = match &args.config {
        Some(path) => canary_config::load(&project_root.resolve_input(path))?,
        None => canary_config::load_from_root(&root)?.unwrap_or_default(),
    };
    let protocol = validated_protocol_flag(args.protocol)?.unwrap_or(config.protocol);

    // `--fixtures-dir` overrides the configured `fixtures_dir`, which
    // overrides the built-in default (`fixtures`, issue #474) — the same
    // cascade `lock verify`, `check` and `fixtures` resolve, so the pack
    // that is pinned is the pack the configuration names.
    let settings = canary_config::resolve_settings(
        &config,
        canary_config::CliOverrides {
            fixtures_dir: args.fixtures_dir.clone(),
            ..canary_config::CliOverrides::default()
        },
    );
    let fixtures_dir = project_root.resolve_input(&settings.fixtures_dir);

    // Fully resolve and validate the fixture pack *before* touching the
    // lockfile: an unreachable or invalid fixture directory must report
    // a clear error without leaving a partial lockfile behind.
    if !fixtures_dir.is_dir() {
        return Err(CanaryError::Configuration(format!(
            "fixtures directory {} does not exist or is not a directory",
            fixtures_dir.display()
        )));
    }
    let loaded_fixtures = canary_fixtures::load_directory(&fixtures_dir)?;
    canary_fixtures::validate(&loaded_fixtures)?;
    let digest = canary_fixtures::pack_digest(&fixtures_dir).map_err(|e| {
        CanaryError::Configuration(format!("failed to digest the fixture pack: {e}"))
    })?;

    let lockfile = canary_config::LockFile {
        lock_version: canary_config::SUPPORTED_LOCK_VERSION,
        tool: Some(canary_config::LockTool {
            version: env!("CARGO_PKG_VERSION").to_string(),
        }),
        fixtures: canary_config::LockFixtures {
            protocol,
            pack_digest: digest.digest,
            registry_version: canary_config::SUPPORTED_REGISTRY_VERSION,
            source: Some(canary_config::LockSource::Directory),
            revision: None,
        },
    };
    let path = root.join(canary_config::LOCK_FILE_NAME);
    canary_config::write_lock(&path, &lockfile)?;

    println!(
        "Wrote {} (lockVersion {}, protocol {}, packDigest {})",
        path.display(),
        lockfile.lock_version,
        lockfile.fixtures.protocol,
        lockfile.fixtures.pack_digest
    );

    Ok(ExitCode::Pass)
}

/// Prints the CLI's own version for `stellar-canary version`.
///
/// This entry point takes no arguments and reads the compile-time package
/// version. It writes a single `stellar-canary <version>` line to stdout,
/// touches no file and opens no socket, so it is safe to call offline. The
/// returned [`ExitCode`] is always [`ExitCode::Pass`].
pub fn run_version() -> ExitCode {
    println!("stellar-canary {}", env!("CARGO_PKG_VERSION"));
    ExitCode::Pass
}

/// Verifies a fixture pack directory against its registry-v1.json manifest.
///
/// Computes the CF-02 canonical pack digest and verifies that all fixture
/// files match their SHA-256 hashes recorded in the registry. Exits 0 on
/// success and 6 ([`ExitCode::VerificationFailure`]) on any verification
/// failure. The pack path must be an unpacked directory; archives are
/// rejected as a configuration error (exit code 2).
///
/// # Errors
///
/// Returns an [`ExitCode`] rather than a `Result`. Any error encountered
/// during verification is printed to stderr and mapped to an appropriate
/// exit code:
/// - [`ExitCode::ConfigurationError`] if the pack path does not exist,
///   the registry manifest is missing or invalid, or the pack is malformed.
/// - [`ExitCode::VerificationFailure`] if any file checksum or the pack
///   digest does not match the registry.
pub async fn run_fixture_pack(args: FixturePackArgs) -> ExitCode {
    match run_fixture_pack_inner(args).await {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

async fn run_fixture_pack_inner(args: FixturePackArgs) -> Result<ExitCode, CanaryError> {
    use canary_fixtures::digest::{pack_digest, sha256_hex, PackError};
    use serde::Deserialize;

    let FixturePackArgs::Verify(verify_args) = args;
    let pack_path = verify_args.path;
    let registry_path_opt = verify_args.registry;

    // Verify the pack path exists and is a directory
    let pack_meta = std::fs::metadata(&pack_path).map_err(|e| {
        CanaryError::Configuration(format!(
            "failed to read pack path {}: {e}",
            pack_path.display()
        ))
    })?;
    if !pack_meta.is_dir() {
        return Err(CanaryError::Configuration(format!(
            "pack path {} is not a directory",
            pack_path.display()
        )));
    }

    // Load the registry manifest
    let registry_path = registry_path_opt.unwrap_or_else(|| pack_path.join("registry.json"));

    let registry_bytes = std::fs::read(&registry_path).map_err(|e| {
        CanaryError::Configuration(format!(
            "failed to read registry manifest {}: {e}",
            registry_path.display()
        ))
    })?;

    // Parse the registry manifest
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RegistryFixture {
        #[allow(dead_code)]
        id: String,
        path: String,
        sha256: String,
        #[serde(default)]
        payloads: Vec<PayloadEntry>,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct PayloadEntry {
        path: String,
        sha256: String,
    }

    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct RegistryManifest {
        registry_version: u32,
        protocol: u32,
        fixtures: Vec<RegistryFixture>,
        pack_digest: String,
    }

    let registry: RegistryManifest = serde_json::from_slice(&registry_bytes).map_err(|e| {
        CanaryError::Configuration(format!(
            "failed to parse registry manifest {}: {e}",
            registry_path.display()
        ))
    })?;

    if registry.registry_version != 1 {
        return Err(CanaryError::Configuration(format!(
            "unsupported registry version: expected 1, got {}",
            registry.registry_version
        )));
    }

    // Compute the pack digest
    let pack_digest_result = pack_digest(&pack_path).map_err(|e| match e {
        PackError::Io { path, source } => CanaryError::Configuration(format!(
            "failed to read pack file {}: {source}",
            path.display()
        )),
        PackError::SymbolicLink { path } => {
            CanaryError::Configuration(format!("pack contains a symbolic link: {}", path.display()))
        }
        PackError::InvalidPath { path, reason } => {
            CanaryError::Configuration(format!("invalid pack path {path}: {reason}"))
        }
        PackError::CaseCollision { first, second } => CanaryError::Configuration(format!(
            "pack paths {first} and {second} differ only by letter case"
        )),
        PackError::BadReference {
            file,
            field,
            reference,
            reason,
        } => CanaryError::Configuration(format!(
            "{file}: {field} {reference:?} is not usable: {reason}"
        )),
        PackError::InvalidToml { file, message } => {
            CanaryError::Configuration(format!("{file} is not valid TOML: {message}"))
        }
        PackError::Limit(msg) => CanaryError::Configuration(format!("pack limit exceeded: {msg}")),
    })?;

    // Verify pack digest matches registry
    if pack_digest_result.digest != registry.pack_digest {
        eprintln!(
            "error: pack digest mismatch\n  computed: {}\n  expected: {}",
            pack_digest_result.digest, registry.pack_digest
        );
        return Ok(ExitCode::VerificationFailure);
    }

    // Build a map of file paths to their expected SHA-256 hashes from the registry
    let mut expected_hashes: std::collections::HashMap<String, String> =
        std::collections::HashMap::new();

    for fixture in &registry.fixtures {
        // Verify fixture file exists and matches its hash
        let fixture_abs_path = pack_path.join(&fixture.path);
        let fixture_meta = std::fs::symlink_metadata(&fixture_abs_path).map_err(|e| {
            CanaryError::Configuration(format!(
                "failed to read fixture file {}: {e}",
                fixture_abs_path.display()
            ))
        })?;

        if !fixture_meta.is_file() {
            eprintln!(
                "error: fixture file not found: {}",
                fixture_abs_path.display()
            );
            return Ok(ExitCode::VerificationFailure);
        }

        let fixture_bytes = std::fs::read(&fixture_abs_path).map_err(|e| {
            CanaryError::Configuration(format!(
                "failed to read fixture file {}: {e}",
                fixture_abs_path.display()
            ))
        })?;

        let actual_hash = sha256_hex(&fixture_bytes);
        if actual_hash != fixture.sha256 {
            eprintln!(
                "error: fixture checksum mismatch for {}\n  computed: {}\n  expected: {}",
                fixture.path, actual_hash, fixture.sha256
            );
            return Ok(ExitCode::VerificationFailure);
        }

        expected_hashes.insert(fixture.path.clone(), fixture.sha256.clone());

        // Verify payload files
        for payload in &fixture.payloads {
            let payload_abs_path = pack_path.join(&payload.path);
            let payload_meta = std::fs::symlink_metadata(&payload_abs_path).map_err(|e| {
                CanaryError::Configuration(format!(
                    "failed to read payload file {}: {e}",
                    payload_abs_path.display()
                ))
            })?;

            if !payload_meta.is_file() {
                eprintln!(
                    "error: payload file not found: {}",
                    payload_abs_path.display()
                );
                return Ok(ExitCode::VerificationFailure);
            }

            let payload_bytes = std::fs::read(&payload_abs_path).map_err(|e| {
                CanaryError::Configuration(format!(
                    "failed to read payload file {}: {e}",
                    payload_abs_path.display()
                ))
            })?;

            let payload_hash = sha256_hex(&payload_bytes);
            if payload_hash != payload.sha256 {
                eprintln!(
                    "error: payload checksum mismatch for {}\n  computed: {}\n  expected: {}",
                    payload.path, payload_hash, payload.sha256
                );
                return Ok(ExitCode::VerificationFailure);
            }

            expected_hashes.insert(payload.path.clone(), payload.sha256.clone());
        }
    }

    // Verify that all files in the pack digest are accounted for in the registry
    for pack_file in &pack_digest_result.files {
        if !expected_hashes.contains_key(&pack_file.path) {
            eprintln!(
                "error: file in pack digest not found in registry: {}",
                pack_file.path
            );
            return Ok(ExitCode::VerificationFailure);
        }
        if expected_hashes.get(&pack_file.path).unwrap() != &pack_file.sha256 {
            eprintln!(
                "error: file hash mismatch in pack digest for {}\n  computed: {}\n  expected: {}",
                pack_file.path,
                pack_file.sha256,
                expected_hashes.get(&pack_file.path).unwrap()
            );
            return Ok(ExitCode::VerificationFailure);
        }
    }

    // Success
    println!("Fixture pack verification passed:");
    println!("  Protocol: {}", registry.protocol);
    println!("  Registry version: {}", registry.registry_version);
    println!("  Pack digest: {}", registry.pack_digest);
    println!("  Fixtures verified: {}", registry.fixtures.len());
    println!("  All file checksums match registry.");
    println!("  Pack digest matches registry.");

    Ok(ExitCode::Pass)
}

/// Deletes every cached fixture execution result under the cache directory
/// and reports how much disk space was reclaimed.
///
/// The cache directory defaults to `.stellar-canary-cache` in the project
/// root and can be overridden with `--cache-dir`. A missing or already-empty
/// directory is not an error: it reports zero bytes reclaimed.
pub fn run_cache_clear(args: CacheClearArgs) -> ExitCode {
    match run_cache_clear_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

fn run_cache_clear_inner(args: CacheClearArgs) -> Result<ExitCode, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();

    let cache_dir = match &args.cache_dir {
        Some(requested) => project_root.resolve_input(requested),
        None => root.join(CACHE_DIR_NAME),
    };

    let store = canary_core::CacheStore::new(cache_dir.clone());
    let cleared = store.cache_size()?;
    store.clear()?;

    if cleared == 0 {
        println!(
            "The cache at {} is already empty: 0 bytes reclaimed.",
            cache_dir.display()
        );
    } else {
        println!(
            "Cleared {} ({} bytes) from the cache at {}.",
            format_bytes(cleared),
            cleared,
            cache_dir.display()
        );
    }
    Ok(ExitCode::Pass)
}

/// Enforces the `.stellar-canary.lock` pin for `check --locked` (CF-03).
///
/// With `--locked`, the lockfile must exist next to the configuration in
/// the project root, must parse under the CF-03 section 3 rules, and its
/// pinned `[fixtures].packDigest` must equal the `canary-pack-v1` digest
/// (CF-02) of the resolved fixture pack. Every deviation — a missing
/// lockfile, an unreadable one, an undigestible pack, or a pack whose
/// bytes no longer hash to the pinned digest — is a configuration error:
/// the run exits with code 2 before any fixture executes, and the message
/// names `stellar-canary lock` as the command that repairs the pin. This
/// is deliberately stricter than `lock verify`, which reports the same
/// conditions as a verification failure with exit code 1: `--locked` is a
/// CI gate, and a gate that cannot tell "the pin does not hold" apart from
/// "the pin was never set" is a gate that invites `|| true`.
fn verify_locked(root: &Path, fixtures_dir: &Path) -> Result<(), CanaryError> {
    let lock_path = root.join(canary_config::LOCK_FILE_NAME);
    let lock = canary_config::load_lock(&lock_path).map_err(|err| match err {
        LockError::Read { path, source } if source.kind() == std::io::ErrorKind::NotFound => {
            CanaryError::Configuration(format!(
                "--locked requires {}, but no lockfile exists: run 'stellar-canary lock' to pin the fixture pack",
                path.display()
            ))
        }
        other => CanaryError::Configuration(format!(
            "--locked could not load the lockfile {}: {other}; run 'stellar-canary lock' to rewrite the pin",
            lock_path.display()
        )),
    })?;

    let pack = canary_fixtures::pack_digest(fixtures_dir).map_err(|e| {
        CanaryError::Configuration(format!(
            "--locked could not digest the fixture pack at {}: {e}; restore the fixture pack, then run 'stellar-canary lock' to re-pin it",
            fixtures_dir.display()
        ))
    })?;

    if lock.fixtures.pack_digest != pack.digest {
        return Err(CanaryError::Configuration(format!(
            "--locked: the lockfile pins fixtures.packDigest {}, but the fixture pack at {} hashes to {}: run 'stellar-canary lock' to update the pin",
            lock.fixtures.pack_digest,
            fixtures_dir.display(),
            pack.digest
        )));
    }
    Ok(())
}

/// What `lock verify` decided (CF-03-D).
///
/// The distinction only shapes the message and which stream it goes to:
/// every result that leaves the run is an `ExitCode::Pass` or an
/// `ExitCode::CompatibilityFailure`. Argument and configuration problems
/// (a missing project root, an unreadable configuration file) never reach
/// this type — they are `CanaryError`s, which keep exit code 2.
enum LockVerifyOutcome {
    /// The lockfile parses under CF-03 section 3 and `packDigest` matches
    /// the computed `canary-pack-v1` digest (CF-02) of the resolved pack.
    Verified(String),
    /// The lockfile is absent, unreadable, not a valid CF-03 lock, or the
    /// pack digest differs. All of these are the "the pin does not hold"
    /// outcome, and none of them is repaired by the command.
    Unverified(String),
}

/// Verifies that the project's lockfile still matches the fixture pack
/// (CF-03-D).
///
/// The command is deliberately small and read-only: it resolves
/// `fixtures_dir` like every other command (the flag, then
/// `.stellar-canary.toml`, then the default), loads `.stellar-canary.lock`
/// under the CF-03 section 3 parser rules, computes the fixture pack's
/// digest, and compares. It writes no file, touches no cache and opens no
/// network socket.
///
/// Exit codes: `0` when the pin holds, `1` when it does not (absent lock,
/// parser failure, changed pack — verification failed, so the CI answer the
/// caller asked for is "no"), and `2` when verification could not start
/// because the invocation itself does not resolve (bad `--project-root`,
/// unreadable configuration file).
pub fn run_lock_verify(args: LockVerifyArgs) -> ExitCode {
    let outcome = match run_lock_verify_inner(&args) {
        Ok(outcome) => outcome,
        Err(err) => {
            print_error(&err);
            return ExitCode::from(&err);
        }
    };
    match outcome {
        LockVerifyOutcome::Verified(message) => {
            println!("{message}");
            ExitCode::Pass
        }
        LockVerifyOutcome::Unverified(message) => {
            eprintln!("{}", plain_if_no_color(format!("error: {message}")));
            ExitCode::CompatibilityFailure
        }
    }
}

fn run_lock_verify_inner(args: &LockVerifyArgs) -> Result<LockVerifyOutcome, CanaryError> {
    let project_root = ProjectRoot::resolve(args.project_root.as_deref())?;
    let root = project_root.path.clone();

    let config = match &args.config {
        Some(path) => canary_config::load(&project_root.resolve_input(path))?,
        None => canary_config::load_from_root(&root)?.unwrap_or_default(),
    };
    // Highest to lowest: flag, configuration file, built-in default
    // (`fixtures`, issue #474). Overriding the location does not waive the
    // pin — the chosen directory is still verified (CF-03 section 4).
    let settings = canary_config::resolve_settings(
        &config,
        canary_config::CliOverrides {
            fixtures_dir: args.fixtures_dir.clone(),
            ..canary_config::CliOverrides::default()
        },
    );
    let fixtures_dir = project_root.resolve_input(&settings.fixtures_dir);

    let lock_path = root.join(canary_config::LOCK_FILE_NAME);
    let lock = match canary_config::load_lock(&lock_path) {
        Ok(lock) => lock,
        Err(LockError::Read { path, source }) if source.kind() == std::io::ErrorKind::NotFound => {
            return Ok(LockVerifyOutcome::Unverified(format!(
                "no lockfile at {}: nothing is pinned, so there is nothing to verify",
                path.display()
            )));
        }
        Err(err) => return Ok(LockVerifyOutcome::Unverified(err.to_string())),
    };

    let pack = match canary_fixtures::pack_digest(&fixtures_dir) {
        Ok(pack) => pack,
        // A pack that cannot be digested (unreadable directory, a broken
        // TOML file, a symbolic link) cannot be identified either, so the
        // pin does not hold and verification fails (exit 1), like every
        // other verification outcome.
        Err(err) => {
            return Ok(LockVerifyOutcome::Unverified(format!(
                "the fixture pack at {} could not be verified: {err}",
                fixtures_dir.display()
            )));
        }
    };

    lock_stale_message(&lock, &pack.digest).map_or_else(
        || {
            Ok(LockVerifyOutcome::Verified(format!(
                "Verified: {} matches the fixture pack at {} (fixtures.packDigest {}, protocol {}).",
                lock_path.display(),
                fixtures_dir.display(),
                lock.fixtures.pack_digest,
                lock.fixtures.protocol
            )))
        },
        |message| Ok(LockVerifyOutcome::Unverified(message)),
    )
}

/// The "the pin does not hold" message for a lock whose `packDigest`
/// differs from the computed one, or `None` when they agree.
///
/// Kept pure so the exact wording is pinned by unit tests in this file.
fn lock_stale_message(lock: &canary_config::LockFile, computed: &str) -> Option<String> {
    let pinned = &lock.fixtures.pack_digest;
    if pinned == computed {
        return None;
    }
    Some(format!(
        "the lockfile pins fixtures.packDigest {pinned}, but the fixture pack hashes to {computed} (protocol {}): the pack must be re-locked before it is trusted",
        lock.fixtures.protocol
    ))
}

/// What `config validate` came back with (issue #457).
///
/// The variants differ in the message, the stream it goes to and the exit
/// code, and they are exhaustive about the three situations the command can
/// meet: a file that is valid, a file that is not, and no file to validate
/// at the default location. A fourth covers the invocation itself failing
/// before any file was read.
enum ConfigValidation {
    /// The file parsed and passed every loader rule. Carries the settings
    /// report, which goes to stdout.
    Valid(String),
    /// No `.stellar-canary.toml` exists at the project root. This is not an
    /// invalid configuration: a project with no configuration file runs on
    /// the built-in defaults, and the defaults are a valid configuration.
    /// Carries the path that was looked for.
    NoFile(PathBuf),
    /// The file exists but is not a valid configuration: a TOML syntax
    /// error, an unknown table or key (which is how a misspelled `[tests]`
    /// presents), a value of the wrong type, an unsupported `version`, or a
    /// rule the loader enforces after parsing. The message is the loader's
    /// own diagnostic, so it names the offending field and — for anything
    /// the parser rejected — the line and column it was found at.
    Invalid(String),
    /// Validation never started, because the invocation does not resolve
    /// (`--project-root` is not a directory) or the named file cannot be
    /// read. These are the caller's problem rather than the project's, so
    /// they keep the configuration-error exit code.
    Blocked(CanaryError),
}

/// Validates `.stellar-canary.toml` without running any check (issue #457).
///
/// The command reads one file and stops: it loads no fixture, executes no
/// check, opens no socket and writes nothing. It parses with
/// [`canary_config::parse_config`], the strict loader `check` uses, so the
/// answer is exactly what a run would have concluded about the same bytes —
/// unknown tables and keys rejected, types checked, and the `version`,
/// `protocol` and surface rules enforced.
///
/// Exit codes follow the shared contract, read through the question the
/// caller asked ("is my configuration valid?"): `0` when the file is valid
/// (and when there is no file, since the defaults are valid), `1` when the
/// file is not a valid configuration — that is the answer "no", the same
/// reading as `lock verify` gives a pin that does not hold — and `2` when
/// validation could not start because the invocation itself does not
/// resolve or the file named by `--config` cannot be read.
pub fn run_config_validate(args: ConfigValidateArgs) -> ExitCode {
    match validate_project_config(args) {
        ConfigValidation::Valid(report) => {
            println!("{report}");
            ExitCode::Pass
        }
        ConfigValidation::NoFile(path) => {
            println!(
                "No configuration file at {}: the project runs on the built-in defaults, which are valid.",
                path.display()
            );
            ExitCode::Pass
        }
        ConfigValidation::Invalid(message) => {
            eprintln!("{}", plain_if_no_color(format!("error: {message}")));
            ExitCode::CompatibilityFailure
        }
        ConfigValidation::Blocked(err) => {
            print_error(&err);
            ExitCode::from(&err)
        }
    }
}

/// Reads and validates the configuration file `args` points at.
///
/// Split out from [`run_config_validate`] so the outcome is testable
/// without capturing stdout, and so the exit-code mapping above is the
/// only place the four outcomes turn into numbers.
fn validate_project_config(args: ConfigValidateArgs) -> ConfigValidation {
    let project_root = match ProjectRoot::resolve(args.project_root.as_deref()) {
        Ok(root) => root,
        Err(err) => return ConfigValidation::Blocked(err),
    };

    let (path, raw) = match &args.config {
        // An explicitly named file must exist: the caller pointed at it, so
        // a missing one is a broken invocation rather than a project with
        // no configuration (which is the `None` branch below).
        Some(explicit) => {
            let path = project_root.resolve_input(explicit);
            match std::fs::read_to_string(&path) {
                Ok(raw) => (path, raw),
                Err(err) => {
                    return ConfigValidation::Blocked(read_config_error(&path, err));
                }
            }
        }
        None => {
            let path = project_root.path.join(canary_config::CONFIG_FILE_NAME);
            match std::fs::read_to_string(&path) {
                Ok(raw) => (path, raw),
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => {
                    return ConfigValidation::NoFile(path);
                }
                Err(err) => return ConfigValidation::Blocked(read_config_error(&path, err)),
            }
        }
    };

    match canary_config::parse_config(&raw, &path) {
        Ok(config) => ConfigValidation::Valid(settings_report(&config, &path)),
        Err(err) => ConfigValidation::Invalid(err.to_string()),
    }
}

/// The "could not start" diagnostic for a configuration file that is there
/// but unreadable, worded the way [`canary_config::load`] words its own
/// read failure so every command reports one cause the same way.
fn read_config_error(path: &Path, err: std::io::Error) -> CanaryError {
    CanaryError::Configuration(format!(
        "failed to read configuration file {}: {err}",
        path.display()
    ))
}

/// The "here is what this configuration says" report for a valid file.
///
/// One line per setting the loader understands, in the file's own key names,
/// showing the value the file gives and — for the three optional run
/// settings — the default that applies when the file leaves them unset.
/// Deterministic and order-fixed, so the output is usable in a CI log.
fn settings_report(config: &canary_config::ConfigFile, path: &Path) -> String {
    let setting = |key: &str, value: String| format!("  {key:<28} = {value}");

    let surfaces = [
        ("xdr", config.tests.xdr),
        ("rpc", config.tests.rpc),
        ("soroban", config.tests.soroban),
    ]
    .map(|(name, enabled)| format!("{name}={enabled}"))
    .join(" ");

    let project_type = match config.project.project_type {
        canary_config::ProjectTypeSetting::Auto => "auto".to_string(),
        canary_config::ProjectTypeSetting::Explicit(kind) => kind.to_string(),
    };

    let lines = [
        format!("Valid: {}", path.display()),
        setting("version", config.version.to_string()),
        setting("protocol", config.protocol.to_string()),
        setting(
            "network",
            config.network.clone().unwrap_or_else(|| {
                format!("(not set: defaults to {})", canary_config::DEFAULT_NETWORK)
            }),
        ),
        setting(
            "rpc_url",
            config
                .rpc_url
                .clone()
                .unwrap_or_else(|| "(not set)".to_string()),
        ),
        setting(
            "fixtures_dir",
            config.fixtures_dir.clone().map_or_else(
                || {
                    format!(
                        "(not set: defaults to {})",
                        canary_config::DEFAULT_FIXTURES_DIR
                    )
                },
                |dir| dir.display().to_string(),
            ),
        ),
        setting("project.type", project_type),
        setting("tests", surfaces),
        setting(
            "policy.warnings_are_failures",
            config.policy.warnings_are_failures.to_string(),
        ),
    ];

    lines.join("\n")
}

/// Generates a shell completion script for `stellar-canary` and writes it
/// to stdout.
///
/// The script is produced from the same [`Cli`] command definition the
/// binary parses with (`Cli::command()`), so it describes the actual
/// command tree — every subcommand, option and flag this build accepts —
/// without duplicating any of it. The shell itself was already validated
/// by clap during argument parsing: an unsupported name exits with a usage
/// error on stderr (exit status 2) before this runs, so stdout carries only
/// the script and stays usable as a completion-script file. A failure to
/// write the script is the one error this command can produce at run time;
/// it is reported on stderr like every other command error.
pub fn run_completions(args: CompletionsArgs) -> ExitCode {
    match run_completions_inner(args) {
        Ok(exit_code) => exit_code,
        Err(err) => {
            eprintln!("error: {err}");
            ExitCode::from(&err)
        }
    }
}

fn run_completions_inner(args: CompletionsArgs) -> Result<ExitCode, CanaryError> {
    let shell = clap_complete::Shell::from(args.shell);
    let mut command = Cli::command();
    let bin_name = command.get_name().to_string();

    let mut script = Vec::new();
    clap_complete::generate(shell, &mut command, bin_name, &mut script);

    let stdout = std::io::stdout();
    let mut handle = stdout.lock();
    handle
        .write_all(&script)
        .and_then(|()| handle.flush())
        .map_err(|err| {
            CanaryError::Internal(format!(
                "failed to write the completion script to stdout: {err}"
            ))
        })?;
    Ok(ExitCode::Pass)
}

/// Formats a byte count in a human-readable form (B, KiB, MiB, ...).
fn format_bytes(bytes: u64) -> String {
    const UNITS: &[&str] = &["B", "KiB", "MiB", "GiB", "TiB"];
    if bytes == 0 {
        return "0 B".to_string();
    }
    let mut size = bytes as f64;
    let mut unit = 0;
    while size >= 1024.0 && unit < UNITS.len() - 1 {
        size /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{} {}", bytes, UNITS[0])
    } else {
        format!("{:.2} {}", size, UNITS[unit])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use canary_core::{
        CompatibilityResult, GitContext, PolicyDecision, ProjectType, Status, Surface,
    };
    use std::path::PathBuf;

    fn lock_with_digest(digest: &str) -> canary_config::LockFile {
        canary_config::LockFile {
            lock_version: 1,
            tool: None,
            fixtures: canary_config::LockFixtures {
                protocol: 28,
                pack_digest: digest.to_string(),
                registry_version: 1,
                source: None,
                revision: None,
            },
        }
    }

    #[test]
    fn a_matching_pin_is_not_stale() {
        let pin = "sha256:5f1d2c0dcc5be904ed88b0f08d9c1f8db4d1d33d5e51b0a42dfe34e0e2e9f9a1";
        let lock = lock_with_digest(pin);
        assert!(lock_stale_message(&lock, pin).is_none());
    }

    #[test]
    fn a_changed_pack_names_both_digests_and_the_protocol() {
        let lock = lock_with_digest(
            "sha256:1111111111111111111111111111111111111111111111111111111111111111",
        );
        let computed = "sha256:2222222222222222222222222222222222222222222222222222222222222222";
        let message = lock_stale_message(&lock, computed).expect("stale");
        assert!(message.contains(&lock.fixtures.pack_digest), "{message}");
        assert!(message.contains(computed), "{message}");
        assert!(message.contains("protocol 28"), "{message}");
    }

    fn fixtures_args(
        protocol: Option<u32>,
        fixtures_dir: &str,
        config: Option<&str>,
    ) -> FixturesArgs {
        FixturesArgs {
            protocol,
            fixtures_dir: Some(PathBuf::from(fixtures_dir)),
            project_root: None,
            config: config.map(PathBuf::from),
            format: crate::cli::FixturesFormat::Terminal,
            json: false,
            surface: None,
            category: None,
        }
    }

    fn inspect_args(
        protocol: Option<u32>,
        fixtures_dir: &str,
        config: Option<&str>,
    ) -> InspectArgs {
        InspectArgs {
            protocol,
            fixtures_dir: Some(PathBuf::from(fixtures_dir)),
            project_root: None,
            config: config.map(PathBuf::from),
            format: crate::cli::InspectFormat::Terminal,
            json: false,
            verbose: false,
            fixture: None,
        }
    }

    #[test]
    fn without_a_flag_the_root_is_the_working_directory_and_inputs_are_untouched() {
        let root = ProjectRoot::resolve(None).unwrap();
        assert_eq!(root.path, std::env::current_dir().unwrap());
        assert!(!root.explicit);
        assert_eq!(
            root.resolve_input(Path::new("fixtures")),
            PathBuf::from("fixtures")
        );
    }

    #[test]
    fn an_explicit_root_is_canonicalized_and_resolves_relative_inputs() {
        let dir = create_unique_temp_dir();
        let nested = dir.join("member");
        std::fs::create_dir_all(&nested).unwrap();
        // A `..` segment proves the path is canonicalized, not just joined.
        let requested = nested.join("..").join("member");

        let root = ProjectRoot::resolve(Some(&requested)).unwrap();
        assert!(root.explicit);
        assert_eq!(
            root.path,
            without_verbatim_prefix(std::fs::canonicalize(&nested).unwrap())
        );
        assert!(root.path.is_absolute());
        assert_eq!(
            root.resolve_input(Path::new("fixtures")),
            root.path.join("fixtures")
        );

        let absolute = std::env::temp_dir().join("elsewhere");
        assert_eq!(root.resolve_input(&absolute), absolute);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_project_root_that_does_not_exist_is_a_configuration_error() {
        let missing = create_unique_temp_dir().join("no-such-directory");
        let err = ProjectRoot::resolve(Some(&missing))
            .err()
            .expect("an error");
        assert!(matches!(err, CanaryError::Configuration(_)));
        assert_eq!(ExitCode::from(&err), ExitCode::ConfigurationError);
        assert!(err.to_string().contains("does not exist"), "{err}");
        assert!(err.to_string().contains("--project-root"), "{err}");
    }

    #[test]
    fn a_project_root_that_is_a_file_is_a_configuration_error() {
        let dir = create_unique_temp_dir();
        let file = dir.join("not-a-directory");
        std::fs::write(&file, "x").unwrap();
        let err = ProjectRoot::resolve(Some(&file)).err().expect("an error");
        assert!(matches!(err, CanaryError::Configuration(_)));
        assert!(err.to_string().contains("is not a directory"), "{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn normalized_commit_accepts_only_full_lowercase_hex_object_names() {
        let sha1 = "0123456789abcdef0123456789abcdef01234567";
        let sha256 = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";
        assert_eq!(normalized_commit(sha1).as_deref(), Some(sha1));
        assert_eq!(normalized_commit(sha256).as_deref(), Some(sha256));
        assert_eq!(
            normalized_commit(&format!("{sha1}\n")).as_deref(),
            Some(sha1)
        );

        assert_eq!(normalized_commit(""), None);
        assert_eq!(normalized_commit("unknown"), None);
        assert_eq!(normalized_commit(&sha1[..39]), None);
        assert_eq!(normalized_commit(&sha1.to_uppercase()), None);
        assert_eq!(normalized_commit(&sha1.replace('0', "g")), None);
        assert_eq!(normalized_commit(&format!("{sha1}0")), None);
    }

    #[test]
    fn the_embedded_build_commit_is_unknown_or_a_full_object_name() {
        // Built from a Git checkout this is `Some`; built from a source
        // archive it is `None`. Either way it is never a placeholder.
        if let Some(commit) = build_commit() {
            assert!(commit.len() == 40 || commit.len() == 64, "{commit:?}");
            assert!(commit.bytes().all(|b| b.is_ascii_hexdigit()));
        }
    }

    #[test]
    fn run_version_returns_the_success_exit_code() {
        assert_eq!(run_version(), ExitCode::Pass);
    }

    #[test]
    fn run_fixtures_passes_when_the_fixture_directory_is_absent() {
        // An absent --fixtures-dir lists nothing rather than failing: fixtures
        // live in a separate repository, so a checkout without one is normal.
        let code = run_fixtures_inner(fixtures_args(Some(28), "no-such-fixtures-dir", None))
            .expect("an absent fixture directory is not an error");
        assert_eq!(code, ExitCode::Pass);
    }

    #[test]
    fn run_fixtures_rejects_a_zero_protocol_before_touching_the_filesystem() {
        let err = run_fixtures_inner(fixtures_args(Some(0), "no-such-fixtures-dir", None))
            .expect_err("--protocol 0 must not be accepted");
        assert!(
            matches!(err, CanaryError::Configuration(_)),
            "unexpected error: {err:?}"
        );
        assert!(
            err.to_string()
                .contains("--protocol must be a positive protocol version number"),
            "unexpected error text: {err}"
        );
    }

    #[test]
    fn run_fixtures_reports_a_missing_explicit_configuration_file() {
        // Only reached when no --protocol was given, since an explicit protocol
        // skips configuration loading entirely.
        let err = run_fixtures_inner(fixtures_args(
            None,
            "no-such-fixtures-dir",
            Some("no-such-config.stellar-canary.toml"),
        ))
        .expect_err("an explicit --config that does not exist must fail");
        assert!(
            matches!(err, CanaryError::Configuration(_)),
            "unexpected error: {err:?}"
        );
    }

    #[test]
    fn run_inspect_reports_a_plan_for_an_empty_fixture_set() {
        // Inspect prints the resolved project, configuration and fixture plan
        // and succeeds even when the fixture directory holds nothing: the plan
        // is simply empty.
        let code = run_inspect_inner(inspect_args(Some(28), "no-such-fixtures-dir", None))
            .expect("an absent fixture directory is not an error");
        assert_eq!(code, ExitCode::Pass);
    }

    #[test]
    fn run_inspect_rejects_a_zero_protocol() {
        let err = run_inspect_inner(inspect_args(Some(0), "no-such-fixtures-dir", None))
            .expect_err("--protocol 0 must not be accepted");
        assert!(
            matches!(err, CanaryError::Configuration(_)),
            "unexpected error: {err:?}"
        );
        assert!(
            err.to_string()
                .contains("--protocol must be a positive protocol version number"),
            "unexpected error text: {err}"
        );
    }

    #[test]
    fn run_inspect_reports_a_missing_explicit_configuration_file() {
        let err = run_inspect_inner(inspect_args(
            None,
            "no-such-fixtures-dir",
            Some("no-such-config.stellar-canary.toml"),
        ))
        .expect_err("an explicit --config that does not exist must fail");
        assert!(
            matches!(err, CanaryError::Configuration(_)),
            "unexpected error: {err:?}"
        );
    }

    /// Minimal temp-file helper: the repo deliberately hand-rolls these
    /// rather than adding a `tempfile` dev-dependency for a few tests.
    struct TempReport {
        dir: PathBuf,
    }

    impl TempReport {
        fn with_contents(contents: &str) -> Self {
            TempReport {
                dir: create_unique_temp_dir(),
            }
            .write(contents)
        }

        fn write(self, contents: &str) -> Self {
            std::fs::write(self.path(), contents).unwrap();
            self
        }

        fn path(&self) -> PathBuf {
            self.dir.join("result.json")
        }
    }

    /// A clock sample alone does not separate two threads that happen to
    /// read the same nanosecond, and several of these tests run at once, so
    /// the attempt counter is retried until `create_dir` — which fails on an
    /// existing path — actually claims a directory.
    fn create_unique_temp_dir() -> PathBuf {
        let pid = std::process::id();
        let nanos = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let mut attempt = 0u32;
        loop {
            attempt += 1;
            let dir =
                std::env::temp_dir().join(format!("canary-cli-report-{pid}-{nanos}-{attempt}"));
            match std::fs::create_dir(&dir) {
                Ok(()) => return dir,
                Err(err) if err.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(err) => panic!("could not create a temporary directory: {err}"),
            }
        }
    }

    impl Drop for TempReport {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.dir);
        }
    }

    fn stored_result(status: Status) -> CompatibilityResult {
        CompatibilityResult {
            test_id: "xdr/stored".into(),
            protocol: ProtocolVersion(28),
            surface: Surface::Xdr,
            status,
            summary: "stored result".into(),
            details: None,
            duration_ms: 1,
            fixture_id: None,
            source: canary_core::ResultSource::Live,
        }
    }

    /// Rendered through the real JSON reporter so this test feeds
    /// `run_report_inner` the same shape `check --json` writes out.
    fn stored_report(results: Vec<CompatibilityResult>, decision: PolicyDecision) -> String {
        JsonReporter::render(&ReportInput {
            tool_version: "0.0.0-test".into(),
            target_protocol: ProtocolVersion(28),
            project: ProjectSummary {
                name: "stored-project".into(),
                project_type: ProjectType::Soroban,
            },
            network: None,
            results,
            skipped: Vec::new(),
            // Verification evidence lives with the fixture pack, not
            // with a stored run.
            verification: Vec::new(),
            decision,
            git: GitContext::default(),
            verbose: false,
            run: None,
        })
    }

    fn report_args(path: PathBuf, format: OutputFormat) -> ReportArgs {
        ReportArgs {
            path,
            format,
            output: None,
        }
    }

    #[test]
    fn run_report_inner_returns_pass_for_a_stored_passing_run() {
        let file = TempReport::with_contents(&stored_report(
            vec![stored_result(Status::Pass)],
            PolicyDecision::Pass,
        ));
        let exit_code = run_report_inner(report_args(file.path(), OutputFormat::Markdown))
            .expect("a valid stored report must be readable");
        assert_eq!(exit_code, ExitCode::Pass);
    }

    #[test]
    fn run_report_inner_returns_a_compatibility_failure_for_a_stored_failed_run() {
        let file = TempReport::with_contents(&stored_report(
            vec![stored_result(Status::Fail)],
            PolicyDecision::Fail,
        ));
        let exit_code = run_report_inner(report_args(file.path(), OutputFormat::Markdown))
            .expect("a failed run is a result, not an error of this command");
        assert_eq!(exit_code, ExitCode::CompatibilityFailure);
    }

    #[test]
    fn run_report_inner_lets_a_stored_execution_error_override_the_decision() {
        // The stored decision is `Pass` (an execution error is excluded from
        // policy evaluation), so only the override inside `exit_code_for_run`
        // can turn this into `ExecutionError`.
        let file = TempReport::with_contents(&stored_report(
            vec![stored_result(Status::Error)],
            PolicyDecision::Pass,
        ));
        let exit_code = run_report_inner(report_args(file.path(), OutputFormat::Markdown))
            .expect("an execution error in the report is still a readable report");
        assert_eq!(exit_code, ExitCode::ExecutionError);
    }

    #[test]
    fn run_report_inner_renders_every_supported_format() {
        let contents = stored_report(vec![stored_result(Status::Pass)], PolicyDecision::Pass);
        for format in [
            OutputFormat::Terminal,
            OutputFormat::Json,
            OutputFormat::Markdown,
        ] {
            let file = TempReport::with_contents(&contents);
            let exit_code = run_report_inner(report_args(file.path(), format))
                .unwrap_or_else(|err| panic!("{format:?} output must render: {err}"));
            assert_eq!(exit_code, ExitCode::Pass);
        }
    }

    #[test]
    fn run_report_inner_reports_a_missing_file_as_a_configuration_error() {
        let missing = std::env::temp_dir().join(format!(
            "canary-cli-absent-report-{}.json",
            std::process::id()
        ));
        let err = run_report_inner(report_args(missing.clone(), OutputFormat::Markdown))
            .expect_err("an absent report file must not be reported as success");
        assert!(matches!(err, CanaryError::Configuration(_)));
        let message = err.to_string();
        assert!(
            message.contains("failed to read report file")
                && message.contains(&missing.display().to_string()),
            "error must name the unreadable file, got: {message}"
        );
    }

    #[test]
    fn run_report_inner_reports_an_unparseable_file_as_a_configuration_error() {
        let file = TempReport::with_contents("not json at all");
        let err = run_report_inner(report_args(file.path(), OutputFormat::Markdown))
            .expect_err("a file that is not a report must not be reported as success");
        assert!(matches!(err, CanaryError::Configuration(_)));
        assert!(
            err.to_string().contains("invalid report file"),
            "error must say the report is invalid, got: {err}"
        );
    }

    #[test]
    fn relative_to_root_resolves_parent_components_inside_the_root() {
        let root = std::env::temp_dir().join("project");
        for (path, expected) in [
            (".stellar-canary.toml", Some(".stellar-canary.toml")),
            (
                "./sub/../.stellar-canary.toml",
                Some(".stellar-canary.toml"),
            ),
            ("sub/./nested/../canary.toml", Some("sub/canary.toml")),
            ("../project/canary.toml", Some("canary.toml")),
            ("../outside.toml", None),
            ("sub/../../outside.toml", None),
            ("../project-old/canary.toml", None),
        ] {
            assert_eq!(
                relative_to_root(&root, Path::new(path)).as_deref(),
                expected,
                "relative {path}"
            );
            assert_eq!(
                relative_to_root(&root, &root.join(path)).as_deref(),
                expected,
                "absolute {path}"
            );
        }
    }

    #[test]
    fn relative_to_root_normalizes_the_root_too() {
        let base = std::env::temp_dir();
        let root = base.join("other").join("..").join("project");
        assert_eq!(
            relative_to_root(&root, &base.join("project").join("canary.toml")).as_deref(),
            Some("canary.toml")
        );
    }

    #[test]
    fn lexical_normalization_never_climbs_above_an_absolute_root() {
        let top = std::env::temp_dir()
            .ancestors()
            .last()
            .unwrap()
            .to_path_buf();
        assert_eq!(
            normalize_lexically(&top.join("..").join("a")),
            top.join("a")
        );
        assert_eq!(
            normalize_lexically(Path::new("../../a")),
            Path::new("..").join("..").join("a")
        );
    }
}
