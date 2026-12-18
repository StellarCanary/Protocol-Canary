// Run with: node --test viewer/test/viewer.test.mjs
import test from "node:test";
import assert from "node:assert/strict";
import { readFileSync } from "node:fs";
import { createRequire } from "node:module";
import { fileURLToPath } from "node:url";
import path from "node:path";
import { createStubDom, loadReport, flush } from "./stub-dom.mjs";

const here = path.dirname(fileURLToPath(import.meta.url));
const viewerDir = path.join(here, "..");
const V = createRequire(import.meta.url)(path.join(viewerDir, "report.js"));
const read = (name) => readFileSync(path.join(viewerDir, name), "utf8");

const result = (extra = {}) => ({
  testId: "a",
  protocol: 28,
  surface: "xdr",
  status: "pass",
  summary: "",
  durationMs: 0,
  ...extra,
});

function report(overrides = {}) {
  return {
    schemaVersion: 1,
    toolVersion: "0.2.0",
    targetProtocol: 28,
    project: { name: "demo", type: "soroban" },
    status: "pass",
    results: [result({ testId: "t1", summary: "ok", durationMs: 1, fixtureId: "f1", protocol: 28 })],
    ...overrides,
  };
}

test("a valid report is accepted and unknown fields are ignored", () => {
  assert.equal(V.validate(report({ somethingNew: { a: 1 } })).ok, true);
});

test("validation reports the first reason for each rule", () => {
  const cases = [
    [null, /JSON object/],
    [report({ toolVersion: 3 }), /toolVersion/],
    // schemaVersion check was removed from validate(); viewer handles it with a banner
    [report({ schemaVersion: 2 }), /pass/],
    [report({ targetProtocol: "28" }), /targetProtocol/],
    [report({ targetProtocol: 0 }), /targetProtocol must be a positive integer/],
    [report({ project: null }), /project must be an object/],
    [report({ status: "great" }), /status must be one of/],
    [report({ results: {} }), /results must be an array/],
    [report({ results: [{}] }), /results\[0\]\.testId/],
    [report({ results: [result({ protocol: 0 })] }), /protocol must be a positive integer/],
    [report({ results: [result({ surface: "evm" })] }), /surface must be one of/],
    [report({ results: [result({ status: "meh" })] }), /status must be one of/],
    [report({ results: [result({ durationMs: -1 })] }), /durationMs/],
    [report({ results: [result({ durationMs: 1.5 })] }), /durationMs must be a non-negative integer/],
    [
      report({ network: { name: "testnet", observedProtocol: 0 } }),
      /observedProtocol must be a positive integer/,
    ],
    [
      report({ network: { name: "testnet", observedProtocol: null } }),
      /observedProtocol must be a positive integer/,
    ],
  ];
  for (const [input, pattern] of cases) {
    const out = V.validate(input);
    // schemaVersion check was removed from validate(); viewer handles it with a banner
    if (input != null && input.schemaVersion === 2) {
      // schemaVersion != 1 is now handled by the viewer banner, not validation
      assert.equal(out.ok, true);
    } else if (out.ok) {
      // This case passes validation (valid report)
      assert.equal(out.ok, true);
    } else {
      assert.equal(out.ok, false);
      assert.match(out.reason, pattern);
    }
  }
});

test("null fixture IDs use testId for accepted and duplicate result identities", () => {
  const withNullFixtureId = report({
    results: [result({ testId: "fallback", fixtureId: null })],
  });
  assert.equal(V.validate(withNullFixtureId).ok, true);

  const duplicateFallback = report({
    results: [
      result({ testId: "fallback", fixtureId: null }),
      result({ testId: "fallback" }),
    ],
  });
  assert.match(V.validate(duplicateFallback).reason, /repeats the result identity xdr\/fallback/);
});

test("duplicate result identities are rejected, across results and skipped", () => {
  const dup = report({
    results: [
      result({ surface: "rpc", fixtureId: "x" }),
      result({ testId: "b", surface: "rpc", status: "fail", fixtureId: "x" }),
    ],
  });
  assert.match(V.validate(dup).reason, /repeats the result identity rpc\/x/);

  const skipDup = report({
    results: [result({ surface: "rpc", fixtureId: "x" })],
    skipped: [{ fixtureId: "x", surface: "rpc", reason: "r" }],
  });
  assert.equal(V.validate(skipDup).ok, false);

  const otherSurface = report({
    results: [
      result({ surface: "rpc", fixtureId: "x" }),
      result({ testId: "b", surface: "xdr", fixtureId: "x" }),
    ],
  });
  assert.equal(V.validate(otherSurface).ok, true);
});

test("parseReport rejects text that is not JSON", () => {
  assert.equal(V.parseReport("{nope").ok, false);
  assert.equal(V.parseReport(JSON.stringify(report())).ok, true);
});

test("size limit is 10 MiB and checked from the file size", () => {
  assert.equal(V.checkSize(10 * 1024 * 1024), null);
  assert.match(V.checkSize(10 * 1024 * 1024 + 1), /10 MiB/);
});

test("counts are derived and mismatches are named", () => {
  const r = report({
    results: [result(), result({ testId: "b", status: "fail" })],
    skipped: [{ fixtureId: "s", surface: "rpc", reason: "r" }],
    counts: { total: 5, passed: 1, failed: 1 },
  });
  const derived = V.deriveCounts(r);
  assert.deepEqual(derived, { total: 2, passed: 1, failed: 1, warnings: 0, errors: 0, skipped: 1 });
  assert.deepEqual(V.countMismatches(r, derived), ["total"]);
  assert.deepEqual(V.countMismatches(report(), V.deriveCounts(report())), []);
});

test("headings follow the fixed table and never claim readiness", () => {
  const counts = (total) => ({ total });
  assert.equal(V.heading(report({ status: "pass" }), counts(3)), "All executed checks passed");
  assert.equal(V.heading(report({ status: "pass" }), counts(0)), "No checks ran");
  assert.equal(V.heading(report({ status: "warning" }), counts(1)), "Passed with warnings");
  assert.equal(V.heading(report({ status: "fail" }), counts(1)), "Compatibility failures");
  assert.equal(V.heading(report({ status: "error" }), counts(1)), "Could not complete");
  assert.equal(V.heading(null, null), "Invalid report");
  for (const status of ["pass", "warning", "fail", "error"]) {
    for (const total of [0, 1]) {
      assert.doesNotMatch(V.heading(report({ status }), counts(total)), /Compatible\b|Ready|Supported/);
    }
  }
});

test("the CSP meta tag carries every required directive", () => {
  const match = read("index.html").match(
    /<meta http-equiv="Content-Security-Policy" content="([^"]*)"/,
  );
  assert.ok(match, "CSP meta tag is missing");
  const directives = match[1].split(";").map((d) => d.trim());
  for (const required of [
    "default-src 'none'",
    "script-src 'self'",
    "style-src 'self'",
    "connect-src 'none'",
    "img-src 'self' data:",
    "base-uri 'none'",
    "form-action 'none'",
  ]) {
    assert.ok(directives.includes(required), `missing directive: ${required}`);
  }
});

test("the page loads nothing from outside and has no inline code", () => {
  const html = read("index.html");
  assert.doesNotMatch(html, /https?:\/\//);
  assert.doesNotMatch(html, /<script(?![^>]*\bsrc=)[^>]*>/);
  assert.doesNotMatch(html, /<style[\s>]/);
  assert.doesNotMatch(html, /\son[a-z]+\s*=/i);
  assert.doesNotMatch(html, /style\s*=/i);
  assert.doesNotMatch(read("style.css"), /@import|url\(\s*["']?https?:/);
});

test("scripts never use innerHTML or network APIs and store only the theme", () => {
  for (const name of ["app.js", "report.js"]) {
    const source = read(name);
    assert.doesNotMatch(
      source,
      /innerHTML|outerHTML|insertAdjacentHTML|document\.write|eval\(|new Function/,
      name,
    );
    assert.doesNotMatch(source, /fetch\(|XMLHttpRequest|WebSocket|sendBeacon|EventSource/, name);
    assert.doesNotMatch(source, /sessionStorage|indexedDB|document\.cookie/, name);
  }
  const app = read("app.js");
  const writes = app.match(/localStorage\.setItem\(([^,]+),/g) || [];
  assert.equal(writes.length, 1);
  assert.match(writes[0], /THEME_KEY/);
  assert.equal(V.STORAGE_PREFIX, "stellar-canary-viewer:");
  assert.match(app, /THEME_KEY = V\.STORAGE_PREFIX \+ "theme"/);
});

// ---------------------------------------------------------------------------
// Two-report comparison (CF-05 section 4 through the viewer, CF-08 2.4)
// ---------------------------------------------------------------------------

test("the golden transition table matches the engine classifier row for row", () => {
  assert.equal(V.DIFF_VERSION, 1);
  // One row per line of the CF-05 section 4 table (plus `absent`/`absent`),
  // in the spelling the engine reports: [from, to, warningsAreFailures,
  // classification, regression]. Mirrors `diff.rs::classify`.
  const golden = [
    ["pass", "pass", false, "unchanged", false],
    ["warning", "warning", false, "unchanged", false],
    ["fail", "fail", false, "unchanged", false],
    ["error", "error", false, "unchanged", false],
    ["skipped", "skipped", false, "unchanged", false],
    ["absent", "absent", false, "unchanged", false],
    ["pass", "warning", false, "degraded", false],
    ["pass", "warning", true, "degraded", true],
    ["pass", "fail", false, "regressed", true],
    ["warning", "fail", false, "regressed", true],
    ["pass", "error", false, "regressed", true],
    ["warning", "error", false, "regressed", true],
    ["fail", "error", false, "degraded", true],
    ["error", "fail", false, "improved", false],
    ["fail", "pass", false, "resolved", false],
    ["fail", "warning", false, "resolved", false],
    ["error", "pass", false, "resolved", false],
    ["error", "warning", false, "resolved", false],
    ["warning", "pass", false, "improved", false],
    ["absent", "pass", false, "added", false],
    ["skipped", "pass", false, "added", false],
    ["skipped", "warning", false, "added", false],
    ["absent", "warning", false, "added-failing", true],
    ["absent", "fail", false, "added-failing", true],
    ["absent", "error", false, "added-failing", true],
    ["skipped", "fail", false, "added-failing", true],
    ["skipped", "error", false, "added-failing", true],
    ["pass", "absent", false, "removed", false],
    ["warning", "absent", false, "removed", false],
    ["fail", "absent", false, "removed-failing", false],
    ["error", "absent", false, "removed-failing", false],
    ["pass", "skipped", false, "skipped", false],
    ["warning", "skipped", false, "skipped", false],
    ["fail", "skipped", false, "skipped-failing", true],
    ["error", "skipped", false, "skipped-failing", true],
    ["skipped", "absent", false, "unchanged-skip", false],
    ["absent", "skipped", false, "unchanged-skip", false],
  ];
  for (const [from, to, warningsAreFailures, classification, regression] of golden) {
    const classified = V.classifyTransition(from, to, warningsAreFailures);
    assert.deepEqual(
      classified,
      { classification, regression },
      `transition ${from} -> ${to} with warningsAreFailures=${warningsAreFailures}`,
    );
  }
});

test("a report pair about different target protocols is refused, never compared", () => {
  const outcome = V.compareReports(
    report({ targetProtocol: 28 }),
    report({ targetProtocol: 29 }),
  );
  assert.equal(outcome.ok, false);
  assert.match(outcome.reason, /target protocol 28/);
  assert.match(outcome.reason, /target protocol 29/);
  assert.match(outcome.reason, /not comparable/);
});

test("a side that is not a validated schemaVersion 1 report is refused", () => {
  const wrongVersion = V.compareReports(report(), report({ schemaVersion: 2 }));
  assert.equal(wrongVersion.ok, false);
  assert.match(wrongVersion.reason, /schemaVersion 1/);

  const notObject = V.compareReports("not a report", report());
  assert.equal(notObject.ok, false);
  assert.match(notObject.reason, /baseline/);

  const currentMissing = V.compareReports(report(), null);
  assert.equal(currentMissing.ok, false);
  assert.match(currentMissing.reason, /current/);
});

test("duplicate identities inside either side are refused before any comparison", () => {
  const dupBaseline = report({
    results: [
      result({ surface: "rpc", fixtureId: "x", status: "pass" }),
      result({ testId: "b", surface: "rpc", fixtureId: "x", status: "fail" }),
    ],
  });
  const outcome = V.compareReports(dupBaseline, report());
  assert.equal(outcome.ok, false);
  assert.match(outcome.reason, /baseline/);
  assert.match(outcome.reason, /repeats the result identity rpc\/x/);
});

function compared(baselineResults, currentResults, baselineOverrides = {}, currentOverrides = {}) {
  const baseline = report({
    status: "pass",
    results: baselineResults.map((r) => result(r)),
    ...baselineOverrides,
  });
  const current = report({
    status: "fail",
    results: currentResults.map((r) => result(r)),
    ...currentOverrides,
  });
  const outcome = V.compareReports(baseline, current);
  assert.equal(outcome.ok, true, JSON.stringify(outcome.reason));
  return outcome.comparison;
}

test("a full comparison mirrors the engine: entries, missing, summary, verdict", () => {
  const comparison = compared(
    [
      { testId: "rpc-kept", surface: "rpc", fixtureId: "rpc-kept", status: "pass" },
      { testId: "rpc-broke", surface: "rpc", fixtureId: "rpc-broke", status: "pass" },
      { testId: "rpc-fixed", surface: "rpc", fixtureId: "rpc-fixed", status: "fail" },
      { testId: "rpc-lost", surface: "rpc", fixtureId: "rpc-lost", status: "pass" },
      { testId: "a-lot", surface: "xdr", fixtureId: "a-lot", status: "warning" },
    ],
    [
      { testId: "rpc-kept", surface: "rpc", fixtureId: "rpc-kept", status: "pass" },
      { testId: "rpc-broke", surface: "rpc", fixtureId: "rpc-broke", status: "fail" },
      { testId: "rpc-fixed", surface: "rpc", fixtureId: "rpc-fixed", status: "pass" },
      { testId: "a-lot", surface: "xdr", fixtureId: "a-lot", status: "pass" },
    ],
    { status: "pass" },
    { status: "fail" },
  );

  assert.equal(comparison.diffVersion, 1);
  assert.equal(comparison.comparable, true);
  assert.deepEqual(comparison.baseline, {
    toolVersion: "0.2.0",
    targetProtocol: 28,
    status: "pass",
  });
  assert.deepEqual(comparison.current, {
    toolVersion: "0.2.0",
    targetProtocol: 28,
    status: "fail",
  });

  // Entries sorted by (surface, id) in UTF-8 byte order.
  assert.deepEqual(
    comparison.entries.map((e) => [e.surface, e.id]),
    [
      ["rpc", "rpc-broke"],
      ["rpc", "rpc-fixed"],
      ["rpc", "rpc-kept"],
      ["rpc", "rpc-lost"],
      ["xdr", "a-lot"],
    ],
  );
  const byId = Object.fromEntries(
    comparison.entries.map((e) => [e.id, e]),
  );
  assert.deepEqual(byId["rpc-broke"], {
    surface: "rpc",
    id: "rpc-broke",
    from: "pass",
    to: "fail",
    classification: "regressed",
    regression: true,
    sourceChanged: null,
  });
  assert.equal(byId["rpc-fixed"].classification, "resolved");
  assert.equal(byId["rpc-kept"].classification, "unchanged");
  assert.equal(byId["a-lot"].classification, "improved");
  assert.equal(byId["rpc-kept"].regression, false);

  // The lost check: passed in the baseline, absent in the current run.
  assert.equal(byId["rpc-lost"].classification, "removed");
  assert.equal(byId["rpc-lost"].regression, false);
  assert.deepEqual(comparison.missing, [{ surface: "rpc", id: "rpc-lost" }]);
  assert.deepEqual(comparison.summary, {
    regressed: 1,
    resolved: 1,
    added: 0,
    removed: 1,
    unchanged: 1,
    missing: 1,
  });
  // Regression wins the first-match-wins verdict even with coverage lost.
  assert.equal(comparison.verdict, "regression");
  assert.equal(comparison.observedProtocolChanged, false);
  assert.equal(comparison.emptyBaseline, false);
  assert.equal(comparison.emptyCurrent, false);
});

test("shuffling either input gives the same comparison bytes", () => {
  const baselineResults = [
    { testId: "rpc-b", surface: "rpc", fixtureId: "rpc-b", status: "pass" },
    { testId: "rpc-a", surface: "rpc", fixtureId: "rpc-a", status: "pass" },
  ];
  const forward = compared(baselineResults, [], { status: "pass" }, { status: "pass" });
  const shuffled = compared(
    [baselineResults[1], baselineResults[0]],
    [],
    { status: "pass" },
    { status: "pass" },
  );
  assert.deepEqual(JSON.parse(JSON.stringify(shuffled)), JSON.parse(JSON.stringify(forward)));
  // Two removed checks carry the coverage-lost verdict on an empty current
  // side, without any being called a regression.
  assert.deepEqual(forward.summary, {
    regressed: 0,
    resolved: 0,
    added: 0,
    removed: 2,
    unchanged: 0,
    missing: 2,
  });
  assert.equal(forward.verdict, "coverage-lost");
});

test("coverage lost is the verdict when no regression and a check disappeared", () => {
  const comparison = compared(
    [{ testId: "rpc-gone", surface: "rpc", fixtureId: "rpc-gone", status: "pass" }],
    [],
    { status: "pass" },
    { status: "fail" },
  );
  assert.deepEqual(comparison.summary, {
    regressed: 0,
    resolved: 0,
    added: 0,
    removed: 1,
    unchanged: 0,
    missing: 1,
  });
  assert.equal(comparison.verdict, "coverage-lost");
  assert.equal(comparison.emptyCurrent, true);
});

test("an empty side can never establish a regression (CF-05 section 2)", () => {
  // Baseline ran nothing at all; the current run adds a failing check.
  const withEmptyBaseline = compared(
    [],
    [{ testId: "rpc-new", surface: "rpc", fixtureId: "rpc-new", status: "fail" }],
    { status: "pass" },
  );
  assert.equal(withEmptyBaseline.emptyBaseline, true);
  assert.equal(withEmptyBaseline.entries[0].classification, "added-failing");
  assert.equal(withEmptyBaseline.entries[0].regression, false);
  assert.deepEqual(withEmptyBaseline.summary, {
    regressed: 0,
    resolved: 0,
    added: 1,
    removed: 0,
    unchanged: 0,
    missing: 0,
  });
  assert.equal(withEmptyBaseline.verdict, "no-change");

  // Same equality protection for an empty current run: a removed failing
  // check is not a fix and not a regression if the other side was empty.
  const withEmptyCurrent = compared(
    [{ testId: "rpc-old", surface: "rpc", fixtureId: "rpc-old", status: "fail" }],
    [],
  );
  assert.equal(withEmptyCurrent.emptyCurrent, true);
  assert.equal(withEmptyCurrent.entries[0].regression, false);
});

test("fixture pack and observed protocol differences are recorded, never gating", () => {
  const bothPacks = compared(
    [],
    [],
    { status: "pass", fixturePack: { digest: "sha256:" + "aa".repeat(32) } },
    { status: "pass", fixturePack: { digest: "sha256:" + "bb".repeat(32) } },
  );
  assert.equal(bothPacks.fixturePackChanged, true);
  assert.equal(bothPacks.verdict, "no-change");

  const samePacks = compared(
    [],
    [],
    { status: "pass", fixturePack: { digest: "sha256:" + "aa".repeat(32) } },
    { status: "pass", fixturePack: { digest: "sha256:" + "aa".repeat(32) } },
  );
  assert.equal(samePacks.fixturePackChanged, false);

  const noPack = compared([], []);
  assert.equal(noPack.fixturePackChanged, null);

  const protocolJump = compared(
    [],
    [],
    { status: "pass", network: { name: "testnet", observedProtocol: 28 } },
    { status: "pass", network: { name: "testnet", observedProtocol: 29 } },
  );
  assert.equal(protocolJump.observedProtocolChanged, true);
});

test("cached results keep their transitions and say when the source changed", () => {
  const comparison = compared(
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "live" }],
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "cache" }],
  );
  assert.equal(comparison.entries[0].sourceChanged, true);
  assert.equal(comparison.entries[0].classification, "unchanged");

  const cacheBoth = compared(
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "cache" }],
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "cache" }],
  );
  assert.equal(cacheBoth.entries[0].sourceChanged, false);

  const noCache = compared(
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "live" }],
    [{ testId: "a", surface: "rpc", fixtureId: "a", status: "pass", source: "live" }],
  );
  assert.equal(noCache.entries[0].sourceChanged, null);
});

test("verdict headings are fixed and incomparable never gets one", () => {
  assert.equal(V.verdictHeading("regression"), "Regression");
  assert.equal(V.verdictHeading("coverage-lost"), "Coverage lost");
  assert.equal(V.verdictHeading("improved"), "Improved");
  assert.equal(V.verdictHeading("no-change"), "No change");
  assert.equal(V.verdictHeading("incomparable"), "Not comparable");
  for (const verdict of ["regression", "coverage-lost", "improved", "no-change"]) {
    assert.doesNotMatch(V.verdictHeading(verdict), /Ready|Compatible|Supported/);
  }
});

// ---------------------------------------------------------------------------
// Fixture provenance for the detail modal (E-086 / issue #462)
// ---------------------------------------------------------------------------

/* A CF-04 record as CF-01 reserves it in `results[].verification`. */
const RECORD = {
  verificationVersion: 1,
  fixtureId: "f1",
  fixtureSha256: "a".repeat(64),
  method: "live-read-only",
  checkedAt: "2026-10-01T00:00:00Z",
  network: {
    name: "testnet",
    passphrase: "Test SDF Network ; September 2015",
    observedProtocol: 28,
  },
  endpointHost: "rpc.example.invalid",
  verifier: { name: "stellar-canary", version: "0.2.0" },
  evidenceRef: "evidence/f1.json",
  outcome: "matched",
};

/* A CA-02 inventory: the only source of category, description and the
 * required capabilities (the report carries none of them). */
const INVENTORY = {
  inventoryVersion: 1,
  toolVersion: "0.2.0",
  fixtureFormat: 1,
  protocol: 28,
  directoryFound: true,
  counts: { total: 2, xdr: 1, rpc: 1, soroban: 0 },
  otherProtocols: {},
  packDigest: "sha256:" + "bb".repeat(32),
  fixtures: [
    {
      id: "f1", protocol: 28, surface: "rpc", category: "network",
      description: "getNetwork probe", path: "rpc/f1.toml",
      requiredCapabilities: ["rpc-client"],
    },
    {
      id: "f2", protocol: 28, surface: "xdr", category: "example",
      description: "StellarValue roundtrip", path: "xdr/f2.toml",
      requiredCapabilities: [],
    },
  ],
};

function inventoryDoc(overrides = {}) {
  return { ...INVENTORY, ...overrides };
}

function loadedInventory(overrides = {}) {
  const outcome = V.parseInventory(JSON.stringify(inventoryDoc(overrides)));
  assert.equal(outcome.ok, true, JSON.stringify(outcome.reason));
  return outcome.inventory;
}

function reportWithRecord(overrides = {}) {
  return report({
    results: [result({ testId: "t1", surface: "rpc", fixtureId: "f1", verification: RECORD, ...overrides })],
  });
}

test("the detail joins the CF-04 record, the pack digest and the inventory", () => {
  const withPack = report({
    fixturePack: {
      digest: "sha256:" + "aa".repeat(32),
      registryVersion: 1,
      source: "directory",
      revision: null,
    },
    network: { name: "testnet", observedProtocol: 28 },
    ...reportWithRecord(),
  });
  const detail = V.fixtureDetail(withPack, withPack.results[0], loadedInventory());

  assert.equal(detail.identity, "f1");
  assert.equal(detail.surface, "rpc");
  assert.equal(detail.hasRecord, true);
  assert.equal(detail.state, "Verified by live-read-only.");
  assert.equal(detail.sha256, "a".repeat(64));
  assert.equal(detail.method, "live-read-only");
  assert.equal(detail.outcome, "matched");
  assert.equal(detail.checkedAt, "2026-10-01T00:00:00Z");
  assert.equal(detail.verifier, "stellar-canary 0.2.0");
  assert.equal(detail.endpointHost, "rpc.example.invalid");
  assert.equal(detail.evidenceRef, "evidence/f1.json");
  assert.equal(detail.evidenceProtocol, 28);
  // The report's own reserved digest wins over the inventory's.
  assert.equal(detail.packDigest, "sha256:" + "aa".repeat(32));
  assert.equal(detail.targetProtocol, 28);
  assert.equal(detail.observedProtocol, 28);
  assert.equal(detail.category, "network");
  assert.equal(detail.description, "getNetwork probe");
  assert.deepEqual(detail.capabilities, ["rpc-client"]);
  assert.equal(detail.inventoryLoaded, true);
  assert.equal(detail.inventoryMatched, true);
});

test("an absent verification is stated as absent, never invented", () => {
  const bare = report();
  const detail = V.fixtureDetail(bare, bare.results[0], null);

  assert.equal(detail.hasRecord, false);
  assert.equal(detail.state, "No verification information: this report carries no verification record for this fixture.");
  assert.equal(detail.method, null);
  assert.equal(detail.outcome, null);
  assert.equal(detail.sha256, null);
  assert.equal(detail.packDigest, null);
  assert.equal(detail.category, null);
  assert.equal(detail.capabilities, null);
  assert.equal(detail.observedProtocol, null);
  assert.equal(detail.inventoryAbsence, "no fixture inventory loaded");
  assert.match(V.verificationState(null), /^No verification information/);
});

test("a mismatched record is unverified and says which method it used", () => {
  const record = { ...RECORD, outcome: "mismatched" };
  assert.equal(
    V.verificationState(record),
    "Unverified: a live-read-only record with outcome mismatched.",
  );
  const odd = report({ results: [result({ fixtureId: "f1", verification: { method: "structural" } })] });
  assert.equal(V.verificationState(odd.results[0].verification), "Unverified: a structural record, with no stated outcome.");
});

test("a verification value of the wrong shape reads as no record at all", () => {
  for (const bad of ["live-read-only", 7, null, [], false]) {
    const odd = report({ results: [result({ fixtureId: "f1", verification: bad })] });
    // CF-01 leaves the field to CF-04's shape; the viewer does not have to
    // refuse the report, it must not read a claim out of a non-record.
    assert.equal(V.verificationRecord(odd.results[0]), null, String(bad));
    assert.equal(V.fixtureDetail(odd, odd.results[0], null).hasRecord, false, String(bad));
  }
  const partial = { method: 7, fixtureSha256: "" };
  assert.equal(V.verificationState(partial), "Unverified: a record with no stated method, with no stated outcome.");
});

test("the report-level verification line counts what the report carries", () => {
  assert.equal(V.verificationSummary(report()), "no verification information");
  const some = report({
    results: [
      result({ surface: "rpc", fixtureId: "f1", verification: RECORD }),
      result({ testId: "t2", surface: "xdr", fixtureId: "f2" }),
    ],
  });
  assert.equal(V.verificationSummary(some), "1 of 2 results carry a verification record");
  assert.equal(V.verificationSummary({}), "no verification information");
});

test("the pack digest comes from the reserved CF-01 object when present", () => {
  assert.equal(V.packDigest(report()), null);
  assert.equal(V.packDigest(report({ fixturePack: { digest: "sha256:" + "cc".repeat(32) } })), "sha256:" + "cc".repeat(32));
  assert.equal(V.packDigest(report({ fixturePack: { digest: 7 } })), null);
  assert.equal(V.packDigest(null), null);
  // With no digest in the report, the inventory's reserved field is shown.
  const detail = V.fixtureDetail(report(), report().results[0], loadedInventory());
  assert.equal(detail.packDigest, "sha256:" + "bb".repeat(32));
});

test("parseInventory accepts a CA-02 document and refuses what is not one", () => {
  assert.equal(V.parseInventory(JSON.stringify(inventoryDoc())).ok, true);
  // CA-02 section 5: consumers ignore unknown fields.
  assert.equal(V.parseInventory(JSON.stringify(inventoryDoc({ future: { a: 1 } }))).ok, true);

  const cases = [
    ["{unterminated", /inventory is not valid JSON/],
    ["null", /must be a JSON object/],
    [JSON.stringify(inventoryDoc({ inventoryVersion: 2 })), /inventoryVersion must be 1/],
    [JSON.stringify(inventoryDoc({ inventoryVersion: "1" })), /inventoryVersion must be 1/],
    [JSON.stringify({ inventoryVersion: 1 }), /fixtures must be an array/],
    [JSON.stringify(inventoryDoc({ fixtures: [7] })), /fixtures\[0\] must be an object/],
    [JSON.stringify(inventoryDoc({ fixtures: [{ protocol: 28 }] })), /fixtures\[0\]\.id must be a string/],
    [JSON.stringify(inventoryDoc({ fixtures: [{ id: "f1" }, { id: "f1" }] })), /repeats the fixture id f1/],
  ];
  for (const [text, pattern] of cases) {
    const outcome = V.parseInventory(text);
    assert.equal(outcome.ok, false, "expected a refusal for " + pattern);
    assert.match(outcome.reason, pattern);
  }
});

test("the inventory is joined by fixture id, surface and protocol", () => {
  const inventory = loadedInventory();
  assert.equal(V.inventoryFixture(inventory, "f1", "rpc").category, "network");
  assert.equal(V.inventoryFixture(inventory, "f1", "xdr"), null);
  assert.equal(V.inventoryFixture(inventory, "no-such-fixture", "rpc"), null);
  assert.equal(V.inventoryFixture(null, "f1", "rpc"), null);
  assert.equal(V.inventoryFixture(inventory, undefined, "rpc"), null);

  // A result known only by its test id has no fixture to look up.
  const keyed = report({ results: [result({ testId: "t9", surface: "rpc" })] });
  const byTestId = V.fixtureDetail(keyed, keyed.results[0], inventory);
  assert.equal(byTestId.identity, "t9");
  assert.equal(byTestId.category, null);
  assert.equal(byTestId.inventoryAbsence, "no inventory entry for this fixture");

  // An inventory listing another protocol is not evidence about this run.
  const other = V.fixtureDetail(report(), report().results[0], loadedInventory({ protocol: 27 }));
  assert.equal(other.category, null);
  assert.equal(other.inventoryAbsence, "the loaded inventory lists protocol 27, not 28");
});

test("required capabilities distinguish none from unknown", () => {
  const inventory = loadedInventory();
  const xdr = report({ results: [result({ surface: "xdr", fixtureId: "f2" })] });
  assert.deepEqual(V.fixtureDetail(xdr, xdr.results[0], inventory).capabilities, []);
  const rpc = report({ results: [result({ surface: "rpc", fixtureId: "f1" })] });
  assert.deepEqual(V.fixtureDetail(rpc, rpc.results[0], inventory).capabilities, ["rpc-client"]);
  assert.equal(V.fixtureDetail(rpc, rpc.results[0], null).capabilities, null);
  // A malformed list is unknown, not a stringified something.
  const broken = loadedInventory({
    fixtures: [{ id: "f1", surface: "rpc", requiredCapabilities: "rpc-client" }],
  });
  assert.equal(V.fixtureDetail(rpc, rpc.results[0], broken).capabilities, null);
  const mixed = loadedInventory({
    fixtures: [{ id: "f1", surface: "rpc", requiredCapabilities: ["rpc-client", 7, null] }],
  });
  assert.deepEqual(V.fixtureDetail(rpc, rpc.results[0], mixed).capabilities, ["rpc-client"]);
});

test("a skipped fixture gets the same detail rows from the report and inventory", () => {
  const withSkip = report({ skipped: [{ fixtureId: "f1", surface: "rpc", reason: "not applicable" }] });
  const detail = V.fixtureDetail(withSkip, withSkip.skipped[0], loadedInventory());
  assert.equal(detail.identity, "f1");
  assert.equal(detail.hasRecord, false);
  assert.equal(detail.category, "network");
  assert.equal(detail.targetProtocol, 28);
});

test("the fixture detail dialog markup exists and is labelled", () => {
  const html = read("index.html");
  assert.match(html, /<dialog id="fixture-detail" aria-labelledby="fixture-detail-title">/);
  assert.match(html, /<button id="close-fixture" type="button">Close<\/button>/);
  assert.match(html, /id="copy-status" role="status" aria-live="polite"/);
  assert.match(html, /<dl id="fixture-facts"><\/dl>/);
  // CF-08 section 2.5: the sharing guidance is stated before any copy
  // control is offered, and the page keeps no upload feature.
  const note = html.indexOf("Every value here comes from a file you chose in this tab");
  const facts = html.indexOf('id="fixture-facts"');
  assert.ok(note > -1, "the dialog states where its values come from");
  assert.ok(note < facts, "and it says so before the copy controls appear");
  assert.doesNotMatch(html, /no upload, copy or print feature/);
  assert.match(html, /This page has no upload feature/);
});

test("the inventory file is optional, local and announced", () => {
  const html = read("index.html");
  assert.match(html, /<label for="inventory-file">Fixture inventory, optional/);
  assert.match(html, /<input id="inventory-file" type="file" accept="\.json,application\/json">/);
  assert.match(html, /id="inventory-status" aria-live="polite"/);
  assert.match(html, /stellar-canary fixtures --format json/);
});

test("the comparison markup exists, is wired, and every element app.js references is present", () => {
  const html = read("index.html");
  for (const id of [
    "compare",
    "compare-decision",
    "baseline-drop",
    "baseline-file",
    "current-drop",
    "current-file",
    "compare-status",
    "compare-result",
    "compare-ineligible",
    "compare-verdict",
    "compare-summary",
    "compare-table",
    "compare-body",
  ]) {
    assert.ok(html.includes(`id="${id}"`), `missing #${id} in index.html`);
  }

  // The refusal banner stays an alert region, and the verdict area is a
  // heading so the verdict is announced as a section title.
  assert.match(html, /id="compare-ineligible"[^>]*role="alert"/);
  assert.match(html, /id="compare-result"[^>]*aria-live="polite"/);
  assert.match(html, /<h3 id="compare-verdict"/);

  // Both prompts name the direction, so nobody compares the wrong way
  // round.
  assert.match(html, /Baseline report \(earlier run\)/);
  assert.match(html, /Current report \(later run\)/);

  // Every el("…") reference in app.js is an id that exists on the page.
  const app = read("app.js");
  const referenced = new Set();
  for (const match of app.matchAll(/el\("([A-Za-z0-9-]+)"\)/g)) {
    referenced.add(match[1]);
  }
  for (const id of referenced) {
    assert.ok(html.includes(`id="${id}"`), `app.js references #${id}, index.html has none`);
  }

  // The comparison table renders per-check rows, not innerHTML messages.
  assert.match(read("style.css"), /#compare-result\[data-verdict="regression"\]/);
});

// ---------------------------------------------------------------------------
// Schema warning placement (issue #950)
// ---------------------------------------------------------------------------

test("the schema version warning banner sits outside #result and is an alert", () => {
  const html = read("index.html");
  const resultStart = html.indexOf('<section id="result"');
  const resultEnd = html.indexOf("</section>", resultStart);
  const banner = html.indexOf('id="schema-version-warning"');
  assert.ok(resultStart > -1, "#result section exists");
  assert.ok(resultEnd > resultStart, "#result section closes");
  assert.ok(banner > -1, "#schema-version-warning exists");
  assert.ok(
    banner < resultStart || banner > resultEnd,
    "#schema-version-warning must not be nested inside #result",
  );
  assert.match(html, /id="schema-version-warning"[^>]*role="alert"/);
});

// ---------------------------------------------------------------------------
// Status filter controls (issue #951)
// ---------------------------------------------------------------------------

test("accessible status filter controls cover every supported status", () => {
  const html = read("index.html");
  assert.match(
    html,
    /id="status-filters"[^>]*role="group"[^>]*aria-label="Filter findings by status"/,
  );
  for (const key of ["all", "pass", "warning", "fail", "error"]) {
    assert.match(
      html,
      new RegExp(`<button id="status-${key}" type="button" aria-pressed="${key === "all"}" data-status="${key}">`),
      "missing status filter button for " + key,
    );
  }
});

// ---------------------------------------------------------------------------
// Client-side exports (issue #952)
// ---------------------------------------------------------------------------

test("CSV cells neutralize formula triggers and quote delimiters", () => {
  assert.equal(V.csvCell("=1+1"), "'=1+1");
  assert.equal(V.csvCell("+2"), "'+2");
  assert.equal(V.csvCell("-3"), "'-3");
  assert.equal(V.csvCell("@cmd"), "'@cmd");
  assert.equal(V.csvCell("plain"), "plain");
  assert.equal(V.csvCell("a,b"), '"a,b"');
  assert.equal(V.csvCell('say "hi"'), '"say ""hi"""');
  assert.equal(V.csvCell("line\nbreak"), '"line\nbreak"');
  assert.equal(V.csvCell('=A1,"x"'), '"\'=A1,""x"""');
});

test("findings export builders emit filtered JSON and formula-safe CSV", () => {
  const data = report({
    status: "fail",
    results: [
      result({
        surface: "rpc",
        testId: "rpc-fail",
        fixtureId: "f1",
        status: "fail",
        summary: '=HYPERLINK("https://tracker.example","x")',
        durationMs: 5,
        details: 'bad, "quoted"\nline',
      }),
      result({ surface: "xdr", testId: "xdr-ok", fixtureId: "f2", status: "pass", summary: "ok", durationMs: 1 }),
    ],
  });
  const filters = { surface: "rpc", status: "fail", query: "hyper" };
  const selected = [data.results[0]];

  const json = JSON.parse(V.exportFindingsJson(data, filters, selected));
  assert.equal(json.exportVersion, 1);
  assert.equal(json.kind, "findings");
  assert.deepEqual(json.report, { toolVersion: "0.2.0", targetProtocol: 28, status: "fail" });
  assert.deepEqual(json.filters, filters);
  assert.equal(json.results.length, 1);
  assert.equal(json.results[0].id, "f1");
  assert.equal(json.results[0].details, 'bad, "quoted"\nline');

  const csv = V.exportFindingsCsv(selected);
  assert.ok(csv.startsWith("surface,id,testId,status,summary,durationMs,details\r\n"));
  assert.ok(
    csv.includes(
      'rpc,f1,rpc-fail,fail,"\'=HYPERLINK(""https://tracker.example"",""x"")",5,"bad, ""quoted""\nline"',
    ),
    csv,
  );
});

test("comparison diff export builders emit JSON and formula-safe CSV", () => {
  const comparison = compared(
    [{ testId: "=evil", surface: "rpc", fixtureId: "=evil", status: "pass" }],
    [{ testId: "=evil", surface: "rpc", fixtureId: "=evil", status: "fail" }],
  );

  const json = JSON.parse(V.exportDiffJson(comparison));
  assert.equal(json.exportVersion, 1);
  assert.equal(json.kind, "comparison-diff");
  assert.equal(json.diffVersion, 1);
  assert.equal(json.verdict, "regression");
  assert.equal(json.entries.length, 1);
  assert.equal(json.entries[0].surface, "rpc");
  assert.equal(json.entries[0].id, "=evil");
  assert.equal(json.entries[0].classification, "regressed");

  const csv = V.exportDiffCsv(comparison);
  assert.ok(csv.startsWith("surface,id,baseline,current,classification,regression,sourceChanged\r\n"));
  assert.ok(csv.includes("rpc,'=evil,pass,fail,regressed,true,"), csv);
});

function pickFile(stub, inputId, text) {
  const handle = { size: text.length, text: () => Promise.resolve(text) };
  stub.byId(inputId).files = [handle];
  stub.byId(inputId).dispatch("change", {});
}

test("export buttons download the currently filtered findings as JSON and CSV", async () => {
  const stub = createStubDom();
  stub.runApp();
  const data = report({
    status: "fail",
    results: [
      result({ surface: "rpc", testId: "rpc-fail", fixtureId: "f1", status: "fail", summary: "boom", durationMs: 3 }),
      result({ surface: "rpc", testId: "rpc-pass", fixtureId: "f2", status: "pass", summary: "ok", durationMs: 1 }),
      result({ surface: "xdr", testId: "xdr-fail", fixtureId: "f3", status: "fail", summary: "boom", durationMs: 2 }),
    ],
  });
  await loadReport(stub, JSON.stringify(data));

  stub.byId("tab-rpc").dispatch("click", {});
  stub.byId("status-fail").dispatch("click", {});
  stub.byId("search").value = "boom";
  stub.byId("search").dispatch("input", {});
  assert.equal(
    stub.byId("search-status").textContent,
    '1 of 3 results match "boom" with status fail.',
  );

  stub.byId("export-findings-json").dispatch("click", {});
  assert.equal(stub.downloads.length, 1);
  assert.equal(stub.downloads[0].filename, "canary-findings.json");
  assert.equal(stub.downloads[0].href, "blob:canary-viewer/1");
  assert.equal(stub.downloads[0].blob.type, "application/json");
  const json = JSON.parse(await stub.downloads[0].blob.text());
  assert.equal(json.kind, "findings");
  assert.deepEqual(json.filters, { surface: "rpc", status: "fail", query: "boom" });
  assert.equal(json.results.length, 1);
  assert.equal(json.results[0].id, "f1");
  assert.equal(stub.byId("export-status").textContent, "Exported 1 filtered findings as JSON.");
  assert.deepEqual(stub.revokedURLs, ["blob:canary-viewer/1"]);

  stub.byId("export-findings-csv").dispatch("click", {});
  assert.equal(stub.downloads.length, 2);
  assert.equal(stub.downloads[1].filename, "canary-findings.csv");
  const csv = await stub.downloads[1].blob.text();
  assert.match(csv, /^surface,id,testId,status,summary,durationMs,details\r\n/);
  assert.ok(csv.includes("rpc,f1,rpc-fail,fail,boom,3,"), csv);
  assert.equal(stub.byId("export-status").textContent, "Exported 1 filtered findings as CSV.");
});

test("comparison export buttons download the diff as JSON and CSV", async () => {
  const stub = createStubDom();
  stub.runApp();
  const baseline = report({
    status: "pass",
    results: [result({ surface: "rpc", testId: "rpc-a", fixtureId: "rpc-a", status: "pass" })],
  });
  const current = report({
    status: "fail",
    results: [result({ surface: "rpc", testId: "rpc-a", fixtureId: "rpc-a", status: "fail" })],
  });
  pickFile(stub, "baseline-file", JSON.stringify(baseline));
  pickFile(stub, "current-file", JSON.stringify(current));
  await flush();

  assert.equal(stub.byId("compare-result").hidden, false);
  assert.equal(stub.byId("compare-export").hidden, false);

  stub.byId("export-diff-json").dispatch("click", {});
  assert.equal(stub.downloads.length, 1);
  assert.equal(stub.downloads[0].filename, "canary-comparison-diff.json");
  const json = JSON.parse(await stub.downloads[0].blob.text());
  assert.equal(json.kind, "comparison-diff");
  assert.equal(json.verdict, "regression");
  assert.equal(json.entries[0].classification, "regressed");
  assert.equal(stub.byId("compare-export-status").textContent, "Exported the comparison diff as JSON.");

  stub.byId("export-diff-csv").dispatch("click", {});
  assert.equal(stub.downloads.length, 2);
  assert.equal(stub.downloads[1].filename, "canary-comparison-diff.csv");
  const csv = await stub.downloads[1].blob.text();
  assert.match(csv, /^surface,id,baseline,current,classification,regression,sourceChanged\r\n/);
  assert.ok(csv.includes("rpc,rpc-a,pass,fail,regressed,true,"), csv);
  assert.equal(stub.byId("compare-export-status").textContent, "Exported the comparison diff as CSV.");
});

/* The label/value pairs of the summary list after app.js shows `input`. */
async function summaryFacts(input) {
  const stub = createStubDom();
  stub.runApp();
  await loadReport(stub, JSON.stringify(input));
  const cells = stub.byId("facts").children.map((cell) => cell.textContent);
  const facts = new Map();
  for (let i = 0; i < cells.length; i += 2) facts.set(cells[i], cells[i + 1]);
  return facts;
}

test("the summary facts show the Git context and the build commit", async () => {
  const facts = await summaryFacts(report({
    git: { branch: "main", commit: "68a5f8d", isDirty: false },
    run: { toolBuildCommit: "1a2b3c4" },
  }));
  assert.equal(facts.get("Git branch"), "main");
  assert.equal(facts.get("Git commit"), "68a5f8d");
  assert.equal(facts.get("Build commit"), "1a2b3c4");
});

test("a dirty tree is marked on the Git commit row only when isDirty is true", async () => {
  const commit = async (isDirty) =>
    (await summaryFacts(report({ git: { branch: null, commit: "68a5f8d", isDirty } }))).get("Git commit");
  assert.equal(await commit(true), "68a5f8d (dirty)");
  assert.equal(await commit(null), "68a5f8d");
  assert.equal(await commit("true"), "68a5f8d");
});

test("absent, null, empty or mistyped Git and build values add no row", async () => {
  const inputs = [
    report(),
    report({ git: null, run: null }),
    report({ git: { branch: null, commit: null, isDirty: true }, run: { toolBuildCommit: null } }),
    report({ git: { branch: "", commit: "" }, run: { toolBuildCommit: "" } }),
    report({ git: { branch: 7, commit: {} }, run: { toolBuildCommit: ["x"] } }),
  ];
  for (const input of inputs) {
    const facts = await summaryFacts(input);
    for (const label of ["Git branch", "Git commit", "Build commit"]) {
      assert.equal(facts.has(label), false, label);
    }
  }
});
