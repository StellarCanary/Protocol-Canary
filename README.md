# Stellar Protocol Canary


![Protocol-Canary](assets/ProtocolCanary-banner.svg)

Rehearse Stellar protocol upgrades before they reach your production stack.

[![CI](https://github.com/StellarCanary/Protocol-Canary/actions/workflows/ci.yml/badge.svg)](https://github.com/StellarCanary/Protocol-Canary/actions/workflows/ci.yml)
[![License: Apache-2.0](https://img.shields.io/badge/license-Apache--2.0-blue.svg)](LICENSE)

[Documentation](https://stellarcanary.github.io/Protocol-Canary/) | [Fixtures](https://github.com/StellarCanary/ProtocolCanary-Fixtures) | [Action](https://github.com/StellarCanary/ProtocolCanary-Action)

## What exactly is Protocol Canary?

Stellar Protocol Canary is a command-line tool that checks whether a Stellar
application or piece of infrastructure remains compatible with a target
Stellar protocol version. It runs a set of deterministic compatibility
assertions ("fixtures") against three surfaces a Stellar project typically
depends on: XDR encoding/decoding, Stellar RPC responses, and Soroban
transaction simulation.

## Why it exists

Stellar protocol upgrades can change XDR structures, RPC behavior, and
Soroban host semantics. Projects usually discover incompatibilities only
after upgrading a dependency or after a network has already moved to a new
protocol version. Protocol Canary lets a project rehearse that upgrade
locally and in CI, against real upstream Stellar types and a real RPC
endpoint, before the network moves.

## What it checks

- **XDR** — decode, encode, and round-trip fixtures against the official
  `stellar-xdr` crate.
- **RPC** — `getNetwork`, `getLatestLedger`, and related response-shape and
  protocol-identity assertions against a configured Stellar RPC endpoint.
- **Soroban** — transaction construction and `simulateTransaction` behavior
  for Soroban-specific protocol changes.

## Quick start

Download a prebuilt archive for Linux x86_64, macOS x86_64, macOS arm64, or
Windows x86_64 from the [Releases](https://github.com/StellarCanary/Protocol-Canary/releases)
page. Every asset has a `.sha256` sidecar and each release publishes a
`SHA256SUMS` manifest: verify with `sha256sum -c SHA256SUMS` (or
`shasum -a 256 -c SHA256SUMS`) on Linux and macOS, and with `Get-FileHash` on
Windows. See [Installation](https://stellarcanary.github.io/Protocol-Canary/installation.html)
for the exact archive names.

Alternatively, install the current release from source:

```bash
cargo install --git https://github.com/StellarCanary/Protocol-Canary --tag v0.3.0 --locked
stellar-canary check
```

Or, from a local checkout of this repository:

```bash
cargo install --path crates/canary-cli
stellar-canary check
```

During development, run the CLI directly from the workspace:

```bash
cargo run -p canary-cli -- check
cargo run -p canary-cli -- inspect
cargo run -p canary-cli -- inspect --fixtures-dir tests/fixtures/protocol-28 --protocol 28
cargo run -p canary-cli -- fixtures --protocol 28
cargo run -p canary-cli -- check --json > result.json && cargo run -p canary-cli -- report result.json --format markdown
```

`inspect` is offline. With `--fixtures-dir` and `--protocol`, it uses the same
compatibility planner as `check` to list fixtures that would run and fixtures
skipped for a protocol mismatch, disabled surface, or missing project
capability. It does not contact Stellar RPC or Soroban endpoints.

## Example output

The following is illustrative example output, not a live result:

```text
Stellar Protocol Canary
──────────────────────────────

Protocol: 28
Project: example-soroban-app

XDR
  2/2 PASS

RPC
  2/2 PASS

Soroban
  3/3 PASS

──────────────────────────────

7/7 applicable checks passed.

Status: PASS
```

## Configuration

Protocol Canary reads `.stellar-canary.toml` from the project root:

<!-- config-example: v1 -->

```toml
version = 1
protocol = 28

[project]
type = "auto"

[tests]
xdr = true
rpc = true
soroban = true

[policy]
warnings_are_failures = false
```

Three run settings are optional and can be written anywhere before the first
table, so a file can pin the network, endpoint or fixture directory a project
always uses:

<!-- config-example: v1 -->

```toml
version = 1
protocol = 28
network = "testnet"
rpc_url = "https://soroban-testnet.stellar.org"
fixtures_dir = "fixtures"
```

`network` is one token (`testnet`, `stg-2.canary.dev`), `rpc_url` is an absolute
`http` or `https` endpoint, and `fixtures_dir` is a path relative to the project
root. A CLI flag outranks the stored value, so `--network`, `--rpc-url` and
`--fixtures-dir` still win over anything written here.

From `0.2.0` an unknown section or key is an error (exit code `2`, naming the
field), not ignored. Before, a misspelling such as `[test]` for `[tests]` left
every surface enabled without a word.

The shape of this file is published as
[`docs/schemas/config-v1.schema.json`](docs/schemas/config-v1.schema.json), a
draft 2020-12 JSON Schema you can point an editor at. Two suites keep it
honest: `crates/canary-config/tests/schema.rs` checks the documented shapes and
rejections, and `crates/canary-config/tests/schema_parity.rs` checks the schema
against the loader itself.

## Protocol 28

The first compatibility pack targets Stellar Protocol 28: a real CAP-0083
XDR fixture, a live RPC network-identity fixture, and a real Soroban
simulation fixture, all verified against `soroban-testnet.stellar.org` and
included under `tests/fixtures/protocol-28/` for local development. See
[docs/protocol-28.md](docs/protocol-28.md) for exactly what is and is not
covered — CAP-0085 and CAP-0086 host-function semantics specifically are
intentionally left to the dedicated `ProtocolCanary-Fixtures` repository
rather than guessed at here.

## How it runs

`stellar-canary` is a single binary with no backend of its own:

- **Locally** — install the CLI, point `--fixtures-dir` at a local or
  `ProtocolCanary-Fixtures` checkout, and run `check`. XDR checks run
  fully offline; RPC and Soroban checks make read-only/simulate-only
  calls to a configured Stellar RPC endpoint (Testnet by default).
- **In CI** — `ProtocolCanary-Action` runs the identical binary inside a
  GitHub-hosted runner and turns its JSON report into a job summary,
  annotations, and an artifact.

No database, no persistent server, no Docker, and no private key or
seed phrase are required for either path. See
[docs/architecture.md](docs/architecture.md) for the full execution
topology, external dependencies, and failure behavior, and
[docs/reproducibility.md](docs/reproducibility.md) for reproducing runs
from lockfiles and fixture packs.

## Ecosystem

This repository is CLI-only and has no GitHub dependency of its own. Two
sibling repositories build on it:

- [`ProtocolCanary-Fixtures`](https://github.com/StellarCanary/ProtocolCanary-Fixtures) —
  canonical, versioned compatibility fixtures (what gets tested).
- [`ProtocolCanary-Action`](https://github.com/StellarCanary/ProtocolCanary-Action) —
  the GitHub Actions integration that installs a pinned release of this
  CLI, runs it, and publishes a job summary, annotations, and a report
  artifact from its JSON output.

See [docs/architecture.md](docs/architecture.md) for how the three
repositories fit together, [docs/reproducibility.md](docs/reproducibility.md)
for step-by-step test run reproduction,
[docs/json-report-contract.md](docs/json-report-contract.md)
for the exact `--json` shape a consumer like the Action should parse, and
[docs/fixture-contract.md](docs/fixture-contract.md) for how fixtures are
supplied via `--fixtures-dir`.

## Version compatibility

| `Protocol-Canary` | Fixture pack | Target protocol | `ProtocolCanary-Action` |
|---|---|---|---|
| `v0.3.0` | `ProtocolCanary-Fixtures` `protocol-28/` | 28 | not yet verified with a published Action release (default input is still `0.1.1`) |
| `v0.2.0` | `ProtocolCanary-Fixtures` `protocol-28/` | 28 | `v1` (explicit `version: "0.2.0"`) |
| `v0.1.1` | `ProtocolCanary-Fixtures` `protocol-28/` | 28 | `v1` (default `version: "0.1.1"`) |

Only combinations that have actually been run together are listed here.
`v0.3.0` is the current Engine release, but no `ProtocolCanary-Action`
release pins it yet: the Action's default `version` input is still `0.1.1`,
so this table does not claim that combination.

`v0.1.0` reports predate the `counts` field and predate `ContractExecutable`
XDR support (needed by two of the current Protocol 28 fixtures); the Action
tolerates the missing field but `v0.1.1` is the version this table
verifies against.

## Security

Protocol Canary never asks for or stores a secret key, seed phrase, or
private key, and the MVP never submits a transaction to any network — only
read operations and simulation are performed. See [SECURITY.md](SECURITY.md).

## Code of Conduct

See [CODE_OF_CONDUCT.md](CODE_OF_CONDUCT.md).

## Maintainers & Community

**Maintainer:** [@Hollujay](https://github.com/Hollujay) — reachable via
this repository's GitHub profile; no other official contact channel is
published for this project.

**Community:** There is no dedicated community channel yet. Contribution
and discussion happen through GitHub
[issues](https://github.com/StellarCanary/Protocol-Canary/issues) and pull
requests on this repository.

**Contributors:**

[![Contributors](https://contrib.rocks/image?repo=StellarCanary/Protocol-Canary)](https://github.com/StellarCanary/Protocol-Canary/graphs/contributors)

## Limitations

A passing result means the declared compatibility assertions for the
configured protocol passed. It is not a guarantee that an application
cannot break in some other way, and it does not replace testing against a
real testnet or mainnet deployment.

From `0.2.0`, `check` reuses results from a local cache (`canary_core::CacheStore`,
written to `.stellar-canary-cache` in the project root). The cache key covers
the fixture's contents, the network, the tool version and the project's
detected shape, so editing a fixture cannot return an old result. Only offline
XDR results are replayed by default; RPC and Soroban results are replayed only
with `--live-cache-ttl <SECONDS>`, and any replayed result is marked
`"source": "cache"` in the JSON report. `--no-cache` skips the cache. See
[`docs/contracts/cf-01-report.md`](docs/contracts/cf-01-report.md#6-cached-results).

## Roadmap

See [ROADMAP.md](ROADMAP.md) for planned work. Highlights: Protocol 29
support once evidence-backed fixtures exist, and additional RPC/Soroban compatibility assertions.

## Workspace layout

See [CONTRIBUTING.md](CONTRIBUTING.md) for the crate layout and development
workflow.
