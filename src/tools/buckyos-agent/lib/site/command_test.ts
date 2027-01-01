import { feedProblems, SiteBucket } from "./store.ts";
import { assert, assertEquals, assertFails, fixture, memoryStore, tempDir } from "./testing.ts";
import { feedKey, SPIDER_KEY } from "./types.ts";
import type { Feed, Spider } from "./types.ts";
import type { SyncReport } from "./pipeline.ts";
import {
  configParent,
  configValue,
  decideUpgrade,
  describeCapture,
  fixtureName,
  gardenApps,
  gardenInstanceId,
  grantGarden,
  HELP,
  notAGarden,
  privateRecords,
  siteStatus,
  syncOutcome,
  withdrawUpgradeNotice,
} from "../../commands/site.ts";

const SPIDER = await fixture("site/spider.json") as Spider;
const FEED = await fixture("site/feed.json") as Feed;
const TOOL = new URL("../../aicc-tool.ts", import.meta.url).pathname;
const CONFIG = new URL("../../deno.json", import.meta.url).pathname;
const SOURCES = new URL("../../site-sources/", import.meta.url).pathname;

interface Ran {
  code: number;
  lines: string[];
  // deno-lint-ignore no-explicit-any
  result: any;
  stderr: string;
}

async function site(args: string[], env: Record<string, string> = {}, cwd?: string): Promise<Ran> {
  const out = await new Deno.Command(Deno.execPath(), {
    args: ["run", "--config", CONFIG, "--allow-net", "--allow-read", "--allow-write", "--allow-env", TOOL, "site", ...args],
    env: { ...env, NO_COLOR: "1" },
    cwd,
    stdout: "piped",
    stderr: "piped",
  }).output();
  const lines = new TextDecoder().decode(out.stdout).trimEnd().split("\n").filter(Boolean);
  let result = null;
  try {
    result = JSON.parse(lines.at(-1) ?? "");
  } catch {
    // not JSON: the caller looks at the lines
  }
  return { code: out.code, lines, result, stderr: new TextDecoder().decode(out.stderr) };
}

Deno.test("site --help lists every subcommand of the contract; bad arguments exit with 1", async () => {
  const help = await site(["--help"]);
  assertEquals([help.code, help.lines, help.stderr.trim()], [0, [], HELP]);
  for (
    const form of [
      "site init", "site status", "site match <url>", "site config get", "site config set", "site source put",
      "site source list", "site source get", "site source rm", "site try <dir>", "site sync <source>",
      "site garden grant <AppInstanceId> --sources a,b [--login] [--title ..]", "site garden revoke <AppInstanceId>",
      "site garden ls", "site preview <garden dir> [--data <dir>] [--port <n>]", "site upgrade open",
      "site upgrade close <id>", "site upgrade dismiss <id>", "site upgrade list",
      "site visits [--days 7] [--json]", "pending, pending_reason", "hs_sent", "hs_pending",
      "site reading [--days 7]", "site hs-sources", "failing_6h, failing_3d",
      "site reading --compact", "Exit codes:", "OPENDAN_JOB_RUN_ID", "user/homestation/<user>/spider",
      "site rules ls [--list feed|th-<id>] [--json]", "site rules put <file|->", "site rules test <file|->",
      "site rules rm <id>", "site rules feed <source>",
      "site capture <url> [--file <page>] [--tags a,b] [--no-translate]", "_found", "--for ..] [--goal <goal_id>]",
      "site capture => program | auth | transient",
      "site things [--days 7]", "metrics { pages, records, unchanged, skipped, enabled }", "--command \"site things\"",
    ]
  ) assert(HELP.includes(form), `the help does not mention: ${form}`);
  for (const gone of ["site template", "site events", "site supplement", "reflow.<zone>", "site.json", "--title .. ] [--language"]) {
    assert(!HELP.includes(gone), `the help still mentions: ${gone}`);
  }

  const bad: [string[], string][] = [
    [[], "a subcommand is required"],
    [["publish"], "unknown subcommand: publish"],
    [["sync"], "expected: site sync"],
    [["sync", "a", "b"], "expected: site sync"],
    [["status", "--verbose"], "unsupported option: --verbose"],
    [["try", "x", "--fixtures", "--record"], "exclude each other"],
    [["try", "x", "--limit", "0"], "--limit must be at least 1"],
    [["config", "set", "title", "not json"], "must be JSON"],
    [["source", "put", "x", "--state", "paused"], "--state must be"],
    [["upgrade", "open", "u1", "--title", "t"], "--summary is required"],
    [["template", "list"], "unknown subcommand: template"],
    [["events", "get"], "unknown subcommand: events"],
    [["supplement", "put", "x"], "unknown subcommand: supplement"],
    [["init", "--event", "x"], "unsupported option: --event"],
    [["garden", "grant", "garden-news"], "--sources is required"],
    [["garden", "revoke"], "expected: site garden"],
    [["garden", "move", "x"], "expected: site garden"],
    [["hs-sources", "x"], "expected: site hs-sources"],
    [["things", "x"], "expected: site things"],
    [["rules"], "expected: site rules"],
    [["rules", "put"], "expected: site rules"],
    [["rules", "move", "r-1"], "expected: site rules"],
    [["rules", "feed"], "expected: site rules"],
    [["upgrade", "dismiss"], "expected: site upgrade"],
    [["visits", "today"], "expected: site visits"],
    [["visits", "--days", "0"], "--days must be at least 1"],
    [["capture"], "expected: site capture <url>"],
    [["capture", "https://a.example/", "x"], "expected: site capture <url>"],
    [["capture", "https://a.example/", "--tags", "x".repeat(65)], "a tag has at most 64 characters"],
    [["capture", "https://a.example/", "--tags", Array.from({ length: 14 }, (_, n) => `t${n}`).join(",")], "at most 13 tags"],
    [["capture", "https://a.example/", "--event", "x"], "unsupported option: --event"],
    [["source", "put", "x", "--for", " "], "--for is one line of text"],
  ];
  for (const [args, text] of bad) {
    const ran = await site(args);
    assertEquals([ran.code, ran.lines.length, ran.result?.status, ran.result?.title], [1, 1, "error", "site => arg_error"], args.join(" "));
    assert(ran.result.summary.includes(text), `${args.join(" ")}: ${ran.result.summary}`);
  }
});

Deno.test("site capture says what was stored and what HomeStation did with it", () => {
  const report = {
    article: "0123456789abcdef",
    object_id: "cyfeed:aa",
    url: "https://sports.example/a",
    title: "湖人加时取胜",
    original_title: "Lakers win in overtime",
    tags: ["体育", "topic:th-lakers"],
    rev: 1,
    stored: "new" as const,
    source: "_found",
    source_title: "Example Sports",
    images: 2,
    missing_images: 1,
    removed: 0,
    homestation: { obj_id: "cyfeed:aa", state: "new" as const, replaced: null },
  };
  assertEquals(
    describeCapture(report),
    "stored 0123456789abcdef rev 1 of _found from Example Sports: 湖人加时取胜 — 2 image(s) (1 missing); tags 体育 topic:th-lakers; HomeStation: new cyfeed:aa",
  );
  assertEquals(
    describeCapture({ ...report, stored: "unchanged", homestation: { error: "connection refused", refused: false } }),
    "https://sports.example/a was captured already: the article 0123456789abcdef rev 1, unchanged; tags 体育 topic:th-lakers; HomeStation did not take it: connection refused",
  );
  assert(describeCapture({ ...report, stored: "source", source: "news-yahoo-co-jp" }).includes("of the source news-yahoo-co-jp: it stays as it is"), "source");
});

Deno.test("site rules put and test read the rule first: one that is no JSON object is an argument error", async () => {
  const dir = await tempDir({ "bad.json": "{ list: feed", "list.json": "[]" });
  try {
    const bad = await site(["rules", "put", `${dir}/bad.json`]);
    assertEquals([bad.code, bad.result.title], [1, "site => invalid"]);
    assert(bad.result.summary.includes("bad.json is not JSON"), bad.result.summary);
    const list = await site(["rules", "test", `${dir}/list.json`]);
    assertEquals([list.code, list.result.summary], [1, "a rule is a JSON object { id?, list, when, scan? }"]);
    const missing = await site(["rules", "put", `${dir}/none.json`]);
    assertEquals([missing.code, missing.result.title], [5, "site => io_failed"]);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

Deno.test("site try --record names a fixture so that every host can store it", () => {
  assertEquals(fixtureName(new URL("https://example.com/a/b?c=1"), "html", {}), "example.com_a_b_c_1.html");
  assertEquals(fixtureName(new URL("https://con/"), "html", {}), "con_.html");
  const index = { "https://example.com/a": "example.com_a.html" };
  assertEquals(fixtureName(new URL("https://example.com/A"), "html", index), "example.com_A-2.html");
  assertEquals(fixtureName(new URL("https://example.com/a"), "html", index), "example.com_a.html");
});

Deno.test("site try runs a package from its fixtures into a directory laid out like the bucket", async () => {
  const out = await tempDir();
  try {
    const ran = await site(["try", `${SOURCES}news-yahoo-co-jp`, "--fixtures", "--no-translate", "--limit", "2", "--out", out]);
    assertEquals([ran.code, ran.lines.length, ran.result.status, ran.result.title], [0, 1, "success", "site try => done"], ran.stderr);
    assert(ran.result.summary.startsWith("news-yahoo-co-jp: 3 listed, 2 new, 2 published"), ran.result.summary);
    assertEquals([ran.result.detail.ok, ran.result.detail.published.length, ran.result.detail.out], [true, 2, out]);
    const feed = JSON.parse(await Deno.readTextFile(`${out}/${feedKey("news-yahoo-co-jp")}`)) as Feed;
    assertEquals([feed.status.state, feed.items.length], ["ok", 2]);
    const article = JSON.parse(await Deno.readTextFile(`${out}/_data/a/${feed.items[0].id}.json`));
    assertEquals([article.title.o === article.title.t, article.comments.length, article.blocks.some((b: { missing?: boolean }) => b.missing)], [true, 10, true]);
    const made = JSON.parse(await Deno.readTextFile(`${out}/${SPIDER_KEY}`)) as Spider;
    assertEquals([made.schema, made.sources.map((source) => source.id), made.language, made.gardens], ["buckyos.spider/1", ["news-yahoo-co-jp"], "ja", {}]);
    assertEquals(await Deno.stat(`${out}/_job/hs_pending.json`).catch(() => null), null, "site try hands nothing to HomeStation");
  } finally {
    await Deno.remove(out, { recursive: true });
  }
});

Deno.test("site try --fixtures runs the record samples offline: the browser's and the model's answers are kept with them", async () => {
  const expected: Record<string, string[]> = {
    "shop-example": ["added product", "added product", "added order"],
    "www-eventbrite-com": ["added event"],
    "calendar-google-com": ["added event", "added event", "added event", "added event"],
    "calendar-google-com-week": ["added event", "added event", "added event"],
    "mail-google-com": ["added email", "added email"],
  };
  for (const [id, acts] of Object.entries(expected)) {
    const out = await tempDir();
    try {
      const ran = await site(["try", `${SOURCES}${id}`, "--fixtures", "--no-translate", "--out", out]);
      assertEquals([ran.code, ran.result.status], [0, "success"], `${id}: ${ran.stderr}`);
      const records = ran.result.detail.records as { act: string; type: string }[];
      assertEquals(records.map((r) => `${r.act} ${r.type}`), acts, ran.result.summary);
      assertEquals(feedProblems(JSON.parse(await Deno.readTextFile(`${out}/${feedKey(id)}`))), [], id);
    } finally {
      await Deno.remove(out, { recursive: true });
    }
  }
});

Deno.test("site try says what the check found and exits with 2 when the run fails it; a bad package is 1", async () => {
  const source = (id: string) =>
    JSON.stringify({
      schema: "buckyos.site.source/1", id, title: "T", home_url: "https://t.example/", match: [{ host: "t.example" }],
      lang: "en", kind: "blog", needs: "http",
    });
  const item = (n: number, text: string) => `{ url: "https://t.example/${n}", title: "T${n}", blocks: [{ type: "p", text: ${JSON.stringify(text)} }] }`;
  const dir = await tempDir({
    "short/source.json": source("short-example"),
    "short/extract.ts": `export default async () => ({ list: [{ url: "https://t.example/1", title: "T1" }], items: [${item(1, "too short")}, ${item(2, "short too")}, ${item(3, "x".repeat(300))}] })`,
    "login/source.json": source("login-example"),
    "login/extract.ts": `export default async () => { throw new SiteError("auth", "the page asks to sign in"); }`,
    "nosource/extract.ts": "export default async () => ({ list: [], items: [] })",
  });
  try {
    const short = await site(["try", `${dir}/short`, "--no-translate", "--out", `${dir}/out`]);
    assertEquals([short.code, short.result.status, short.result.title], [2, "error", "site try => program"], short.stderr);
    assert(short.result.summary.includes("2 of 3 articles did not pass the check"), short.result.summary);
    assert(short.result.summary.includes("rejected https://t.example/1: the body has 9 characters, fewer than 200"), short.result.summary);
    const login = await site(["try", `${dir}/login`, "--no-translate", "--out", `${dir}/out2`]);
    assertEquals([login.code, login.result.title, login.result.detail.status.state], [2, "site try => auth", "needs_login"]);
    const none = await site(["try", `${dir}/nosource`, "--no-translate"]);
    assertEquals([none.code, none.result.title, none.result.detail.problems], [1, "site => invalid", ["source.json is missing"]]);
    const missing = await site(["try", `${dir}/nowhere`, "--no-translate"]);
    assertEquals([missing.code, missing.result.title], [5, "site => io_failed"]);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

Deno.test("site preview serves a garden through lib/site/preview.ts; a directory that is no garden is an argument error", async () => {
  const dir = await tempDir({
    "garden/web/index.html": "<!doctype html><title>garden</title>",
    "garden/web/garden.json": JSON.stringify({ schema: "buckyos.garden/1", title: "G", language: "zh-CN", user: "alice", app: "garden-news.alice.bns.did@alice", home: null, columns: [] }),
    "data/_data/spider.json": JSON.stringify(SPIDER),
    "data/_data/feed/news-yahoo-co-jp.json": JSON.stringify(FEED),
  });
  const child = new Deno.Command(Deno.execPath(), {
    args: ["run", "--config", CONFIG, "--allow-net", "--allow-read", "--allow-write", "--allow-env", TOOL, "site", "preview", `${dir}/garden`, "--data", `${dir}/data`],
    stdout: "piped",
    stderr: "null",
  }).spawn();
  try {
    const reader = child.stdout.getReader();
    let text = "";
    while (!text.includes("\n")) {
      const { value, done } = await reader.read();
      if (done) break;
      text += new TextDecoder().decode(value);
    }
    reader.releaseLock();
    const started = JSON.parse(text.split("\n")[0]);
    assertEquals([started.status, started.title, started.detail.dir, started.detail.data], ["success", "site preview => serving", `${dir}/garden`, `${dir}/data`]);
    const url = started.detail.url as string;
    assert(/^http:\/\/127\.0\.0\.1:\d+\/$/.test(url), url);
    const page = await fetch(url);
    assertEquals([page.status, await page.text()], [200, "<!doctype html><title>garden</title>"]);
    const sources = await fetch(`${url}home/alice/garden/garden-news.alice.bns.did@alice/sources.json`);
    assertEquals(sources.status, 200);
    assert(((await sources.json()).sources as { id: string }[]).some((source) => source.id === "news-yahoo-co-jp"), "the data of --data");
  } finally {
    child.kill();
    await child.status;
    await child.stdout.cancel().catch(() => {});
  }
  try {
    const none = await site(["preview", `${dir}/data`, "--data", `${dir}/data`]);
    assertEquals([none.code, none.result.title], [1, "site => invalid"]);
    assert(none.result.summary.includes("web/index.html is missing"), none.result.summary);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

Deno.test("as a Goal job a failed start still ends with the job's result line", async () => {
  const cwd = await tempDir();
  try {
    const env = {
      OPENDAN_JOB_RUN_ID: "run-1",
      BUCKYOS_APPCLIENT_SESSION_TOKEN: "not-a-token",
      BUCKYOS_HOST_GATEWAY: "127.0.0.1",
      BUCKYOS_NODE_GATEWAY_PORT: "9",
      HOME: cwd,
    };
    for (const args of [["sync", "news-example-com"], ["reading", "--compact"], ["hs-sources"]]) {
      const ran = await site(args, env, cwd);
      assertEquals([ran.code, Object.keys(ran.result).sort(), ran.result.kind], [2, ["kind", "summary"], "transient"], ran.stderr);
      assert(typeof ran.result.summary === "string" && ran.result.summary.length > 0, "a summary");
    }
    // Outside a job the same failure is one AgentToolResult.
    const plain = await site(["sync", "news-example-com"], { ...env, OPENDAN_JOB_RUN_ID: "" }, cwd);
    assertEquals([plain.code, plain.result.agent_tool_protocol, plain.result.status], [2, "1", "error"]);
  } finally {
    await Deno.remove(cwd, { recursive: true });
  }
});

const report = (patch: Partial<SyncReport> = {}): SyncReport => ({
  ok: true,
  summary: "news-example-com: 8 listed, 2 new, 2 published",
  metrics: { listed: 8, new: 2, published: 2, rejected: 0, images: 3, tokens: 4200, ms: 61000, pending: 0, pending_reason: null, hs_sent: 2, hs_pending: 0, records: 0, read_tokens: 0 },
  status: { state: "ok", checked_at: 1, published_at: 1, error: null, pending: null, login_url: null },
  published: [],
  rejected: [],
  records: [],
  requests: 7,
  not_modified: 0,
  removed: 0,
  ...patch,
});

Deno.test("site sync: the job's result line as a Goal job, an AgentToolResult elsewhere; exit code by the check", () => {
  assertEquals(syncOutcome(report(), true, "mock-mt"), {
    result: {
      summary: "news-example-com: 8 listed, 2 new, 2 published",
      metrics: { listed: 8, new: 2, published: 2, rejected: 0, images: 3, tokens: 4200, ms: 61000, pending: 0, pending_reason: null, hs_sent: 2, hs_pending: 0, records: 0, read_tokens: 0 },
    },
    exitCode: 0,
  });
  // The host drops `kind` of a run that exits 0: what a check script reads of a refused translation is in the metrics.
  const waiting = { ...report().metrics, published: 0, pending: 2, pending_reason: "translate_budget" as const };
  const refused = syncOutcome(report({ kind: "budget", metrics: waiting }), true, null);
  assertEquals(
    [(refused.result as { kind: string }).kind, (refused.result as { metrics: unknown }).metrics, refused.exitCode],
    ["budget", waiting, 0],
    "a refused translation is not a failed run",
  );
  for (const kind of ["auth", "program", "transient"] as const) {
    const failed = syncOutcome(report({ ok: false, kind, summary: `news-example-com: ${kind}: why` }), true, null);
    assertEquals([failed.result, failed.exitCode], [{ summary: `news-example-com: ${kind}: why`, kind, metrics: report().metrics }, 2]);
    // deno-lint-ignore no-explicit-any
    const tool = syncOutcome(report({ ok: false, kind }), false, null) as any;
    assertEquals([tool.result.status, tool.result.title, tool.exitCode], ["error", `site sync => ${kind}`, 2]);
  }
  // deno-lint-ignore no-explicit-any
  const done = syncOutcome(report(), false, "mock-mt") as any;
  assertEquals([done.result.status, done.result.title, done.result.detail.model, done.result.detail.metrics.tokens, done.exitCode], ["success", "site sync => done", "mock-mt", 4200, 0]);
  assert(done.result.summary.includes("7 request(s), 4200 model token(s), 61s"), done.result.summary);
});

Deno.test("site config reads any field and changes only the ones that are the user's or the maintainer's", async () => {
  const spider = structuredClone(SPIDER);
  assertEquals(configValue(spider, "language"), "zh-CN");
  assertEquals(configValue(spider, "sources.news-yahoo-co-jp.every_secs"), 1800);
  assertEquals(configValue(spider, "maintainer.goal_id"), "g-20261123T020304-9c8d7e6f");
  assertEquals(Object.keys(configValue(spider, "gardens") as object), ["garden-news.alice.bns.did@alice", "garden-paid.alice.bns.did@alice"]);
  await assertFails(() => configValue(spider, "sources.nope.title"), "no sources.nope.title");

  const set = (path: string, value: unknown) => {
    const { parent, field } = configParent(spider, path);
    parent[field] = value;
  };
  set("language", "ja");
  set("topics", ["国际"]);
  set("sources.news-ycombinator-com.state", "paused");
  set("sources.news-ycombinator-com.every_secs", 7200);
  set("reading.enabled", false);
  set("limits.model_tokens_per_day", 500000);
  set("maintainer", null);
  assertEquals(
    [spider.language, spider.topics, spider.sources[1].state, spider.sources[1].every_secs, spider.reading.enabled, spider.limits.model_tokens_per_day, spider.maintainer],
    ["ja", ["国际"], "paused", 7200, false, 500000, null],
  );
  for (const path of ["title", "columns", "template.params.per_column", "gardens", "gardens.garden-news.alice.bns.did@alice", "owner_did", "schema", "sources", "sources.news-yahoo-co-jp.id", "sources.news-yahoo-co-jp.version", "sources.news-yahoo-co-jp.match", "upgrades", "updated_at", "reading"]) {
    await assertFails(() => configParent(spider, path), "is not a field site config changes");
  }
  await assertFails(() => configParent(spider, "sources.nope.title"), "no source nope");
});

Deno.test("site status shows each source with its state, and the gardens with what they may read", async () => {
  const memory = memoryStore({ [SPIDER_KEY]: JSON.stringify(SPIDER), [feedKey("news-yahoo-co-jp")]: JSON.stringify(FEED) });
  await memory.seed();
  const status = await siteStatus(new SiteBucket(memory.store, "b"), SPIDER);
  assertEquals(status.detail.sources.map((source) => [source.id, source.state, source.items]), [
    ["news-yahoo-co-jp", "ok", 3],
    ["news-ycombinator-com", "needs_upgrade", 0],
    ["www-nikkei-com", "failed", 0],
  ]);
  assertEquals(status.detail.upgrades.map((upgrade) => upgrade.id), ["hn-comments-layout"]);
  assertEquals(Object.keys(status.detail.gardens), ["garden-news.alice.bns.did@alice", "garden-paid.alice.bns.did@alice"]);
  const lines = status.summary.split("\n");
  assert(lines[0].startsWith("the Spider library (zh-CN), kept by did:bns:jarvis.alice") && lines[0].endsWith("2 garden(s)"), lines[0]);
  assert(lines[1].includes("waiting: 2 (translate_budget)"), lines[1]);
  assert(lines[3].includes("note: 正文需要订阅"), lines[3]);
  assertEquals(lines[4], 'garden garden-news.alice.bns.did@alice "日本和科技": news-yahoo-co-jp, news-ycombinator-com');
  assertEquals(lines[5], 'garden garden-paid.alice.bns.did@alice "订阅的报纸": www-nikkei-com, login sources for every visitor');
  assert(lines[6].startsWith("upgrade hn-comments-layout (news-ycombinator-com)"), lines[6]);
});

Deno.test("a garden is named by its AppInstanceId, AppId, AppDID or, for a did:bns: owner, its name", async () => {
  const alice = { user: "alice", did: "did:bns:alice" };
  for (const input of ["garden-news", "garden-news.alice.bns.did", "did:bns:garden-news.alice", "garden-news.alice.bns.did@alice"]) {
    assertEquals(gardenInstanceId(input, alice), "garden-news.alice.bns.did@alice", input);
  }
  assertEquals(gardenInstanceId("garden-news", { user: "al", did: "did:bns:alice" }), "garden-news.alice.bns.did@al");
  await assertFails(() => gardenInstanceId("garden-news", { user: "alice", did: "did:web:alice.example.com" }), "is only a name");
  await assertFails(() => gardenInstanceId("garden-news.alice.bns.did@bob", alice), "is not a garden App of alice");
  await assertFails(() => gardenInstanceId("Garden_News", alice), "is not a garden App of alice");
});

Deno.test("a garden App is known by the garden category of its AppDoc, not by its name", () => {
  const listed = {
    apps: [
      { app_instance_id: "garden-news.alice.bns.did@alice", categories: ["web", "garden"] },
      { app_instance_id: "reading.alice.bns.did@alice", categories: ["web", "garden"] },
      { app_instance_id: "garden-like.alice.bns.did@alice", categories: ["web"] },
      { app_instance_id: "garden-old.alice.bns.did@alice" },
      { app_instance_id: "garden-bob.bob.bns.did@bob", categories: ["web", "garden"] },
      "not an app",
    ],
  };
  assertEquals(gardenApps(listed, "alice"), ["garden-news.alice.bns.did@alice", "reading.alice.bns.did@alice"]);
  assertEquals(gardenApps(null, "alice"), []);
  assertEquals(notAGarden(listed, "reading.alice.bns.did@alice"), null);
  for (const [id, said] of [["garden-like", '"categories": ["web", "garden"]'], ["garden-old", "does not declare itself a garden"], ["garden-gone", "is not installed"]]) {
    const problem = notAGarden(listed, `${id}.alice.bns.did@alice`);
    assert(problem?.includes(said), `${id}: ${problem}`);
  }
});

Deno.test("a garden is granted the sources it may read, which must be the library's; at most 32 gardens", async () => {
  const spider = structuredClone(SPIDER);
  const T = 1764100000000;
  const granted = grantGarden(spider, "garden-tech.alice.bns.did@alice", { sources: ["news-ycombinator-com", "news-ycombinator-com"], login: false, by: "did:bns:alice", now: T });
  assertEquals(granted, {
    id: "garden-tech.alice.bns.did@alice",
    garden: { title: "garden-tech", sources: ["news-ycombinator-com"], login: false, granted_at: T, granted_by: "did:bns:alice" },
  });
  // Granting again replaces what it may read; the title stays unless a new one is given.
  spider.gardens["garden-tech.alice.bns.did@alice"].title = "科技";
  const again = grantGarden(spider, "garden-tech.alice.bns.did@alice", { sources: ["www-nikkei-com"], login: true, by: "did:bns:jarvis.alice", now: T + 1 });
  assertEquals([again.garden.title, again.garden.sources, again.garden.login, again.garden.granted_by], ["科技", ["www-nikkei-com"], true, "did:bns:jarvis.alice"]);
  await assertFails(() => grantGarden(spider, "garden-x.alice.bns.did@alice", { sources: ["news-yahoo-co-jp", "nowhere-example"], login: false, by: "a", now: T }), "no source nowhere-example");
  for (let n = Object.keys(spider.gardens).length; n < 32; n += 1) {
    grantGarden(spider, `garden-${n}.alice.bns.did@alice`, { sources: [], login: false, by: "a", now: T });
  }
  await assertFails(() => grantGarden(spider, "garden-33.alice.bns.did@alice", { sources: [], login: false, by: "a", now: T }), "32 gardens already");
  assertEquals(grantGarden(spider, "garden-tech.alice.bns.did@alice", { sources: [], login: false, by: "a", now: T }).garden.sources, [], "one that is there is changed");
});

Deno.test("a source that brings in orders, mails or the owner's calendar is not for a garden", () => {
  const entry = (type: string, section: string) => ({ ...FEED.items[0], type, section, record: "0123456789abcdef" });
  const feed = (...list: ReturnType<typeof entry>[]) => ({ ...FEED, items: [FEED.items[0], ...list] }) as Feed;
  assertEquals(privateRecords(null), null);
  assertEquals(privateRecords(FEED), null);
  assertEquals(privateRecords(feed(entry("product", "listing"), entry("event", "listing"))), null);
  assertEquals(privateRecords(feed(entry("order", "orders"))), "orders");
  assertEquals(privateRecords(feed(entry("email", "inbox"))), "mails");
  assertEquals(privateRecords(feed(entry("event", "calendar"))), "the user's calendar");
});

Deno.test("the help tells to give the reading job a directory with a file in it", () => {
  assert(!HELP.includes("--dir <empty dir>"), "a job is not installed from an empty directory");
  assert(HELP.includes("a directory with one file in it"), "what the directory has to be");
});

Deno.test("an upgrade request is closed when the upgrade was made and dismissed when the user declined", async () => {
  const spider = structuredClone(SPIDER);
  const dismissed = decideUpgrade(spider, "hn-comments-layout", "dismissed", 1764100000000);
  assertEquals([dismissed.state, dismissed.decided_at, spider.upgrades[0].state], ["dismissed", 1764100000000, "dismissed"]);
  assertEquals(decideUpgrade(spider, "hn-comments-layout", "closed", 1764100000001).state, "closed");
  await assertFails(() => decideUpgrade(spider, "no-such", "dismissed"), "there is no upgrade request no-such");
});

Deno.test("closing an upgrade request withdraws the notification sent for it, found again by its key, as resolved; a failure leaves the request closed", async () => {
  const spider = structuredClone(SPIDER);
  const closed = decideUpgrade(spider, "hn-comments-layout", "closed", 1764100000000);
  const calls: { method: string; params: unknown }[] = [];
  const service = (answers: unknown[]) => <T>(method: string, params: unknown): Promise<T> => {
    calls.push({ method, params });
    const answer = answers.shift();
    return answer instanceof Error ? Promise.reject(answer) : Promise.resolve(answer as T);
  };
  const agent = "did:bns:jarvis";
  assertEquals(
    await withdrawUpgradeNotice(closed, agent, service([{ notify_id: "nt-1", status: "read" }, { notify_id: "nt-1", status: "canceled" }]), "work-1"),
    "its notification is withdrawn as resolved",
  );
  assertEquals(calls, [
    {
      method: "notify.send",
      params: {
        request: {
          to_user: "",
          kind: "notice",
          level: "quiet",
          prompt: { title: closed.title },
          source: { goal_id: closed.goal_id, link: `/?agent_browser=${agent}&upgrade=hn-comments-layout`, session_id: "work-1" },
          idempotency_key: `upgrade:${closed.goal_id}:hn-comments-layout`,
        },
      },
    },
    { method: "notify.cancel", params: { notify_id: "nt-1", reason: "resolved" } },
  ]);

  calls.length = 0;
  const refused = new Error(JSON.stringify({ kind: "no_permission", message: "notify.cancel is not this session's" }));
  assertEquals(
    await withdrawUpgradeNotice(closed, agent, service([{ notify_id: "nt-1" }, refused])),
    "its notification stays: notify.cancel is not this session's",
  );
  assertEquals(calls.map((call) => call.method), ["notify.send", "notify.cancel"]);
  assertEquals((calls[0].params as { request: { source: unknown } }).request.source, { goal_id: closed.goal_id, link: `/?agent_browser=${agent}&upgrade=hn-comments-layout` });
  assertEquals(await withdrawUpgradeNotice(closed, agent, null), "its notification stays: this session does not reach the Agent Service");
  assertEquals(await withdrawUpgradeNotice(closed, undefined, service([])), "its notification stays: this session does not reach the Agent Service");
  assertEquals(closed.state, "closed");
});

Deno.test("site visits asks this Agent's browser service and says when recording is off or the service is out of reach", async () => {
  const DAY = 86_400_000;
  const calls: { method: string; params: { since_ms: number }; token: string }[] = [];
  const answers: unknown[] = [
    {
      result: {
        enabled: true,
        visits: [
          { url: "https://www.itmedia.co.jp/news/articles/1.html", title: "ITmedia の記事", first_at_ms: 1764000000000, last_at_ms: 1764003600000, dwell_ms: 95000, count: 2 },
          { url: "https://example.org/blog/a", title: "", first_at_ms: 1763990000000, last_at_ms: 1763990060000, dwell_ms: 61000, count: 1 },
          { url: "https://www.itmedia.co.jp/", title: "ITmedia", first_at_ms: 1763980000000, last_at_ms: 1763980005000, dwell_ms: 4000, count: 3 },
        ],
      },
    },
    { result: { enabled: false, visits: [] } },
    { error: JSON.stringify({ kind: "no_permission", code: "no_permission", message: "browser.visits is the owner's and this Agent's" }) },
  ];
  const server = Deno.serve({ hostname: "127.0.0.1", port: 0, onListen: () => {} }, async (request) => {
    const body = await request.json();
    calls.push({ method: body.method, params: body.params, token: body.sys[1] });
    return Response.json(answers.shift());
  });
  const env = { OPENDAN_BROWSER_RPC: `http://127.0.0.1:${server.addr.port}/kapi/agent`, BUCKYOS_APPCLIENT_SESSION_TOKEN: "token-1" };
  try {
    const before = Date.now();
    const shown = await site(["visits", "--days", "3"], env);
    assertEquals([shown.code, shown.result.status, shown.result.title], [0, "success", "site visits => done"], shown.stderr);
    assertEquals([calls[0].method, calls[0].token], ["browser.visits", "token-1"]);
    assert(Math.abs(calls[0].params.since_ms - (before - 3 * DAY)) < 60_000, `since_ms ${calls[0].params.since_ms}`);
    const at = (ms: number) => new Date(ms).toISOString();
    assertEquals(shown.result.summary.split("\n"), [
      "recording is on; 3 page(s) on 2 host(s) in the last 3 day(s)",
      `host www.itmedia.co.jp  2 page(s), 5 visit(s), 99s, last ${at(1764003600000)}`,
      `host example.org  1 page(s), 1 visit(s), 61s, last ${at(1763990060000)}`,
      `https://www.itmedia.co.jp/news/articles/1.html  "ITmedia の記事"  2 visit(s), 95s, last ${at(1764003600000)}`,
      `https://example.org/blog/a  (no title)  1 visit(s), 61s, last ${at(1763990060000)}`,
      `https://www.itmedia.co.jp/  "ITmedia"  3 visit(s), 4s, last ${at(1763980005000)}`,
    ]);
    assertEquals(at(1764003600000), "2025-11-24T17:00:00.000Z");
    assertEquals([shown.result.detail.enabled, shown.result.detail.days, shown.result.detail.visits.length, shown.result.detail.hosts[0]], [
      true,
      3,
      3,
      { host: "www.itmedia.co.jp", pages: 2, count: 5, dwell_ms: 99000, last_at_ms: 1764003600000 },
    ]);

    const off = await site(["visits", "--json"], env);
    assertEquals([off.code, JSON.parse(off.result.summary), off.result.detail.enabled], [0, { days: 7, enabled: false, hosts: [], visits: [] }, false]);
    const plain = (await import("./visits.ts")).describeVisits({ enabled: false, visits: [] }, 7).summary;
    assert(plain.startsWith("recording is switched off (the owner turned it off)") && plain.endsWith("nothing was recorded in the last 7 day(s)"), plain);

    const refused = await site(["visits"], env);
    assertEquals([refused.code, refused.result.title, refused.result.detail.error_code], [2, "site visits => no_permission", "no_permission"]);
  } finally {
    await server.shutdown();
  }

  // Not on the Agent's own runtime, or the service does not answer: the same, plain answer.
  const nowhere = await site(["visits"], { OPENDAN_BROWSER_RPC: "", BUCKYOS_APPCLIENT_SESSION_TOKEN: "" });
  assertEquals([nowhere.code, nowhere.result.status, nowhere.result.title], [2, "error", "site visits => no_browser"]);
  assert(nowhere.result.summary.includes("not reachable from this runtime") && nowhere.result.summary.includes("$OPENDAN_BROWSER_RPC"), nowhere.result.summary);
  const down = await site(["visits"], { OPENDAN_BROWSER_RPC: `http://127.0.0.1:${server.addr.port}/kapi/agent`, BUCKYOS_APPCLIENT_SESSION_TOKEN: "token-1" });
  assertEquals([down.code, down.result.title], [2, "site visits => no_browser"]);
  assert(down.result.summary.includes("cannot reach the Agent Service"), down.result.summary);
  // As a Goal job, site things says so in its result line.
  const away = await site(["things"], { OPENDAN_BROWSER_RPC: "", BUCKYOS_APPCLIENT_SESSION_TOKEN: "" });
  assertEquals([away.code, away.result.title], [2, "site things => no_browser"]);
  const dir = await tempDir();
  try {
    const job = await site(["things"], { OPENDAN_JOB_RUN_ID: "r1", OPENDAN_BROWSER_RPC: "", BUCKYOS_APPCLIENT_SESSION_TOKEN: "" }, dir);
    assertEquals([job.code, job.result.kind], [2, "program"]);
    assert(job.result.summary.includes("not reachable from this runtime"), job.result.summary);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});
