import { MeteredModel } from "../model.ts";
import type { ModelRequest } from "../model.ts";
import { captureArticle, FOUND_KEEP_DAYS, MAX_CAPTURE_CHARS, pageArticle, savedPage } from "./capture.ts";
import { bodyOf } from "./check.ts";
import type { CaptureEnv, CaptureReport } from "./capture.ts";
import { Net } from "./extract.ts";
import { sourceEntry } from "./packages.ts";
import { articleAddress, articleProblems, feedProblems, SiteBucket, spiderProblems } from "./store.ts";
import { assert, assertEquals, assertFails, cannedFetch, fakeHomeStation, fixture, memoryStore, tinyPng } from "./testing.ts";
import type { Page } from "./testing.ts";
import { createTranslator } from "./translate.ts";
import { articleKey, feedKey, FOUND_SOURCE, markdownKey, READING_KEY, SiteError } from "./types.ts";
import type { Article, Feed, Spider } from "./types.ts";

const DAY = 86_400_000;
const T0 = 20_500 * DAY;
const PAGES = new URL("./fixtures/capture/", import.meta.url);
const page = (name: string) => Deno.readTextFileSync(new URL(name, PAGES));
const SPORTS = "https://sports.example/2026/11/28/lakers-ot";

function world(options: { spider?: Partial<Spider> } = {}) {
  const memory = memoryStore();
  const bucket = new SiteBucket(memory.store, "b");
  const pages: Record<string, Page | (() => Page)> = {
    [SPORTS]: page("article.html"),
    "https://sports.example/img/corner.png": { body: tinyPng(1), headers: { "content-type": "image/png" } },
    "https://sports.example/img/hero.png": { body: tinyPng(2), headers: { "content-type": "image/png" } },
  };
  const web = cannedFetch(pages);
  const clock = { now: T0 };
  const spider: Spider = {
    schema: "buckyos.spider/1",
    language: "zh-CN",
    owner_did: "did:bns:alice",
    topics: ["体育", "科技"],
    sources: [],
    upgrades: [],
    reading: { enabled: true },
    limits: { model_tokens_per_day: 1_000_000 },
    maintainer: null,
    gardens: {},
    updated_at: T0,
    updated_by: "test",
    ...options.spider,
  };
  const hs = fakeHomeStation();
  const requests: { texts: string[] }[] = [];
  const call = (request: ModelRequest) => {
    const sent = JSON.parse(request.user) as { texts: string[]; write_summary: boolean };
    requests.push(sent);
    return Promise.resolve({
      text: JSON.stringify({ translations: sent.texts.map((text) => `译(${text})`), tags: ["体育"], summary: "" }),
      model: "mock-mt",
      usage: { input_tokens: 90, output_tokens: 10, total_tokens: 100 },
    });
  };
  const logs: string[] = [];
  const capture = async (url: string, overrides: Partial<CaptureEnv> = {}): Promise<CaptureReport> => {
    const cache = await Deno.makeTempDir({ prefix: "site-capture-test-" });
    try {
      return await captureArticle({
        bucket,
        spider,
        url,
        tags: [],
        net: new Net({ fetcher: web.fetcher, sleep: () => Promise.resolve(), now: () => clock.now }),
        translator: createTranslator({
          model: new MeteredModel(call, {}, () => clock.now),
          cacheDir: cache,
          dailyCap: 1_000_000,
          now: () => clock.now,
        }),
        resize: null,
        homestation: hs.homestation,
        now: () => clock.now,
        log: (message) => logs.push(message),
        ...overrides,
      });
    } finally {
      await Deno.remove(cache, { recursive: true });
    }
  };
  const article = async (url: string) => memory.json(articleKey((await articleAddress(url)).id)) as Article;
  const found = () => memory.json(feedKey(FOUND_SOURCE)) as Feed;
  return { memory, bucket, pages, web, clock, spider, hs, requests, logs, capture, article, found };
}

Deno.test("the text of a page is the block with most text: navigation, asides, share links and the footer are left out", async () => {
  const { raw, site, paid, signIn } = await pageArticle(page("article.html"), SPORTS, SPORTS);
  assertEquals([site, paid, signIn], ["Example Sports", false, false]);
  assertEquals(
    [raw.title, raw.lang, raw.byline, raw.summary, raw.published_at],
    ["Lakers win in overtime", "en", "Jo Writer", "A late three sends the game to overtime.", Date.parse("2026-11-28T04:30:00Z")],
  );
  assertEquals(raw.blocks.map((block) => block.type), ["p", "p", "h2", "p", "p", "img", "p"], "the heading equal to the title is dropped");
  assertEquals(raw.blocks[5], { type: "img", url: "https://sports.example/img/corner.png", alt: "The corner three" });
  const text = JSON.stringify(raw.blocks);
  for (const left of ["Most read", "Home", "Share", "Copyright", "By Jo Writer"]) assert(!text.includes(left), `${left} is not article text`);
  assertEquals(raw.links, [{ url: "https://sports.example/a/3", text: "as he had said before" }]);

  // Text straight in a <div>, lines kept apart by <br>, in a table beside a column of links; no <h1>, a picture only in og:image.
  const notes = (await pageArticle(page("notes.html"), "https://fans.example/p/9", "https://fans.example/p/9")).raw;
  assertEquals([notes.title, notes.lang, notes.blocks.length], ["一位老球迷的笔记", "zh-CN", 2]);
  assertEquals(notes.blocks[0], { type: "img", url: "https://fans.example/cover.png" }, "og:image stands for the picture");
  assert(notes.blocks[1].type === "p" && notes.blocks[1].text.startsWith("今晚的加时赛") && !notes.blocks[1].text.includes("下一篇"), "the post");

  // A long page: what one translation carries is kept, the rest is left to the original.
  const long = `<html><body><article>${Array.from({ length: 100 }, (_, n) => `<p>${`Paragraph ${n} of a very long page. `.repeat(6)}</p>`).join("")}</article></body></html>`;
  const kept = (await pageArticle(long, "https://long.example/", "https://long.example/")).raw.blocks;
  const chars = bodyOf({ url: "", title: "", blocks: kept }).length;
  assert(kept.length < 100 && chars <= MAX_CAPTURE_CHARS && chars > MAX_CAPTURE_CHARS - 300, `${kept.length} blocks, ${chars} characters`);

  const wall = await pageArticle(page("paywall.html"), "https://times.example/t", "https://times.example/t");
  assertEquals([wall.paid, (await pageArticle(page("signin.html"), "https://club.example/r", "https://club.example/r")).signIn], [true, true]);
  assertEquals((await pageArticle(page("frame.html"), "https://app.example/", "https://app.example/")).raw.blocks, []);
});

Deno.test("a capture stores the page as an article of _found, with the tags in its FeedObject, and hands it to HomeStation", async () => {
  const w = world();
  const report = await w.capture(SPORTS, { tags: ["topic:th-lakers", "Lakers"] });
  const stored = await w.article(SPORTS);
  assertEquals(
    [report.stored, report.source, report.source_title, report.rev, report.images, report.title, report.original_title],
    ["new", FOUND_SOURCE, "Example Sports", 1, 1, "译(Lakers win in overtime)", "Lakers win in overtime"],
  );
  assertEquals([report.article, report.object_id, report.url], [stored.id, stored.object_id, SPORTS]);
  assertEquals(stored.tags, ["体育"], "the article's own tags are its topics");
  assertEquals(stored.object.tags, ["体育", "topic:th-lakers", "Lakers"]);
  assertEquals(report.tags, stored.object.tags);
  assertEquals(articleProblems(stored), []);
  assertEquals(stored.blocks[0], { type: "p", text: { o: "The Lakers came back from twelve points down in the fourth quarter and won in overtime on Friday night.", t: "译(The Lakers came back from twelve points down in the fourth quarter and won in overtime on Friday night.)" } });
  assert(w.memory.keys("_data/md/").length === 1 && w.memory.keys("_data/img/").length >= 1, "the Markdown and the picture are stored");

  const taken = w.hs.taken();
  assertEquals(taken.map((c) => c.spider), [{ source: FOUND_SOURCE, source_title: "Example Sports", needs: "http", article: stored.id, url: SPORTS }]);
  assertEquals(taken[0].object, stored.object);
  assertEquals(report.homestation, { obj_id: (report.homestation as { obj_id: string }).obj_id, state: "new", replaced: null });

  const feed = w.found();
  assertEquals(feedProblems(feed), []);
  assertEquals(feed.items.map((item) => [item.id, item.object_id, item.rev, item.tags]), [[stored.id, stored.object_id, 1, ["体育"]]]);
});

Deno.test("--no-translate keeps the original as the translation and asks no model; --file takes the page the browser saved", async () => {
  const w = world();
  const report = await w.capture("https://fans.example/p/9", {
    translator: null,
    page: savedPage(JSON.stringify({ url: "https://fans.example/p/9?from=app", html: page("notes.html") })),
  });
  const stored = await w.article("https://fans.example/p/9");
  assertEquals([report.stored, stored.title.o, stored.title.t, w.requests.length, w.web.requests.map((r) => r.url)], [
    "new",
    "一位老球迷的笔记",
    "一位老球迷的笔记",
    0,
    ["https://fans.example/cover.png"],
  ]);
  assertEquals([stored.tags, stored.object.tags, w.hs.taken()[0].spider.needs, report.source_title], [[], undefined, "browser", "fans.example"]);

  assertEquals(savedPage("<html><body>x</body></html>"), { html: "<html><body>x</body></html>" });
  assertEquals(savedPage(JSON.stringify("<p>x</p>")), { html: "<p>x</p>" });
  await assertFails(() => savedPage(JSON.stringify({ title: "x" })), "JSON without the page");
});

Deno.test("no article text fails as program and says to use the browser; a sign-in or a paywall fails as auth", async () => {
  const w = world();
  w.pages["https://app.example/"] = page("frame.html");
  w.pages["https://club.example/r"] = page("signin.html");
  w.pages["https://times.example/t"] = page("paywall.html");
  w.pages["https://gone.example/x"] = { status: 404 };
  w.pages["https://bots.example/x"] = { status: 403 };
  w.pages["https://members.example/x"] = { status: 401 };
  w.pages["https://files.example/x.pdf"] = { body: "%PDF", headers: { "content-type": "application/pdf" } };
  const kind = async (url: string, overrides: Partial<CaptureEnv> = {}) => {
    try {
      await w.capture(url, overrides);
    } catch (err) {
      if (err instanceof SiteError) return [err.kind, err.message];
      throw err;
    }
    throw new Error(`${url} was captured`);
  };
  const [frameKind, frame] = await kind("https://app.example/");
  assert(frameKind === "program" && frame.includes("no article text") && frame.includes("--file") && frame.includes("agent-browser"), frame);
  const [givenKind, given] = await kind("https://app.example/", { page: { html: page("frame.html") } });
  assert(givenKind === "program" && !given.includes("--file"), "a page given with --file is not sent to the browser again");
  assertEquals((await kind("https://club.example/r"))[0], "auth");
  assertEquals((await kind("https://times.example/t"))[0], "auth");
  assertEquals((await kind("https://members.example/x"))[0], "auth");
  const [botKind, bot] = await kind("https://bots.example/x");
  assert(botKind === "program" && bot.includes("HTTP 403") && bot.includes("--file"), bot);
  assertEquals(await kind("https://gone.example/x"), ["program", "https://gone.example/x: HTTP 404, there is no such page"]);
  assertEquals((await kind("https://files.example/x.pdf"))[0], "program");
  assertEquals([w.memory.keys("_data/a/"), w.hs.taken()], [[], []], "nothing was stored or handed over");
});

Deno.test("the same address again: unchanged, a new version with the new tags, or a new version of the changed page", async () => {
  const w = world();
  const first = await w.capture(SPORTS, { tags: ["topic:th-a"] });
  const asked = w.requests.length;

  w.clock.now += 60_000;
  const again = await w.capture(SPORTS, { tags: ["topic:th-a"] });
  assertEquals([again.stored, again.object_id, again.rev, (again.homestation as { state: string }).state], ["unchanged", first.object_id, 1, "exists"]);

  const tagged = await w.capture(SPORTS, { tags: ["topic:th-b"] });
  const second = await w.article(SPORTS);
  assertEquals([tagged.stored, tagged.rev, second.object.base_on, second.object.tags], ["revised", 2, first.object_id, ["体育", "topic:th-a", "topic:th-b"]]);
  assertEquals([w.requests.length, (tagged.homestation as { state: string }).state], [asked, "replaced"], "nothing is translated anew");
  assertEquals(articleProblems(second), []);

  w.pages[SPORTS] = page("article.html").replace("won in overtime on Friday night", "won in double overtime on Friday night");
  const changed = await w.capture(SPORTS);
  const third = await w.article(SPORTS);
  assertEquals([changed.stored, third.rev, third.object.base_on, third.object.tags], ["revised", 3, second.object_id, ["体育", "topic:th-a", "topic:th-b"]]);
  assertEquals(w.requests.length, asked + 1, "the changed page is translated");
  assertEquals(w.found().items.map((item) => [item.id, item.rev]), [[third.id, 3]]);
});

Deno.test("an article of a source stays its source's: not fetched, not changed, handed to HomeStation as it is", async () => {
  const w = world();
  const def = { schema: "buckyos.site.source/1" as const, id: "sports-example", title: "Example Sports", home_url: "https://sports.example/", match: [{ host: "sports.example" }], lang: "en", kind: "news" as const, needs: "http" as const };
  w.spider.sources.push({ ...sourceEntry(def, "s1", "test", T0), state: "active" });
  const theirs = await w.capture(SPORTS);
  const synced = { ...await w.article(SPORTS), source: "sports-example" };
  w.memory.write(articleKey(synced.id), JSON.stringify(synced));
  const before = w.web.requests.length;
  const report = await w.capture(SPORTS, { tags: ["topic:th-a"] });
  assertEquals([report.stored, report.source, report.source_title, report.object_id, report.tags], ["source", "sports-example", "Example Sports", theirs.object_id, ["体育"]]);
  assertEquals([w.web.requests.length, w.hs.taken().at(-1)!.spider.source], [before, "sports-example"]);
});

Deno.test("HomeStation not answering: the article is stored, and the same capture again hands it over", async () => {
  const w = world();
  w.hs.state.down = true;
  const report = await w.capture(SPORTS);
  assert("error" in report.homestation && !report.homestation.refused, "HomeStation did not take it");
  assertEquals(report.stored, "new");
  w.hs.state.down = false;
  const again = await w.capture(SPORTS);
  assertEquals([again.stored, (again.homestation as { state: string }).state], ["unchanged", "new"]);
});

Deno.test("old articles of _found are cleaned up like a source's: what HomeStation holds and what was read lately stay", async () => {
  const w = world();
  const urls = ["https://sports.example/old/1", "https://sports.example/old/2", "https://sports.example/old/3"];
  for (const url of urls) w.pages[url] = page("article.html").replace("Friday night", url);
  for (const url of urls) await w.capture(url);
  const [held, read, gone] = await Promise.all(urls.map((url) => w.article(url)));
  w.hs.state.held.add(held.object_id);
  w.memory.write(READING_KEY, JSON.stringify({ articles: { [read.id]: { source: FOUND_SOURCE } } }));

  w.clock.now += (FOUND_KEEP_DAYS + 1) * DAY;
  const report = await w.capture(SPORTS);
  assertEquals(report.removed, 2, "the article and its Markdown; the picture is the others' too");
  assertEquals([w.memory.keys(articleKey(gone.id)), w.memory.keys(markdownKey(gone.id))], [[], []]);
  assertEquals(w.found().items.map((item) => item.id).sort(), [held.id, read.id, report.article].sort());
  assert(w.memory.keys("_data/img/").length > 0, "pictures still shown stay");
});

Deno.test("an old article of _found stays while a card shows its picture (#933)", async () => {
  const w = world();
  const url = "https://sports.example/old/1";
  w.pages[url] = page("article.html").replace("Friday night", url);
  await w.capture(url);
  const old = await w.article(url);
  w.hs.state.held.add(Object.keys(old.images)[0]);

  w.clock.now += (FOUND_KEEP_DAYS + 1) * DAY;
  assertEquals((await w.capture(SPORTS)).removed, 0);
  assertEquals(w.memory.keys(articleKey(old.id)).length, 1);
  w.hs.state.held.clear();
  assertEquals((await w.capture(SPORTS)).removed, 2);
  assertEquals([w.memory.keys(articleKey(old.id)), w.memory.keys(markdownKey(old.id))], [[], []]);
});

Deno.test("_found is the only source id that starts with an underscore, and only articles and feeds have it", async () => {
  const article = await fixture("site/article.json") as Article;
  assertEquals(articleProblems({ ...article, source: FOUND_SOURCE }), []);
  assertEquals(articleProblems({ ...article, source: "_other" }), ["source must be a source id or _found"]);
  const feed = await fixture("site/feed.json") as Feed;
  assertEquals(feedProblems({ ...feed, source: FOUND_SOURCE }), []);
  const spider = await fixture("site/spider.json") as Spider;
  const problems = spiderProblems({ ...spider, sources: [{ ...spider.sources[0], id: FOUND_SOURCE, job: `src-${FOUND_SOURCE}` }] });
  assert(problems.some((problem) => problem.includes("id must be")), "a source of spider.json cannot be _found");
  const first = (patch: Record<string, unknown>) => ({ ...spider, sources: [{ ...spider.sources[0], ...patch }, ...spider.sources.slice(1)] });
  assertEquals(spiderProblems(first({ added_by: "goal:g-1", added_for: "Lakers season" })), []);
  assertEquals(spiderProblems(first({ added_for: "" })), ["sources[0].added_for must be text"]);
});

Deno.test("a product page is taken in as a record of _found: section page, handed over with the noun", async () => {
  const w = world();
  const SHOP = "https://shop.example/p/mini-4-pro";
  const ld = (price: string) => `<html lang="en"><head><meta property="og:site_name" content="Shop Example">
<script type="application/ld+json">${JSON.stringify({
    "@type": "Product",
    name: "DJI Mini 4 Pro",
    sku: "CP.MA.00000735.01",
    image: "/img/mini4.png",
    offers: { "@type": "Offer", url: SHOP, price, priceCurrency: "USD", availability: "https://schema.org/InStock" },
  })}</script></head><body><h1>DJI Mini 4 Pro</h1></body></html>`;
  w.pages[SHOP] = ld("759.00");
  w.pages["https://shop.example/img/mini4.png"] = { body: tinyPng(5), headers: { "content-type": "image/png" } };
  const first = await w.capture(SHOP);
  assertEquals(
    [first.stored, first.source, first.source_title, first.title, first.record?.type, first.record?.act, first.record?.summary],
    ["new", FOUND_SOURCE, "Shop Example", "DJI Mini 4 Pro", "product", "added", "US$759.00"],
  );
  assertEquals(w.requests.length, 0, "a record needs no translation");
  const feed = w.found();
  assertEquals(feedProblems(feed), []);
  assertEquals(feed.items.map((item) => [item.type, item.section, item.act]), [["product", "page", "added"]]);
  const sent = w.hs.taken()[0];
  assertEquals([sent.wrapped?.obj_type, sent.object.source?.section, sent.spider.source], ["cyprod", "page", FOUND_SOURCE]);

  w.clock.now += DAY;
  const again = await w.capture(SHOP);
  assertEquals([again.stored, "state" in again.homestation && again.homestation.state, w.hs.taken().length], ["unchanged", "exists", 1]);

  w.pages[SHOP] = ld("699.00");
  w.clock.now += DAY;
  const cut = await w.capture(SHOP);
  assertEquals([cut.stored, cut.record?.act, cut.record?.summary, cut.rev], ["revised", "changed", "US$759.00 → US$699.00", 2]);
  assertEquals(w.found().items.length, 1);
});

Deno.test("a product handed over while HomeStation was down goes when the page is captured again", async () => {
  const w = world();
  const SHOP = "https://shop.example/p/filters";
  w.pages[SHOP] = `<html><head><script type="application/ld+json">${
    JSON.stringify({ "@type": "Product", name: "ND Filter Set", offers: { "@type": "Offer", price: "89.00", priceCurrency: "USD" } })
  }</script></head><body></body></html>`;
  w.hs.state.down = true;
  const first = await w.capture(SHOP);
  assertEquals([first.stored, "error" in first.homestation], ["new", true]);
  w.hs.state.down = false;
  w.clock.now += DAY;
  const second = await w.capture(SHOP);
  assertEquals([second.stored, "state" in second.homestation && second.homestation.state], ["unchanged", "new"]);
  assertEquals(w.hs.taken().map((c) => [c.object.act, c.wrapped?.obj_type]), [["added", "cyprod"]]);
});
