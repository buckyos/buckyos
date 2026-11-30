import { reflowAddress } from "../reflow.ts";
import {
  articleAddress,
  articleProblems,
  displayState,
  expiryOf,
  feedProblems,
  IMMUTABLE,
  isAppInstanceId,
  isReadRecord,
  isSourceId,
  SiteBucket,
  sourceDefProblems,
  sourceOfUrl,
  spiderProblems,
} from "./store.ts";
import { assert, assertEquals, assertFails, fixture, memoryStore } from "./testing.ts";
import { SiteError, SPIDER_KEY, spiderBucketId } from "./types.ts";
import type { Feed, Spider } from "./types.ts";

const SPIDER = await fixture("site/spider.json") as Spider;
const FEED = await fixture("site/feed.json") as Feed;
const ARTICLE = await fixture("site/article.json") as Record<string, unknown>;
const clone = <T>(value: T): T => structuredClone(value);

function one(problems: string[], includes: string, what: unknown): void {
  if (problems.length !== 1 || !problems[0].includes(includes)) {
    throw new Error(`${JSON.stringify(what)}: expected one problem with "${includes}", got ${JSON.stringify(problems)}`);
  }
}

Deno.test("the shared samples are valid; the library is HomeStation's per-user bucket", async () => {
  assertEquals(spiderProblems(SPIDER), []);
  assertEquals(feedProblems(FEED), []);
  assertEquals(articleProblems(ARTICLE), []);
  for (const record of await fixture("site/read_batch.json") as unknown[]) assertEquals(isReadRecord(record), true);
  assertEquals(spiderBucketId("alice"), "user/homestation/alice/spider");
});

Deno.test("an article id is the page of phase 1: same algorithm, same vectors", async () => {
  const vectors = await fixture("reflow_vectors.json") as { normalize: { url: string; normalized: string; page: string }[] };
  for (const vector of vectors.normalize) {
    assertEquals(await articleAddress(vector.url), { url: vector.normalized, id: vector.page }, vector.url);
    assertEquals((await reflowAddress(vector.url)).page, vector.page);
  }
  assertEquals((await articleAddress(ARTICLE.url as string)).id, ARTICLE.id);
  await assertFails(() => articleAddress("ftp://example.com/a"), "http(s)");
});

Deno.test("a source id is 1-48 of a-z, 0-9 and dashes, not at the ends", () => {
  for (const id of ["a", "news-yahoo-co-jp", "a".repeat(48), "0-9"]) assertEquals(isSourceId(id), true, id);
  for (const id of ["", "-a", "a-", "A", "a_b", "a.b", "a".repeat(49), "_supplement"]) assertEquals(isSourceId(id), false, id);
  for (const id of ["garden-news.alice.bns.did@alice", "filebrowser.buckyos.bns.did@bob_2", "garden.example.com@a.b"]) {
    assertEquals(isAppInstanceId(id), true, id);
  }
  for (
    const id of [
      "garden-news", "garden-news@alice", "garden-news.alice.bns.did", "@alice", "garden.x@", "Garden.x@alice",
      "a.b@c@d", "garden news.x@alice", "garden_news.alice.bns.did@alice", "-garden.alice.bns.did@alice",
    ]
  ) {
    assertEquals(isAppInstanceId(id), false, id);
  }
});

Deno.test("spider.json is checked field by field", () => {
  const bad: [(spider: Spider) => void, string][] = [
    [(s) => (s as unknown as { schema: string }).schema = "buckyos.site/1", "schema"],
    [(s) => s.owner_did = "alice", "owner_did"],
    [(s) => s.topics = Array.from({ length: 17 }, (_, i) => `t${i}`), "topics"],
    [(s) => s.topics = ["a", "a"], "topics"],
    [(s) => (s.sources[0].id = "News", s.gardens = {}), "sources[0].id"],
    [(s) => s.sources[0].job = "job-1", "sources[0].job"],
    [(s) => s.sources[0].version = "v1", "sources[0].version"],
    [(s) => s.sources[0].every_secs = 299, "sources[0].every_secs"],
    [(s) => s.sources[0].comments = 11, "sources[0].comments"],
    [(s) => s.sources[0].match = [{ host: "News.Yahoo.co.jp" }], "sources[0].match[0].host"],
    [(s) => s.sources[0].match = [{ host: "news.yahoo.co.jp", path: "x" }], "sources[0].match[0].path"],
    [(s) => s.sources[0].state = "ok" as "active", "sources[0].state"],
    [(s) => s.sources[1].id = s.sources[0].id, "listed twice"],
    [(s) => s.upgrades[0].state = "done" as "open", "upgrades[0].state"],
    [(s) => (s.reading as unknown as { enabled: string }).enabled = "yes", "reading.enabled"],
    [(s) => s.limits.translate_tokens_per_day = -1, "limits"],
    [(s) => s.maintainer = { agent: "", goal_id: "g" }, "maintainer"],
    [(s) => s.updated_at = 1.5, "updated_at"],
    [(s) => (s as unknown as { gardens: unknown }).gardens = [], "gardens must map"],
    [(s) => s.gardens["garden-news.alice.bns.did@alice"].sources = ["www-example-com"], "www-example-com is not a source of the library"],
    [(s) => s.gardens["garden-news.alice.bns.did@alice"].login = "no" as unknown as boolean, "login"],
    [(s) => s.gardens["garden-news.alice.bns.did@alice"].title = "", "title"],
    [(s) => s.gardens["garden-news.alice.bns.did@alice"].granted_by = "", "granted_by"],
    [(s) => s.gardens["garden-news"] = { ...s.gardens["garden-news.alice.bns.did@alice"] }, "the key must be an AppInstanceId"],
    [(s) => {
      for (let n = 0; n < 31; n += 1) s.gardens[`garden-${n}.alice.bns.did@alice`] = { ...s.gardens["garden-news.alice.bns.did@alice"] };
    }, "at most 32"],
  ];
  for (const [change, field] of bad) {
    const spider = clone(SPIDER);
    change(spider);
    const problems = spiderProblems(spider);
    // The duplicate id also breaks the job name of that entry.
    if (field === "listed twice") assert(problems.some((problem) => problem.includes(field)), JSON.stringify(problems));
    else one(problems, field, field);
  }
  const bare = clone(SPIDER);
  bare.maintainer = null;
  bare.sources[0].version = null;
  bare.gardens = { "garden-empty.alice.bns.did@alice": { ...SPIDER.gardens["garden-news.alice.bns.did@alice"], sources: [] } };
  assertEquals(spiderProblems(bare), []);
  one(spiderProblems({ ...clone(SPIDER), gardens: undefined }), "gardens", "gardens");
  assertEquals(spiderProblems([]), ["spider.json is not a JSON object"]);
});

Deno.test("a feed is checked field by field", () => {
  const bad: [(feed: Feed) => void, string][] = [
    [(f) => f.source = "_x", "source"],
    [(f) => f.status.state = "paused" as "ok", "status.state"],
    [(f) => f.status.checked_at = "now" as unknown as number, "checked_at"],
    [(f) => f.status.error = { kind: "budget" as "auth", message: "x", at: 1 }, "status.error"],
    [(f) => f.status.pending = { count: 0, reason: "time", message: "" }, "status.pending"],
    [(f) => f.status.pending = { count: 2, reason: "tired" as "time", message: "" }, "status.pending"],
    [(f) => f.status.pending = { count: 2, reason: "translate" as "time", message: "" }, "status.pending"],
    [(f) => f.status.login_url = "https://news.yahoo.co.jp/", "login_url"],
    [(f) => f.items[0].id = "xyz", "items[0].id"],
    [(f) => f.items[0].object_id = "cyfile:00", "items[0].object_id"],
    [(f) => f.items[0].image = "img/a.jpg", "items[0].image"],
    [(f) => f.items[0].tags = ["a", "b", "c", "d"], "items[0].tags"],
    [(f) => f.items[0].rev = 0, "items[0].rev"],
    [(f) => f.items = Array.from({ length: 101 }, () => f.items[0]), "at most 100"],
  ];
  for (const [change, field] of bad) {
    const feed = clone(FEED);
    change(feed);
    one(feedProblems(feed), field, field);
  }
  const login = clone(FEED);
  login.status.state = "needs_login";
  login.status.login_url = "https://news.yahoo.co.jp/";
  assertEquals(feedProblems(login), []);
  for (const reason of ["translate_budget", "translate_config", "translate_failed", "time", "images"] as const) {
    const waiting = clone(FEED);
    waiting.status.pending = { count: 1, reason, message: "" };
    assertEquals(feedProblems(waiting), [], reason);
  }
});

Deno.test("an article is checked field by field, its shell with the FeedObject rules", () => {
  type A = Record<string, unknown> & { blocks: Record<string, unknown>[]; object: Record<string, unknown> };
  const bad: [(article: A) => void, string][] = [
    [(a) => a.id = "7EEC8758D56A244A", "id"],
    [(a) => a.source = "Yahoo", "source"],
    [(a) => a.rev = 0, "rev"],
    [(a) => a.title = { o: "x" }, "title"],
    [(a) => a.tags = ["a", "b", "c", "d"], "tags"],
    [(a) => a.blocks[0] = { type: "p", text: "plain" }, "blocks[0]"],
    [(a) => a.blocks[0] = { type: "video" }, "blocks[0]"],
    [(a) => a.blocks[1].src = "https://example.com/a.jpg", "blocks[1]"],
    [(a) => a.blocks.find((b) => b.missing)!.src = "_data/img/" + "a".repeat(64) + ".jpg", "missing"],
    [(a) => a.comments = [{ author: "x", text: { o: "", t: "" } }], "comments"],
    [(a) => a.links = [{ url: "javascript:alert(1)", text: { o: "", t: "" } }], "links"],
    [(a) => a.images = { "x": { key: "k", w: 1, h: 1 } }, "images"],
    [(a) => a.thumb = "thumb.jpg", "thumb"],
    [(a) => a.source = "_supplement", "source"],
    [(a) => a.object.publisher = "alice", "object: publisher"],
    [(a) => a.object.wraps = "https://example.com/a.md", "object: wraps"],
  ];
  for (const [change, field] of bad) {
    const article = clone(ARTICLE) as A;
    change(article);
    one(articleProblems(article), field, field);
  }
});

Deno.test("source.json is checked", () => {
  const def = {
    schema: "buckyos.site.source/1",
    id: "news-example-com",
    title: "Example",
    home_url: "https://news.example.com/",
    match: [{ host: "news.example.com", path: "/a/*" }],
    lang: "ja",
    kind: "news",
    needs: "http",
  };
  assertEquals(sourceDefProblems(def), []);
  assertEquals(sourceDefProblems({ ...def, every_secs: 1800, max_new: 5, keep_days: 7, comments: 0, check: { min_chars: 50 } }), []);
  one(sourceDefProblems({ ...def, schema: "x" }), "schema", "schema");
  one(sourceDefProblems({ ...def, id: "News" }), "id", "id");
  one(sourceDefProblems({ ...def, home_url: "news.example.com" }), "home_url", "home_url");
  one(sourceDefProblems({ ...def, match: [] }), "match", "match");
  one(sourceDefProblems({ ...def, kind: "video" }), "kind", "kind");
  one(sourceDefProblems({ ...def, needs: "vpn" }), "needs", "needs");
  one(sourceDefProblems({ ...def, every_secs: 60 }), "every_secs", "every_secs");
  one(sourceDefProblems({ ...def, check: { median_ratio: 2 } }), "check", "check");
});

Deno.test("what a source shows as is composed from spider.json, its upgrades and its feed", () => {
  const spider = clone(SPIDER);
  const [yahoo, hn, nikkei] = spider.sources;
  assertEquals(displayState(spider, yahoo, FEED), "ok");
  assertEquals(displayState(spider, yahoo, null), "preparing");
  assertEquals(displayState(spider, hn, FEED), "needs_upgrade");
  assertEquals(displayState(spider, nikkei, FEED), "failed");
  hn.state = "paused";
  assertEquals(displayState(spider, hn, FEED), "paused");
  spider.upgrades[0].state = "dismissed";
  hn.state = "active";
  const login = clone(FEED);
  login.status.state = "needs_login";
  assertEquals(displayState(spider, hn, login), "needs_login");
  yahoo.state = "preparing";
  assertEquals(displayState(spider, yahoo, FEED), "preparing");

  assertEquals(sourceOfUrl(SPIDER, "https://news.yahoo.co.jp/articles/abc#x")?.id, "news-yahoo-co-jp");
  assertEquals(sourceOfUrl(SPIDER, "https://example.org/"), null);
  assertEquals(sourceOfUrl(SPIDER, "not a url"), null);
});

Deno.test("spider.json is written with If-Match; a change made in between is read and changed again", async () => {
  const memory = memoryStore();
  const bucket = new SiteBucket(memory.store, "b");
  assertEquals(await bucket.spider(), null);
  assertEquals(await bucket.createSpider(clone(SPIDER)), true);
  assertEquals(await bucket.createSpider(clone(SPIDER)), false, "a second create must not overwrite");

  // Somebody else grants a garden once while we are writing ours.
  let interfered = 0;
  memory.hooks.beforePut = async (key) => {
    if (key !== SPIDER_KEY || interfered) return;
    interfered += 1;
    const theirs = memory.json(SPIDER_KEY) as Spider;
    theirs.gardens["garden-theirs.alice.bns.did@alice"] = { ...theirs.gardens["garden-news.alice.bns.did@alice"], title: "theirs" };
    await memory.write(SPIDER_KEY, JSON.stringify(theirs));
  };
  const spider = await bucket.updateSpider((draft) => draft.topics = ["一", "二"], "did:bns:jarvis.alice", 1764100000000);
  assertEquals(
    [spider.gardens["garden-theirs.alice.bns.did@alice"]?.title, spider.topics, spider.updated_at, spider.updated_by],
    ["theirs", ["一", "二"], 1764100000000, "did:bns:jarvis.alice"],
  );
  assertEquals((memory.json(SPIDER_KEY) as Spider).gardens["garden-theirs.alice.bns.did@alice"].title, "theirs");

  // A writer that keeps getting in the way: three tries, then the failure.
  memory.hooks.beforePut = async (key) => {
    if (key === SPIDER_KEY) await memory.write(SPIDER_KEY, JSON.stringify({ ...memory.json(SPIDER_KEY), updated_at: ++interfered }));
  };
  const before = interfered;
  const err = await assertFails(() => bucket.updateSpider((draft) => draft.language = "ja", "me"), "3 times");
  assertEquals([(err as { code?: string }).code, interfered - before], ["precondition_failed", 3]);
  memory.hooks.beforePut = undefined;

  // A change that makes the library invalid is not written.
  const kept = memory.text(SPIDER_KEY);
  const invalid = await assertFails(() => bucket.updateSpider((draft) => draft.sources[0].every_secs = 10, "me"), "every_secs");
  assert(invalid instanceof SiteError && invalid.kind === "invalid", "an invalid change is a SiteError");
  assertEquals(memory.text(SPIDER_KEY), kept);
});

Deno.test("a key the caller may not delete is set to expire instead", async () => {
  const memory = memoryStore({ "_src/a-b/s1/source.json": "{}", "_data/feed/a-b.json": "{}" });
  await memory.seed();
  const bucket = new SiteBucket(memory.store, "b");
  await bucket.remove("_src/a-b/s1/source.json", 1764100000000);
  assertEquals(memory.objects.has("_src/a-b/s1/source.json"), false);
  memory.hooks.noDelete = true;
  await bucket.remove("_data/feed/a-b.json", 1764100000000);
  assertEquals(memory.objects.get("_data/feed/a-b.json")!.expiresAt, 1764100000000);
  await bucket.remove("_data/none");
  assertEquals(memory.log.filter((entry) => entry.startsWith("delete") || entry.startsWith("bind")), [
    "delete _src/a-b/s1/source.json",
    "bind _data/feed/a-b.json",
  ]);
  // A read-only caller writes nothing either: that is a failure.
  memory.hooks.readOnly = true;
  await assertFails(() => bucket.remove("_data/feed/a-b.json"), "write on");
});

Deno.test("images are named after their bytes, written once and served as immutable", async () => {
  const memory = memoryStore();
  const bucket = new SiteBucket(memory.store, "b");
  const bytes = new TextEncoder().encode("not really a picture");
  const T = 1764001700000;
  const first = await bucket.writeImage(bytes, "jpg", T);
  assert(/^_data\/img\/[0-9a-f]{64}\.jpg$/.test(first.key), first.key);
  assertEquals(memory.objects.get(first.key)!.headers, { "cache-control": IMMUTABLE });
  assertEquals([memory.objects.get(first.key)!.expiresAt, expiryOf(T) - T], [expiryOf(T), 181 * 86_400_000]);
  // An article fetched earlier refers to it again: nothing changes. A later one moves the expiry on.
  assertEquals(await bucket.writeImage(bytes, "jpg", T - 1000), first);
  assertEquals([memory.log.filter((entry) => entry.endsWith(first.key)), memory.objects.get(first.key)!.expiresAt], [[`put ${first.key}`, `bind ${first.key}`], expiryOf(T)]);
  assertEquals(await bucket.writeImage(bytes, "jpg", T + 86_400_000), first);
  assertEquals(memory.objects.get(first.key)!.expiresAt, expiryOf(T + 86_400_000));
  assertEquals(memory.objects.get(first.key)!.headers, { "cache-control": IMMUTABLE });
  assertEquals(memory.log.filter((entry) => entry.endsWith(first.key)), [`put ${first.key}`, `bind ${first.key}`, `bind ${first.key}`]);

  // Without an expiry the key never expires and is left alone when it is there.
  await bucket.writeImmutable("_src/a/s1/x.js", "1");
  await bucket.writeImmutable("_src/a/s1/x.js", "1");
  assertEquals([memory.objects.get("_src/a/s1/x.js")!.expiresAt, memory.log.filter((entry) => entry.endsWith("x.js")).length], [undefined, 2]);

  assertEquals(await bucket.keys("_data/"), [first.key]);
  memory.objects.delete("_src/a/s1/x.js");
  for (let n = 0; n < 7; n += 1) await bucket.write(`_src/s/s${n + 1}/source.json`, "{}");
  assertEquals((await bucket.keys("_src/")).length, 7, "listing follows the pages");
  assertEquals(await bucket.folders("_src/s/"), ["s1", "s2", "s3", "s4", "s5", "s6", "s7"]);
  await bucket.remove("_data/none");
});

Deno.test("what is in the bucket is checked when it is read", async () => {
  const memory = memoryStore({ "_data/feed/news-yahoo-co-jp.json": '{"schema":"x"}', [SPIDER_KEY]: "not json" });
  await memory.seed();
  const bucket = new SiteBucket(memory.store, "b");
  await assertFails(() => bucket.feed("news-yahoo-co-jp"), "is not valid");
  await assertFails(() => bucket.spider(), "is not JSON");
  assertEquals(await bucket.feed("other-source"), null);
  memory.hooks.readOnly = true;
  const err = await assertFails(() => bucket.writeFeed(clone(FEED)), "write on");
  assertEquals((err as { code?: string }).code, "permission_denied");
});
