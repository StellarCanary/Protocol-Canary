# Roadmap

This reflects [`Protocol-Canary`'s own `ROADMAP.md`](https://github.com/StellarCanary/Protocol-Canary/blob/main/ROADMAP.md).
It is practical, scoped work that fits the current architecture — **not a
schedule with committed dates**. Items move up when someone (maintainer
or contributor) picks them up.

## Near term

- **Additional Protocol 28 fixtures.** CAP-0086 sparse-map host functions
  have no fixture yet — the currently published Soroban SDK surface does
  not expose the host functionality the intended fixture would need. See
  [Protocol 28](./protocol-28.md). Track upstream SDK releases and add
  the fixture (in `ProtocolCanary-Fixtures`) once that changes.
- **More RPC compatibility assertions.** `canary-rpc` already supports
  9 Stellar RPC methods (`getNetwork`, `getLatestLedger`, `getHealth`,
  `getVersionInfo`, `getFeeStats`, `getLedgerEntries`, `getLedgers`,
  `getTransaction`, `getTransactions`, plus `getEvents` and
  `simulateTransaction`), while additional shipped fixtures continue to
  expand coverage across those methods.

## Medium term

- **Protocol 29 and Protocol 30 completion.** Protocol 30 already has
  offline XDR test vectors and CAP-84/CAP-87/CAP-88 conformance in CI;
  live-verified Protocol 30 RPC and Soroban simulation fixtures (such as
  live CAP-87 contract simulation) remain in progress before switching
  the default protocol.
- **Expanded Soroban compatibility assertions** beyond the current
  construct → simulate → result smoke fixture, covering more host
  functions as they stabilize.
- **Additional CI integrations** beyond GitHub Actions, if a real need
  arises, scoped as their own repository rather than bolted onto
  `ProtocolCanary-Action`.

## Explicitly out of scope for now

- A hosted backend, database, or web frontend — this is a CLI and CI tool.
- Remote/versioned fixture fetching (as opposed to a local checkout).
- Transaction submission of any kind.

## How to propose an addition

Open an issue describing the real upstream behavior (a CAP, an RPC
method, a host function) the work would cover. See
[Contributing](./contributing.md).
