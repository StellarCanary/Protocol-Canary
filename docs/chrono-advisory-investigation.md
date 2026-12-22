# Transitive `chrono` Advisory (`RUSTSEC-2026-0543`) Investigation

## Summary

`cargo audit` reports `RUSTSEC-2026-0543` (`chrono 0.4.45`, unmaintained, dated `2026-09-14`) as an allowed warning against `Cargo.lock`. Investigation confirms that `chrono` is **not** compiled or linked into any workspace crate; it appears in `Cargo.lock` solely as an unenabled optional dependency (`chrono_0_4`) of `serde_with`, pulled in by `stellar-xdr = "=30.0.0"` (`serde` feature) for `canary-xdr`.

Because `canary-xdr` requires `stellar-xdr`'s `serde` feature, `RUSTSEC-2026-0543` applies to the `chrono` crate itself (not a specific patch version), and `serde_with` retains the optional `chrono_0_4` dependency in newer releases, no safe local remediation is available without breaking `canary-xdr` or weakening the repository's audit policy.

## Dependency Path & Evidence

1. **`cargo audit` output**:
   - Crate: `chrono` `0.4.45`
   - Advisory: `RUSTSEC-2026-0543` ("chrono is unmaintained", `https://rustsec.org/advisories/RUSTSEC-2026-0543`)
   - Result: `warning: 1 allowed warning found`

2. **`cargo tree -i chrono --target all`**:
   - Outputs `warning: nothing to print.` — confirming `chrono` is not an active build dependency for any workspace target.

3. **`cargo metadata --format-version 1 --locked` & `Cargo.lock` trace**:
   - `canary-xdr` depends on `stellar-xdr = { version = "=30.0.0", features = ["base64", "alloc", "serde"] }` (used in `crates/canary-xdr/src/decoder.rs` via `serde_json::to_value` in `DecodedValue::to_json`).
   - `stellar-xdr 30.0.0` (`serde` feature) depends on `serde_with 3.24.0` with active features `alloc`, `default`, `macros`, `schemars_0_8`, and `std` (neither `chrono` nor `chrono_0_4` is enabled).
   - `serde_with 3.24.0` declares `[dependencies.chrono_0_4]` (`package = "chrono"`, `optional = true`) and weak dependency features `"chrono_0_4?/alloc"`, `"chrono_0_4?/clock"`, and `"chrono_0_4?/std"` inside its `alloc` and `std` features.
   - Cargo resolves optional dependencies referenced by weak dependency features into `Cargo.lock` so `--locked` builds remain valid, causing `chrono 0.4.45` to appear in `Cargo.lock` under `serde_with 3.24.0` even though it is never compiled.

## Remediation Evaluation

- **Upgrading `chrono`**: `RUSTSEC-2026-0543` marks the `chrono` crate as unmaintained rather than a version-bounded vulnerability, so bumping `chrono` (e.g., to `0.4.46`) does not clear the advisory.
- **Updating `serde_with`**: Newer `serde_with` releases (`3.25.0`) still declare the optional `chrono_0_4` dependency with weak features under `alloc` and `std`.
- **Disabling `stellar-xdr/serde`**: Not viable because `canary-xdr` requires `stellar-xdr`'s `serde` derives to serialize decoded XDR values to JSON.
- **Suppressing the advisory**: Adding an audit exception or weakening the `cargo audit` policy is out of scope.

## Upstream Blocker

Resolving `RUSTSEC-2026-0543` from `Cargo.lock` requires an upstream change in `serde_with` (removing or gating `chrono_0_4` without weak feature resolution under `alloc`/`std`) or in `stellar-xdr` (removing its dependency on `serde_with`).
