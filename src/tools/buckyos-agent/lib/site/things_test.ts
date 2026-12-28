import { Net } from "./extract.ts";
import { feedProblems, SiteBucket } from "./store.ts";
import { assertEquals, cannedFetch, fakeHomeStation, memoryStore, tinyPng } from "./testing.ts";
import { describeThings, takeThings } from "./things.ts";
import type { Thing } from "./things.ts";
import { feedKey, FOUND_SOURCE } from "./types.ts";
import type { Feed, Spider } from "./types.ts";

const DAY = 86_400_000;
const T0 = Date.UTC(2026, 11, 4, 9);

function world() {
  const memory = memoryStore();
  const bucket = new SiteBucket(memory.store, "b");
  const hs = fakeHomeStation();
  const web = cannedFetch({ "https://shop.example/img/mini4.png": { body: tinyPng(3), headers: { "content-type": "image/png" } } });
  const clock = { now: T0 };
  const spider = {
    schema: "buckyos.spider/1",
    language: "en",
    owner_did: "did:bns:alice",
    topics: [],
    sources: [],
    upgrades: [],
    reading: { enabled: true },
    limits: { model_tokens_per_day: 1_000_000 },
    maintainer: null,
    gardens: {},
    updated_at: T0,
    updated_by: "test",
  } as unknown as Spider;
  const take = (things: Thing[], since: number) =>
    takeThings({
      bucket,
      spider,
      net: new Net({ fetcher: web.fetcher, sleep: () => Promise.resolve(), now: () => clock.now }),
      resize: null,
      homestation: hs.homestation,
      now: () => clock.now,
      log: () => {},
    }, things, since);
  const found = () => memory.json(feedKey(FOUND_SOURCE)) as Feed;
  return { memory, hs, web, clock, take, found };
}

const drone = (at: number, price = "759.00"): Thing => ({
  url: "https://shop.example/p/mini-4-pro",
  title: "DJI Mini 4 Pro | Shop Example",
  lang: "en",
  site_name: "Shop Example",
  at_ms: at,
  nodes: [{
    "@type": "Product",
    name: "DJI Mini 4 Pro",
    image: "/img/mini4.png",
    offers: { "@type": "Offer", price, priceCurrency: "USD" },
  }],
});
const meetup = (at: number): Thing => ({
  url: "https://www.meetup.example/e/42",
  at_ms: at,
  nodes: [{ "@type": "MusicEvent", name: "Seed swap", startDate: "2026-12-12T18:30:00-08:00", url: "https://www.meetup.example/e/42" }],
});
const about = (at: number): Thing => ({ url: "https://shop.example/about", at_ms: at, nodes: [{ "@type": "Organization", name: "Shop" }] });

Deno.test("what the owner looked at becomes records of _found, one a page, handed over with the noun", async () => {
  const w = world();
  const report = await w.take([meetup(T0 - 2000), drone(T0 - 3000), about(T0 - 1000)], T0 - DAY);
  assertEquals(report.records.map((r) => [r.act, r.type, r.title, r.homestation]), [
    ["added", "product", "DJI Mini 4 Pro", "new"],
    ["added", "event", "Seed swap", "new"],
  ]);
  assertEquals([report.pages, report.skipped.map((s) => s.url), report.seen_until, report.transient], [3, ["https://shop.example/about"], T0 - 1000, false]);
  const feed = w.found();
  assertEquals(feedProblems(feed), []);
  assertEquals(feed.items.map((item) => [item.type, item.section, item.image?.startsWith("_data/rf/product/") ?? null]), [
    ["product", "page", true],
    ["event", "page", null],
  ]);
  assertEquals(w.hs.taken().map((c) => [c.spider.source_title, c.spider.needs, c.wrapped?.obj_type]), [
    ["Shop Example", "browser", "cyprod"],
    ["meetup.example", "browser", "cyevent"],
  ]);
  assertEquals(describeThings(report, true).split("\n")[0], "3 page(s) with products or events looked at, 2 record act(s), 0 unchanged, 1 skipped");
});

Deno.test("a page looked at again is unchanged; a new price is a change; what was taken before is not asked again", async () => {
  const w = world();
  await w.take([drone(T0)], T0 - DAY);
  w.clock.now += DAY;
  const again = await w.take([drone(T0), drone(T0 + DAY)], T0);
  assertEquals(again.records.map((r) => [r.act, r.homestation]), [[null, "exists"]]);
  w.clock.now += DAY;
  const cut = await w.take([drone(T0 + 2 * DAY, "699.00")], T0 + DAY);
  assertEquals(cut.records.map((r) => [r.act, r.summary]), [["changed", "$759.00 → $699.00"]]);
  assertEquals(w.found().items.length, 1);
});

Deno.test("HomeStation not reached: the run stops there, and the page is handed over next run", async () => {
  const w = world();
  w.hs.state.down = true;
  const first = await w.take([drone(T0 - 2000), meetup(T0 - 1000)], T0 - DAY);
  assertEquals([first.transient, first.records.length, first.seen_until], [true, 0, T0 - DAY]);
  w.hs.state.down = false;
  const second = await w.take([drone(T0 - 2000), meetup(T0 - 1000)], first.seen_until);
  assertEquals(second.records.map((r) => [r.title, r.act, r.homestation]), [["DJI Mini 4 Pro", null, "new"], ["Seed swap", "added", "new"]]);
  assertEquals(second.seen_until, T0 - 1000);
});
