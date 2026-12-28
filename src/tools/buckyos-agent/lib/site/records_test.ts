// Records through a whole sync (Agent browser capture TODO §8, acceptance 3–8 and 10): the sample packages of
// site-sources/ against their fixtures, with the pages changed the way the TODO asks.

import { MeteredModel } from "../model.ts";
import { Net, recordedBrowser } from "./extract.ts";
import type { BrowserRun } from "./extract.ts";
import { readSourcePackage, sourceEntry } from "./packages.ts";
import { syncSource } from "./pipeline.ts";
import type { SyncEnv } from "./pipeline.ts";
import { createReader, recordedReader } from "./read.ts";
import { chainId, diffPaths, readRecordFile } from "./records.ts";
import type { RecordFile } from "./records.ts";
import { feedProblems, SiteBucket } from "./store.ts";
import { assert, assertEquals, assertFails, cannedFetch, fakeHomeStation, memoryStore, tempDir } from "./testing.ts";
import type { Page } from "./testing.ts";
import { feedKey, recordFileKey } from "./types.ts";
import type { Feed, FeedItem, RecordType, Spider } from "./types.ts";

const DAY = 86_400_000;
const T0 = Date.UTC(2026, 11, 4, 9);
const SOURCES = new URL("../../site-sources/", import.meta.url);

const MIME: Record<string, string> = { html: "text/html; charset=utf-8", png: "image/png", ics: "text/calendar", pdf: "application/pdf" };

/** One library (bucket, HomeStation) whose sources are sample packages. */
function library(options: { cap?: number } = {}) {
  const memory = memoryStore();
  const bucket = new SiteBucket(memory.store, "b");
  const hs = fakeHomeStation();
  const clock = { now: T0 };
  const spider = {
    schema: "buckyos.spider/1",
    language: "en",
    owner_did: "did:bns:alice",
    topics: [],
    sources: [],
    upgrades: [],
    reading: { enabled: true },
    limits: { model_tokens_per_day: options.cap ?? 1_000_000 },
    maintainer: null,
    gardens: {},
    updated_at: T0,
    updated_by: "test",
  } as unknown as Spider;
  const feed = (id: string) => memory.json(feedKey(id)) as Feed;
  const record = async (type: RecordType, id: string) => (await readRecordFile(bucket, type, id))!;
  return { memory, bucket, hs, clock, spider, feed, record };
}
type Library = ReturnType<typeof library>;

async function samplePackage(lib: Library, id: string) {
  const dir = decodeURIComponent(new URL(id, SOURCES).pathname);
  const { def } = await readSourcePackage(dir);
  const index = JSON.parse(await Deno.readTextFile(`${dir}/fixtures/index.json`)) as Record<string, string>;
  const pages: Record<string, Page> = {};
  for (const [url, file] of Object.entries(index)) {
    pages[url] = { body: await Deno.readFile(`${dir}/fixtures/${file}`), headers: { "content-type": MIME[file.split(".").pop()!] } };
  }
  const variant = (name: string) => Deno.readTextFile(`${dir}/fixtures/variants/${name}`);
  const web = cannedFetch(pages);
  const data = await tempDir();
  const recorded = recordedBrowser(dir, null);
  /** Browser answers that differ from the recorded ones, by `<script> <url>`. */
  const answers: Record<string, unknown> = {};
  const runs: string[] = [];
  const browser: BrowserRun = (params) => {
    const args = params.args as { url?: string } | undefined;
    const key = `${params.script_path.split("/").pop()} ${args?.url ?? params.url ?? ""}`;
    runs.push(key);
    return key in answers ? Promise.resolve(structuredClone(answers[key])) : recorded(params);
  };
  const source = { ...sourceEntry(def, "s1", "test", T0), state: "active" as const };
  lib.spider.sources.push(source);
  const logs: string[] = [];
  const sync = async (overrides: Partial<SyncEnv> = {}) => {
    const realNow = Date.now;
    Date.now = () => lib.clock.now;
    try {
      return await syncSource({
        bucket: lib.bucket,
        spider: lib.spider,
        source,
        def,
        dir,
        dataDir: data,
        net: new Net({ fetcher: web.fetcher, sleep: () => Promise.resolve(), now: () => lib.clock.now }),
        translator: null,
        reader: recordedReader(`${dir}/fixtures`, null),
        browser,
        resize: null,
        timeLimitMs: 480_000,
        now: () => lib.clock.now,
        homestation: lib.hs.homestation,
        log: (message) => logs.push(message),
        ...overrides,
      });
    } finally {
      Date.now = realNow;
    }
  };
  const close = () => Deno.remove(data, { recursive: true });
  return { dir, def, pages, web, answers, runs, variant, sync, close, logs };
}

const items = (feed: Feed, type?: string) => feed.items.filter((item) => !type || item.type === type);
const byTitle = (feed: Feed, title: string) => feed.items.find((item) => item.title === title)!;

Deno.test("a shop: the cart's products and an order are added once, and the same pages again write nothing", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    const first = await shop.sync();
    assertEquals([first.ok, first.metrics.records, first.rejected], [true, 3, []], first.summary);
    const feed = lib.feed("shop-example");
    assertEquals(feedProblems(feed), []);
    assertEquals(
      feed.items.map((item) => [item.type, item.act, item.section, item.title]),
      [
        ["product", "added", "cart", "DJI Mini 4 Pro"],
        ["product", "added", "cart", "ND Filter Set for Mini 4 Pro"],
        ["order", "added", "orders", "Order 112-0000001 · DJI Mini 4 Pro"],
      ],
    );
    assert(items(feed, "product").every((item) => item.image?.startsWith("_data/rf/product/")), "a product shows its picture");

    // The order: address, payment, charges, the shipment, and the invoice as a stored file.
    const order = await lib.record("order", byTitle(feed, "Order 112-0000001 · DJI Mini 4 Pro").record!);
    assertEquals([order.object.ship_to.place.locality, order.object.payments[0].last4, order.object.charges.length], ["Palo Alto", "4242", 4]);
    assertEquals([order.object.shipments[0].carrier, order.object.documents[0].kind], ["UPS", "invoice"]);
    const invoice = order.files[`doc:https://shop.example/orders/112-0000001/invoice.pdf`];
    assertEquals([invoice.object, lib.memory.text(invoice.key).startsWith("%PDF")], [order.object.documents[0].object, true]);
    assert(order.object.items.every((item: { image: string }) => item.image.startsWith("cyfile:")), "the items' pictures are stored");

    // Products go to HomeStation with the noun (Q7); the order stays in the library.
    const taken = lib.hs.taken();
    assertEquals(taken.map((c) => [c.object.content.type, c.wrapped?.obj_type]), [["product", "cyprod"], ["product", "cyprod"]]);
    assertEquals(taken[0].object.wraps, (await lib.record("product", taken[0].spider.article === feed.items[0].id ? feed.items[0].record! : feed.items[1].record!)).object_id);

    lib.clock.now += DAY;
    const again = await shop.sync();
    assertEquals([again.ok, again.metrics.records, again.metrics.hs_sent], [true, 0, 0], again.summary);
    assertEquals(lib.feed("shop-example").items.length, 3);
  } finally {
    await shop.close();
  }
});

Deno.test("a price cut is one changed act on the one before, with the old and the new price", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    const before = byTitle(lib.feed("shop-example"), "DJI Mini 4 Pro");
    shop.pages["https://shop.example/p/mini-4-pro"] = await shop.variant("mini-4-pro-price-cut.html");
    lib.clock.now += DAY;
    const report = await shop.sync();
    assertEquals(report.records.map((r) => [r.act, r.title, r.summary]), [["changed", "DJI Mini 4 Pro", "$759.00 → $699.00"]]);
    const after = byTitle(lib.feed("shop-example"), "DJI Mini 4 Pro");
    assertEquals([after.id, after.act, after.rev], [before.id, "changed", 2]);
    const file = await lib.record("product", after.record!);
    assertEquals(file.history.map((h) => [h.act, h.feed.base_on ?? null]), [["added", null], ["changed", before.object_id]]);
    assertEquals(diffPaths(file.history[0].object, file.history[1].object), ["offer.price.amount"]);
    const sent = lib.hs.taken().at(-1)!;
    assertEquals([sent.object.act, sent.object.base_on, sent.wrapped?.object], ["changed", before.object_id, file.object]);
  } finally {
    await shop.close();
  }
});

Deno.test("a product page without JSON-LD gives the same object as with it", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    shop.pages["https://shop.example/p/mini-4-pro"] = await shop.variant("mini-4-pro-without-json-ld.html");
    lib.clock.now += DAY;
    const report = await shop.sync();
    assertEquals([report.ok, report.metrics.records], [true, 0], report.summary);
    const file = await lib.record("product", byTitle(lib.feed("shop-example"), "DJI Mini 4 Pro").record!);
    assertEquals(file.history.map((h) => h.via), ["jsonld"]);
  } finally {
    await shop.close();
  }
});

Deno.test("a product taken out of the cart is removed; an order is never made of the cart", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    shop.answers["fetch.mjs https://shop.example/cart"] = {
      status: 200,
      url: "https://shop.example/cart",
      html: await shop.variant("cart-without-filters.html"),
    };
    lib.clock.now += DAY;
    const report = await shop.sync();
    assertEquals(report.records.map((r) => [r.act, r.type, r.section, r.title, r.summary]), [
      ["removed", "product", "cart", "ND Filter Set for Mini 4 Pro", "Removed from the cart"],
    ]);
    const feed = lib.feed("shop-example");
    assertEquals(feedProblems(feed), []);
    assert(items(feed, "order").every((item) => item.section === "orders"), "orders come from the orders only");
    assert(items(feed).filter((item) => item.section === "cart").every((item) => item.type === "product"), "the cart holds products");
    // Back in the cart: added again.
    delete shop.answers["fetch.mjs https://shop.example/cart"];
    lib.clock.now += DAY;
    assertEquals((await shop.sync()).records.map((r) => [r.act, r.title]), [["added", "ND Filter Set for Mini 4 Pro"]]);
  } finally {
    await shop.close();
  }
});

Deno.test("an order delivered is a change, and is not fetched again after", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    const answer = JSON.parse(await Deno.readTextFile(`${shop.dir}/fixtures/browser/${await orderFixture(shop.dir)}`)).data;
    shop.answers["order.mjs https://shop.example/orders/112-0000001"] = { ...answer, html: await shop.variant("order-delivered.html") };
    lib.clock.now += DAY;
    const report = await shop.sync();
    assertEquals(report.records.map((r) => [r.act, r.summary]), [["changed", "Delivered · UPS"]]);
    shop.runs.length = 0;
    lib.clock.now += DAY;
    await shop.sync();
    assertEquals(shop.runs, ["fetch.mjs https://shop.example/cart", "fetch.mjs https://shop.example/orders"]);
  } finally {
    await shop.close();
  }
});

async function orderFixture(dir: string): Promise<string> {
  for await (const entry of Deno.readDir(`${dir}/fixtures/browser`)) {
    const kept = JSON.parse(await Deno.readTextFile(`${dir}/fixtures/browser/${entry.name}`));
    if (kept.script === "order.mjs") return entry.name;
  }
  throw new Error("no recorded order.mjs");
}

Deno.test("a calendar from its iCal file: moved is changed, deleted in the window is removed, outside it is not judged", async () => {
  const lib = library();
  const cal = await samplePackage(lib, "calendar-google-com");
  const ICAL = Object.keys(cal.pages)[0];
  const file = async (name: string) => ({ body: await cal.variant(name), headers: { "content-type": "text/calendar" } });
  try {
    const first = await cal.sync();
    assertEquals([first.ok, first.records.map((r) => r.title)], [true, ["Planning Q1", "Holiday", "Weekly sync", "Dinner with Carol"]]);
    const feed = lib.feed("calendar-google-com");
    const plan = await lib.record("event", byTitle(feed, "Planning Q1").record!);
    assertEquals([plan.object.start, plan.object.tz], ["2026-12-12T18:30:00", "America/Los_Angeles"]);
    const holiday = await lib.record("event", byTitle(feed, "Holiday").record!);
    assertEquals([holiday.object.start_date, holiday.object.end_date], ["2026-12-24", "2026-12-26"]);
    // Events go to HomeStation; the secret address is in no object and no record.
    assertEquals(lib.hs.taken().length, 4);
    for (const key of lib.memory.keys("_data/")) assert(!lib.memory.text(key).includes("private-0123"), `${key} holds the secret address`);

    cal.pages[ICAL] = await file("basic-restamped.ics");
    lib.clock.now += DAY;
    assertEquals((await cal.sync()).metrics.records, 0);

    cal.pages[ICAL] = await file("basic-moved.ics");
    lib.clock.now += DAY;
    assertEquals((await cal.sync()).records.map((r) => [r.act, r.title, r.summary]), [
      ["changed", "Planning Q1", "Moved to Dec 13, 2026, 10:00 AM"],
    ]);

    // Seven weeks on the dinner is outside the window: deleted from the file, it is not judged.
    cal.pages[ICAL] = await file("basic-dinner-deleted.ics");
    const later = lib.clock.now + 49 * DAY;
    const saved = lib.clock.now;
    lib.clock.now = later;
    assertEquals((await cal.sync()).metrics.records, 0);
    lib.clock.now = saved + DAY;
    assertEquals((await cal.sync()).records.map((r) => [r.act, r.title]), [["changed", "Planning Q1"], ["removed", "Dinner with Carol"]]);
  } finally {
    await cal.close();
  }
});

Deno.test("the calendar's week pages read by the model give the same events as its iCal file", async () => {
  const lib = library();
  const ics = await samplePackage(lib, "calendar-google-com");
  const week = await samplePackage(lib, "calendar-google-com-week");
  try {
    await ics.sync();
    const report = await week.sync();
    assertEquals([report.ok, report.records.map((r) => [r.act, r.title])], [true, [
      ["added", "Planning Q1"],
      ["added", "Weekly sync"],
      ["added", "Dinner with Carol"],
    ]], report.summary);
    for (const title of ["Planning Q1", "Dinner with Carol"]) {
      const fromIcs = byTitle(lib.feed("calendar-google-com"), title);
      const fromPage = byTitle(lib.feed("calendar-google-com-week"), title);
      assertEquals(fromPage.record, fromIcs.record, title);
      const file = await lib.record("event", fromPage.record!);
      assertEquals(Object.keys(file.chains).sort(), ["calendar-google-com-week/calendar", "calendar-google-com/calendar"]);
      const [a, b] = file.history.map((h) => h.object);
      assertEquals([b.uid, b.title, b.start, b.end, b.tz], [a.uid, a.title, a.start, a.end, a.tz], title);
    }
    // One time of the weekly meeting is the series' UID with that start.
    const weekly = await lib.record("event", byTitle(lib.feed("calendar-google-com-week"), "Weekly sync").record!);
    assertEquals(weekly.key, "event:9z8y7x6w5v4u3t2s1r0q9p8o7n@google.com#2026-12-15T17:00:00");
    // The model's answers are kept: the same pages again read nothing.
    const again = await week.sync({ reader: null });
    assertEquals([again.ok, again.metrics.records], [true, 0], again.summary);
  } finally {
    await ics.close();
    await week.close();
  }
});

Deno.test("an event page: the description is a Markdown file; cancelled is a change", async () => {
  const lib = library();
  const eb = await samplePackage(lib, "www-eventbrite-com");
  const URL_ = "https://www.eventbrite.com/e/home-gardening-meetup-winter-seeds-tickets-1234567890";
  try {
    await eb.sync();
    const item = items(lib.feed("www-eventbrite-com"))[0];
    const file = await lib.record("event", item.record!);
    const body = Object.values(file.files).find((f) => f.object === file.object.body)!;
    assert(lib.memory.text(body.key).includes("## Agenda\n\n- 18:30 Seed swap"), lib.memory.text(body.key));
    assertEquals([file.object.place.locality, file.object.organizer.name, file.object.tickets[0].price.amount], ["Palo Alto", "Garden Club", 1500]);
    eb.pages[URL_] = await eb.variant("event-cancelled.html");
    lib.clock.now += DAY;
    const report = await eb.sync();
    assertEquals(report.records.map((r) => [r.act, r.summary]), [["changed", "Cancelled"]]);
    assertEquals((await lib.record("event", item.record!)).object.status, "cancelled");
  } finally {
    await eb.close();
  }
});

Deno.test("a mail from its original: files stored, remote pictures never fetched, the same mail again is nothing", async () => {
  const lib = library();
  const mail = await samplePackage(lib, "mail-google-com");
  try {
    const first = await mail.sync();
    assertEquals(first.records.map((r) => [r.act, r.type, r.section]), [["added", "email", "inbox"], ["added", "email", "inbox"]]);
    assertEquals(mail.web.requests.filter((r) => r.url.includes("track.shop.example")), []);
    const receipt = await lib.record("email", byTitle(lib.feed("mail-google-com"), "Your Shop Example order 112-0000001 has shipped").record!);
    assertEquals(receipt.object.attachments.map((a: { name: string; cid?: string }) => [a.name, a.cid ?? null]), [
      ["logo.png", "logo@shop.example"],
      ["packing-slip-112-0000001.pdf", null],
    ]);
    assert(lib.memory.text(receipt.files.raw.key).includes("Message-ID: <0100019c-shipped-112-0000001@mail.shop.example>"), "the original");
    assert(lib.memory.text(receipt.files.html.key).includes("track.shop.example"), "the HTML as it came");
    // Mails stay in the library (Q7).
    assertEquals(lib.hs.taken(), []);

    const kept = JSON.parse(await Deno.readTextFile(`${mail.dir}/fixtures/browser/${await firstFixture(mail.dir)}`)).data;
    mail.answers["originals.mjs https://mail.google.com/mail/u/0/#inbox"] = kept;
    lib.clock.now += DAY;
    assertEquals((await mail.sync()).metrics.records, 0);
  } finally {
    await mail.close();
  }
});

async function firstFixture(dir: string): Promise<string> {
  for await (const entry of Deno.readDir(`${dir}/fixtures/browser`)) return entry.name;
  throw new Error("no recorded answer");
}

Deno.test("HomeStation down: the record's act waits and goes with its noun next time", async () => {
  const lib = library();
  const eb = await samplePackage(lib, "www-eventbrite-com");
  try {
    lib.hs.state.down = true;
    const first = await eb.sync();
    assertEquals([first.ok, first.metrics.hs_sent, first.metrics.hs_pending], [true, 0, 1]);
    lib.hs.state.down = false;
    lib.clock.now += DAY;
    const second = await eb.sync();
    assertEquals([second.metrics.records, second.metrics.hs_sent, second.metrics.hs_pending], [0, 1, 0]);
    const sent = lib.hs.taken()[0];
    const item = items(lib.feed("www-eventbrite-com"))[0];
    assertEquals([sent.spider.article, sent.wrapped?.obj_type, sent.object.wraps], [item.id, "cyevent", (await lib.record("event", item.record!)).object_id]);
  } finally {
    await eb.close();
  }
});

Deno.test("records are kept for their time, and as long as HomeStation holds them", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    const feed = lib.feed("shop-example");
    const drone = byTitle(feed, "DJI Mini 4 Pro");
    const filters = byTitle(feed, "ND Filter Set for Mini 4 Pro");
    const empty = { status: 200, url: "https://shop.example/cart", html: '<html><body><ul class="cart"></ul></body></html>' };
    shop.answers["fetch.mjs https://shop.example/cart"] = empty;
    lib.clock.now += DAY;
    assertEquals((await shop.sync()).records.map((r) => r.act), ["removed", "removed"]);
    const removedDrone = byTitle(lib.feed("shop-example"), "DJI Mini 4 Pro");
    lib.hs.state.held.add(removedDrone.object_id);

    lib.clock.now += 181 * DAY;
    const report = await shop.sync();
    assert(report.removed > 0, report.summary);
    const left = lib.feed("shop-example").items.map((item) => item.title);
    assertEquals(left, ["DJI Mini 4 Pro", "Order 112-0000001 · DJI Mini 4 Pro"]);
    assertEquals(lib.memory.keys(`_data/r/product/${filters.record}`), []);
    assertEquals(lib.memory.keys(`_data/rf/product/${filters.record}/`), []);
    assert(lib.memory.keys(`_data/r/product/${drone.record}`).length === 1, "held by HomeStation");
  } finally {
    await shop.close();
  }
});

Deno.test("a record stays while a card shows it or one of its pictures (#933)", async () => {
  const lib = library();
  const shop = await samplePackage(lib, "shop-example");
  try {
    await shop.sync();
    const feed = lib.feed("shop-example");
    const drone = await lib.record("product", byTitle(feed, "DJI Mini 4 Pro").record!);
    const filters = byTitle(feed, "ND Filter Set for Mini 4 Pro");
    const picture = Object.values(drone.files)[0];
    lib.hs.state.held.add(picture.object);
    lib.hs.state.held.add((await lib.record("product", filters.record!)).object_id);
    shop.answers["fetch.mjs https://shop.example/cart"] = { status: 200, url: "https://shop.example/cart", html: '<html><body><ul class="cart"></ul></body></html>' };
    lib.clock.now += DAY;
    await shop.sync();
    lib.clock.now += 181 * DAY;
    await shop.sync();
    assertEquals([lib.memory.objects.has(picture.key), lib.memory.keys("_data/r/product/").length], [true, 2]);

    lib.hs.state.held.clear();
    lib.clock.now += DAY;
    await shop.sync();
    assertEquals([lib.memory.keys("_data/r/product/"), lib.memory.keys("_data/rf/product/")], [[], []]);
  } finally {
    await shop.close();
  }
});

// A source of raw records (the guard and the budget need records the samples do not have).
const RAW_EXTRACT = `export default async function extract(ctx) {
  const page = await ctx.fetch(ctx.source.home_url + "records.json");
  const spec = JSON.parse(page.text);
  const records = spec.records ?? [];
  for (const text of spec.read ?? []) records.push({ ...await ctx.read("product", text), section: "listing" });
  return { list: [], items: [], records, sections: spec.sections ?? [] };
}`;

async function rawSource(lib: Library, id: string) {
  const def = {
    schema: "buckyos.site.source/1",
    id,
    title: id,
    home_url: `https://${id}.example/`,
    match: [{ host: `${id}.example` }],
    lang: "en",
    kind: "blog",
    needs: "http",
  };
  const dir = await tempDir({ "source.json": JSON.stringify(def), "extract.ts": RAW_EXTRACT });
  const { def: sourceDef } = await readSourcePackage(dir);
  const data = await tempDir();
  const pages: Record<string, Page> = {};
  const web = cannedFetch(pages);
  const source = { ...sourceEntry(sourceDef, "s1", "test", T0), state: "active" as const };
  lib.spider.sources.push(source);
  const put = (spec: unknown) => pages[`${def.home_url}records.json`] = JSON.stringify(spec);
  const sync = (overrides: Partial<SyncEnv> = {}) =>
    syncSource({
      bucket: lib.bucket,
      spider: lib.spider,
      source,
      def: sourceDef,
      dir,
      dataDir: data,
      net: new Net({ fetcher: web.fetcher, sleep: () => Promise.resolve() }),
      translator: null,
      resize: null,
      timeLimitMs: 480_000,
      now: () => lib.clock.now,
      homestation: lib.hs.homestation,
      log: () => {},
      ...overrides,
    });
  const close = async () => {
    await Deno.remove(dir, { recursive: true });
    await Deno.remove(data, { recursive: true });
  };
  return { def, put, sync, close };
}

const product = (n: number, category: string) => ({
  type: "product",
  section: "listing",
  data: { url: `https://guard.example/p/${n}`, name: `Thing ${n}`, category, offer: { price: { amount: 1000 + n, currency: "USD" } } },
});

Deno.test("more than half changing in one same field fails the run: the field is volatile", async () => {
  const lib = library();
  const raw = await rawSource(lib, "guard");
  try {
    raw.put({ records: [1, 2, 3, 4, 5].map((n) => product(n, "Viewed 10 times")) });
    assertEquals((await raw.sync()).metrics.records, 5);
    raw.put({ records: [1, 2, 3, 4, 5].map((n) => product(n, "Viewed 11 times")) });
    lib.clock.now += DAY;
    const report = await raw.sync();
    assertEquals([report.ok, report.kind], [false, "program"]);
    assert(report.summary.includes("only in category"), report.summary);
    assertEquals(items(lib.feed("guard")).map((item) => item.act), Array(5).fill("added"));
    // Two of five changing is news, not noise.
    raw.put({ records: [1, 2, 3, 4, 5].map((n) => product(n, n <= 2 ? "Viewed 11 times" : "Viewed 10 times")) });
    lib.clock.now += DAY;
    assertEquals((await raw.sync()).records.map((r) => r.act), ["changed", "changed"]);
  } finally {
    await raw.close();
  }
});

Deno.test("the day's model tokens used up: a source that reads with the model ends as budget, one that does not publishes", async () => {
  const lib = library({ cap: 50 });
  const reading = await rawSource(lib, "reading");
  const plain = await rawSource(lib, "plain");
  try {
    const call = () => Promise.resolve({ text: "{}", model: "mock", usage: { input_tokens: 60, output_tokens: 0, total_tokens: 60 } });
    const model = new MeteredModel(call, {}, () => lib.clock.now);
    await model.ask({ model: "m", system: "", user: "", schema: { name: "x", schema: {} } });
    const reader = createReader({ model, dailyCap: lib.spider.limits.model_tokens_per_day, now: () => lib.clock.now });
    reading.put({ read: ["Thing 1, $10.00"] });
    const report = await reading.sync({ reader });
    assertEquals([report.ok, report.kind, report.metrics.records], [true, "budget", 0], report.summary);
    assertEquals((lib.feed("reading") as Feed).items, []);
    plain.put({ records: [product(1, "Drones")] });
    const other = await plain.sync({ reader });
    assertEquals([other.ok, other.kind, other.metrics.records], [true, undefined, 1], other.summary);
  } finally {
    await reading.close();
    await plain.close();
  }
});

Deno.test("chain ids are per section: the same thing in the cart and on its page are two entries of one record", async () => {
  const lib = library();
  const raw = await rawSource(lib, "two");
  try {
    const thing = product(1, "Drones");
    raw.put({ records: [thing, { ...thing, section: "page" }] });
    const report = await raw.sync();
    const key = "prod:https://guard.example/p/1";
    assertEquals(report.records.map((r) => r.id), [await chainId("listing", key), await chainId("page", key)]);
    assertEquals(new Set(report.records.map((r) => r.record)).size, 1);
    const file: RecordFile = await lib.record("product", report.records[0].record);
    assertEquals(Object.keys(file.chains), ["two/listing", "two/page"]);
    const listed = (lib.feed("two") as Feed).items as FeedItem[];
    assertEquals(listed.map((item) => item.section), ["listing", "page"]);
  } finally {
    await raw.close();
  }
});

Deno.test("a record file of another schema is refused, not read as no record", async () => {
  const lib = library();
  const raw = await rawSource(lib, "two");
  try {
    raw.put({ records: [product(1, "Drones")] });
    const report = await raw.sync();
    const id = report.records[0].record;
    const key = recordFileKey("product", id);
    const file = await lib.record("product", id);
    await lib.bucket.write(key, JSON.stringify({ ...file, schema: "buckyos.site.record/0" }));
    const err = await assertFails(() => readRecordFile(lib.bucket, "product", id), `${key} in the bucket is not valid`);
    assert(err.message.includes('found "buckyos.site.record/0"') && err.message.includes("pre-release build of BuckyOS"), err.message);
    assertEquals(await readRecordFile(lib.bucket, "product", "0000000000000000"), null);
  } finally {
    await raw.close();
  }
});
