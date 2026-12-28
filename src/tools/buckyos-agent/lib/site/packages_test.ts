import { getSource, putSource, readSourcePackage, removeSource } from "./packages.ts";
import { SiteBucket } from "./store.ts";
import { assertEquals, assertFails, fixture, memoryStore, tempDir } from "./testing.ts";
import { feedKey, SPIDER_KEY } from "./types.ts";
import type { Spider } from "./types.ts";

const SPIDER = await fixture("site/spider.json") as Spider;
const T = 1764100000000;

const SOURCE = {
  schema: "buckyos.site.source/1",
  id: "www-itmedia-co-jp",
  title: "ITmedia",
  home_url: "https://www.itmedia.co.jp/",
  match: [{ host: "www.itmedia.co.jp" }],
  lang: "ja",
  kind: "blog",
  needs: "http",
  comments: 0,
};

function pkg(patch: Record<string, unknown> = {}, files: Record<string, string> = {}) {
  return tempDir({
    "source.json": JSON.stringify({ ...SOURCE, ...patch }),
    "extract.ts": "export default async () => ({ list: [], items: [] })",
    "fixtures/index.json": "{}",
    "NOTES.md": "notes",
    ".git/config": "hidden",
    ...files,
  });
}

async function library() {
  const memory = memoryStore({ [SPIDER_KEY]: JSON.stringify(SPIDER), [feedKey("news-yahoo-co-jp")]: "{}" });
  await memory.seed();
  return { memory, bucket: new SiteBucket(memory.store, "b") };
}

Deno.test("a source package is checked before anything is stored", async () => {
  const { memory, bucket } = await library();
  const bad = await tempDir({ "source.json": JSON.stringify({ ...SOURCE, id: "ITmedia", needs: "vpn" }), "readme.txt": "x" });
  const notJson = await tempDir({ "source.json": "{", "extract.ts": "" });
  try {
    const err = await assertFails(() => putSource(bucket, bad, { by: "me", addedBy: "me" }), "is not valid");
    assertEquals((err as unknown as { problems: string[] }).problems.length, 3, JSON.stringify(err.message));
    await assertFails(() => readSourcePackage(notJson), "source.json is not JSON");
    await assertFails(() => readSourcePackage(`${bad}/nowhere`), "");
    assertEquals(memory.log, []);
  } finally {
    await Deno.remove(bad, { recursive: true });
    await Deno.remove(notJson, { recursive: true });
  }
});

Deno.test("source put stores the next version and writes the entry; the owner's settings survive a new put", async () => {
  const { memory, bucket } = await library();
  const dir = await pkg();
  try {
    const first = await putSource(bucket, dir, { by: "did:bns:jarvis.alice", addedBy: "work:ws-1", now: T });
    assertEquals([first.id, first.version, first.files], ["www-itmedia-co-jp", "s1", ["NOTES.md", "extract.ts", "fixtures/index.json", "source.json"]]);
    assertEquals(memory.keys("_src/www-itmedia-co-jp/"), [
      "_src/www-itmedia-co-jp/s1/NOTES.md",
      "_src/www-itmedia-co-jp/s1/extract.ts",
      "_src/www-itmedia-co-jp/s1/fixtures/index.json",
      "_src/www-itmedia-co-jp/s1/source.json",
    ]);
    assertEquals(memory.log.at(-1), `put ${SPIDER_KEY}`, "spider.json after the package");
    const stored = memory.json(SPIDER_KEY) as Spider;
    assertEquals(stored.sources.at(-1), {
      id: "www-itmedia-co-jp",
      title: "ITmedia",
      home_url: "https://www.itmedia.co.jp/",
      match: [{ host: "www.itmedia.co.jp" }],
      lang: "ja",
      kind: "blog",
      needs: "http",
      job: "src-www-itmedia-co-jp",
      version: "s1",
      every_secs: 21600,
      max_new: 20,
      keep_days: 30,
      comments: 0,
      state: "preparing",
      note: null,
      added_at: T,
      added_by: "work:ws-1",
    });
    assertEquals([stored.updated_at, stored.updated_by, stored.sources.length], [T, "did:bns:jarvis.alice", 4]);

    // The owner renames it and slows it down; the next package changes the address rules.
    await bucket.updateSpider((draft) => Object.assign(draft.sources.at(-1)!, { title: "IT 新闻", every_secs: 43200, keep_days: 7 }), "owner");
    await Deno.writeTextFile(`${dir}/source.json`, JSON.stringify({ ...SOURCE, title: "ITmedia NEWS", every_secs: 3600, match: [{ host: "www.itmedia.co.jp", path: "/news/*" }] }));
    const second = await putSource(bucket, dir, { state: "active", by: "did:bns:jarvis.alice", addedBy: "work:ws-2", now: T + 1 });
    const entry = (memory.json(SPIDER_KEY) as Spider).sources.at(-1)!;
    assertEquals(
      [second.version, entry.version, entry.title, entry.every_secs, entry.keep_days, entry.match, entry.state, entry.added_at, entry.added_by],
      ["s2", "s2", "IT 新闻", 43200, 7, [{ host: "www.itmedia.co.jp", path: "/news/*" }], "active", T, "work:ws-1"],
    );

    // failed with the reason; three versions are kept.
    const failed = await putSource(bucket, dir, { state: "failed", note: "正文需要订阅", by: "a", addedBy: "a" });
    assertEquals([failed.entry.state, failed.entry.note, failed.version], ["failed", "正文需要订阅", "s3"]);
    const fourth = await putSource(bucket, dir, { state: "active", by: "a", addedBy: "a" });
    assertEquals([fourth.version, fourth.entry.note, await bucket.folders("_src/www-itmedia-co-jp/")], ["s4", null, ["s2", "s3", "s4"]]);
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

Deno.test("a goal that adds a source says what for; who added it and what for stay with the source", async () => {
  const { memory, bucket } = await library();
  const dir = await pkg();
  try {
    const added = await putSource(bucket, dir, { state: "active", by: "did:bns:jarvis.alice", addedBy: "goal:g-1", addedFor: "湖人赛季", now: T });
    assertEquals([added.entry.added_by, added.entry.added_for, added.entry.note], ["goal:g-1", "湖人赛季", null]);
    const repaired = await putSource(bucket, dir, { by: "did:bns:jarvis.alice", addedBy: "goal:g-2" });
    const failed = await putSource(bucket, dir, { state: "failed", note: "要登录", by: "a", addedBy: "a" });
    assertEquals([repaired.entry.added_by, repaired.entry.added_for, failed.entry.added_for, failed.entry.note], ["goal:g-1", "湖人赛季", "湖人赛季", "要登录"]);
    assertEquals((memory.json(SPIDER_KEY) as Spider).sources.at(-1)!.added_for, "湖人赛季");
  } finally {
    await Deno.remove(dir, { recursive: true });
  }
});

Deno.test("source get writes the current version into an empty directory; source rm takes the source out of the library and its gardens", async () => {
  const { memory, bucket } = await library();
  const dir = await pkg();
  const out = await tempDir();
  try {
    await putSource(bucket, dir, { by: "a", addedBy: "a" });
    await putSource(bucket, dir, { by: "a", addedBy: "a" });
    const got = await getSource(bucket, memory.json(SPIDER_KEY) as Spider, "www-itmedia-co-jp", `${out}/pkg`);
    assertEquals([got.version, got.files], ["s2", ["NOTES.md", "extract.ts", "fixtures/index.json", "source.json"]]);
    assertEquals((await readSourcePackage(`${out}/pkg`)).def.id, "www-itmedia-co-jp");
    await assertFails(() => getSource(bucket, memory.json(SPIDER_KEY) as Spider, "www-itmedia-co-jp", `${out}/pkg`), "not empty");
    await assertFails(() => getSource(bucket, memory.json(SPIDER_KEY) as Spider, "nothing-here", `${out}/x`), "no source");

    // Yahoo is granted to a garden and has a feed.
    await memory.write("_src/news-yahoo-co-jp/s2/source.json", "{}");
    const removed = await removeSource(bucket, "news-yahoo-co-jp", "owner");
    const after = memory.json(SPIDER_KEY) as Spider;
    assertEquals(
      [removed, after.sources.some((source) => source.id === "news-yahoo-co-jp"), after.gardens["garden-news.alice.bns.did@alice"].sources],
      [2, false, ["news-ycombinator-com"]],
    );
    assertEquals([memory.objects.has(feedKey("news-yahoo-co-jp")), memory.keys("_src/news-yahoo-co-jp/")], [false, []]);
    await assertFails(() => removeSource(bucket, "news-yahoo-co-jp", "owner"), "no source");

    // An Agent may not delete in the owner's bucket: what it cannot remove is set to expire, and the source is gone.
    memory.hooks.noDelete = true;
    const at = Date.now();
    assertEquals(await removeSource(bucket, "www-itmedia-co-jp", "did:bns:jarvis.alice"), 9);
    assertEquals((memory.json(SPIDER_KEY) as Spider).sources.map((source) => source.id), ["news-ycombinator-com", "www-nikkei-com"]);
    for (const key of memory.keys("_src/www-itmedia-co-jp/")) {
      const expires = memory.objects.get(key)!.expiresAt!;
      assertEquals(expires >= at && expires <= Date.now(), true, key);
    }
  } finally {
    await Deno.remove(dir, { recursive: true });
    await Deno.remove(out, { recursive: true });
  }
});
