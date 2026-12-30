import importlib.util
import json
from pathlib import Path
import sys
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch

TOOLS = Path(__file__).resolve().parents[1]
sys.path.insert(0, str(TOOLS))
try:
    SPEC = importlib.util.spec_from_file_location("seed_regression", TOOLS / "run_seed_regression.py")
    seeds = importlib.util.module_from_spec(SPEC)
    SPEC.loader.exec_module(seeds)
finally:
    sys.path.pop(0)


class SeedRegressionTests(unittest.TestCase):
    def test_seed_bounds_duplicates_overflow_and_replay(self):
        self.assertEqual(seeds.seeds_for(None, 42, 3), [42, 43, 44])
        self.assertEqual(seeds.seeds_for([0, 2**64-1], None, 3), [0, 2**64-1])
        for explicit, base, count in [([], None, 3), ([1, 1], None, 3), ([-1], None, 3), ([1], 2, 3), (None, 2**64-1, 2), (list(range(17)), None, 3)]:
            with self.subTest(explicit=explicit, base=base), self.assertRaises(ValueError):
                seeds.seeds_for(explicit, base, count)

    def report(self):
        return {"schema_version": 1, "status": "passed", "selected_scenarios": seeds.SEEDED,
                "cases": [{"scenario": s, "status": "passed"} for s in seeds.SEEDED],
                "phases": [{"name": p, "status": "passed"} for p in ["build", "inventory"]],
                "counts": {"passed": 3, "failed": 0, "not_run": 0}}

    def test_zero_cases_wrong_scope_and_nonzero_exit_cannot_pass(self):
        execution = {"exit_code": 0, "termination": None}
        self.assertEqual(seeds.child_verdict(execution, self.report(), seeds.SEEDED), "passed")
        for mutation in [{"cases": []}, {"counts": {"passed": 4, "failed": 0, "not_run": 0}}, {"selected_scenarios": ["vm-soak"]}, {"phases": []}, {"status": "running"}, {"cases": [1]}, {"phases": [None]}, {"cases": "wrong"}, {"phases": [{"name": "build", "status": "failed"}, {"name": "build", "status": "passed"}, {"name": "inventory", "status": "passed"}]}, {"phases": [{"name": "build", "status": "passed"}, {"name": "inventory", "status": "passed"}, {"name": "other", "status": "running"}]}]:
            with self.subTest(mutation=mutation):
                self.assertEqual(seeds.child_verdict(execution, {**self.report(), **mutation}, seeds.SEEDED), "failed")
        for changed in [{"exit_code": 1}, {"termination": "timeout"}, {"exit_code": 2}]:
            self.assertEqual(seeds.child_verdict({**execution, **changed}, self.report(), seeds.SEEDED), "failed")

    def test_not_run_is_distinct_from_passed_and_failure(self):
        report = self.report()
        report.update(status="not_run", counts={"passed": 2, "failed": 0, "not_run": 1})
        report["cases"][0]["status"] = "not_run"
        self.assertEqual(seeds.child_verdict({"exit_code": 2, "termination": None}, report, seeds.SEEDED), "not_run")

    def test_receipts_must_prove_requested_seed_and_all_backends(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            paths = [root / "cases" / name / "seed-receipt.json" for name in ["model", "history"]]
            model = {"kind": "model", "status": "passed", "seeds": [42], "backends": 4, "actions": [320]}
            history = {"kind": "history", "status": "passed", "seed": 42, "schedule": [{"node": 1, "delay_ms": 0, "operation": "ReadMeta"}]*5}
            for path, value in zip(paths, [model, history]):
                path.parent.mkdir(parents=True)
                path.write_text(json.dumps(value))
            self.assertEqual(len(seeds.seed_evidence(root, 42)), 2)
            for value in [{**model, "seeds": [1]}, {**model, "backends": 3}, {**model, "actions": []}, {**model, "actions": [True]}, {**model, "status": "running"}]:
                paths[0].write_text(json.dumps(value))
                with self.assertRaises(ValueError):
                    seeds.seed_evidence(root, 42)
            paths[0].write_text(json.dumps(model))
            paths[1].write_text(json.dumps({**history, "seed": 1}))
            with self.assertRaises(ValueError):
                seeds.seed_evidence(root, 42)
            paths[1].write_text(json.dumps({**history, "schedule": "wrong"}))
            with self.assertRaises(ValueError):
                seeds.seed_evidence(root, 42)
            paths[1].write_text(json.dumps({**history, "schedule": [{}]*5}))
            with self.assertRaises(ValueError):
                seeds.seed_evidence(root, 42)
            paths[1].unlink()
            with self.assertRaises(ValueError):
                seeds.seed_evidence(root, 42)

    def test_failure_cannot_be_overwritten_by_later_success_and_logs_are_private(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report = {"schema_version": 1, "seeds": [1, 2], "scope": "local", "runs": [
                {"id": "seed-1", "seed": 1, "status": "failed", "reason": "private token", "command": ["secret"]},
                {"id": "seed-2", "seed": 2, "status": "passed"}]}
            self.assertEqual(seeds.finish(report, root), 1)
            self.assertNotIn("secret", (root / "ci/result.json").read_text())
            self.assertNotIn("private token", (root / "ci/result.json").read_text())
            report["runs"][0]["status"] = "not_run"
            self.assertEqual(seeds.finish(report, root), 2)
            report["runs"][0]["status"] = "running"
            self.assertEqual(seeds.finish(report, root), 1)

    def test_wrapper_sets_each_seed_and_preserves_both_failed_runs(self):
        with tempfile.TemporaryDirectory() as tmp:
            args = SimpleNamespace(seeds=[7, 9], base_seed=None, seed_count=3, output=Path(tmp) / "batch", skip_cross=True, budget_seconds=30, timeout=10, online=False)
            seen = []
            def execute(command, cwd, env, output, *extra, **kw):
                seen.append(env["KLOG_TEST_SEED"])
                self.assertNotIn("KLOG_MODEL_REPLAY", env)
                child = Path(command[command.index("--output")+1])
                child.mkdir()
                output.write_text("failed child")
                (child / "result.json").write_text(json.dumps(self.report()))
                return {"exit_code": 1, "termination": None}
            with patch.object(seeds, "source_identity", return_value={}), patch.object(seeds, "execute", side_effect=execute), patch.dict(seeds.os.environ, {"KLOG_MODEL_REPLAY": "old-trace"}):
                self.assertEqual(seeds.run(args), 1)
            self.assertEqual(seen, ["7", "9"])
            self.assertTrue((args.output / "seed-7.log").exists())
            self.assertTrue((args.output / "seed-9.log").exists())


if __name__ == "__main__":
    unittest.main()
