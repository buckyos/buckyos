import argparse
import json
import os
from pathlib import Path
import shutil
import signal
import sys
import time
import uuid

from run_validation import REPO, MODULE, execute, interrupt_runner, source_identity, write_json

SEEDED = ["unit-state-model", "unit-history-checker", "cluster-business-history"]
CROSS = ["cluster-retention-recovery", "cluster-membership-pressure", "cluster-membership-transitions"]


def seeds_for(seeds, base, count):
    if seeds is not None and base is not None:
        raise ValueError("Choose explicit seeds or base-seed, not both")
    values = seeds if seeds is not None else list(range(base, base + count)) if base is not None else [1, 42, 24301]
    if not 1 <= len(values) <= 16 or len(set(values)) != len(values) or any(type(s) is not int or not 0 <= s < 2**64 for s in values):
        raise ValueError("Require 1..16 distinct unsigned 64-bit seeds")
    return values


def seed_evidence(path, seed):
    receipts = [json.loads(p.read_text()) for p in (path / "cases").rglob("seed-receipt.json")]
    if len(receipts) != 2 or any(not isinstance(r, dict) for r in receipts) or {r.get("kind") for r in receipts} != {"model", "history"}:
        raise ValueError("Missing or duplicate model/history seed receipts")
    for receipt in receipts:
        if receipt.get("status") != "passed":
            raise ValueError("Seed receipt did not finish")
        if receipt["kind"] == "model":
            if receipt.get("seeds") != [seed] or receipt.get("backends") != 4 or len(receipt.get("actions", [])) != 1 or type(receipt["actions"][0]) is not int or not 1 <= receipt["actions"][0] <= 4096:
                raise ValueError("Model did not execute the requested seed across four stores")
        else:
            schedule = receipt.get("schedule")
            if receipt.get("seed") != seed or not isinstance(schedule, list) or len(schedule) != 5:
                raise ValueError("History did not execute the requested seed schedule")
            if any(not isinstance(step, dict) or type(step.get("node")) is not int or not 1 <= step["node"] <= 3 or type(step.get("delay_ms")) is not int or not 0 <= step["delay_ms"] <= 7 or not isinstance(step.get("operation"), (str, dict)) or not step["operation"] for step in schedule):
                raise ValueError("History seed schedule is malformed")
    return receipts


def child_verdict(execution, report, scenarios):
    if execution["termination"] or execution["exit_code"] not in [0, 2]:
        return "failed"
    if not isinstance(report, dict) or report.get("schema_version") != 1 or set(report.get("selected_scenarios", [])) != set(scenarios) or not report.get("cases"):
        return "failed"
    if not isinstance(report["cases"], list) or any(not isinstance(c, dict) for c in report["cases"]):
        return "failed"
    if not isinstance(report.get("phases"), list) or any(not isinstance(p, dict) for p in report["phases"]):
        return "failed"
    counts = {s: sum(c.get("status") == s for c in report["cases"]) for s in ["passed", "failed", "not_run"]}
    if counts != report.get("counts") or sum(counts.values()) != len(report["cases"]):
        return "failed"
    phases = {p.get("name"): p.get("status") for p in report.get("phases", [])}
    if phases.get("build") != "passed" or phases.get("inventory") != "passed" or len(phases) != len(report["phases"]) or any(p["status"] != "passed" for p in report["phases"]):
        return "failed"
    if execution["exit_code"] == 2 and report.get("status") == "not_run" and counts["not_run"] and not counts["failed"]:
        return "not_run"
    if execution["exit_code"] != 0 or report.get("status") != "passed" or counts["not_run"] or counts["failed"]:
        return "failed"
    if {c.get("scenario") for c in report["cases"]} != set(scenarios):
        return "failed"
    return "passed"


def finish(report, output):
    for item in report["runs"]:
        if item["status"] == "running":
            item.update(status="failed", reason="interrupted; child artifacts retained")
    report["status"] = "failed" if any(r["status"] == "failed" for r in report["runs"]) else "not_run" if any(r["status"] != "passed" for r in report["runs"]) else "passed"
    write_json(output / "result.json", report)
    public = output / "ci"
    public.mkdir(exist_ok=True)
    safe = {key: report[key] for key in ["schema_version", "status", "seeds", "scope", "config", "elapsed_seconds"] if key in report}
    safe["runs"] = [{k: r[k] for k in ["id", "seed", "status", "scenarios", "elapsed_seconds"] if k in r} for r in report["runs"]]
    write_json(public / "result.json", safe)
    (public / "summary.md").write_text(f"Klog multi-seed regression: {report['status']}\n\n| Run | Seed | Status |\n| --- | --- | --- |\n" + "".join(f"| {r['id']} | {r.get('seed', 'fixed cross scenarios')} | {r['status']} |\n" for r in report["runs"]) + "\nOS thread timing is not deterministic; replayed seeds reproduce inputs and requested delays. VM and privileged storage drills are not included.\n")
    print(f"Result: {report['status']}; {output / 'result.json'}", flush=True)
    return {"passed": 0, "failed": 1, "not_run": 2}[report["status"]]


def run(args):
    seeds = seeds_for(args.seeds, args.base_seed, args.seed_count)
    output = (args.output or REPO / "src/target/klog-validation" / f"seeds-{time.time_ns()}-{uuid.uuid4().hex[:8]}").absolute()
    output.mkdir(parents=True, exist_ok=False, mode=0o700)
    runs = [{"id": f"seed-{s}", "seed": s, "scenarios": SEEDED, "status": "not_run"} for s in seeds]
    if not args.skip_cross:
        runs.append({"id": "cross", "scenarios": CROSS, "status": "not_run"})
    report = {"schema_version": 1, "status": "running", "seeds": seeds, "source": source_identity(), "runs": runs,
              "config": {"budget_seconds": args.budget_seconds, "timeout_seconds": args.timeout, "cargo_online": args.online, "skip_cross": args.skip_cross},
              "scope": "local seeded model and concurrent history; fixed cleanup/membership cross scenarios once per batch" if not args.skip_cross else "local seeded model and concurrent history only; cross scenarios omitted"}
    write_json(output / "result.json", report)
    print(f"Artifacts: {output}", flush=True)
    started = time.monotonic()
    env = dict(os.environ)
    for name in ["KLOG_TEST_SEED", "KLOG_MODEL_REPLAY", "KLOG_HISTORY_REPLAY"]:
        env.pop(name, None)
    try:
        for item in runs:
            remaining = args.budget_seconds - (time.monotonic() - started)
            if remaining <= 0:
                item["reason"] = "batch time budget exhausted"
                continue
            child = output / item["id"]
            child_env = dict(env)
            if "seed" in item:
                child_env["KLOG_TEST_SEED"] = str(item["seed"])
            command = [sys.executable, str(MODULE / "tools/run_validation.py"), "--output", str(child), "--timeout", str(args.timeout)]
            for scenario in item["scenarios"]:
                command.extend(["--scenario", scenario])
            if args.online:
                command.append("--online")
            item.update(status="running", reason="child started")
            print(f"running {item['id']}", flush=True)
            write_json(output / "result.json", report)
            execution = execute(command, REPO, child_env, output / f"{item['id']}.log", remaining, graceful=True)
            item.update(execution)
            try:
                result = json.loads((child / "result.json").read_text())
                item["status"] = child_verdict(execution, result, item["scenarios"])
                if item["status"] == "passed" and "seed" in item:
                    item["seed_evidence"] = seed_evidence(child, item["seed"])
                item["reason"] = "child report and requested scope checked"
                if (child / "ci").is_dir():
                    shutil.copytree(child / "ci", output / "ci" / item["id"])
            except (OSError, ValueError, KeyError, TypeError) as error:
                item.update(status="failed", reason=str(error))
            print(f"{item['status']} {item['id']}; {child / 'result.json'}", flush=True)
            write_json(output / "result.json", report)
    except (KeyboardInterrupt, OSError) as error:
        report["error"] = str(error) or "interrupted"
        next((r for r in runs if r["status"] == "running"), runs[-1])["status"] = "failed"
    report["elapsed_seconds"] = round(time.monotonic() - started, 3)
    return finish(report, output)


def main():
    parser = argparse.ArgumentParser(description="Run bounded, replayable local multi-seed klog regression batches")
    parser.add_argument("--seeds", nargs="+", type=int)
    parser.add_argument("--base-seed", type=int)
    parser.add_argument("--seed-count", type=int, default=3)
    parser.add_argument("--budget-seconds", type=int, default=5400)
    parser.add_argument("--timeout", type=int, default=360)
    parser.add_argument("--skip-cross", action="store_true")
    parser.add_argument("--online", action="store_true")
    parser.add_argument("--output", type=Path)
    args = parser.parse_args()
    if not 1 <= args.seed_count <= 16 or not 1 <= args.budget_seconds <= 86400 or args.timeout <= 0:
        parser.error("invalid seed count or time budget")
    signal.signal(signal.SIGTERM, interrupt_runner)
    os.umask(0o077)
    try:
        return run(args)
    except (OSError, ValueError) as error:
        print(f"Regression setup failed: {error}", file=sys.stderr)
        return 2


if __name__ == "__main__":
    sys.exit(main())
