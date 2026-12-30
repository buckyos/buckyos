import argparse
import fnmatch
import hashlib
import json
import math
import os
from pathlib import Path
import re
import shutil
import signal
import socket
import subprocess
import sys
import time
import tomllib
import uuid

MODULE = Path(__file__).resolve().parents[1]
REPO = MODULE.parents[2]
NOT_RUN = "KLOG_TEST_NOT_RUN:"
MAX_LOG_BYTES = 64 * 1024 * 1024


def write_json(path, value):
    pending = path.with_suffix(path.suffix + ".pending")
    pending.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")
    pending.replace(path)


def load_catalog(path):
    catalog = tomllib.loads(path.read_text())
    if catalog.get("schema_version") != 1:
        raise ValueError("Unsupported scenario catalog version")
    scenarios = catalog["scenario"]
    ids = [s["id"] for s in scenarios]
    if len(ids) != len(set(ids)):
        raise ValueError("Duplicate scenario IDs")
    for item in scenarios:
        if item["kind"] not in {"rust", "python", "bench", "resource", "planned"}:
            raise ValueError(f"Unknown scenario kind: {item}")
        if not item.get("assertions") or not re.fullmatch(r"[a-z0-9_-]+", item["id"]):
            raise ValueError(f"Invalid scenario definition: {item}")
    return scenarios


def load_exclusions(path):
    return tomllib.loads(path.read_text()).get("excluded_test", [])


def scenario_names(scenario, names):
    return [name for name in names if fnmatch.fnmatchcase(name, scenario.get("case", "*"))
            and not any(fnmatch.fnmatchcase(name, pattern) for pattern in scenario.get("exclude_cases", []))]


def select_scenarios(scenarios, suite, requested):
    return [s for s in scenarios if
            (requested and s["id"] in requested) or
            (not requested and s["kind"] != "planned" and
             ((suite == "all" and not s.get("manual", False)) or
              (suite == "ci" and s["suite"] in {"unit", "cluster"} and not s.get("manual", False)) or
              s["suite"] == suite))]


def audit_inventory(scenarios, exclusions, discovered):
    errors, cases = [], []
    rust = [s for s in scenarios if s["kind"] == "rust"]
    targets = {s["target"] for s in rust}
    if set(discovered) != targets:
        errors.append(f"target mismatch: unlisted={sorted(set(discovered)-targets)}, missing={sorted(targets-set(discovered))}")
    excluded = {}
    for item in exclusions:
        key = (item.get("target"), item.get("name"))
        if key in excluded or not isinstance(item.get("reason"), str) or not item["reason"].strip():
            errors.append(f"duplicate exclusion or missing reason: {key}")
        excluded[key] = item
        if key[0] not in discovered or key[1] not in discovered.get(key[0], {}).get("names", []):
            errors.append(f"stale exclusion: {key}")
    mapped = {}
    for scenario in rust:
        listing = discovered.get(scenario["target"], {"names": [], "ignored": []})
        names = scenario_names(scenario, listing["names"])
        if not names:
            errors.append(f"empty scenario selector: {scenario['id']}")
        for pattern in scenario.get("exclude_cases", []):
            if not any(fnmatch.fnmatchcase(n, scenario.get("case", "*")) and fnmatch.fnmatchcase(n, pattern) for n in listing["names"]):
                errors.append(f"stale scenario exclusion: {scenario['id']}: {pattern}")
        for name in names:
            key = (scenario["target"], name)
            mapped.setdefault(key, []).append(scenario["id"])
            if name in listing["ignored"] and not scenario.get("run_ignored", False):
                errors.append(f"ignored test has no execution opt-in: {scenario['id']}: {name}")
    for target, listing in sorted(discovered.items()):
        if len(set(listing["names"])) != len(listing["names"]) or not set(listing["ignored"]).issubset(listing["names"]):
            errors.append(f"invalid test listing: {target}")
        for name in sorted(listing["names"]):
            key = (target, name)
            owners, exclusion = mapped.get(key, []), excluded.get(key)
            if not owners and exclusion is None:
                errors.append(f"unmapped test: {target}::{name}")
            if owners and exclusion is not None:
                errors.append(f"mapped test also excluded: {target}::{name}")
            case = {"target": target, "name": name, "ignored": name in listing["ignored"], "scenarios": owners}
            if exclusion is not None:
                case["exclusion"] = exclusion
                alias = exclusion.get("covered_by")
                if alias is not None and (not isinstance(alias, dict) or not mapped.get((alias.get("target"), alias.get("name")))):
                    errors.append(f"exclusion alias has no mapped test: {target}::{name}")
            cases.append(case)
    return {"schema_version": 1, "status": "failed" if errors else "passed", "errors": errors,
            "counts": {"targets": len(discovered), "tests": len(cases),
                       "mapped": sum(bool(c["scenarios"]) for c in cases),
                       "excluded": sum("exclusion" in c for c in cases)}, "cases": cases}


def discover_python(env, output):
    script = """import json, sys, unittest
loader = unittest.TestLoader()
suite = loader.discover(sys.argv[1], pattern='test_*.py')
def names(node):
    if isinstance(node, unittest.TestSuite):
        return [name for child in node for name in names(child)]
    return [node.id()]
if loader.errors:
    raise RuntimeError('Python discovery failed')
print(json.dumps(names(suite)))
"""
    path = output / "list-python.json"
    execution = execute([sys.executable, "-c", script, str(MODULE / "tools/tests")], REPO / "src", env, path, 30)
    try:
        names = json.loads(path.read_text())
        if execution["exit_code"] or execution["termination"] or not isinstance(names, list) or not names or any(not isinstance(n, str) for n in names) or len(names) != len(set(names)):
            raise ValueError("invalid or empty Python discovery")
        return {"status": "passed", "count": len(names), "names": names}
    except (OSError, ValueError, TypeError):
        return {"status": "failed", "count": 0, "names": []}


def discover_inventory(tests, scenarios, exclusions, env, output):
    discovered, failures = {}, []
    for target, binary in sorted(tests.items()):
        listing = {}
        for kind, flags in [("names", []), ("ignored", ["--ignored"])]:
            path = output / f"list-{target}-{kind}.log"
            execution = execute([binary, "--list", "--format", "terse", *flags], REPO / "src", env, path, 20)
            names = re.findall(r"^(.+): test$", path.read_text(errors="replace"), re.MULTILINE)
            if execution["exit_code"] or execution["termination"] or (kind == "names" and not names):
                failures.append(f"discovery failed: {target}/{kind}")
            listing[kind] = names
        discovered[target] = listing
    inventory = audit_inventory(scenarios, exclusions, discovered)
    inventory["errors"].extend(failures)
    if failures:
        inventory["status"] = "failed"
    write_json(output / "inventory.json", inventory)
    return discovered, inventory


def kill_group(process):
    try:
        os.killpg(process.pid, signal.SIGKILL)
    except ProcessLookupError:
        pass


def execute(command, cwd, env, output, timeout, stderr=None, limit=MAX_LOG_BYTES, graceful=False):
    started = time.monotonic()
    result = {"command": [str(v) for v in command], "exit_code": None, "termination": None}
    with output.open("wb") as log:
        errors = stderr.open("wb") if stderr else None
        try:
            process = subprocess.Popen(command, cwd=cwd, env=env, stdout=log,
                                       stderr=errors or subprocess.STDOUT, start_new_session=True)
        except OSError as error:
            if errors:
                errors.close()
            return {**result, "termination": f"spawn_error: {error}", "elapsed_seconds": 0}
        try:
            while process.poll() is None:
                if time.monotonic() - started > timeout:
                    result["termination"] = "timeout"
                    break
                if output.stat().st_size > limit or (stderr and stderr.stat().st_size > limit):
                    result["termination"] = "log_limit"
                    break
                try:
                    process.wait(timeout=0.1)
                except subprocess.TimeoutExpired:
                    pass
        finally:
            if graceful and process.poll() is None:
                try:
                    os.killpg(process.pid, signal.SIGINT)
                    process.wait(timeout=10)
                except (ProcessLookupError, subprocess.TimeoutExpired):
                    pass
            kill_group(process)
            process.wait()
            if errors:
                errors.close()
        result["exit_code"] = process.returncode
    if output.stat().st_size > limit or (stderr and stderr.stat().st_size > limit):
        result["termination"] = result["termination"] or "log_limit"
    result["elapsed_seconds"] = round(time.monotonic() - started, 3)
    return result


def rust_verdict(result, text):
    if result["termination"]:
        return "failed", result["termination"]
    if NOT_RUN in text:
        reason = next(line for line in text.splitlines() if NOT_RUN in line)
        if "KLOG_VM_RESULT:" in reason:
            try:
                detail = json.loads(reason.split("KLOG_VM_RESULT:", 1)[1])
                if isinstance(detail.get("error"), str) and NOT_RUN in detail["error"]:
                    reason = detail["error"]
            except (ValueError, AttributeError):
                pass
        return "not_run", reason[:1000]
    summaries = re.findall(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored;", text)
    if not summaries:
        return "failed", "test harness result missing"
    state, passed, failed, ignored = summaries[-1]
    if int(ignored) or (int(passed) == 0 and int(failed) == 0):
        return "not_run", "selected case was ignored or executed zero tests"
    if result["exit_code"] != 0 or state != "ok" or int(failed):
        for line in reversed(text.splitlines()):
            if "KLOG_VM_RESULT:" not in line:
                continue
            try:
                detail = json.loads(line.split("KLOG_VM_RESULT:", 1)[1])
                if isinstance(detail.get("error"), str) and detail["error"]:
                    return "failed", detail["error"][:1000]
            except (ValueError, AttributeError):
                pass
        return "failed", "test assertion or process failure"
    if int(passed) != 1:
        return "failed", "expected exactly one selected Rust test"
    return "passed", "one selected test executed successfully"


def python_verdict(result, text, expected_count=None):
    if result["termination"] or result["exit_code"] != 0:
        return "failed", result["termination"] or "Python tests failed"
    counts = re.findall(r"Ran (\d+) tests?", text)
    if not counts or int(counts[-1]) == 0 or re.search(r"skipped=\d+", text):
        return "not_run", "Python suite did not execute all tests"
    if expected_count is not None and int(counts[-1]) != expected_count:
        return "failed", "Python execution count differs from discovered inventory"
    if not re.search(r"^OK$", text, re.MULTILINE):
        return "failed", "Python test result missing"
    return "passed", f"{counts[-1]} Python tests executed successfully"


def doctest_verdict(result, text):
    summaries = re.findall(r"test result: (\w+)\. (\d+) passed; (\d+) failed; (\d+) ignored;", text)
    if result["exit_code"] != 0 or result["termination"] or not summaries:
        return "failed"
    if any(state != "ok" or int(failed) or int(ignored) for state, _, failed, ignored in summaries):
        return "failed"
    return "passed"


def bench_verdict(report, scenario):
    try:
        if report["schema_version"] != 1:
            raise ValueError("unknown benchmark report version")
        total, success, failed = (report[k] for k in ["total_requests", "success_requests", "failed_requests"])
        if total <= 0 or success <= 0 or total != success + failed:
            raise ValueError("invalid or empty request counts")
        if report["failed_latency"]["count"] != failed:
            raise ValueError("failed-request latency coverage mismatch")
        if not report["latency_scope"].startswith("all completed attempts"):
            raise ValueError("latency coverage is not explicit")
        for key in ["latency_avg_ms", "latency_p50_ms", "latency_p95_ms", "latency_p99_ms", "latency_max_ms"]:
            if not math.isfinite(report[key]) or report[key] < 0:
                raise ValueError(f"invalid {key}")
        if report["append_sample_duplicate_id_count"] != 0:
            raise ValueError("duplicate ID in checked append samples")
        if not 0 < report["append_sample_count"] <= report["append_observed"] <= success:
            raise ValueError("invalid append sample coverage")
        if report["append_max_observed_id"] <= 0:
            raise ValueError("maximum successful append ID missing")
        if sum(report["error_code_counts"].values()) != failed:
            raise ValueError("error count coverage mismatch")
        if report["append_sample_truncated"] != (report["append_observed"] > report["append_sample_count"]):
            raise ValueError("sample coverage mismatch")
        expected = set(report["node_rpc_ports"])
        if len(expected) != scenario["nodes"]:
            raise ValueError("configured node count mismatch")
        fault = report["fault"]
        if scenario.get("fault", False):
            if not fault["enabled"] or not fault["injected"] or fault["error"]:
                raise ValueError("required fault was not injected successfully")
            if fault["first_success_recovery_ms"] is None or fault["new_leader_node_id"] is None:
                raise ValueError("post-fault write recovery was not observed")
            if fault["old_leader_node_id"] == fault["new_leader_node_id"]:
                raise ValueError("leader did not change")
            expected.remove(str(fault["old_leader_node_id"]))
            unexpected = set(report["error_code_counts"]) - set(scenario["allowed_errors"])
            if unexpected:
                raise ValueError(f"unexpected failure codes: {sorted(unexpected)}")
        elif failed or fault["enabled"]:
            raise ValueError("no-fault smoke requires zero failed requests and no injection")
        values = report["node_max_log_ids"]
        if (not expected or not expected.issubset(values) or len({values[n] for n in expected}) != 1
                or any(values[n] < report["append_max_observed_id"] for n in expected)):
            raise ValueError("required live nodes did not report converged local maximum IDs")
    except (KeyError, TypeError, ValueError) as error:
        return "failed", f"benchmark criterion: {error}"
    return "passed", "smoke criteria passed; sampled IDs/local maxima do not prove full-history correctness"



def resource_verdict(report, scenario):
    try:
        if report["schema_version"] != 1 or report["kind"] != "resource_baseline" or report["status"] != "passed":
            raise ValueError("resource report is incomplete or failed")
        config = report["config"]
        if report["verified_logs"] != scenario["entries"] or config["entries"] != scenario["entries"]:
            raise ValueError("log restore verification count mismatch")
        if report["verified_meta"] != config["meta_entries"] or report["restored_next_log_id"] != config["entries"] + 1:
            raise ValueError("restored metadata or next ID mismatch")
        if report["snapshot_bytes"] <= 0 or report["process_vm_hwm_bytes"] <= 0:
            raise ValueError("snapshot or process memory observation missing")
        budget = report["snapshot_budget"]
        for side in ["source", "target"]:
            if not 0 < budget[f"{side}_peak_reserved_bytes"] <= budget["limits"]["max_temporary_bytes"]:
                raise ValueError("snapshot temporary reservation exceeded budget or was not observed")
            if budget[f"{side}_remaining_bytes"] != 0:
                raise ValueError("snapshot temporary reservation leaked after restore")
        for phase in ["seed", "query_page", "query_sparse", "query_source_sparse", "query_level_sparse", "snapshot_build", "snapshot_restore", "verify_restore"]:
            resource = report["resources"][phase]
            if resource["samples"] <= 0 or resource["sample_errors"] or resource["rss_peak_bytes"] <= 0:
                raise ValueError(f"missing or failed resource samples: {phase}")
        for phase in ["query_page", "query_sparse", "query_source_sparse", "query_level_sparse"]:
            query = report[phase]
            if query["latency"]["count"] != config["iterations"] or len(query["observations"]) != config["iterations"]:
                raise ValueError("query iterations were not completed")
            for observation in query["observations"]:
                usage = observation["usage"]
                if usage["scanned_rows"] > report["query_limits"]["max_scan_rows"] or usage["scanned_bytes"] > report["query_limits"]["max_scan_bytes"]:
                    raise ValueError("query work accounting exceeded budget")
                if phase == "query_page" and (observation["error"] or observation["rows"] <= 0):
                    raise ValueError("normal query page failed")
                if phase != "query_page" and config["entries"] > report["query_limits"]["max_scan_rows"] and not observation["error"]:
                    raise ValueError("sparse query did not encounter its budget")
    except (KeyError, TypeError, ValueError) as error:
        return "failed", f"resource criterion: {error}"
    return "passed", "state-store resource baseline and restore checks passed; sampled peaks are lower bounds"


def cleanup_verdict(state, require_gc):
    try:
        paths = list(state.rglob("cleanup-report.json"))
        if len(paths) != 1 or paths[0].stat().st_size > 16 * 1024 * 1024:
            raise ValueError("requires one bounded cleanup report")
        report = json.loads(paths[0].read_text())
        config = report["config"]
        if report["schema_version"] != 1 or report["status"] != "passed":
            raise ValueError("cleanup report is incomplete")
        if config["require_gc"] is not require_gc:
            raise ValueError("cleanup TTL scope differs from selected scenario")
        windows = report["windows"]
        if report["cycles"] != len(windows) or len(windows) < 3:
            raise ValueError("missing recovery cycles")
        if not math.isfinite(report["elapsed_seconds"]) or report["elapsed_seconds"] <= 0:
            raise ValueError("invalid cleanup observation duration")
        if require_gc and (config["seconds"] < 660 or report["elapsed_seconds"] < config["seconds"] or report["gc_removed"] <= 0):
            raise ValueError("required real TTL GC was not observed")
        final = report["final"]
        if final["retired"] <= 0 or final["verified_live"] != config["keep"] or final["total"] != final["retired"] + config["keep"]:
            raise ValueError("final consumer history is incomplete")
        for kind in ("overlap_retired", "overlap_writes"):
            if report[kind]["recovery"] <= 0 or report[kind]["restart"] <= 0:
                raise ValueError("writes/retention did not overlap recovery/restart")
        stopped = report["shutdown"]
        ids = {n["node"] for n in stopped}
        if len(stopped) != 3 or len(ids) != 3:
            raise ValueError("missing stopped replicas")
        for node in stopped:
            if (node["clean_shutdown"] is not True or node["scratch_entries"] != 0 or node["generations"] != 1
                or node["reopened_live_count"] != config["keep"] or not 0 <= node["dedup_count"] <= node["dedup_limit"]):
                raise ValueError("reopened cleanup or resource state differs")
        trends = report["resource_trends"]
        if len(trends) != 3 or {n["node"] for n in trends} != ids:
            raise ValueError("missing replica resource trends")
        for window in [*windows, final]:
            nodes = window["nodes"]
            if len(nodes) != 3 or {n["node"] for n in nodes} != ids or window["verified_live"] <= 0:
                raise ValueError("missing live-state verification")
        histories = list(state.rglob("cleanup-history.jsonl"))
        if len(histories) != 1 or histories[0].stat().st_size == 0:
            raise ValueError("missing cleanup operation history")
    except (OSError, ValueError, KeyError, TypeError) as error:
        return "failed", f"cleanup evidence missing/invalid: {error}"
    return "passed", "cleanup history, recovery, resource and TTL scope verified"


def membership_verdict(state, require_soak):
    try:
        paths = list(state.rglob("membership-report.json"))
        if len(paths) != 1 or paths[0].stat().st_size > 1024 * 1024:
            raise ValueError("requires one bounded membership report")
        report = json.loads(paths[0].read_text())
        if report["schema_version"] != 1 or report["status"] != "passed" or report["scope"] != "membership-transitions":
            raise ValueError("membership report incomplete or wrong scope")
        counts = report["matrix_counts"]
        if len(counts) != 4 or any(type(n) is not int or n < 1 for n in counts) or sum(counts) != report["cycles"]:
            raise ValueError("missing transition combinations")
        if not 4 <= report["cycles"] <= 1440 or report["acknowledged_rows"] != 48 + 32 * report["cycles"]:
            raise ValueError("incomplete acknowledged history")
        seconds = report["seconds"]
        elapsed = report["elapsed_seconds"]
        if not math.isfinite(elapsed) or elapsed <= 0:
            raise ValueError("invalid observation time")
        if require_soak:
            if not 300 <= seconds <= 86400 or elapsed < seconds:
                raise ValueError("required soak duration not observed")
        elif seconds != 0 or report["cycles"] != 4:
            raise ValueError("quick matrix scope differs")
        if report["reopened_nodes"] != 5 or report["released_nodes"] != 5:
            raise ValueError("missing full-history reopen or resource release")
        for samples in (report["baseline"], report["final"]):
            if len(samples) != 5 or {n["node"] for n in samples} != set(range(1, 6)):
                raise ValueError("missing replica resource samples")
            for node in samples:
                if not 0 < node["rss_bytes"] <= 768 * 1024**2 or not 0 < node["allocated_bytes"] <= 1024**3:
                    raise ValueError("membership resource ceiling exceeded")
        events = list(state.rglob("membership-events.jsonl"))
        if len(events) != 1 or events[0].stat().st_size == 0:
            raise ValueError("missing transition phase evidence")
        observed = {name: 0 for name in ("shrink-retain-leader", "shrink-remove-leader", "replace-retain-leader", "replace-remove-leader")}
        with events[0].open() as stream:
            for line in stream:
                if len(line) > 1024 * 1024:
                    raise ValueError("oversized membership event")
                event = json.loads(line)
                if event["phase"] == "cycle-passed":
                    value = event["value"]
                    if value["snapshot_restored"] is not True or value["verified_rows"] != 32 or value["final_version"] <= value["joint_version"]:
                        raise ValueError("incomplete transition result")
                    observed[value["kind"]] += 1
        if list(observed.values()) != counts:
            raise ValueError("phase evidence differs from report")
    except (OSError, ValueError, KeyError, TypeError) as error:
        return "failed", f"membership evidence missing/invalid: {error}"
    return "passed", "membership combinations, reopen history, resources and duration verified"


def large_state_verdict(state):
    try:
        paths = list(state.rglob("large-state.json"))
        if len(paths) != 1 or paths[0].stat().st_size > 4 * 1024 * 1024:
            raise ValueError("requires one bounded final large-state report")
        report = json.loads(paths[0].read_text())
        if report["schema_version"] != 2 or report["status"] != "passed" or report["history_verified"] is not True or report["resources_verified"] is not True:
            raise ValueError("large-state history/resources incomplete")
        base = report["base_entries"]
        if base not in (20_000, 100_000, 500_000) or type(report["verified_logs"]) is not int or report["verified_logs"] <= base:
            raise ValueError("missing acknowledged history")
        dedup = report["dedup"]
        if dedup["ttl_us"] != 300_000_000 or dedup["safe_window_us"] != 270_000_000:
            raise ValueError("unexpected dedup contract")
        safe = dedup["safe_window_us"]
        snapshot, fresh = dedup["snapshot"], dedup["fresh"]
        for item, fields in ((snapshot, ("age_us", "sequence", "expected_id")), (fresh, ("sequence", "id"))):
            if any(type(item[k]) is not int or item[k] < 0 for k in fields):
                raise ValueError("invalid dedup identity/time")
        if snapshot["sequence"] != (1 if base == 20_000 else base - 10_000) or fresh["sequence"] <= base or fresh["id"] == snapshot["expected_id"]:
            raise ValueError("dedup request identity is not distinct")
        if fresh["status"] != "verified" or len(fresh["retries"]) != 2 or [r["endpoint"] for r in fresh["retries"]] != [0, 1]:
            raise ValueError("missing recovered-client retry endpoints")
        previous = 0
        for retry in fresh["retries"]:
            age = retry["age_us"]
            if type(age) is not int or not previous <= age < 20_000_000 or retry["id"] != fresh["id"]:
                raise ValueError("fresh retry changed ID or exceeded probe deadline")
            previous = age
        if snapshot["status"] == "verified":
            age = snapshot["completed_age_us"]
            if type(age) is not int or not 0 <= snapshot["age_us"] <= age < safe or snapshot["replayed_id"] != snapshot["expected_id"] or dedup["coverage"] != "snapshot_and_fresh":
                raise ValueError("snapshot retry ID/time/scope invalid")
        elif snapshot["status"] == "outside_safe_window":
            if base == 20_000 or snapshot["age_us"] < safe or snapshot["replayed_id"] is not None or snapshot["completed_age_us"] is not None or dedup["coverage"] != "fresh_only_snapshot_window_unverified":
                raise ValueError("unverified snapshot dedup scope misreported")
        else:
            raise ValueError("unknown snapshot dedup outcome")
    except (OSError, ValueError, KeyError, TypeError) as error:
        return "failed", f"large-state evidence missing/invalid: {error}"
    if snapshot["status"] == "outside_safe_window":
        return "passed", "full history/resources and fresh idempotency verified; snapshot dedup NOT VERIFIED: anchor outside safe TTL window"
    return "passed", "full history/resources, snapshot dedup and fresh idempotency verified"


def retain_or_clean(state, case_dir, status, keep_passed=False):
    if status != "passed" or keep_passed:
        return
    evidence = case_dir / "diagnostics"
    for path in state.rglob("*"):
        if path.is_symlink() or not path.is_file():
            continue
        if path.name.endswith((".daemon.log", ".processes.jsonl", ".toml")) or path.name.startswith("model-trace-") or path.name in {"seed-receipt.json", "history.json", "events.jsonl", "cleanup-report.json", "cleanup-history.jsonl", "cleanup-model-trace.json", "membership-report.json", "membership-events.jsonl", "large-state.json", "large-state-progress.json"}:
            target = evidence / path.relative_to(state)
            target.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(path, target)
    shutil.rmtree(state)


def artifacts_from_build(path):
    tests, bins = {}, {}
    for line in path.read_text().splitlines():
        try:
            item = json.loads(line)
        except ValueError:
            continue
        if item.get("reason") != "compiler-artifact" or not item.get("executable"):
            continue
        name = item["target"]["name"]
        if item["profile"]["test"]:
            tests[name] = item["executable"]
        elif name in {"klog_daemon", "klog_bench"}:
            bins[name] = item["executable"]
    return tests, bins


def loopback_error():
    try:
        with socket.socket() as listener:
            listener.bind(("127.0.0.1", 0))
        return None
    except OSError as error:
        return f"loopback unavailable: {error}"


def source_identity():
    def git(*args):
        result = subprocess.run(["git", *args], cwd=REPO, capture_output=True, text=True, timeout=10)
        return result.stdout.strip()
    hashes = {}
    for folder in [MODULE, MODULE.parent / "klog"]:
        for path in sorted(folder.rglob("*")):
            if path.is_file() and not path.is_symlink() and path.suffix in {".rs", ".py", ".toml"}:
                hashes[str(path.relative_to(REPO))] = hashlib.sha256(path.read_bytes()).hexdigest()
    for name in ["src/Cargo.toml", "src/Cargo.lock", ".github/workflows/dev-tests.yml", ".github/workflows/klog-regression.yml"]:
        path = REPO / name
        if path.is_file():
            hashes[name] = hashlib.sha256(path.read_bytes()).hexdigest()
    return {"commit": git("rev-parse", "HEAD"), "branch": git("branch", "--show-current"),
            "dirty_paths": git("status", "--porcelain=v1"), "source_sha256": hashes}


def execution_identity(args):
    versions = {"python": sys.version.split()[0]}
    for tool in ["rustc", "cargo"]:
        try:
            value = subprocess.run([tool, "--version"], capture_output=True, text=True, timeout=10)
            versions[tool] = value.stdout.strip() if value.returncode == 0 else "unavailable"
        except (OSError, subprocess.SubprocessError):
            versions[tool] = "unavailable"
    return {"toolchain": versions, "platform": sys.platform,
            "selection": {"suite": args.suite, "scenarios": args.scenario, "case": args.case},
            "timeout_seconds": args.timeout, "build_timeout_seconds": args.build_timeout,
            "cargo_online": args.online}


def write_ci_report(report, output):
    destination = output / "ci"
    destination.mkdir(exist_ok=True)
    public = {key: report[key] for key in ["schema_version", "status", "counts", "selected_scenarios", "unselected_scenarios", "scope"] if key in report}
    source = report.get("source", {})
    public["source"] = {key: source[key] for key in ["commit", "branch", "source_sha256"] if key in source}
    public["source"]["dirty"] = bool(source.get("dirty_paths"))
    public["execution"] = report.get("execution", {})
    public["python_inventory"] = report.get("python_inventory", {})
    public["phases"] = [{key: p[key] for key in ["name", "status", "exit_code", "elapsed_seconds"] if key in p} for p in report["phases"]]
    public["cases"] = [{key: c[key] for key in ["scenario", "name", "status", "elapsed_seconds", "exit_code"] if key in c} for c in report["cases"]]
    write_json(destination / "result.json", public)
    inventory = output / "inventory.json"
    if inventory.is_file():
        shutil.copyfile(inventory, destination / "inventory.json")
    lines = [f"Klog validation: {report['status']}", "", f"Counts: {report.get('counts', {})}", "",
             "| Phase | Status |", "| --- | --- |"]
    lines.extend(f"| {p['name']} | {p['status']} |" for p in public["phases"])
    lines.extend(["", "| Scenario | Case | Status |", "| --- | --- | --- |"])
    lines.extend(f"| {c.get('scenario', 'unknown')} | {c.get('name', 'not started')} | {c['status']} |" for c in public["cases"] if c["status"] != "passed")
    lines.extend(["", "Results apply only to selected scenarios. Inventory mappings and exclusions do not prove execution.",
                  "Raw logs, state, configuration, commands and failure text are not included in this CI artifact."])
    (destination / "summary.md").write_text("\n".join(lines) + "\n")


def run(args):
    scenarios = load_catalog(MODULE / "validation.toml")
    if args.list:
        for item in scenarios:
            print(f"{item['id']:30} {item['suite']:8} {item['kind']:8} {item['assertions']}")
        return 0
    selected = select_scenarios(scenarios, args.suite, args.scenario)
    output = args.output or REPO / "src/target/klog-validation" / (time.strftime("%Y%m%d-%H%M%S") + "-" + uuid.uuid4().hex[:8])
    output = output.absolute()
    output.mkdir(parents=True, exist_ok=False, mode=0o700)
    report = {"schema_version": 1, "status": "running", "source": source_identity(), "execution": execution_identity(args),
              "selected_scenarios": [s["id"] for s in selected], "phases": [],
              "cases": [{"scenario": s["id"], "status": "not_run", "reason": "scenario not started"} for s in selected],
              "unselected_scenarios": [s["id"] for s in scenarios if s not in selected],
              "scope": "selected scenarios only; no system multi-OOD, physical-failure-domain or disaster-recovery certification"}
    print(f"Artifacts: {output}", flush=True)
    report_path = output / "result.json"
    write_json(report_path, report)
    env = dict(os.environ, NO_COLOR="1", RUST_BACKTRACE="1")
    for key in ["KLOG_DAEMON_BIN", "KLOG_CONFIG_FILE", "KLOG_SECURITY_FILE", "KLOG_TEST_KEEP_DATA"]:
        env.pop(key, None)
    tests, bins, discovered = {}, {}, {}
    unavailable = loopback_error()
    build_error = None
    try:
        unknown = set(args.scenario or []) - {s["id"] for s in scenarios}
        if unknown or not selected:
            raise ValueError(f"No matching selection or unknown scenario: {sorted(unknown)}")
        if os.name != "posix":
            for item in report["cases"]:
                item["reason"] = "isolated process-group runner currently requires POSIX"
            return finish(report, report_path)
        if any(s["kind"] == "python" for s in selected):
            report["python_inventory"] = discover_python(env, output)
            report["phases"].append({"name": "python-discovery", "status": report["python_inventory"]["status"]})
            write_json(report_path, report)
        if any(s["kind"] in {"rust", "bench", "resource"} for s in selected):
            command = ["cargo", "test", "-p", "klog", "-p", "klog_daemon", "--no-run", "--message-format=json"]
            if not args.online:
                command.append("--offline")
            build = execute(command, REPO / "src", env, output / "build.jsonl", args.build_timeout, output / "build.log")
            build["status"] = "passed" if build["exit_code"] == 0 and not build["termination"] else "failed"
            report["phases"].append({"name": "build", **build})
            if build["status"] == "passed":
                tests, bins = artifacts_from_build(output / "build.jsonl")
                discovered, inventory = discover_inventory(tests, scenarios, load_exclusions(MODULE / "validation.toml"), env, output)
                if not {"klog_daemon", "klog_bench"}.issubset(bins):
                    inventory["errors"].append("required daemon or benchmark binary missing")
                    inventory["status"] = "failed"
                    write_json(output / "inventory.json", inventory)
                report["phases"].append({"name": "inventory", "status": inventory["status"], "reason": "; ".join(inventory["errors"])})
                if inventory["status"] == "failed":
                    build_error = "test inventory invalid; inspect inventory.json"
            else:
                build_error = "Cargo build failed; inspect build.log and build.jsonl"
        if args.suite == "ci" and not args.scenario and not build_error:
            command = ["cargo", "test", "-p", "klog", "-p", "klog_daemon", "--doc"]
            if not args.online:
                command.append("--offline")
            command.extend(["--", "--test-threads=1"])
            docs = execute(command, REPO / "src", env, output / "doctests.log", args.build_timeout)
            report["phases"].append({"name": "doctests", **docs,
                                     "status": doctest_verdict(docs, (output / "doctests.log").read_text(errors="replace"))})
            write_json(report_path, report)
        for scenario in selected:
            pending = next(item for item in report["cases"] if item["scenario"] == scenario["id"])
            kind = scenario["kind"]
            reason = (scenario.get("reason", "planned scenario has no executable") if kind == "planned" else
                      build_error if kind in {"rust", "bench", "resource"} else None)
            if reason:
                pending["reason"] = reason
                write_json(report_path, report)
                continue
            names = [scenario["id"]]
            if kind == "rust":
                names = scenario_names(scenario, discovered[scenario["target"]]["names"])
            if args.case:
                names = [name for name in names if fnmatch.fnmatchcase(name, args.case)]
                if not names:
                    pending["reason"] = "case filter matched zero tests"
                    write_json(report_path, report)
                    continue
            items = [{"scenario": scenario["id"], "name": name, "assertions": scenario["assertions"],
                      "status": "not_run", "reason": "case not started"} for name in names]
            report["cases"].remove(pending)
            report["cases"].extend(items)
            write_json(report_path, report)
            for item in items:
                name = item["name"]
                case_dir = output / "cases" / scenario["id"] / (re.sub(r"[^a-zA-Z0-9_-]", "_", name) + "-" + hashlib.sha256(name.encode()).hexdigest()[:8])
                case_dir.mkdir(parents=True)
                state = case_dir / "state"
                state.mkdir(mode=0o700)
                item["artifacts"] = str(case_dir.relative_to(output))
                requires_network = scenario.get("loopback", False) or any(name.startswith(p) for p in scenario.get("loopback_prefixes", []))
                if requires_network and unavailable:
                    item.update(status="not_run", reason=unavailable)
                else:
                    case_env = dict(env, TMPDIR=str(state), TMP=str(state), TEMP=str(state), KLOG_TEST_KEEP_DATA="1")
                    if bins:
                        case_env["KLOG_DAEMON_BIN"] = bins["klog_daemon"]
                    if kind == "rust":
                        command = [tests[scenario["target"]], name, "--exact", "--nocapture", "--test-threads=1"]
                        if scenario.get("run_ignored", False):
                            command.append("--include-ignored")
                    elif kind == "python":
                        command = [sys.executable, "-m", "unittest", "discover", "-s", str(MODULE / "tools/tests"), "-p", "test_*.py"]
                    elif kind == "resource":
                        command = [bins["klog_bench"], "resource", "--work-dir", str(state / "resource"), "--report-json", str(case_dir / "benchmark.json"), *scenario["args"]]
                    else:
                        command = [bins["klog_bench"], "--daemon-bin", bins["klog_daemon"], "--report-json", str(case_dir / "benchmark.json"), *scenario["args"]]
                    item.update(status="running", reason="case started", command=[str(v) for v in command])
                    write_json(case_dir / "case.json", item)
                    write_json(report_path, report)
                    execution = execute(command, REPO / "src", case_env, case_dir / "command.log", args.timeout)
                    item.update(execution)
                    text = (case_dir / "command.log").read_text(errors="replace")
                    if kind == "rust":
                        status, reason = rust_verdict(execution, text)
                        if status == "passed" and scenario.get("cleanup_report"):
                            status, reason = cleanup_verdict(state, scenario.get("manual", False))
                        if status == "passed" and scenario.get("membership_report"):
                            status, reason = membership_verdict(state, scenario.get("manual", False))
                        if status == "passed" and scenario.get("large_state_report"):
                            status, reason = large_state_verdict(state)
                    elif kind == "python":
                        status, reason = python_verdict(execution, text, report["python_inventory"]["count"])
                    elif kind == "resource" and NOT_RUN in text:
                        status, reason = "not_run", "resource sampling platform unavailable"
                    elif execution["exit_code"] != 0 or execution["termination"]:
                        status, reason = "failed", execution["termination"] or "benchmark process failed"
                    else:
                        try:
                            verdict = resource_verdict if kind == "resource" else bench_verdict
                            status, reason = verdict(json.loads((case_dir / "benchmark.json").read_text()), scenario)
                        except (OSError, ValueError) as error:
                            status, reason = "failed", f"benchmark report missing/invalid: {error}"
                    item.update(status=status, reason=reason)
                write_json(case_dir / "case.json", item)
                retain_or_clean(state, case_dir, item["status"], args.keep_passed)
                print(f"{item['status']:8} {scenario['id']}::{name}", flush=True)
                write_json(report_path, report)
    except KeyboardInterrupt:
        report["phases"].append({"name": "runner", "status": "failed", "reason": "interrupted; unfinished cases not completed"})
    except (OSError, ValueError, KeyError, subprocess.SubprocessError) as error:
        report["phases"].append({"name": "runner", "status": "failed", "reason": str(error)})
    return finish(report, report_path)


def finish(report, path):
    for item in report["cases"]:
        if item["status"] == "running":
            item.update(status="failed", reason="case interrupted before verdict; artifacts retained")
            if item.get("artifacts"):
                write_json(path.parent / item["artifacts"] / "case.json", item)
    counts = {status: sum(item["status"] == status for item in report["cases"]) for status in ["passed", "failed", "not_run"]}
    if counts["failed"] or any(p["status"] == "failed" for p in report["phases"]):
        report["status"] = "failed"
    elif counts["not_run"] or not counts["passed"]:
        report["status"] = "not_run"
    else:
        report["status"] = "passed"
    report["counts"] = counts
    write_json(path, report)
    write_ci_report(report, path.parent)
    print(f"Result: {report['status']} {counts}; {path}", flush=True)
    return {"passed": 0, "failed": 1, "not_run": 2}[report["status"]]


def interrupt_runner(signum, frame):
    raise KeyboardInterrupt


def main():
    parser = argparse.ArgumentParser(description="Run catalogued klog validation with strict execution accounting and failure artifacts")
    parser.add_argument("--list", action="store_true")
    parser.add_argument("--suite", choices=["all", "ci", "unit", "cluster", "bench", "resource", "storage", "vm", "soak"], default="all")
    parser.add_argument("--scenario", action="append")
    parser.add_argument("--case", help="case name glob; zero matches is not_run")
    parser.add_argument("--output", type=Path, help="new artifact directory; existing paths are refused")
    parser.add_argument("--timeout", type=int, default=180)
    parser.add_argument("--build-timeout", type=int, default=1800)
    parser.add_argument("--online", action="store_true", help="allow Cargo dependency access; offline by default")
    parser.add_argument("--keep-passed", action="store_true")
    args = parser.parse_args()
    if args.timeout <= 0 or args.build_timeout <= 0:
        parser.error("timeouts must be positive")
    signal.signal(signal.SIGTERM, interrupt_runner)
    os.umask(0o077)
    try:
        return run(args)
    except (OSError, ValueError) as error:
        print(f"Validation setup failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
