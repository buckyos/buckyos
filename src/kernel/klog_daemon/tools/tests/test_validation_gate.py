import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from types import SimpleNamespace
from unittest.mock import patch

SPEC = importlib.util.spec_from_file_location("validation_gate", Path(__file__).resolve().parents[1] / "run_validation.py")
validation = importlib.util.module_from_spec(SPEC)
SPEC.loader.exec_module(validation)


class CatalogGateTests(unittest.TestCase):
    def setUp(self):
        self.scenarios = [
            {"id": "unit", "kind": "rust", "suite": "unit", "target": "shared", "case": "unit::*"},
            {"id": "vm", "kind": "rust", "suite": "vm", "target": "shared", "case": "remote", "manual": True, "run_ignored": True},
        ]
        self.discovered = {"shared": {"names": ["unit::one", "remote", "alias"], "ignored": ["remote"]}}
        self.excluded = [{"target": "shared", "name": "alias", "reason": "Same implementation",
                          "covered_by": {"target": "shared", "name": "unit::one"}}]

    def audit(self):
        return validation.audit_inventory(self.scenarios, self.excluded, self.discovered)

    def test_all_tests_have_a_mapping_or_reviewable_exclusion(self):
        result = self.audit()
        self.assertEqual(result["status"], "passed")
        self.assertEqual(result["counts"], {"targets": 1, "tests": 3, "mapped": 2, "excluded": 1})
        self.assertEqual(next(c for c in result["cases"] if c["name"] == "remote")["scenarios"], ["vm"])

    def test_new_case_inside_registered_target_cannot_disappear(self):
        self.discovered["shared"]["names"].append("new::unlisted")
        result = self.audit()
        self.assertEqual(result["status"], "failed")
        self.assertIn("unmapped test: shared::new::unlisted", result["errors"])

    def test_new_case_in_default_target_is_automatically_mapped(self):
        self.discovered["shared"]["names"].append("unit::new")
        self.assertEqual(self.audit()["counts"]["mapped"], 3)
        self.assertEqual(self.audit()["status"], "passed")

    def test_stale_selectors_and_target_mismatch_fail(self):
        for change in [lambda: self.scenarios[0].update(case="missing*"),
                       lambda: self.scenarios[0].update(target="missing"),
                       lambda: self.discovered.update(extra={"names": ["new"], "ignored": []}),
                       lambda: self.scenarios[0].update(exclude_cases=["missing*"])]:
            with self.subTest(change=change):
                self.setUp()
                change()
                self.assertEqual(self.audit()["status"], "failed")

    def test_exclusion_must_be_current_unique_explained_and_unmapped(self):
        for change in [lambda: self.excluded[0].update(reason="  "),
                       lambda: self.excluded[0].pop("reason"),
                       lambda: self.excluded[0].update(name="stale"),
                       lambda: self.excluded.append(dict(self.excluded[0])),
                       lambda: self.excluded[0].update(name="unit::one"),
                       lambda: self.excluded[0].update(covered_by={"target": "shared", "name": "alias"})]:
            with self.subTest(change=change):
                self.setUp()
                change()
                self.assertEqual(self.audit()["status"], "failed")

    def test_scoped_exclusion_needs_another_mapping_or_reason(self):
        self.scenarios[0]["exclude_cases"] = ["unit::one"]
        self.assertIn("unmapped test: shared::unit::one", self.audit()["errors"])

    def test_ignored_requires_execution_opt_in(self):
        del self.scenarios[1]["run_ignored"]
        self.assertTrue(any("ignored test" in e for e in self.audit()["errors"]))
        self.setUp()
        self.discovered["shared"]["ignored"].append("unit::one")
        self.assertEqual(self.audit()["status"], "failed")

    def test_manual_alias_is_allowed_but_ci_never_selects_it(self):
        self.scenarios.append({**self.scenarios[0], "id": "storage-alias", "suite": "storage", "manual": True})
        self.assertEqual(self.audit()["status"], "passed")
        self.assertEqual([s["id"] for s in validation.select_scenarios(self.scenarios, "ci", None)], ["unit"])

    def test_real_ci_selection_includes_models_python_and_history(self):
        catalog = validation.load_catalog(validation.MODULE / "validation.toml")
        selected = validation.select_scenarios(catalog, "ci", None)
        ids = {s["id"] for s in selected}
        self.assertTrue({"unit-runner", "unit-state-model", "unit-history-checker", "cluster-business-history", "cluster-retention-recovery", "cluster-membership-transitions"} <= ids)
        self.assertTrue(all(s["suite"] in {"unit", "cluster"} and not s.get("manual") and not s.get("run_ignored") for s in selected))
        self.assertEqual(validation.select_scenarios(catalog, "ci", ["vm-soak"])[0]["id"], "vm-soak")

    def test_duplicate_listing_and_unlisted_ignored_case_fail(self):
        self.discovered["shared"]["names"].append("unit::one")
        self.assertEqual(self.audit()["status"], "failed")
        self.setUp()
        self.discovered["shared"]["ignored"].append("missing")
        self.assertEqual(self.audit()["status"], "failed")


class ReportingGateTests(unittest.TestCase):
    def test_python_discovery_import_failure_cannot_be_counted_as_a_test(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            (root / "tools/tests").mkdir(parents=True)
            (root / "tools/tests/test_broken.py").write_text("raise RuntimeError('broken import')")
            with patch.object(validation, "MODULE", root):
                result = validation.discover_python(dict(validation.os.environ), root)
            self.assertEqual(result["status"], "failed")
            self.assertEqual(result["count"], 0)

    def test_doctests_preserve_workspace_gate_without_inventing_test_counts(self):
        result = {"exit_code": 0, "termination": None}
        self.assertEqual(validation.doctest_verdict(result, "test result: ok. 0 passed; 0 failed; 0 ignored;"), "passed")
        for text in ["", "test result: ok. 0 passed; 0 failed; 1 ignored;", "test result: FAILED. 0 passed; 1 failed; 0 ignored;"]:
            self.assertEqual(validation.doctest_verdict(result, text), "failed")

    def test_python_execution_count_must_match_discovery(self):
        result = {"exit_code": 0, "termination": None}
        self.assertEqual(validation.python_verdict(result, "Ran 2 tests in 0s\nOK\n", 3)[0], "failed")
        self.assertEqual(validation.python_verdict(result, "Ran 2 tests in 0s\nOK\n", 2)[0], "passed")

    def test_failure_and_not_run_remain_nonzero_with_public_reports(self):
        for status, code in [("passed", 0), ("failed", 1), ("not_run", 2), ("running", 1)]:
            with self.subTest(status=status), tempfile.TemporaryDirectory() as tmp:
                root = Path(tmp)
                report = {"schema_version": 1, "status": "running", "source": {"commit": "abcdef", "dirty_paths": "secret-path"},
                          "selected_scenarios": ["unit"], "unselected_scenarios": ["vm"], "scope": "local only",
                          "phases": [{"name": "build", "status": "passed", "command": ["private-argument"]}],
                          "cases": [{"scenario": "unit", "name": "one", "status": status, "reason": "synthetic-secret"}]}
                self.assertEqual(validation.finish(report, root / "result.json"), code)
                public = (root / "ci/result.json").read_text()
                summary = (root / "ci/summary.md").read_text()
                for secret in ["synthetic-secret", "private-argument", "secret-path"]:
                    self.assertNotIn(secret, public + summary)
                self.assertEqual(json.loads(public)["status"], "failed" if status == "running" else status)
                self.assertEqual(set(p.name for p in (root / "ci").iterdir()), {"result.json", "summary.md"})

    def test_build_failure_still_runs_python_and_publishes_a_failed_report(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            args = SimpleNamespace(list=False, scenario=None, suite="ci", output=root / "run", online=False,
                                   build_timeout=10, timeout=10, case=None, keep_passed=False)
            scenarios = [{"id": "unit-rust", "kind": "rust", "suite": "unit", "target": "fixture", "assertions": "fixture"},
                         {"id": "unit-python", "kind": "python", "suite": "unit", "assertions": "fixture"}]
            def execute(command, cwd, env, output, *extra):
                if command[0] == "cargo":
                    output.write_text("build failed")
                    return {"exit_code": 1, "termination": None}
                self.assertIn("unittest", command)
                output.write_text("Ran 2 tests in 0s\nOK\n")
                return {"exit_code": 0, "termination": None}
            with patch.object(validation, "load_catalog", return_value=scenarios), patch.object(validation, "source_identity", return_value={}), patch.object(validation, "execution_identity", return_value={}), patch.object(validation, "discover_python", return_value={"status": "passed", "count": 2, "names": ["one", "two"]}), patch.object(validation, "execute", side_effect=execute):
                self.assertEqual(validation.run(args), 1)
            public = json.loads((args.output / "ci/result.json").read_text())
            self.assertEqual(public["status"], "failed")
            self.assertEqual(public["counts"], {"passed": 1, "failed": 0, "not_run": 1})
            self.assertEqual(public["python_inventory"]["count"], 2)

    def test_inventory_failure_blocks_otherwise_passing_cases(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            report = {"status": "running", "phases": [{"name": "inventory", "status": "failed"}],
                      "cases": [{"scenario": "unit", "name": "one", "status": "passed"}]}
            self.assertEqual(validation.finish(report, root / "result.json"), 1)

    def test_workflow_uses_runner_once_and_only_uploads_public_directory(self):
        workflow = (validation.REPO / ".github/workflows/dev-tests.yml").read_text()
        self.assertIn("cargo test --workspace --exclude klog --exclude klog_daemon", workflow)
        self.assertEqual(workflow.count("run_validation.py --suite ci --online"), 1)
        gate = workflow.split("- name: Klog local validation gate", 1)[1].split("- name: Check the generated AI Workspace package", 1)[0]
        self.assertIn("if: ${{ !cancelled() }}", gate)
        self.assertEqual(gate.count("if: ${{ always() }}"), 2)
        self.assertIn("path: src/target/klog-validation/ci/ci/", gate)
        self.assertIn("if-no-files-found: error", gate)
        self.assertIn("github.run_attempt", gate)
        self.assertNotIn("continue-on-error", gate)


if __name__ == "__main__":
    unittest.main()
