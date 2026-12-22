# Protocol 30

Protocol 30 support in this repository is **offline/local conformance** for
three CAPs: CAP-84 (muxed Soroban addresses), CAP-87 (ML-DSA host functions),
and CAP-88 (millisecond timestamps in `StellarValue`). It is not a claim of
live network compatibility. For the released, live-verified fixture pack, see
[Protocol 28](./protocol-28.md).

```text
Protocol 30
    ├── CAP-0084  (muxed accounts and contracts as Soroban addresses)
    ├── CAP-0087  (ML-DSA signature verification host functions)
    └── CAP-0088  (millisecond timestamps in StellarValue)
```

## Currently implemented Protocol 30 checks

| CAP | Surface | Offline/local conformance |
|---|---|---|
| [CAP-0084](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0084.md) | XDR | Protocol 30 XDR fixtures round-trip `ScVal::Address` values using the muxed account and muxed contract address cases, including zero and `u64::MAX` muxed ids. `canary-xdr` encoder tests also pin the canonical base64 bytes for both address arms. The Soroban invocation builder accepts `M...` and `W...` strkeys as `address` arguments, and its tests decode the built envelope to check the muxed id and contract id. |
| [CAP-0087](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0087.md) | Soroban host functions (local `Env`) | The standalone `tests/cap87-env` crate exercises `ml_dsa_44_verify`, `ml_dsa_65_verify`, and `ml_dsa_87_verify` in a local Soroban `Env` with `soroban-sdk = "=30.0.0"`. It covers valid empty/ordinary/maximum-length contexts and empty messages, and rejects wrong messages, wrong contexts, wrong public keys, corrupted signatures, and contexts over 255 bytes, each with exactly `Error(Crypto, InvalidInput)` as in the `soroban-sdk` v30.0.0 reference tests (`soroban-sdk/src/tests/crypto_ml_dsa.rs`). The Soroban builder tests also encode ML-DSA public keys, messages, signatures, and contexts as XDR byte arguments. |
| [CAP-0088](https://github.com/stellar/stellar-protocol/blob/master/core/cap-0088.md) | XDR | Protocol 30 XDR fixtures round-trip `TimePointMs` endpoint values and `StellarValue` entries using the `SignedMs` and `EmptyTxSetMs` extensions, including millisecond values ending in `999`. `canary-xdr` ledger tests also cover these variants inside `LedgerHeader` and `LedgerCloseMeta`, including the JSON millisecond representation. |

The Protocol 30 fixture pack contains 11 XDR fixtures and one RPC fixture
(`p30-rpc-version-info-protocol-30`). The RPC fixture is not part of the
offline conformance claim: CI's Protocol 30 canonical-pack lane runs with RPC
and Soroban disabled, expects the 11 XDR fixtures to pass, and expects the RPC
fixture to be reported as skipped.

## Offline/local checks

The Protocol 30 XDR fixtures run with no network access:

```bash
stellar-canary check --fixtures-dir <checkout>/protocol-30 --protocol 30 --json
```

To keep a run offline, disable the RPC and Soroban surfaces in the project
configuration, as the canonical-pack CI lane does:

```toml
version = 1
protocol = 30

[tests]
xdr = true
rpc = false
soroban = false
```

Focused repository checks for the same surfaces:

```bash
cargo test -p canary-xdr --test ledger_roundtrip --locked
cargo test -p canary-soroban --test builder --locked
cargo test --manifest-path tests/cap87-env/Cargo.toml --locked
```

`tests/cap87-env` is a standalone crate outside the root workspace because
`soroban-sdk = "=30.0.0"` requires Rust 1.91 while the Protocol Canary
workspace preserves MSRV 1.88. It runs a local host `Env` only and needs no
network. The `cap87-env` job in `.github/workflows/ci.yml` runs its fmt, test
and Clippy checks on every pull request and push to `main`.

## Live simulation boundaries

- **No live Protocol 30 RPC claim.** The RPC fixture
  (`p30-rpc-version-info-protocol-30`) is skipped in the offline CI lane. A run
  that enables RPC against a Protocol 30 endpoint is a live check whose result
  depends on that endpoint's response and protocol version.
- **No live Protocol 30 Soroban deployment or simulation claim.** The CAP-87
  conformance suite calls the host functions in a local `Env`; it does not
  deploy a contract, build a signed transaction, or call a live RPC endpoint.
  CAP-84 and CAP-88 XDR fixtures prove byte-level encoding, decoding, and JSON
  projection, not that a live network accepts or executes the values.
- **No mainnet or testnet verification is claimed for Protocol 30.** Protocol
  30 remains an offline/local conformance surface; Protocol 28 remains the
  released pack verified against a live endpoint.
- **Normal safety rules still apply.** Protocol Canary never handles secret
  keys and never submits transactions.

## Adding Protocol 30 fixtures

See [Authoring a Fixture](./fixture-authoring.md). New fixtures must declare
`protocol = 30`, cite an authoritative CAP or XDR source in
`source_reference`, and stay deterministic and offline unless the fixture is
explicitly documented as a live-network check.
