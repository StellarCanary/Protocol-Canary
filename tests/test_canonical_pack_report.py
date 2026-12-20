"""Regression tests for exact canonical-pack result verification."""

from __future__ import annotations

import io
import json
import re
import sys
import tempfile
import unittest
from contextlib import redirect_stderr
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(ROOT / "scripts"))

import canonical_pack_report as report_guard

P30_IDS = (
    "p30-xdr-cap0084-muxed-contract-address-roundtrip",
    "p30-xdr-cap0088-stellar-value-empty-tx-set-ms-roundtrip",
    "p30-xdr-cap0088-stellar-value-signed-ms-roundtrip",
)
P30_RPC_IDS = (
    "p30-rpc-fee-stats-shape",
    "p30-rpc-get-ledgers-bounded-page",
    "p30-rpc-get-transactions-bounded-page",
    "p30-rpc-health-shape",
    "p30-rpc-network",
    "p30-rpc-version-info-protocol-30",
    "p30-soroban-native-asset-name",
    "p30-soroban-sim-error-missing-contract",
    "p30-soroban-sim-error-unknown-function",
)


def skip_surface(fixture_id: str) -> str:
    """The disabled surface a skipped Protocol 30 fixture belongs to."""
    return "soroban" if fixture_id.startswith("p30-soroban-") else "rpc"


def p30_report() -> dict:
    return {
        "targetProtocol": 30,
        "status": "pass",
        "counts": {"total": 3, "passed": 3, "failed": 0, "errors": 0, "skipped": len(P30_RPC_IDS)},
        "results": [
            {
                "fixtureId": fixture_id,
                "protocol": 30,
                "surface": "xdr",
                "status": "pass",
                "source": "live",
            }
            for fixture_id in P30_IDS
        ],
        "skipped": [
            {
                "fixtureId": fixture_id,
                "surface": skip_surface(fixture_id),
                "code": "SURFACE_DISABLED",
                "reason": f"{skip_surface(fixture_id)} checks are disabled in configuration",
            }
            for fixture_id in P30_RPC_IDS
        ],
    }


class CanonicalPackReportTests(unittest.TestCase):
    def assert_p30_valid(self, report: dict) -> None:
        report_guard.validate_report(
            report,
            protocol=30,
            minimum_xdr=3,
            expected_xdr_ids=P30_IDS,
            expected_skipped_ids=P30_RPC_IDS,
        )

    def test_all_expected_protocol30_xdr_fixtures_pass_and_rpc_is_skipped(self) -> None:
        self.assert_p30_valid(p30_report())

    def test_missing_expected_protocol30_fixture_fails(self) -> None:
        report = p30_report()
        report["results"].pop()
        report["counts"].update(total=2, passed=2)
        with self.assertRaisesRegex(report_guard.ReportValidationError, "missing=.*stellar-value-signed-ms"):
            self.assert_p30_valid(report)

    def test_skipped_expected_protocol30_fixture_fails(self) -> None:
        report = p30_report()
        missing = report["results"].pop()
        report["counts"].update(total=2, passed=2, skipped=len(P30_RPC_IDS) + 1)
        report["skipped"].append(
            {
                "fixtureId": missing["fixtureId"],
                "surface": "xdr",
                "code": "SURFACE_DISABLED",
                "reason": "fixture skipped",
            }
        )
        with self.assertRaisesRegex(report_guard.ReportValidationError, "missing=.*stellar-value-signed-ms"):
            self.assert_p30_valid(report)

    def test_failed_expected_protocol30_fixture_fails(self) -> None:
        report = p30_report()
        report["status"] = "fail"
        report["counts"].update(passed=2, failed=1)
        report["results"][0]["status"] = "fail"
        with self.assertRaisesRegex(report_guard.ReportValidationError, "status is 'fail'"):
            self.assert_p30_valid(report)

    def test_rpc_fixture_in_results_fails_even_if_it_is_also_skipped(self) -> None:
        report = p30_report()
        report["counts"].update(total=4, passed=4, skipped=len(P30_RPC_IDS))
        report["results"].append(
            {
                "fixtureId": P30_RPC_IDS[-1],
                "protocol": 30,
                "surface": "rpc",
                "status": "pass",
                "source": "live",
            }
        )
        with self.assertRaisesRegex(report_guard.ReportValidationError, "only XDR may run"):
            self.assert_p30_valid(report)

    def test_legacy_protocol28_minimum_check_still_accepts_xdr_results(self) -> None:
        report = {
            "targetProtocol": 28,
            "status": "pass",
            "counts": {"total": 3, "passed": 3, "failed": 0, "errors": 0, "skipped": 0},
            "results": [
                {
                    "fixtureId": f"p28-xdr-{index}",
                    "protocol": 28,
                    "surface": "xdr",
                    "status": "pass",
                    "source": "live",
                }
                for index in range(3)
            ],
            "skipped": [],
        }
        counts = report_guard.validate_report(report, protocol=28, minimum_xdr=3)
        self.assertEqual(counts["total"], 3)

    def test_non_string_expected_skip_reason_is_a_controlled_cli_error(self) -> None:
        report = p30_report()
        report["skipped"][0]["reason"] = 42
        stderr = io.StringIO()

        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory) / "report.json"
            path.write_text(json.dumps(report), encoding="utf-8")
            with redirect_stderr(stderr):
                status = report_guard.main(
                    [
                        str(path),
                        "--protocol",
                        "30",
                        "--minimum-xdr",
                        "3",
                        "--expected-skipped-ids",
                        ",".join(P30_RPC_IDS),
                    ]
                )

        self.assertEqual(status, 1)
        self.assertIn(
            "canonical pack report invalid: skipped[0].reason must be a string",
            stderr.getvalue(),
        )
        self.assertNotIn("Traceback", stderr.getvalue())


CI_WORKFLOW = ROOT / ".github" / "workflows" / "ci.yml"


def ci_p30_matrix_entry() -> dict[str, str]:
    """Return the scalar keys of the Protocol 30 canonical-pack matrix entry."""
    text = CI_WORKFLOW.read_text(encoding="utf-8")
    entries = re.split(r"^          - pack: ", text, flags=re.MULTILINE)[1:]
    matches = [entry for entry in entries if re.search(r"^            protocol: 30$", entry, re.MULTILINE)]
    if len(matches) != 1:
        raise AssertionError(f"expected exactly one Protocol 30 canonical-pack matrix entry, found {len(matches)}")
    values: dict[str, str] = {}
    for key, value in re.findall(r"^            (\w+): (.*)$", matches[0], re.MULTILINE):
        values[key] = value.strip()
    return values


class CiAllowlistTests(unittest.TestCase):
    """Keep the workflow's exact Protocol 30 allowlist internally consistent.

    The allowlist must be reconciled by hand with the Fixtures repository's
    reviewed `protocol-30/xdr` inventory: list an ID only after its fixture PR
    has merged there. These checks catch the drift that can be detected
    offline, so a bad edit fails here rather than in the canonical-pack lane.
    """

    def setUp(self) -> None:
        self.entry = ci_p30_matrix_entry()
        self.ids = [item for item in self.entry["expected_xdr_ids"].split(",") if item]

    def test_ids_are_unique_and_well_formed(self) -> None:
        self.assertEqual(len(self.ids), len(set(self.ids)), "duplicate fixture ID in expected_xdr_ids")
        for fixture_id in self.ids:
            self.assertRegex(fixture_id, r"^p30-xdr-[a-z0-9-]+$")
            self.assertEqual(fixture_id, fixture_id.strip())

    def test_min_xdr_equals_the_number_of_expected_ids(self) -> None:
        self.assertEqual(int(self.entry["min_xdr"]), len(self.ids))

    def test_rpc_identity_fixture_stays_skipped_and_out_of_the_xdr_set(self) -> None:
        skipped = [item for item in self.entry["expected_skipped_id"].split(",") if item]
        self.assertEqual(tuple(skipped), P30_RPC_IDS)
        for fixture_id in skipped:
            self.assertNotIn(fixture_id, self.ids)

    def test_workflow_ids_are_accepted_exactly_by_the_guard(self) -> None:
        report = p30_report()
        report["results"] = [
            {"fixtureId": fixture_id, "protocol": 30, "surface": "xdr", "status": "pass", "source": "live"}
            for fixture_id in self.ids
        ]
        report["skipped"] = [
            {"fixtureId": fixture_id, "surface": skip_surface(fixture_id), "code": "SURFACE_DISABLED", "reason": f"{skip_surface(fixture_id)} checks are disabled in configuration"}
            for fixture_id in self.entry["expected_skipped_id"].split(",") if fixture_id
        ]
        report["counts"].update(total=len(self.ids), passed=len(self.ids), skipped=len(report["skipped"]))
        kwargs = dict(
            protocol=30,
            minimum_xdr=int(self.entry["min_xdr"]),
            expected_xdr_ids=tuple(self.ids),
            expected_skipped_ids=tuple(self.entry["expected_skipped_id"].split(",")),
        )
        report_guard.validate_report(report, **kwargs)

        extra = json.loads(json.dumps(report))
        extra["results"].append(
            {"fixtureId": "p30-xdr-unlisted-extra", "protocol": 30, "surface": "xdr", "status": "pass", "source": "live"}
        )
        extra["counts"].update(total=len(self.ids) + 1, passed=len(self.ids) + 1)
        with self.assertRaisesRegex(report_guard.ReportValidationError, "extra=.*p30-xdr-unlisted-extra"):
            report_guard.validate_report(extra, **kwargs)

        short = json.loads(json.dumps(report))
        dropped = short["results"].pop()
        short["counts"].update(total=len(self.ids) - 1, passed=len(self.ids) - 1)
        with self.assertRaisesRegex(report_guard.ReportValidationError, "missing=.*" + re.escape(dropped["fixtureId"])):
            report_guard.validate_report(short, **kwargs)


if __name__ == "__main__":
    unittest.main()
