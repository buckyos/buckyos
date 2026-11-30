import { assert, assertEquals, assertFails } from "./testing.ts";
import { PreviewError, previewHandler, servePreview } from "./preview.ts";
import type { PreviewBucket } from "./preview.ts";

const USER = "alice";
const APP = "garden-news.alice.bns.did@alice";
const ORIGIN = "http://127.0.0.1:9";
const BASE = `${ORIGIN}/home/${USER}/garden/${encodeURIComponent(APP)}/`;
const IMAGE = `${"a".repeat(64)}.jpg`;
const OTHER_IMAGE = `${"b".repeat(64)}.png`;

const source = (id: string, state = "active", extra: Record<string, unknown> = {}) => ({
  id,
  title: `Title of ${id}`,
  home_url: `https://${id}.example.com/`,
  lang: "ja",
  kind: "news",
  needs: "http",
  state,
  ...extra,
});

const feed = (id: string, state = "ok", image: string | null = null) => ({
  schema: "buckyos.site.feed/1",
  source: id,
  status: { state, checked_at: 1764001800000, published_at: 1764001800000, error: null, pending: null, login_url: null },
  items: [{ id: "0123456789abcdef", title: "t", summary: "", image, tags: [], published_at: 1, fetched_at: 1, rev: 1 }],
  updated_at: 1764001800000,
});

const article = (id: string, src: string) => ({
  schema: "buckyos.site.article/1",
  id,
  source: src,
  url: "https://example.com/a",
  blocks: [
    { type: "p", text: { o: "x", t: "x" } },
    { type: "img", src: `_data/img/${IMAGE}`, w: 10, h: 10 },
    { type: "img", src: "https://evil.example/x.png", w: 10, h: 10 },
  ],
  images: { "cyfile:1": { key: `_data/img/${IMAGE}`, w: 10, h: 10 } },
  thumb: `_data/img/${OTHER_IMAGE}`,
});

const SPIDER = {
  schema: "buckyos.spider/1",
  language: "zh-CN",
  sources: [
    source("fine"),
    source("paused", "paused"),
    source("upgrade"),
    source("setup", "failed"),
    source("waiting"),
    source("hidden"),
  ],
  upgrades: [
    { id: "u1", source: "upgrade", state: "open" },
    { id: "u2", source: "fine", state: "closed" },
  ],
  updated_at: 5,
};

const EVENTS = {
  schema: "buckyos.garden.events/1",
  events: [
    {
      id: "e-both",
      title: "Both",
      summary: "s",
      articles: [
        { id: "1111111111111111", adds: "a", title: "one", source: "fine", at: 1 },
        { id: "2222222222222222", adds: "b", title: "two", source: "elsewhere", at: 2 },
      ],
      updated_at: 3,
    },
    { id: "e-none", title: "None", summary: "", articles: [{ id: "3333333333333333", source: "elsewhere" }], updated_at: 3 },
    { id: "Bad Id!", title: "x", articles: [{ id: "1111111111111111", source: "fine" }] },
  ],
  updated_at: 4,
};

async function write(path: string, value: unknown) {
  await Deno.mkdir(path.slice(0, path.lastIndexOf("/")), { recursive: true });
  await Deno.writeFile(path, value instanceof Uint8Array ? value : new TextEncoder().encode(JSON.stringify(value)));
}

/** A garden directory and, beside it, a data directory in the `site try --out` layout. */
async function fixture(columns: unknown[] = []): Promise<{ gardenDir: string; dataDir: string; root: string }> {
  const root = await Deno.makeTempDir({ prefix: "preview-test-" });
  const gardenDir = `${root}/garden`;
  const dataDir = `${root}/data`;
  await write(`${gardenDir}/web/index.html`, new TextEncoder().encode("<!doctype html><title>g</title>"));
  await write(`${gardenDir}/web/app.js`, new TextEncoder().encode("export default 1"));
  await write(`${gardenDir}/web/garden.json`, {
    schema: "buckyos.garden/1",
    title: "My garden",
    language: "en",
    user: USER,
    app: APP,
    home: null,
    columns,
    params: {},
  });
  await write(`${dataDir}/_data/spider.json`, SPIDER);
  for (const id of ["fine", "paused", "upgrade", "setup"]) await write(`${dataDir}/_data/feed/${id}.json`, feed(id));
  await write(`${dataDir}/_data/feed/onlyfeed.json`, feed("onlyfeed", "needs_login", `_data/img/${IMAGE}`));
  await write(`${dataDir}/_data/a/1111111111111111.json`, article("1111111111111111", "fine"));
  await write(`${dataDir}/_data/a/2222222222222222.json`, article("2222222222222222", "elsewhere"));
  await write(`${dataDir}/_data/img/${IMAGE}`, new Uint8Array([1, 2, 3]));
  await write(`${dataDir}/events.json`, EVENTS);
  return { gardenDir, dataDir, root };
}

const get = (handler: (r: Request) => Promise<Response>, path: string, init: RequestInit = {}) =>
  handler(new Request(path.startsWith("http") ? path : `${ORIGIN}${path}`, init));

async function ownerToken(handler: (r: Request) => Promise<Response>): Promise<string> {
  const response = await get(handler, "/sso_refresh", { method: "POST" });
  const body = await response.json();
  assertEquals(body.identity.kind, "account");
  assertEquals(body.identity.user_id, USER);
  return body.session_token;
}

async function reads(dataDir: string): Promise<unknown[]> {
  const out: unknown[] = [];
  try {
    for await (const day of Deno.readDir(`${dataDir}/_read`)) {
      assert(/^\d{8}$/.test(day.name), `a day: ${day.name}`);
      for await (const file of Deno.readDir(`${dataDir}/_read/${day.name}`)) {
        assert(/^[0-9A-HJKMNP-TV-Z]{26}\.json$/.test(file.name), `a ULID: ${file.name}`);
        out.push(JSON.parse(await Deno.readTextFile(`${dataDir}/_read/${day.name}/${file.name}`)));
      }
    }
  } catch (err) {
    if (!(err instanceof Deno.errors.NotFound)) throw err;
  }
  return out;
}

Deno.test("the page is the garden's web/, and garden.json points at this server's read API", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const page = await get(handler, "/");
    assertEquals(page.status, 200);
    assertEquals(page.headers.get("content-type"), "text/html; charset=utf-8");
    assertEquals((await get(handler, "/app.js")).headers.get("content-type"), "text/javascript; charset=utf-8");
    const garden = await (await get(handler, "/garden.json")).json();
    assertEquals(garden.home, BASE);
    assertEquals(garden.title, "My garden");
    // the address the page was asked for is the one it is told
    assertEquals((await (await get(handler, "http://garden-news.localhost:9/garden.json")).json()).home,
      `http://garden-news.localhost:9/home/${USER}/garden/${encodeURIComponent(APP)}/`);
    for (const path of ["/missing.js", "/../data/_data/spider.json", "/%2e%2e/data/events.json"]) {
      assertEquals((await get(handler, path)).status, 404, path);
    }
    assertEquals((await get(handler, "/", { method: "POST" })).status, 405);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("sources.json: every source of the data with a feed or a line in spider.json, in its display state", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const response = await get(handler, `${BASE}sources.json`);
    assertEquals(response.headers.get("cache-control"), "no-cache");
    const etag = response.headers.get("etag")!;
    const body = await response.json();
    assertEquals(body.schema, "buckyos.garden.sources/1");
    assertEquals(body.title, "My garden");
    assertEquals(body.language, "zh-CN");
    // reading records are the owner's: on for the owner's token only, and only while spider.json has them on
    assertEquals(body.reading, false);
    const token = await ownerToken(handler);
    const reading = async (auth: string) =>
      (await (await get(handler, `${BASE}sources.json`, { headers: { authorization: auth } })).json()).reading;
    assertEquals([await reading(`Bearer ${token}`), await reading("Bearer someone-else")], [true, false]);
    await write(`${dataDir}/_data/spider.json`, { ...SPIDER, reading: { enabled: false } });
    assertEquals(await reading(`Bearer ${token}`), false);
    await write(`${dataDir}/_data/spider.json`, SPIDER);
    assertEquals(body.updated_at, 1764001800000);
    const states = Object.fromEntries(body.sources.map((one: { id: string; state: string }) => [one.id, one.state]));
    assertEquals(states, {
      fine: "ok",
      paused: "paused",
      upgrade: "needs_upgrade",
      setup: "failed",
      waiting: "preparing",
      hidden: "preparing",
      onlyfeed: "needs_login",
    });
    assertEquals(body.sources[0], {
      id: "fine",
      title: "Title of fine",
      home_url: "https://fine.example.com/",
      lang: "ja",
      kind: "news",
      state: "ok",
      checked_at: 1764001800000,
    });
    const known = body.sources.find((one: { id: string }) => one.id === "onlyfeed");
    assertEquals([known.title, known.home_url], ["onlyfeed", null]);
    // `@` as it is, and an unchanged answer by its ETag
    const again = await get(handler, `${ORIGIN}/home/${USER}/garden/${APP}/sources.json`, { headers: { "if-none-match": etag } });
    assertEquals(again.status, 304);
    assertEquals((await get(handler, `${ORIGIN}/home/bob/garden/${encodeURIComponent(APP)}/sources.json`)).status, 404);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("feeds, articles and images are the API's: picture keys become img/<name>, and only those of the garden's sources", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const items = (await (await get(handler, `${BASE}feed/onlyfeed.json`)).json()).items;
    assertEquals(items[0].image, `img/${IMAGE}`);
    assertEquals((await get(handler, `${BASE}feed/waiting.json`)).status, 404);
    assertEquals((await get(handler, `${BASE}feed/nowhere.json`)).status, 404);

    const a = await (await get(handler, `${BASE}a/1111111111111111.json`)).json();
    assertEquals(a.blocks.map((block: { src?: unknown }) => block.src), [undefined, `img/${IMAGE}`, null]);
    assertEquals(a.thumb, `img/${OTHER_IMAGE}`);
    assertEquals(a.images["cyfile:1"].key, `img/${IMAGE}`);
    // an article whose source is not the garden's is not there
    assertEquals((await get(handler, `${BASE}a/2222222222222222.json`)).status, 404);
    assertEquals((await get(handler, `${BASE}a/nothex.json`)).status, 404);

    const image = await get(handler, `${BASE}img/${IMAGE}`);
    assertEquals(image.headers.get("content-type"), "image/jpeg");
    assertEquals(image.headers.get("cache-control"), "private, max-age=31536000, immutable");
    assertEquals(new Uint8Array(await image.arrayBuffer()), new Uint8Array([1, 2, 3]));
    assertEquals((await get(handler, `${BASE}img/${OTHER_IMAGE}`)).status, 404);
    assertEquals((await get(handler, `${BASE}img/x.jpg`)).status, 404);
    assertEquals((await get(handler, `${BASE}feed/fine.json`, { method: "DELETE" })).status, 405);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("events.json keeps the articles of the garden's sources and the events left with any", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const body = await (await get(handler, `${BASE}events.json`)).json();
    assertEquals(body.schema, "buckyos.garden.events/1");
    assertEquals(body.events, [{
      id: "e-both",
      title: "Both",
      summary: "s",
      articles: [{ id: "1111111111111111", adds: "a", title: "one", source: "fine", at: 1 }],
      updated_at: 3,
    }]);
    await Deno.remove(`${dataDir}/events.json`);
    assertEquals((await (await get(handler, `${BASE}events.json`)).json()).events, []);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("_read takes the owner's records only, checked as the Zone checks them, into <data>/_read/", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const token = await ownerToken(handler);
    const record = { article: "1111111111111111", source: "fine", opened_at: 1, dwell_ms: 3000, max_scroll: 40 };
    const post = (body: string, auth?: string) =>
      get(handler, `${BASE}_read`, { method: "POST", body, headers: auth ? { authorization: auth } : {} });
    assertEquals((await post(JSON.stringify([record]))).status, 401);
    assertEquals((await post(JSON.stringify([record]), "Bearer someone-else")).status, 403);
    assertEquals((await post(" ".repeat((16 << 10) + 1), `Bearer ${token}`)).status, 413);
    for (const bad of [[], [{ ...record, extra: 1 }], [{ ...record, max_scroll: 101 }], [{ ...record, article: "X" }], {}, Array(51).fill(record)]) {
      assertEquals((await post(JSON.stringify(bad), `Bearer ${token}`)).status, 400, JSON.stringify(bad).slice(0, 60));
    }
    // PSP §3.6 has no `_supplement` source any more
    assertEquals((await post(JSON.stringify([{ ...record, source: "_supplement" }]), `Bearer ${token}`)).status, 400);
    assertEquals((await post(JSON.stringify([record]), `Bearer ${token}`)).status, 204);
    assertEquals((await post(JSON.stringify([record, record]), `Bearer ${token}`)).status, 204);
    assertEquals((await reads(dataDir)).length, 2);
    assertEquals((await get(handler, `${BASE}_read`)).status, 405);

    // with reading records off in spider.json they are taken and dropped
    await write(`${dataDir}/_data/spider.json`, { ...SPIDER, reading: { enabled: false } });
    assertEquals((await post(JSON.stringify([record]), `Bearer ${token}`)).status, 204);
    assertEquals((await reads(dataDir)).length, 2);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("the read API answers another origin, and its preflight", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const handler = await previewHandler({ gardenDir, dataDir });
    const app = "http://garden-news.localhost:9";
    const preflight = await get(handler, `${BASE}_read`, {
      method: "OPTIONS",
      headers: { origin: app, "access-control-request-method": "POST", "access-control-request-headers": "authorization,content-type" },
    });
    assertEquals(preflight.status, 204);
    assertEquals(preflight.headers.get("access-control-allow-origin"), app);
    assertEquals(preflight.headers.get("access-control-allow-headers"), "Authorization, Content-Type");
    assertEquals(preflight.headers.get("access-control-allow-credentials"), "true");
    assertEquals(preflight.headers.get("access-control-max-age"), "600");
    const answer = await get(handler, `${BASE}sources.json`, { headers: { origin: app } });
    assertEquals(answer.headers.get("access-control-allow-origin"), app);
    assertEquals(answer.headers.get("vary"), "Origin");
    const missing = await get(handler, `${BASE}feed/nowhere.json`, { headers: { origin: app } });
    assertEquals([missing.status, missing.headers.get("access-control-allow-origin")], [404, app]);
    assertEquals((await get(handler, `${BASE}sources.json`)).headers.get("access-control-allow-origin"), null);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("without --data the Spider bucket is read: the sources the columns name, no events, nothing written", async () => {
  const { gardenDir, dataDir, root } = await fixture([{ id: "c", title: "C", sources: ["fine", "upgrade", "onlyfeed", "nowhere"] }]);
  try {
    const asked: string[] = [];
    const bucket: PreviewBucket = {
      async read(key) {
        asked.push(key);
        try {
          return { bytes: await Deno.readFile(`${dataDir}/${key}`), etag: null };
        } catch {
          return null;
        }
      },
    };
    const handler = await previewHandler({ gardenDir, bucket });
    const sources = await (await get(handler, `${BASE}sources.json`)).json();
    // onlyfeed has no line in spider.json, nowhere is not a source at all
    assertEquals(sources.sources.map((one: { id: string; state: string }) => [one.id, one.state]), [["fine", "ok"], ["upgrade", "needs_upgrade"]]);
    assert(asked.includes("_data/spider.json"), "spider.json is read from the bucket");
    assertEquals((await get(handler, `${BASE}feed/paused.json`)).status, 404);
    assertEquals((await get(handler, `${BASE}a/1111111111111111.json`)).status, 200);
    assertEquals((await (await get(handler, `${BASE}events.json`)).json()).events, []);
    assertEquals((await get(handler, `${BASE}img/${IMAGE}`)).status, 200);
    const token = await ownerToken(handler);
    const record = { article: "1111111111111111", source: "fine", opened_at: 1, dwell_ms: 3000, max_scroll: 40 };
    const sent = await get(handler, `${BASE}_read`, { method: "POST", body: JSON.stringify([record]), headers: { authorization: `Bearer ${token}` } });
    assertEquals(sent.status, 204);
    assertEquals(await reads(dataDir), []);
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("a directory that is not a garden, or nothing to read, is refused", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const refused = [
      await assertFails(() => previewHandler({ gardenDir: `${root}/nowhere`, dataDir }), "index.html"),
      await assertFails(() => previewHandler({ gardenDir }), "data directory or the Spider bucket"),
      await assertFails(() => previewHandler({ gardenDir, dataDir: `${root}/nowhere` }), "not a directory"),
    ];
    await write(`${gardenDir}/web/garden.json`, { schema: "buckyos.garden/1", title: "x" });
    refused.push(await assertFails(() => previewHandler({ gardenDir, dataDir }), "user (the owner's user name) is not set"));
    assert(refused.every((err) => err instanceof PreviewError), "a PreviewError each");
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});

Deno.test("servePreview listens on the port and stops", async () => {
  const { gardenDir, dataDir, root } = await fixture();
  try {
    const preview = await servePreview({ gardenDir, dataDir, port: 0 });
    assert(preview.port > 0, "a port");
    assertEquals(preview.url, `http://127.0.0.1:${preview.port}/`);
    const garden = await (await fetch(`${preview.url}garden.json`)).json();
    assertEquals(garden.home, `http://127.0.0.1:${preview.port}/home/${USER}/garden/${encodeURIComponent(APP)}/`);
    const sources = await (await fetch(`${garden.home}sources.json`)).json();
    assertEquals(sources.sources.length, 7);
    await preview.shutdown();
    await preview.finished;
  } finally {
    await Deno.remove(root, { recursive: true });
  }
});
