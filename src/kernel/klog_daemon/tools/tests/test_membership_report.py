import copy
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest

SPEC = importlib.util.spec_from_file_location("validation", Path(__file__).resolve().parents[1] / "run_validation.py")
validation = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(validation)


class MembershipReportTests(unittest.TestCase):
    def fixture(self):
        samples = [{"node": n, "rss_bytes": 1024, "allocated_bytes": 4096} for n in range(1, 6)]
        report = {"schema_version": 1, "status": "passed", "scope": "membership-transitions",
                  "seconds": 0, "elapsed_seconds": 120, "cycles": 4, "matrix_counts": [1, 1, 1, 1],
                  "acknowledged_rows": 176, "reopened_nodes": 5, "released_nodes": 5,
                  "baseline": samples, "final": samples}
        events = [{"phase": "cycle-passed", "value": {"kind": name, "snapshot_restored": True,
                   "verified_rows": 32, "joint_version": 7, "final_version": 9}} for name in
                  ("shrink-retain-leader", "shrink-remove-leader", "replace-retain-leader", "replace-remove-leader")]
        return report, events

    def verdict(self, report, events, soak=False):
        with tempfile.TemporaryDirectory() as root:
            root = Path(root)
            (root / "membership-report.json").write_text(json.dumps(report))
            (root / "membership-events.jsonl").write_text("".join(json.dumps(e) + "\n" for e in events))
            return validation.membership_verdict(root, soak)[0]

    def test_complete_matrix_and_manual_duration_have_distinct_acceptance(self):
        report, events = self.fixture()
        self.assertEqual(self.verdict(report, events), "passed")
        self.assertEqual(self.verdict(report, events, True), "failed")
        report.update(seconds=300, elapsed_seconds=301)
        self.assertEqual(self.verdict(report, events, True), "passed")
        self.assertEqual(self.verdict(report, events), "failed")
        for elapsed in [299, float("nan"), float("inf"), -1]:
            report["elapsed_seconds"] = elapsed
            self.assertEqual(self.verdict(report, events, True), "failed")

    def test_missing_combinations_history_release_and_resources_fail(self):
        base, events = self.fixture()
        for field, value in [("status", "running"), ("scope", "expansion"),
                             ("matrix_counts", [2, 1, 1, 0]), ("matrix_counts", [True, 1, 1, 1]),
                             ("cycles", 5), ("acknowledged_rows", 175), ("reopened_nodes", 4),
                             ("released_nodes", 4), ("baseline", []), ("final", base["final"][:-1])]:
            with self.subTest(field=field, value=value):
                report = copy.deepcopy(base)
                report[field] = value
                self.assertEqual(self.verdict(report, events), "failed")
        for field, value in [("node", 2), ("rss_bytes", 768 * 1024**2 + 1), ("allocated_bytes", 1024**3 + 1)]:
            report = copy.deepcopy(base)
            report["final"][0][field] = value
            self.assertEqual(self.verdict(report, events), "failed")

    def test_phase_evidence_must_match_summary(self):
        report, base = self.fixture()
        for events in [[], base[:-1], [base[0]] * 4]:
            self.assertEqual(self.verdict(report, events), "failed")
        for field, value in [("snapshot_restored", False), ("verified_rows", 0), ("final_version", 7), ("kind", "unknown")]:
            events = copy.deepcopy(base)
            events[0]["value"][field] = value
            self.assertEqual(self.verdict(report, events), "failed")
        with tempfile.TemporaryDirectory() as root:
            self.assertEqual(validation.membership_verdict(Path(root), False)[0], "failed")

    def test_long_membership_scenario_is_explicit_and_ignored_by_default(self):
        scenarios = validation.load_catalog(validation.MODULE / "validation.toml")
        scenario = next(s for s in scenarios if s["id"] == "local-membership-soak")
        self.assertTrue(scenario["manual"])
        self.assertTrue(scenario["run_ignored"])
        self.assertTrue(scenario["membership_report"])
        self.assertEqual(scenario["suite"], "soak")
        self.assertEqual(scenario["target"], "membership_pressure")
