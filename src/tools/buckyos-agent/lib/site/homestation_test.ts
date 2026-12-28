import { describeRule, describeRuleTest, feedRule, feedsSource, homestation, hsSourcesReport, refusedObject } from "./homestation.ts";
import type { HsSource, Rule } from "./homestation.ts";
import { assertEquals, assertFails, fakeHomeStation, fixture } from "./testing.ts";
import type { Article } from "./types.ts";

const HOUR = 3_600_000;
const NOW = 1764100000000;

Deno.test("the calls to the owner's HomeStation name the owner as home", async () => {
  const sent: [string, unknown][] = [];
  const answers: Record<string, unknown> = {
    "capture.put": { obj_id: "cyfeed:1", state: "new", replaced: null },
    "capture.held": { held: ["cyfeed:1"] },
    "sources.list": { sources: [{ id: "src-1", name: "Feed", kind: "rss" }], intents: [] },
  };
  const hs = homestation({ call: (method, params) => (sent.push([method, params]), Promise.resolve(answers[method])) }, "alice");
  const article = await fixture("site/article.json") as Article;
  const spider = { source: article.source, source_title: "雅虎日本", needs: "http" as const, article: article.id, url: article.url };
  assertEquals(await hs.put({ object: article.object, spider }), answers["capture.put"]);
  const many = Array.from({ length: 600 }, (_, n) => `cyfeed:${n}`);
  assertEquals([await hs.held(many), await hs.held([])], [["cyfeed:1", "cyfeed:1"], []]);
  assertEquals((await hs.sources()).map((source) => source.id), ["src-1"]);
  assertEquals(sent.map(([method]) => method), ["capture.put", "capture.held", "capture.held", "sources.list"]);
  assertEquals(sent[0][1], { home: "alice", object: article.object, spider });
  assertEquals(
    sent.slice(1, 3).map(([, params]) => params as { home: string; obj_ids: string[] }).map((ask) => [ask.home, ask.obj_ids.length]),
    [["alice", 500], ["alice", 100]],
  );
  assertEquals(sent[3][1], { home: "alice" });

  // A HomeStation that does not answer fails the call in time.
  const silent = homestation({ call: () => new Promise(() => {}) }, "alice", 20);
  const late = await silent.sources().then(() => null, (err) => err);
  assertEquals([late?.code, refusedObject(late)], ["timeout", false]);

  assertEquals(refusedObject(new Error("RPC call error: bad_request: publisher is not the owner")), true);
  assertEquals(refusedObject(Object.assign(new Error("x"), { code: "bad_request" })), true);
  for (const message of ["RPC call error: forbidden: homestation.agentNotAllowed: read-only", "RPC call failed: connection refused", "RPC call error: unavailable: busy"]) {
    assertEquals(refusedObject(new Error(message)), false, message);
  }
});

Deno.test("hs-sources: HomeStation's own fetching sources failing for more than 6 hours, longest first", () => {
  const source = (id: string, patch: Partial<HsSource>): HsSource => ({ id, name: `Name ${id}`, kind: "rss", paused: false, ...patch });
  const error = (at: number, reason = "HTTP 503") => ({ at, reason });
  const listed: HsSource[] = [
    source("ok", { lastSuccessAt: NOW - HOUR, lastError: null }),
    source("short", { lastSuccessAt: NOW - 5 * HOUR, lastError: error(NOW - HOUR) }),
    source("day", { lastSuccessAt: NOW - 30 * HOUR, lastError: error(NOW - HOUR, "timeout") }),
    source("week", { kind: "website", lastSuccessAt: NOW - 7 * 24 * HOUR, lastError: error(NOW - HOUR, "the page moved") }),
    source("paused", { paused: true, lastSuccessAt: NOW - 7 * 24 * HOUR, lastError: error(NOW - HOUR) }),
    source("friend", { kind: "person", lastSuccessAt: NOW - 7 * 24 * HOUR, lastError: error(NOW - HOUR) }),
    source("made", { createdAt: NOW - 8 * HOUR, lastError: error(NOW - HOUR) }),
    source("never", { lastError: error(NOW - 2 * HOUR) }),
  ];
  const first = hsSourcesReport(listed, NOW, {});
  assertEquals(first.metrics, {
    sources: 7,
    failing_6h: 3,
    failing_3d: 1,
    failing: [
      { id: "week", title: "Name week", kind: "website", since: NOW - 7 * 24 * HOUR, error: "the page moved" },
      { id: "day", title: "Name day", kind: "rss", since: NOW - 30 * HOUR, error: "timeout" },
      { id: "made", title: "Name made", kind: "rss", since: NOW - 8 * HOUR, error: "HTTP 503" },
    ],
  });
  // A source that never fetched and gives no time it was made: failing from when this job first saw it.
  assertEquals(first.seen, { never: NOW - 2 * HOUR });
  const later = hsSourcesReport(listed, NOW + 5 * HOUR, first.seen);
  assertEquals(later.metrics.failing.map((entry) => [entry.id, entry.since]).at(-1), ["never", NOW - 2 * HOUR]);
  assertEquals(later.metrics.failing_6h, 5);
  assertEquals(
    later.summary.split("\n")[0],
    "HomeStation fetches 7 source(s); 5 failing for more than 6 hours, 1 for more than 3 days",
  );
  // Fetching again ends it: nothing is kept of it.
  const recovered = listed.map((entry) => entry.id === "never" ? { ...entry, lastError: null, lastSuccessAt: NOW } : entry);
  assertEquals(hsSourcesReport(recovered, NOW + 6 * HOUR, later.seen).seen, {});

  const many = Array.from({ length: 25 }, (_, n) => source(`s${n}`, { lastSuccessAt: NOW - (10 + n) * HOUR, lastError: error(NOW) }));
  const capped = hsSourcesReport(many, NOW, {}).metrics;
  assertEquals([capped.failing_6h, capped.failing.length, capped.failing[0].id], [25, 20, "s24"]);
});

Deno.test("site rules: the rules of the owner's HomeStation, named by home like every call", async () => {
  const sent: [string, unknown][] = [];
  const rule: Rule = { id: "r-1", list: "feed", when: { sources: ["news-yahoo-co-jp"] }, by: "agent", rev: 1 };
  const answers: Record<string, unknown> = {
    "rules.list": { rules: [rule] },
    "rules.put": { rule, backfilled: 4 },
    "rules.test": { hits: [{ obj_id: "cyfeed:1", title: "T", source: "news-yahoo-co-jp", why: "来源 news-yahoo-co-jp" }], total: 3, need_scan: 1 },
    "rules.delete": { ok: true },
  };
  const hs = homestation({ call: (method, params) => (sent.push([method, params]), Promise.resolve(answers[method])) }, "alice");
  assertEquals(await hs.rules.list("feed"), [rule]);
  await hs.rules.list();
  assertEquals(await hs.rules.put({ list: "feed", when: { sources: ["news-yahoo-co-jp"] } }), { rule, backfilled: 4 });
  assertEquals((await hs.rules.test(rule)).total, 3);
  assertEquals(await hs.rules.delete("r-1"), true);
  assertEquals(sent, [
    ["rules.list", { home: "alice", list: "feed" }],
    ["rules.list", { home: "alice" }],
    ["rules.put", { home: "alice", rule: { list: "feed", when: { sources: ["news-yahoo-co-jp"] } } }],
    ["rules.test", { home: "alice", rule }],
    ["rules.delete", { home: "alice", id: "r-1" }],
  ]);
  assertEquals(
    describeRule({ id: "r-2", list: "th-1", when: { keywords_any: ["大谷", "Ohtani"], within_days: 30 }, scan: { criterion: "关于大谷的比赛" }, by: "wizard", rev: 2 }),
    "r-2 → th-1  keywords_any: 大谷, Ohtani; within 30 day(s); scan: 关于大谷的比赛  (by wizard, rev 2)",
  );
  assertEquals(describeRuleTest(answers["rules.test"] as never).split("\n"), [
    "3 object(s) match now, 1 shown; 1 wait for a scan",
    "cyfeed:1  news-yahoo-co-jp  T — 来源 news-yahoo-co-jp",
  ]);
});

Deno.test("site rules feed: one rule sends a source to the default Feed, unless one does already", async () => {
  const hs = fakeHomeStation({
    rules: [
      { id: "r-1", list: "feed", when: { sources: ["news-ycombinator-com"], keywords_any: ["Rust"] }, by: "agent", rev: 1 },
      { id: "r-2", list: "th-1", when: { sources: ["news-yahoo-co-jp"] }, by: "wizard", rev: 1 },
    ],
  });
  const first = await feedRule(hs.homestation, "news-yahoo-co-jp");
  assertEquals(first, {
    rule: { list: "feed", when: { sources: ["news-yahoo-co-jp"] }, by: "agent", id: "r-3", rev: 1, updated_at: 1 },
    backfilled: 2,
    existed: false,
  });
  const again = await feedRule(hs.homestation, "news-yahoo-co-jp");
  assertEquals([again.existed, again.rule.id, hs.state.rules.length], [true, "r-3", 3]);
  // A rule of the Feed that narrows the source by keywords does not take all of it; one for two sources does.
  assertEquals((await feedRule(hs.homestation, "news-ycombinator-com")).existed, false);
  hs.state.rules.push({ id: "r-9", list: "feed", when: { sources: ["a-b", "news-web-nhk"], within_days: 7 } });
  assertEquals((await feedRule(hs.homestation, "news-web-nhk")).existed, true);
  assertEquals(feedsSource({ list: "feed", when: { sources: ["a-b"] }, scan: { criterion: "x" } }, "feed", "a-b"), false);
  assertEquals(hs.calls.filter((call) => call.startsWith("rules.put")), ["rules.put new", "rules.put new"]);

  // What HomeStation refuses comes back as its error.
  await assertFails(() => hs.homestation.rules.put({ list: "feed", when: {} }), "homestation.rules.emptyWhen");
});
