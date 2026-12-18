// Each branch of the check template of goal skill spider_ops (goal_skills/spider_ops/references/check.ts) with a
// hand-written ctx. spider.json comes from a fake buckyos-agent runtime under a temporary $BUCKYOS_ROOT.
// Run: deno test -A --no-config spider_ops_check_test.ts

import check from "../goal_skills/spider_ops/references/check.ts";

function assertEquals(actual: unknown, expected: unknown, message = "") {
  const a = JSON.stringify(actual);
  const e = JSON.stringify(expected);
  if (a !== e) throw new Error(`${message}\n  actual:   ${a}\n  expected: ${e}`);
}

const MIN = 60 * 1000;
const HOUR = 60 * MIN;
const DAY = 24 * HOUR;
const T0 = Date.UTC(2026, 10, 29, 8, 0, 0);
const GOAL = "g-spider";

// deno-lint-ignore no-explicit-any
type Result = { run: boolean; reason?: string; notify?: { title: string; message: string; url: string; level: string }; state: any };

const root = await Deno.makeTempDir({ prefix: "spider-check-" });
const agentRoot = `${root}/agent`;
const tools = `${root}/buckyos/bin/opendan/buckyos-agent`;
await Deno.mkdir(`${tools}/lib`, { recursive: true });
await Deno.writeTextFile(
  `${tools}/lib/runtime.ts`,
  `export async function initRuntime() {
  const spider = await Deno.readTextFile(new URL("../spider.json", import.meta.url)).catch(() => null);
  return { ownerUserId: "alice", buckyos: { getBucketClient: () => ({ fetchObject: async (bucket, key) => {
    globalThis.spiderFetches.push(bucket + " " + key);
    if (spider === null) throw Object.assign(new Error("no such key"), { code: "no_such_key" });
    return new Response(spider);
  } }) } };
}
`,
);
// deno-lint-ignore no-explicit-any
(globalThis as any).spiderFetches = [];
const fetches = () => (globalThis as unknown as { spiderFetches: string[] }).spiderFetches;
Deno.env.set("BUCKYOS_ROOT", `${root}/buckyos`);

async function library(sources: { id: string; state?: string; version?: string | null; added_by?: string }[] | null) {
  if (sources === null) return await Deno.remove(`${tools}/spider.json`).catch(() => {});
  await Deno.writeTextFile(
    `${tools}/spider.json`,
    JSON.stringify({ schema: "buckyos.spider/1", sources: sources.map((s) => ({ title: s.id.toUpperCase(), job: `src-${s.id}`, state: "active", version: "s1", added_by: "work:w-1", ...s })) }),
  );
}

async function installed(jobId: string, version: number, every: number, def: Record<string, unknown> = {}) {
  const dir = `${agentRoot}/state/goals/${GOAL}/jobs/${jobId}`;
  await Deno.mkdir(`${dir}/versions/${version}`, { recursive: true });
  await Deno.writeTextFile(`${dir}/job.json`, JSON.stringify({ job_id: jobId, version, every_secs: every }));
  await Deno.writeTextFile(`${dir}/versions/${version}/source.json`, JSON.stringify({ id: jobId.slice(4), title: jobId.slice(4).toUpperCase(), ...def }));
}

type Patch = { version?: number; enabled?: boolean; failures?: number; status?: string; kind?: string; summary?: string; metrics?: Record<string, unknown>; at?: number; none?: boolean };
const job = (id: string, patch: Patch = {}) => ({
  job_id: id,
  version: patch.version ?? 1,
  enabled: patch.enabled ?? true,
  failures: patch.failures ?? 0,
  last_run: patch.none ? null : {
    status: patch.status ?? "ok",
    ...(patch.kind ? { kind: patch.kind } : {}),
    summary: patch.summary ?? "",
    metrics: patch.metrics ?? null,
    ended_at_ms: patch.at ?? T0,
  },
});

// deno-lint-ignore no-explicit-any
const run = async (slot: number, jobs: unknown[], state: any) => (await check({ goal_id: GOAL, agent_root: agentRoot, slot_ms: slot, jobs } as never, state)) as Result;

await installed("src-news", 1, 3600, { home_url: "https://news.example.com/" });
await installed("src-blog", 2, 3600);

Deno.test("sources that sync, are paused, or wait for translation budget wake nobody", async () => {
  await library([]);
  const r = await run(T0, [
    job("src-news", { metrics: { published: 3, pending: 2, pending_reason: "translate_budget" } }),
    job("src-blog", { enabled: false, status: "failed", kind: "program", failures: 9 }),
  ], null);
  assertEquals([r.run, r.notify], [false, undefined]);
});

Deno.test("a broken source wakes the goal once per version, a stale one once until it syncs, sign-in and no model notify", async () => {
  await library([]);
  const broken = await run(T0, [job("src-news", { status: "failed", kind: "program", failures: 2, summary: "no articles in the list" })], null);
  assertEquals([broken.run, broken.reason], [true, "source news: job src-news v1 failed 2 times in a row (program): no articles in the list"]);
  assertEquals((await run(T0 + HOUR, [job("src-news", { status: "failed", kind: "program", failures: 3 })], broken.state)).run, false);
  assertEquals((await run(T0 + HOUR, [job("src-news", { version: 2, status: "failed", kind: "program", failures: 2 })], broken.state)).run, true, "the repair did not work");

  let state = (await run(T0, [job("src-news", { at: T0 })], null)).state;
  const down = job("src-news", { status: "failed", kind: "transient", failures: 5, at: T0 + 3 * HOUR, summary: "503" });
  assertEquals((await run(T0 + 3 * HOUR, [down], state)).run, false, "three periods have not passed");
  const stale = await run(T0 + 3 * HOUR + MIN, [down], state);
  assertEquals([stale.run, stale.reason?.startsWith("source news: no successful sync for 181 min (its period is 60 min)")], [true, true], stale.reason);
  state = stale.state;
  assertEquals((await run(T0 + 5 * HOUR, [down], state)).run, false, "once until it syncs again");

  const auth = await run(T0, [job("src-news", { status: "failed", kind: "auth", failures: 1 })], null);
  assertEquals([auth.run, auth.notify?.title, auth.notify?.url], [false, "NEWS: sign-in needed", "/?agent_browser=&mode=page&url=https%3A%2F%2Fnews.example.com%2F"]);
  assertEquals((await run(T0 + HOUR, [job("src-news", { status: "failed", kind: "auth", failures: 2 })], auth.state)).notify, undefined, "once per episode");
  const authNoHome = await run(T0, [job("src-blog", { version: 2, status: "failed", kind: "auth", failures: 1 })], null);
  assertEquals([authNoHome.notify?.title, authNoHome.notify?.url], ["BLOG: sign-in needed", "/?agent_browser="]);

  const noModel = await run(T0, [job("src-news", { metrics: { published: 0, pending: 8, pending_reason: "translate_config" } })], null);
  assertEquals([noModel.notify?.title, noModel.notify?.url], ["Reading sources: no model for translation", "/?agent_browser="]);
  const other = await run(T0, [job("site-reading", { status: "failed", failures: 3, kind: "program", summary: "bad" })], null);
  assertEquals([other.run, other.reason], [true, "job site-reading v1 failed 3 times in a row: program bad"]);
});

Deno.test("a version that keeps failing wakes the goal again after 6 and 24 hours while no work session runs, then not", async () => {
  await library([]);
  const failing = (failures: number) => [job("src-news", { status: "failed", kind: "program", failures, summary: "no articles in the list" })];
  // The activation it opened ran out of budget before it repaired anything or created a work session.
  const first = await run(T0, failing(2), null);
  assertEquals(first.run, true);
  assertEquals((await run(T0 + 6 * HOUR - MIN, failing(9), first.state)).run, false, "not before 6 hours");
  const busy = await check({ goal_id: GOAL, agent_root: agentRoot, slot_ms: T0 + 6 * HOUR, jobs: failing(9), active_works: ["w-repair"] } as never, first.state) as Result;
  assertEquals(busy.run, false, "a work session of the goal runs: its end wakes the goal");
  const second = await run(T0 + 6 * HOUR, failing(9), first.state);
  assertEquals([second.run, second.reason?.startsWith("source news: job src-news v1 still fails (program, 9 times in a row) since you were first woken for it at 2026-11-29T08:00:00.000Z; woken 1 time(s)")], [true, true], second.reason);
  assertEquals((await run(T0 + 6 * HOUR + 23 * HOUR, failing(30), second.state)).run, false, "24 hours after the second");
  const third = await run(T0 + 30 * HOUR, failing(31), second.state);
  assertEquals([third.run, third.reason?.includes("woken 2 time(s)")], [true, true], third.reason);
  assertEquals((await run(T0 + 30 * DAY, failing(99), third.state)).run, false, "then the hard guarantee");
  // A new version wakes it at once; a sync that passed ends the episode.
  assertEquals((await run(T0 + 30 * DAY, [job("src-news", { version: 2, status: "failed", kind: "program", failures: 2 })], third.state)).run, true);
  const ok = await run(T0 + 31 * DAY, [job("src-news", { at: T0 + 31 * DAY })], third.state);
  assertEquals((await run(T0 + 32 * DAY, failing(2), ok.state)).run, true, "a new episode");
  // The disabled job (an upgrade was asked for) is left alone.
  assertEquals((await run(T0 + 6 * HOUR, [job("src-news", { enabled: false, status: "failed", kind: "program", failures: 9 })], first.state)).run, false);
  // The state of the check before: woken once for v1, counted from now.
  const old = { sources: { news: { seen_at: T0, told: "program:1" } } };
  const upgraded = await run(T0 + DAY, failing(40), old);
  assertEquals([upgraded.run, upgraded.state.sources.news.told, upgraded.state.sources.news.program?.n], [false, undefined, 1]);
  assertEquals((await run(T0 + DAY + 6 * HOUR, failing(41), upgraded.state)).run, true);
});

Deno.test("HomeStation's sources: one notification per source per outage, the goal woken after 3 days", async () => {
  await library([]);
  const hs = (failing: { id: string; since: number; error?: string }[], extra: Record<string, unknown> = {}) =>
    job("hs-sources", {
      metrics: {
        sources: 4,
        failing_6h: failing.length,
        failing_3d: 0,
        failing: failing.map((f) => ({ id: f.id, title: `Feed ${f.id}`, kind: "rss", since: f.since, error: f.error ?? "HTTP 404" })),
        ...extra,
      },
    });
  const two = [{ id: "s-1", since: T0 - 7 * HOUR }, { id: "s-2", since: T0 - 8 * HOUR, error: "timed out" }];
  const a = await run(T0, [hs(two)], null);
  assertEquals([a.run, a.notify], [false, { title: "HomeStation cannot fetch Feed s-1: HTTP 404", message: "HomeStation keeps trying by itself. Its sources page shows the address and the error.", url: "/homestation", level: "normal" }]);
  const b = await run(T0 + 5 * MIN, [hs(two)], a.state);
  assertEquals(b.notify?.title, "HomeStation cannot fetch Feed s-2: timed out", "one per check, the next one next");
  const c = await run(T0 + 10 * MIN, [hs(two)], b.state);
  assertEquals([c.run, c.notify], [false, undefined], "nothing new: quiet");
  const recovered = await run(T0 + HOUR, [hs([two[1]])], c.state);
  assertEquals([recovered.notify, Object.keys(recovered.state.hs)], [undefined, ["s-2"]]);
  const again = await run(T0 + 9 * HOUR, [hs([{ id: "s-1", since: T0 + 2 * HOUR }, two[1]])], recovered.state);
  assertEquals(again.notify?.title, "HomeStation cannot fetch Feed s-1: HTTP 404", "a new outage of the same source");

  const long = [{ id: "s-3", since: T0 - 4 * DAY, error: "HTTP 403" }];
  const told = await run(T0, [hs(long)], null);
  assertEquals([told.run, told.notify?.title], [false, "HomeStation cannot fetch Feed s-3: HTTP 403"], "the notification first");
  const woke = await run(T0 + 5 * MIN, [hs(long)], told.state);
  assertEquals([woke.run, woke.reason], [true, "HomeStation source s-3 (Feed s-3, rss) has failed since 2026-11-25T08:00:00.000Z: HTTP 403"]);
  assertEquals((await run(T0 + 10 * MIN, [hs(long)], woke.state)).run, false, "once per outage");
  const many = await run(T0 + 15 * MIN, [hs([], { failing_6h: 25 })], woke.state);
  assertEquals(Object.keys(many.state.hs), ["s-3"], "more fail than are listed: what was seen is kept");
});

Deno.test("spider.json: an active source without a job, and a package newer than its job, wake the goal once", async () => {
  fetches().length = 0;
  await library([{ id: "news" }, { id: "new-one", added_by: "goal:g-home" }, { id: "paused", state: "paused" }]);
  const jobs = (v = 1) => [job("src-news", { version: v })];
  const first = await run(T0, jobs(), null);
  assertEquals([first.run, first.reason], [true, "source new-one (NEW-ONE): active in spider.json (package s1, added by goal:g-home) but no job src-new-one is installed: install it from _src/"]);
  assertEquals(fetches(), ["user/homestation/alice/spider _data/spider.json"]);
  const soon = await run(T0 + 5 * MIN, jobs(), first.state);
  assertEquals([soon.run, fetches().length], [false, 1], "spider.json is read every 30 minutes");
  const later = await run(T0 + 31 * MIN, jobs(), first.state);
  assertEquals([later.run, fetches().length], [false, 2], "told once");

  await library([{ id: "news", version: "s2", added_by: "goal:g-home" }, { id: "new-one", added_by: "goal:g-home" }]);
  const lag = await run(T0 + 62 * MIN, jobs(), later.state);
  assertEquals([lag.run, lag.reason], [true, "source news (NEWS): the library has package s2, added by goal:g-home, newer than s1, which job src-news v1 was installed with"]);
  const still = await run(T0 + 93 * MIN, jobs(), lag.state);
  assertEquals(still.run, false, "once per package version");
  const installedNow = await run(T0 + 124 * MIN, [...jobs(2), job("src-new-one")], still.state);
  assertEquals([installedNow.run, installedNow.state.library.news], [false, { v: "s2", job: 2, told: "lag:s2" }]);
  await library([{ id: "news", version: "s3" }, { id: "new-one" }]);
  const ours = await run(T0 + 155 * MIN, [...jobs(3), job("src-new-one")], installedNow.state);
  assertEquals(ours.run, false, "a package put and installed in the same look is no lag");

  await library(null);
  assertEquals((await run(T0, [], null)).run, false, "no spider.json yet");
  Deno.env.set("BUCKYOS_ROOT", `${root}/nowhere`);
  const none = await run(T0, [], null);
  assertEquals([none.run, none.state.spider_error], [false, "spider.json: no buckyos-agent commands on this machine"]);
  Deno.env.set("BUCKYOS_ROOT", `${root}/buckyos`);
});

Deno.test("a changed reading profile wakes the goal once a week at most", async () => {
  await library([]);
  const reading = (profile: string, opens = 9) => job("site-reading", { metrics: { profile, opens_7d: opens } });
  const first = await run(T0, [reading("tags:a,b;sources:x")], null);
  assertEquals(first.run, true);
  assertEquals((await run(T0 + 2 * DAY, [reading("tags:c;sources:y")], first.state)).run, false, "not within a week");
  assertEquals((await run(T0 + 8 * DAY, [reading("tags:b,a;sources:x")], first.state)).run, false, "the same reading in another order");
  assertEquals((await run(T0 + 8 * DAY, [reading("tags:c;sources:y")], first.state)).run, true);
  assertEquals((await run(T0, [reading("tags:c;sources:y", 3)], null)).run, false, "too few opens");
});

Deno.test("the source that read most with the model in a week wakes the goal, once a week", async () => {
  await library([]);
  const sync = (id: string, at: number, read: number, tokens = read) => job(`src-${id}`, { at, metrics: { published: 1, read_tokens: read, tokens } });
  let state = (await run(T0, [sync("news", T0, 0, 900), sync("blog", T0, 40_000)], null)).state;
  state = (await run(T0 + 5 * MIN, [sync("news", T0, 0, 900), sync("blog", T0, 40_000)], state)).state;
  assertEquals(state.spend.by.blog, { read: 40_000, tokens: 40_000, last: T0 }, "a run is counted once");
  state = (await run(T0 + DAY, [sync("news", T0 + DAY, 0, 900), sync("blog", T0 + DAY, 70_000)], state)).state;
  const week = await run(T0 + 7 * DAY, [sync("news", T0 + DAY, 0, 900), sync("blog", T0 + DAY, 70_000)], state);
  assertEquals([week.run, week.reason], [true, "source blog read with the model (ctx.read) for 110000 tokens in 7 days, of 111800 the syncs used: look for a way without the model"]);
  assertEquals([week.state.spend.from, week.state.spend.by.blog], [T0 + 7 * DAY, { read: 0, tokens: 0, last: T0 + DAY }]);
  const quiet = await run(T0 + 14 * DAY, [sync("blog", T0 + 8 * DAY, 30_000)], week.state);
  assertEquals([quiet.run, quiet.state.spend.from], [false, T0 + 14 * DAY], "below the threshold: a new week all the same");
  // A notification that goes out first leaves the week as it was: the goal is woken at the next look.
  const held = await run(T0 + 7 * DAY, [sync("blog", T0 + DAY, 70_000), job("src-news", { status: "failed", kind: "auth", failures: 1 })], state);
  assertEquals([held.run, held.notify?.title, held.state.spend.from], [false, "NEWS: sign-in needed", T0]);
  assertEquals((await run(T0 + 7 * DAY + 5 * MIN, [sync("blog", T0 + DAY, 70_000), job("src-news", { status: "failed", kind: "auth", failures: 1 })], held.state)).run, true);
});
