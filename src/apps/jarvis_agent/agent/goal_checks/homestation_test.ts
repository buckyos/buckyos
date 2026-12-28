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

// ── topics ────────────────────────────────────────────────────────────────

const ISSUE_AT = Date.UTC(2026, 10, 30, 15, 0, 0); // 07:00 in Los Angeles
const issueTopic = (patch: Record<string, unknown> = {}) => ({
  thread: "th-ohtani",
  mode: "issue",
  template: "morning",
  last_at: ISSUE_AT - DAY + 10 * 60_000,
  keys: ["20261129-0700"],
  new: 3,
  unread: 2,
  items: 12,
  notes: 0,
  due: { key: "20261129-0700", at: ISSUE_AT - DAY },
  next: { key: "20261130-0700", at: ISSUE_AT },
  key: "20261129-0700",
  ...patch,
});
const livingTopic = (patch: Record<string, unknown> = {}) => ({
  thread: "th-season",
  mode: "living",
  template: "season",
  last_at: ISSUE_AT - 2 * HOUR,
  keys: ["20261130-1200"],
  new: 2,
  unread: 2,
  items: 30,
  notes: 0,
  due: null,
  next: null,
  key: "20261130-1440",
  ...patch,
});
const topicJob = (topics: unknown[], patch: { at?: number; failures?: number; version?: number; status?: string; summary?: string } = {}) => ({
  job_id: "topic-scan",
  version: patch.version ?? 1,
  enabled: true,
  failures: patch.failures ?? 0,
  last_run: {
    status: patch.status ?? "ok",
    summary: patch.summary ?? "looked",
    metrics: { followed: topics.length, topics },
    ended_at_ms: patch.at ?? ISSUE_AT - 5 * 60_000,
  },
});
// deno-lint-ignore no-explicit-any
const at = (slot: number, jobs: unknown[], state: any, lastInference: number | null = null) =>
  check({ slot_ms: slot, last_inference_at_ms: lastInference, jobs } as never, state) as Result;

Deno.test("topics, quiet: no job, nothing followed, an issue not due yet, one done, a living Topic with little news", () => {
  assertEquals(at(ISSUE_AT, [topicJob([])], null).run, false);
  assertEquals(at(ISSUE_AT - 60_000, [topicJob([issueTopic()])], null).run, false, "07:00 has not come");
  assertEquals(at(ISSUE_AT, [topicJob([issueTopic({ keys: ["20261129-0700", "20261130-0700"] })])], null).run, false, "done or skipped");
  assertEquals(at(ISSUE_AT, [topicJob([livingTopic()])], null).run, false, "2 new, 2 hours after the last update");
  assertEquals(at(ISSUE_AT, [{ ...topicJob([issueTopic()]), enabled: false }], null).run, false, "a switched-off job");
});

Deno.test("an issue that has come wakes the goal once, once more when the activation left it undone, never late", () => {
  const first = at(ISSUE_AT, [topicJob([issueTopic()])], null);
  assertEquals(first.run, true);
  assertEquals(first.reason, "topics: th-ohtani issue 20261130-0700 (morning) is due since 2026-11-30T15:00:00.000Z: 3 new, 2 unread since the last one (2026-11-29T15:10:00.000Z)");
  assertEquals(first.state.topics.by["th-ohtani"], { woke: "20261130-0700", woke_at: ISSUE_AT, tries: 1 });
  const due = issueTopic({ due: { key: "20261130-0700", at: ISSUE_AT }, next: { key: "20261201-0700", at: ISSUE_AT + DAY } });
  assertEquals(at(ISSUE_AT + 30 * 60_000, [topicJob([issueTopic()])], first.state).run, false, "not again before an activation");
  const acted = ISSUE_AT + 20 * 60_000;
  assertEquals(at(ISSUE_AT + 30 * 60_000, [topicJob([due], { at: acted - 60_000 })], first.state, acted).run, false, "no run of the job since the activation");
  const retry = at(ISSUE_AT + 30 * 60_000, [topicJob([due], { at: acted + 60_000 })], first.state, acted);
  assertEquals([retry.run, retry.reason.endsWith("the activation woken for it did not finish it (try 2)")], [true, true], retry.reason);
  const again = ISSUE_AT + 50 * 60_000;
  assertEquals(at(ISSUE_AT + HOUR, [topicJob([due], { at: again + 60_000 })], retry.state, again).run, false, "then it waits for the next issue");
  const late = at(ISSUE_AT + 2 * HOUR + 60_000, [topicJob([due])], null);
  assertEquals([late.run, late.state.topics.by["th-ohtani"].missed], [false, ["20261130-0700"]], "two hours late: missed, not made up for");
  const tomorrow = issueTopic({ due: { key: "20261130-0700", at: ISSUE_AT }, next: { key: "20261201-0700", at: ISSUE_AT + DAY } });
  const next = at(ISSUE_AT + DAY, [topicJob([tomorrow])], late.state);
  assertEquals(next.reason.startsWith("topics: th-ohtani issue 20261201-0700 (morning)"), true, next.reason);
  assertEquals(next.reason.endsWith(" (missed, not made up for: 20261130-0700)"), true, next.reason);
  const after = at(ISSUE_AT + DAY + 30 * 60_000, [topicJob([tomorrow])], next.state, ISSUE_AT + DAY + 60_000);
  assertEquals(after.run, false, "the missed issue is named once");
  assertEquals(next.state.topics.by["th-ohtani"].missed_told, "20261130-0700");
});

Deno.test("a living Topic: three new items, or one after a quiet day, or its first update; each key once", () => {
  const three = at(ISSUE_AT, [topicJob([livingTopic({ new: 3 })])], null);
  assertEquals(three.reason, "topics: th-season living: 3 new since the last one (2026-11-30T13:00:00.000Z) (key 20261130-1440)");
  assertEquals(at(ISSUE_AT + HOUR, [topicJob([livingTopic({ new: 3 })])], three.state).run, false, "the same update");
  const quiet = at(ISSUE_AT, [topicJob([livingTopic({ new: 1, last_at: ISSUE_AT - DAY })])], null);
  assertEquals(quiet.run, true, quiet.reason);
  assertEquals(at(ISSUE_AT, [topicJob([livingTopic({ new: 1, last_at: ISSUE_AT - DAY + HOUR })])], null).run, false, "one, 23 hours after");
  const first = at(ISSUE_AT, [topicJob([livingTopic({ new: 0, last_at: null, keys: [], key: "20261127-1410" })])], null);
  assertEquals(first.reason, "topics: th-season living: first update (key 20261127-1410), 30 item(s) in the Thread");
  assertEquals(at(ISSUE_AT, [topicJob([livingTopic({ new: 5, keys: ["20261130-1440"] })])], null).run, false, "done or skipped");
  assertEquals(at(ISSUE_AT, [topicJob([livingTopic({ new: 5, key: null })])], null).run, false, "no key, nothing to update");
});

Deno.test("notes on a paper wake the goal once a day per Topic", () => {
  const job = (notes: number) => topicJob([issueTopic({ notes, keys: ["20261130-0700"] }), livingTopic({ notes })]);
  const one = at(ISSUE_AT, [job(2)], null);
  assertEquals(one.reason, "topics: th-ohtani notes: 2 new note(s) on its paper since the last one (2026-11-29T15:10:00.000Z)");
  const two = at(ISSUE_AT + 30 * 60_000, [job(2)], one.state);
  assertEquals(two.reason.startsWith("topics: th-season notes: 2 new note(s)"), true, "the other Topic next");
  assertEquals(at(ISSUE_AT + HOUR, [job(3)], two.state).run, false, "both once today");
  assertEquals(at(ISSUE_AT + DAY, [job(3)], two.state).run, true, "and again tomorrow");
});

Deno.test("one reason at a time: a due issue, then the scan, then the rest; the others wait for the next check", () => {
  const failing = job({ status: "failed", kind: "transient", failures: 3, summary: "transport error" });
  const second = issueTopic({ thread: "th-dodgers" });
  const jobs = [failing, topicJob([livingTopic({ new: 4 }), issueTopic(), second])];
  const a = at(ISSUE_AT, jobs, null);
  assertEquals(a.reason.startsWith("topics: th-ohtani issue 20261130-0700"), true, a.reason);
  assertEquals(a.state.scan.told_failing, undefined, "the scan's reason is not given yet");
  const b = at(ISSUE_AT + 30 * 60_000, jobs, a.state);
  assertEquals(b.reason.startsWith("topics: th-dodgers issue 20261130-0700"), true, b.reason);
  const c = at(ISSUE_AT + HOUR, jobs, b.state);
  assertEquals(c.reason, "scan: job hs-scan v1 failed 3 times in a row: transient transport error");
  const d = at(ISSUE_AT + 90 * 60_000, jobs, c.state);
  assertEquals(d.reason.startsWith("topics: th-season living: 4 new"), true, d.reason);
  assertEquals(at(ISSUE_AT + 2 * HOUR, jobs, d.state).run, false, "all given");
});

Deno.test("topics: a failing job wakes the goal once per version; a Topic no longer followed is forgotten", () => {
  const failing = topicJob([], { failures: 3, status: "failed", summary: "HomeStation threads.list: transport error" });
  failing.last_run.metrics = { followed: 0, topics: null } as never;
  const first = at(ISSUE_AT, [failing], null);
  assertEquals(first.reason, "topics: job topic-scan v1 failed 3 times in a row: failed HomeStation threads.list: transport error");
  assertEquals(at(ISSUE_AT + HOUR, [failing], first.state).run, false);
  assertEquals(at(ISSUE_AT + HOUR, [{ ...failing, version: 2 }], first.state).run, true);
  const woke = at(ISSUE_AT, [topicJob([issueTopic()])], null);
  assertEquals(Object.keys(at(ISSUE_AT + HOUR, [topicJob([])], woke.state).state.topics.by), []);
});
