// Each branch of homestation.ts with a hand-written ctx. Run: deno test -A --no-config homestation_test.ts

import check from "./homestation.ts";

function assertEquals(actual: unknown, expected: unknown, message = "") {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${message}\n  actual:   ${a}\n  expected: ${e}`);
}

const HOUR = 3600 * 1000;
const DAY = 24 * HOUR;
const T0 = Date.UTC(2026, 10, 29, 8, 0, 0);

type Metrics = { scanned?: number; pending?: number | null; stop?: string };
const job = (patch: { version?: number; enabled?: boolean; failures?: number; status?: string; kind?: string; summary?: string; metrics?: Metrics; at?: number } = {}) => ({
  job_id: "hs-scan",
  version: patch.version ?? 1,
  enabled: patch.enabled ?? true,
  failures: patch.failures ?? 0,
  last_run: {
    status: patch.status ?? "ok",
    ...(patch.kind ? { kind: patch.kind } : {}),
    summary: patch.summary ?? "scanned",
    metrics: { scanned: 30, hits: 0, relations: 0, events: 0, tokens: 1000, pending: 0, stop: "done", ...patch.metrics },
    ended_at_ms: patch.at ?? T0,
  },
});

// deno-lint-ignore no-explicit-any
type Result = { run: boolean; reason: string; state: any };
// deno-lint-ignore no-explicit-any
const run = (slot: number, jobs: unknown[], state: any) => check({ slot_ms: slot, jobs } as never, state) as Result;

Deno.test("quiet: no job, a switched-off job, a run that cleared the Inbox, a short backlog", () => {
  assertEquals(run(T0, [], null).run, false);
  assertEquals(run(T0, [job({ enabled: false, failures: 9 })], null).run, false);
  assertEquals(run(T0, [job()], null).run, false);
  let state = null;
  for (let n = 0; n < 6; n++) {
    const r = run(T0 + n * HOUR, [job({ at: T0 + n * HOUR, metrics: { pending: 500, stop: "time" } })], state);
    assertEquals(r.run, false, `${n} hours of backlog wakes nobody`);
    state = r.state;
  }
  const cleared = run(T0 + 7 * HOUR, [job({ at: T0 + 7 * HOUR, metrics: { pending: 20, stop: "done" } })], state);
  assertEquals([cleared.run, cleared.state.scan.high_since], [false, undefined], "the backlog is gone");
});

Deno.test("a job that keeps failing wakes the goal once per version", () => {
  const failing = job({ status: "failed", kind: "transient", failures: 3, summary: "HomeStation scan.pending: transport error" });
  const first = run(T0, [failing], null);
  assertEquals(first.run, true);
  assertEquals(first.reason, "scan: job hs-scan v1 failed 3 times in a row: transient HomeStation scan.pending: transport error");
  assertEquals(run(T0 + HOUR, [{ ...failing, failures: 4 }], first.state).run, false, "once for this version");
  assertEquals(run(T0 + 2 * HOUR, [{ ...failing, version: 2 }], first.state).run, true, "a new version that fails again");
  const ok = run(T0 + 3 * HOUR, [job()], first.state);
  assertEquals(ok.state.scan.told_failing, undefined, "it works again");
  assertEquals(run(T0 + 4 * HOUR, [failing], ok.state).run, true, "a new episode of the same version");
  const twice = run(T0, [job({ status: "failed", failures: 2 })], null);
  assertEquals(twice.run, false, "two failures are the job's");
});

Deno.test("a backlog that stays for 12 hours over 3 runs wakes the goal, then again after 3 days while it lasts", () => {
  let state = null;
  let woke: number[] = [];
  for (let h = 0; h <= 90; h++) {
    const at = T0 + h * HOUR;
    const r = run(at, [job({ at, metrics: { pending: 350, stop: "daily_tokens" } })], state);
    if (r.run) woke = [...woke, h];
    state = r.state;
    if (h === 12) assertEquals(r.reason.startsWith("scan: backlog: 350 item(s) wait for the scan; more than 200 have waited in each of the last 13 run(s) since 2026-11-29T08:00:00.000Z (the last run stopped: daily_tokens)"), true, r.reason);
  }
  assertEquals(woke, [12, 84], "once, and once more 3 days later");
  const same = run(T0 + 91 * HOUR, [job({ at: T0 + 90 * HOUR, metrics: { pending: 350, stop: "daily_tokens" } })], state);
  assertEquals(same.state.scan.high_runs, state.scan.high_runs, "a run seen before is not counted twice");
  const few = run(T0 + 13 * HOUR, [job({ at: T0, metrics: { pending: 350 } })], null);
  assertEquals(few.run, false, "one run seen is no trend");
});

Deno.test("the daily cap three days in a row wakes the goal even when what waits is little", () => {
  let state = null;
  const woke: string[] = [];
  for (const d of [0, 1, 2, 3]) {
    for (const h of [6, 20]) {
      const at = T0 + d * DAY + h * HOUR;
      const r = run(at, [job({ at, metrics: { pending: h === 6 ? 40 : 5, stop: h === 6 ? "daily_items" : "done" } })], state);
      if (r.run) woke.push(`${d}:${h} ${r.reason}`);
      state = r.state;
    }
  }
  assertEquals(woke, ["2:6 scan: backlog: the job's daily cap stopped the scan on 3 days in a row"]);
  const gap = run(T0 + 6 * DAY, [job({ at: T0 + 6 * DAY, metrics: { pending: 5, stop: "done" } })], state);
  assertEquals([gap.run, gap.state.scan.told_backlog_at], [false, undefined], "the streak ended");
});
