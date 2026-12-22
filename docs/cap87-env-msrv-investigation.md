# Rust 1.91 MSRV Implications for CAP-87 `Env` Test Integration

## Summary

The `Protocol-Canary` workspace declares `rust-version = "1.88"` in `Cargo.toml` and enforces it in the `msrv` job of `.github/workflows/ci.yml`, while `rust-toolchain.toml` pins `1.91.0` for local development and releases. The CAP-87 host-function conformance suite lives outside the root workspace in `tests/cap87-env/` because `soroban-sdk = "=30.0.0"` requires Rust `1.91.0`.

This document records the verified toolchain requirements, compares integration options, and outlines a migration sequence without modifying the workspace `rust-version`, CI MSRV job, or compatibility policy.

## Verified Toolchain & Dependency Requirements

- **Root workspace (`Cargo.toml`)**: `rust-version = "1.88"` (verified passing with `cargo +1.88.0 check --workspace --all-targets --locked`).
- **Pinned toolchain (`rust-toolchain.toml`)**: `1.91.0`.
- **Isolated test crate (`tests/cap87-env/Cargo.toml`)**: `canary-cap87-env-tests 0.1.0` declares `rust-version = "1.91.0"` and `[workspace]` (verified passing with `cargo +1.91.0 check --manifest-path tests/cap87-env/Cargo.toml --all-targets --locked`).

Packages in the `tests/cap87-env` dependency graph (`soroban-sdk = "=30.0.0"`, `ml-dsa = "=0.1.1"`) that declare `rust-version` above `1.88`:

| Package | Version | `rust-version` |
|---|---|---|
| `soroban-sdk` | `30.0.0` | `1.91.0` |
| `soroban-sdk-macros` | `30.1.0` | `1.91.0` |
| `soroban-spec` | `30.1.0` | `1.91.0` |
| `soroban-spec-rust` | `30.1.0` | `1.91.0` |
| `soroban-meta` | `30.1.0` | `1.91.0` |
| `soroban-ledger-snapshot` | `30.1.0` | `1.91.0` |
| `enum-ordinalize` | `4.4.2` | `1.89` |
| `enum-ordinalize-derive` | `4.4.2` | `1.89` |
| `keccak` | `0.2.4` | `1.89` |

## Integration Options Compared

### Option 1: Retain Isolated Test Crate (`tests/cap87-env`)

- **Compatibility**: Preserves `rust-version = "1.88"` across all workspace crates and keeps `soroban-sdk` (and its 226-package dependency tree, including `soroban-env-host`) out of the root `Cargo.lock`.
- **Maintenance cost**: Low disruption to published crates, and `.github/workflows/ci.yml` now runs `tests/cap87-env` in a dedicated `cap87-env` job pinned to Rust `1.91.0` with its own checked-in `tests/cap87-env/Cargo.lock`. However, `tests/cap87-env` remains excluded from `cargo test --workspace` and requires maintaining a separate lockfile and CI job.

### Option 2: Move Tests into `crates/canary-soroban` (`dev-dependencies`)

- **Compatibility**: **Incompatible with MSRV `1.88`.** `.github/workflows/ci.yml` runs `cargo +1.88.0 check --workspace --all-targets --locked` and `cargo +1.88.0 test --workspace --locked`, both of which build `dev-dependencies`. Adding `soroban-sdk = "=30.0.0"` to `canary-soroban` fails compilation on Rust `1.88.0` and pulls `soroban-sdk` into the root `Cargo.lock`.
- **Maintenance cost**: Cannot be adopted without raising the workspace MSRV or splitting `--all-targets` / `--lib` checks in CI.

### Option 3: Raise Workspace MSRV to `1.91` and Merge into `canary-soroban`

- **Compatibility**: Aligns `Cargo.toml` (`rust-version = "1.91"`) with `rust-toolchain.toml` (`1.91.0`). Downstream library consumers of `canary-*` crates on Rust `1.88`–`1.90` would be unable to compile newer releases.
- **Maintenance cost**: Eliminates the split workspace and lets `cargo test --workspace` exercise CAP-87 `Env` tests directly, at the cost of a larger root `Cargo.lock` (including `soroban-sdk` / `soroban-env-host` audit surface) and an MSRV bump in release notes.

## Ecosystem & Policy Effects

- **Published crate consumers**: Library crates (`canary-core`, `canary-xdr`, `canary-soroban`, etc.) currently guarantee Rust `1.88` compatibility. Raising `rust-version` to `1.91` should be paired with a coordinated `0.x.0` release.
- **CI toolchains**: `.github/workflows/ci.yml` validates `1.88.0` in the `msrv` job, `1.91.0` (via `rust-toolchain.toml`) in `test` and `docs`, and `1.91.0` in the standalone `cap87-env` job for `tests/cap87-env`.
- **Dependency resolution**: Merging `tests/cap87-env` into the root workspace unifies `Cargo.lock` under Cargo resolver v2, which also brings `soroban-sdk` transitive crates into `cargo audit` scans.
- **Release policy**: `docs/releasing.md` already specifies `rust-toolchain.toml` (`1.91.0`) for reproducible release builds, so release binaries are unaffected.

## Recommendation & Migration Sequence

**Recommended near-term path**: Retain **Option 1** (`tests/cap87-env` as an isolated crate, tested by the dedicated `1.91.0` `cap87-env` job in `.github/workflows/ci.yml`) while keeping workspace MSRV at `1.88`.

**If maintainers choose to raise the workspace MSRV to `1.91` (Option 3)**, execute the following sequence:

1. **Release planning**: Document the MSRV bump (`1.88` → `1.91`) for the next `0.x.0` release.
2. **Workspace manifest (`Cargo.toml`)**: Update `[workspace.package]` `rust-version = "1.88"` to `"1.91"`.
3. **CI workflow (`.github/workflows/ci.yml`)**: Update the `msrv` job (`MSRV (Rust 1.88.0)` toolchain, cache keys `msrv-1.88.0`, and `cargo +1.88.0` commands) to `1.91.0` (or remove the redundant job if `test` already pins `1.91.0`), and remove the separate `cap87-env` job once the tests are integrated into `canary-soroban`.
4. **Integrate CAP-87 tests (`crates/canary-soroban/Cargo.toml`, `tests/cap87-env/`)**: Move `ml-dsa` and `soroban-sdk` `dev-dependencies` and `tests/cap87-env/tests/cap87_ml_dsa_env.rs` into `crates/canary-soroban/`, regenerate `Cargo.lock`, and remove `tests/cap87-env/`.
5. **Verify**: Run `cargo fmt --all --check`, `cargo check --workspace --all-targets --locked`, `cargo test --workspace --locked`, `cargo clippy --workspace --all-targets --locked -- -D warnings`, `cargo doc --workspace --no-deps --locked`, and `cargo audit`.
