// `site capture`: one page found outside the sources (a search result), into the
// library as an article of the reserved source `_found` and into the owner's
// HomeStation: Spider Library Protocol §5.7. The page comes from a plain request,
// or as the browser saved it; its text is where most text is (`mainElement`),
// made into blocks as `ctx.blocks` does; images, translation, the FeedObject
// and the article are those of a sync. A page whose JSON-LD says it is a product
// or an event is taken in as a record of that thing (`section: page`) instead.
// The feed of `_found` lists what was taken in, cleaned up like a source's.

import { errorCode } from "../reflow.ts";
import { checkBatch } from "./check.ts";
import { decodeText, domBlocks, loadDom, mainElement, Net } from "./extract.ts";
import { buildFeedObject } from "./feed.ts";
import { jsonldNodes, jsonldRecords } from "./jsonld.ts";
import { chainId, cleanRecords, expiredChains, processRecords, readRecordFile } from "./records.ts";
import type { ChainIndex } from "./records.ts";
import { refusedObject } from "./homestation.ts";
import type { CaptureResult, HomeStation } from "./homestation.ts";
import type { Resize } from "./images.ts";
import { KEEP_READ_DAYS, sameOriginal, shownImages, storeImages, writeArticle } from "./pipeline.ts";
import type { Fetched } from "./pipeline.ts";
import { articleAddress, feedProblems, invalid, MAX_FEED_ITEMS, SiteBucket } from "./store.ts";
import { articleKey, FEED_SCHEMA, feedKey, FOUND_SOURCE, markdownKey, RECORD_OBJ_TYPES, SiteError } from "./types.ts";
import type { Article, Feed, FeedItem, RawArticle, RawBlock, RecordDraft, SourceDef, SourceEntry, SourceNeeds, Spider } from "./types.ts";
import type { Translator } from "./translate.ts";

const DAY_MS = 86_400_000;
/** How long an article of `_found` is kept: a news source's `keep_days` (180 days when the owner read it). */
export const FOUND_KEEP_DAYS = 30;
const MAX_LINKS = 20;
/** Text kept of one page: what one translation request carries; the rest is in the original. */
export const MAX_CAPTURE_CHARS = 12_000;
const MAX_SITE_NAME = 200;
const FEED_WRITE_TRIES = 3;

export const BROWSER_HINT =
  "When a reader who is not signed in sees the article in a browser, open it there (agent-browser open <url>), save it with agent-browser run and a script that returns { url: page.url(), html: await page.content() }, and give what it printed with --file";

/** The page as the browser saved it (`--file`). */
export interface SavedPage {
  html: string;
  url?: string;
}

/**
 * A saved page: HTML, or what `agent-browser run` printed for a script that
 * returned `{ url, html }` or the HTML itself.
 */
export function savedPage(text: string): SavedPage {
  const start = text.trimStart()[0];
  if (start !== "{" && start !== '"') return { html: text };
  let value: unknown;
  try {
    value = JSON.parse(text);
  } catch {
    return { html: text };
  }
  if (typeof value === "string") return { html: value };
  const page = value as { html?: unknown; url?: unknown } | null;
  if (typeof page?.html !== "string") {
    throw new SiteError("invalid", "the file is JSON without the page: give the HTML, or what agent-browser run printed for a script that returns { url, html }");
  }
  return { html: page.html, ...(typeof page.url === "string" ? { url: page.url } : {}) };
}

/** What a page of a site gives as an article, and what it says about itself. */
export interface PageArticle {
  raw: RawArticle;
  site: string;
  /** The page says it is not free to read (schema.org `isAccessibleForFree`). */
  paid: boolean;
  /** The page has a password field. */
  signIn: boolean;
}

// The objects of the page's JSON-LD blocks, `@graph` entries among them.
function linkedData(doc: Document): Record<string, unknown>[] {
  const found: Record<string, unknown>[] = [];
  const walk = (value: unknown) => {
    if (Array.isArray(value)) {
      value.forEach(walk);
    } else if (value && typeof value === "object") {
      found.push(value as Record<string, unknown>);
      walk((value as Record<string, unknown>)["@graph"]);
    }
  };
  for (const script of Array.from(doc.querySelectorAll('script[type="application/ld+json"]'))) {
    try {
      walk(JSON.parse(script.textContent ?? ""));
    } catch {
      // a block that is not JSON says nothing
    }
  }
  return found;
}

function names(author: unknown): string {
  const list = Array.isArray(author) ? author : [author];
  return list.flatMap((entry) => {
    const name = typeof entry === "string" ? entry : (entry as { name?: unknown } | null)?.name;
    return typeof name === "string" && name.trim() ? [name.trim()] : [];
  }).join(", ");
}

function absolute(href: string, base: string): string | null {
  try {
    const url = new URL(href, base);
    return url.protocol === "http:" || url.protocol === "https:" ? url.href : null;
  } catch {
    return null;
  }
}

/** The article of an HTML page at `url`; `base` resolves its relative addresses (where the page was in the end). */
export async function pageArticle(html: string, url: string, base: string, log?: (message: string) => void): Promise<PageArticle> {
  const doc = (await loadDom()).html(html);
  const meta = (...keys: string[]) => {
    for (const key of keys) {
      const value = doc.querySelector(`meta[property="${key}"], meta[name="${key}"], meta[itemprop="${key}"]`)
        ?.getAttribute("content")?.trim();
      if (value) return value;
    }
    return "";
  };
  const text = (element: Element | null | undefined) => (element?.textContent ?? "").replace(/\s+/g, " ").trim();
  const data = linkedData(doc);
  const field = (name: string) => data.map((entry) => entry[name]).find((value) => value !== undefined && value !== null);

  const main = mainElement(doc);
  const headline = field("headline");
  const title = meta("og:title", "twitter:title") || (typeof headline === "string" ? headline.trim() : "") ||
    text(doc.querySelector("h1")) || text(doc.querySelector("title"));
  const { blocks, links } = main ? domBlocks(main, base, log) : { blocks: [] as RawBlock[], links: [] };
  if (blocks[0]?.type === "h2" && blocks[0].text === title) blocks.shift();
  let chars = 0;
  const kept = blocks.findIndex((block) =>
    (chars += block.type === "img" ? 0 : block.type === "table" ? block.rows.flat().join("").length : block.text.length) >
      MAX_CAPTURE_CHARS
  );
  if (kept >= 0) {
    log?.(`${url}: ${blocks.length - Math.max(kept, 1)} of ${blocks.length} blocks left out: the first ${MAX_CAPTURE_CHARS} characters are kept`);
    blocks.splice(Math.max(kept, 1));
  }
  const image = meta("og:image", "twitter:image");
  const cover = image ? absolute(image, base) : null;
  if (cover && !/\.svg$/i.test(new URL(cover).pathname) && !blocks.some((block) => block.type === "img")) {
    blocks.unshift({ type: "img", url: cover });
  }
  const datePublished = field("datePublished");
  const published = Date.parse(
    meta("article:published_time", "datePublished") || (typeof datePublished === "string" ? datePublished : "") ||
      (main?.querySelector("time[datetime]")?.getAttribute("datetime") ?? ""),
  );
  const lang = doc.documentElement?.getAttribute("lang")?.trim() || meta("og:locale").replace("_", "-");
  const byline = meta("author", "article:author") || names(field("author"));
  const summary = meta("description", "og:description");
  const raw: RawArticle = {
    url,
    title,
    ...(lang ? { lang } : {}),
    ...(Number.isFinite(published) ? { published_at: published } : {}),
    ...(byline ? { byline } : {}),
    ...(summary ? { summary } : {}),
    blocks,
    links: links.slice(0, MAX_LINKS),
  };
  return {
    raw,
    site: (meta("og:site_name") || new URL(base).hostname.replace(/^www\./, "")).slice(0, MAX_SITE_NAME),
    paid: data.some((entry) => entry.isAccessibleForFree === false || /^false$/i.test(String(entry.isAccessibleForFree))),
    signIn: !!doc.querySelector('input[type="password"]'),
  };
}

/** The page at `url` with a plain request. Only HTML that every reader gets is taken. */
async function fetchPage(net: Net, url: string): Promise<SavedPage> {
  const response = await net.get(url, { headers: { accept: "text/html,application/xhtml+xml;q=0.9,*/*;q=0.5" } });
  const status = response.status;
  if (status === 401 || status === 402) {
    throw new SiteError("auth", `${url}: HTTP ${status}, the page asks to sign in or to pay; only public pages are captured`);
  }
  if (status === 404 || status === 410) throw new SiteError("program", `${url}: HTTP ${status}, there is no such page`);
  if (status !== 200) throw new SiteError("program", `${url}: HTTP ${status} to a plain request. ${BROWSER_HINT}`);
  const type = response.headers.get("content-type");
  if (type && !/html|xml/i.test(type)) throw new SiteError("program", `${url} is ${type.split(";")[0]}, not a web page`);
  return { html: decodeText(response.bytes, type), url: response.url };
}

export interface CaptureEnv {
  bucket: SiteBucket;
  spider: Spider;
  url: string;
  /** The page as the browser saved it (`--file`); without it the page is fetched. */
  page?: SavedPage;
  /** Tags for the FeedObject, besides the article's topics. */
  tags: string[];
  net: Net;
  /** `null`: the original is kept as the translation. */
  translator: Translator | null;
  resize: Resize | null;
  homestation: HomeStation;
  now?: () => number;
  log: (message: string) => void;
}

export interface CaptureReport {
  article: string;
  object_id: string;
  url: string;
  title: string;
  original_title: string;
  tags: string[];
  rev: number;
  /**
   * `new`; `revised`: a new version of what was captured before (the page changed, or there are new tags);
   * `unchanged`: as it was captured before; `source`: an article of that source of the library, left as it is.
   */
  stored: "new" | "revised" | "unchanged" | "source";
  source: string;
  source_title: string;
  images: number;
  missing_images: number;
  /** Old articles of `_found` removed (or set to expire) on the way. */
  removed: number;
  homestation: CaptureResult | { error: string; refused: boolean };
  /** The page was a product or an event: its record, and what happened to it (`null`: nothing changed). */
  record?: { type: string; id: string; act: string | null; summary: string };
}

/** The next version of an article captured before, with more tags in its FeedObject: nothing fetched or translated anew. */
async function retag(bucket: SiteBucket, spider: Spider, previous: Article, tags: string[]): Promise<Article> {
  const { object, object_id: _, ...body } = previous;
  const next = { ...body, rev: previous.rev + 1 };
  const shell = buildFeedObject(next, { ownerDid: spider.owner_did, wraps: object.wraps ?? "", baseOn: previous.object_id, tags });
  const article: Article = { ...next, ...shell };
  await bucket.writeArticle(article);
  return article;
}

const listed = (article: Article): FeedItem => ({
  id: article.id,
  type: "article",
  act: article.object.act ?? "added",
  object_id: article.object_id,
  url: article.url,
  title: article.title.t,
  summary: article.summary.t,
  image: article.thumb,
  tags: article.tags,
  published_at: article.published_at,
  fetched_at: article.fetched_at,
  rev: article.rev,
});

/** Changes the feed of `_found` with `If-Match`; newest capture first, at most 100 entries. */
async function updateFound(bucket: SiteBucket, change: (feed: Feed) => void, now: number): Promise<void> {
  const key = feedKey(FOUND_SOURCE);
  for (let attempt = 1;; attempt += 1) {
    const found = await bucket.readJson(key);
    const problems = found ? feedProblems(found.value) : [];
    if (problems.length) throw invalid(`${key} in the bucket`, problems);
    const feed: Feed = found ? found.value as Feed : {
      schema: FEED_SCHEMA,
      source: FOUND_SOURCE,
      status: { state: "ok", checked_at: null, published_at: null, error: null, pending: null, login_url: null },
      items: [],
      updated_at: now,
    };
    change(feed);
    feed.items = feed.items.sort((a, b) => b.fetched_at - a.fetched_at).slice(0, MAX_FEED_ITEMS);
    feed.status.checked_at = now;
    feed.updated_at = now;
    const wrong = feedProblems(feed);
    if (wrong.length) throw invalid(`the feed of ${FOUND_SOURCE}`, wrong);
    try {
      await bucket.write(key, JSON.stringify(feed, null, 2), found ? (found.etag ? { if_match: found.etag } : {}) : { if_none_match: "*" });
      return;
    } catch (err) {
      if (errorCode(err) !== "precondition_failed" || attempt === FEED_WRITE_TRIES) throw err;
    }
  }
}

/**
 * The articles of `_found` past their keeping time that HomeStation does not
 * hold and whose images it does not show, with the keys to remove: the article, its Markdown and the images no
 * other article of `_found` shows.
 */
async function expiredFound(
  bucket: SiteBucket,
  hs: HomeStation,
  current: string,
  now: number,
): Promise<{ id: string; keys: string[] }[]> {
  const items = ((await bucket.feed(FOUND_SOURCE))?.items ?? []).filter((item) => item.type === "article");
  const old = items.filter((item) => item.id !== current && now - item.fetched_at > FOUND_KEEP_DAYS * DAY_MS);
  if (!old.length) return [];
  const read = new Set(Object.keys((await bucket.reading())?.articles ?? {}));
  let expired = old.filter((item) => !read.has(item.id) || now - item.fetched_at > KEEP_READ_DAYS * DAY_MS);
  if (!expired.length) return [];
  const held = new Set(await hs.held(expired.map((item) => item.object_id)));
  expired = expired.filter((item) => !held.has(item.object_id));
  if (!expired.length) return [];
  const imagesOf = async (id: string) => {
    const article = await bucket.article(id).catch(() => null);
    return article ? [...Object.values(article.images).map((image) => image.key), ...(article.thumb ? [article.thumb] : [])] : [];
  };
  const images = new Map<string, string[]>();
  for (const { id } of expired) images.set(id, [...new Set(await imagesOf(id))]);
  const shown = await shownImages(bucket, hs, [...images.values()].flat());
  expired = expired.filter(({ id }) => !images.get(id)!.some((key) => shown.has(key)));
  const doomed = new Set(expired.map((item) => item.id));
  const inUse = new Set<string>();
  for (const id of new Set([current, ...items.map((item) => item.id)])) {
    if (!doomed.has(id)) for (const key of await imagesOf(id)) inUse.add(key);
  }
  const plan = [];
  for (const { id } of expired) {
    plan.push({ id, keys: [articleKey(id), markdownKey(id), ...images.get(id)!.filter((key) => !inUse.has(key))] });
  }
  return plan;
}

/** The records of `_found` past their keeping time, as chains of the feed's entries. */
async function expiredFoundRecords(bucket: SiteBucket, hs: HomeStation, now: number, log: (m: string) => void) {
  const items = ((await bucket.feed(FOUND_SOURCE))?.items ?? []).filter((item) => item.type !== "article");
  const chains: ChainIndex = Object.fromEntries(items.map((item) => [item.id, {
    type: item.type as Exclude<FeedItem["type"], "article">,
    record: item.record!,
    section: item.section!,
    last_seen_at: item.fetched_at,
    removed: item.act === "removed",
  }]));
  const expired = expiredChains(chains, now);
  if (!expired.length) return { dropped: [] as string[], removed: 0 };
  return await cleanRecords(bucket, FOUND_SOURCE, chains, expired, (ids) => hs.held(ids), now, log);
}

/** A product or an event page as a record of `_found` (S10), and the products and events the owner looked at (S9). */
export async function captureRecord(
  env: Pick<CaptureEnv, "bucket" | "spider" | "net" | "resize" | "homestation" | "now" | "log">,
  url: string,
  site: string,
  draft: RecordDraft,
  needs: SourceNeeds,
): Promise<CaptureReport> {
  const now = (env.now ?? Date.now)();
  const home = new URL(url).origin + "/";
  const source = { id: FOUND_SOURCE, title: site, needs, home_url: home } as SourceEntry;
  const outcome = await processRecords({
    bucket: env.bucket,
    net: env.net,
    spider: env.spider,
    source,
    def: { home_url: home } as SourceDef,
    records: [{ ...draft, section: "page" }],
    sections: [],
    chains: {},
    now,
    resize: env.resize,
    log: env.log,
  });
  if (outcome.rejected.length) throw new SiteError("program", `${url}: ${outcome.rejected[0].reason}`);
  const act = outcome.acts[0];
  let cleaned = { dropped: [] as string[], removed: 0 };
  try {
    cleaned = await expiredFoundRecords(env.bucket, env.homestation, now, env.log);
  } catch (err) {
    env.log(`clean-up of ${FOUND_SOURCE} records skipped: ${(err as Error).message}`);
  }
  const dropped = new Set(cleaned.dropped);
  let item: FeedItem | undefined = act?.item;
  await updateFound(env.bucket, (feed) => {
    feed.items = feed.items.filter((entry) => !dropped.has(entry.id));
    if (act) {
      feed.items = [...feed.items.filter((entry) => entry.id !== act.item.id), act.item];
      feed.status.published_at = now;
    }
    item ??= feed.items.find((entry) => entry.type === draft.type && entry.url === (draft.data as { url?: string }).url);
  }, now);
  // As an article captured again, the version there is handed over again: HomeStation has it, or gets it now.
  const version = act ?? await (async () => {
    if (!item?.record) return null;
    const file = await readRecordFile(env.bucket, draft.type, item.record).catch(() => null);
    const kept = file?.history.find((entry) => entry.feed_id === item!.object_id);
    return kept ? { type: draft.type, feed: kept.feed, object: kept.object, item } : null;
  })();
  let homestation: CaptureReport["homestation"] = { error: "nothing to hand over", refused: false };
  if (version) {
    try {
      homestation = await env.homestation.put({
        object: version.feed,
        spider: { source: FOUND_SOURCE, source_title: site, needs, article: version.item.id, url: version.item.url },
        wrapped: { obj_type: RECORD_OBJ_TYPES[version.type], object: version.object },
      });
    } catch (err) {
      homestation = { error: (err as Error)?.message ?? String(err), refused: refusedObject(err) };
    }
  }
  return {
    article: item?.id ?? await chainId("page", url),
    object_id: item?.object_id ?? "",
    url: item?.url ?? url,
    title: item?.title ?? "",
    original_title: item?.title ?? "",
    tags: [],
    rev: item?.rev ?? 1,
    stored: !act ? "unchanged" : act.act === "added" ? "new" : "revised",
    source: FOUND_SOURCE,
    source_title: site,
    images: act ? (act.object.images?.length ?? 0) : 0,
    missing_images: 0,
    removed: cleaned.removed,
    homestation,
    record: { type: draft.type, id: item?.record ?? "", act: act?.act ?? null, summary: item?.summary ?? "" },
  };
}

export async function captureArticle(env: CaptureEnv): Promise<CaptureReport> {
  const now = env.now ?? Date.now;
  const { bucket, spider } = env;
  const { url, id } = await articleAddress(env.url);
  const previous = await bucket.article(id);
  const report = (article: Article, stored: CaptureReport["stored"], source_title: string) => ({
    article: article.id,
    object_id: article.object_id,
    url: article.url,
    title: article.title.t,
    original_title: article.title.o,
    tags: article.object.tags ?? [],
    rev: article.rev,
    stored,
    source: article.source,
    source_title,
    images: Object.keys(article.images).length,
    missing_images: article.blocks.filter((block) => block.type === "img" && block.missing).length,
    removed: 0,
  });
  const toHomeStation = async (article: Article, title: string, needs: SourceNeeds): Promise<CaptureReport["homestation"]> => {
    try {
      return await env.homestation.put({
        object: article.object,
        spider: { source: article.source, source_title: title, needs, article: article.id, url: article.url },
      });
    } catch (err) {
      return { error: (err as Error)?.message ?? String(err), refused: refusedObject(err) };
    }
  };

  // A page of a source is that source's job's: it stays as it is.
  if (previous && previous.source !== FOUND_SOURCE) {
    const source = spider.sources.find((entry) => entry.id === previous.source);
    const title = source?.title ?? previous.source;
    return { ...report(previous, "source", title), homestation: await toHomeStation(previous, title, source?.needs ?? "http") };
  }

  const page = env.page ?? await fetchPage(env.net, url);
  const base = absolute(page.url ?? "", url) ?? url;
  const doc = (await loadDom()).html(page.html);
  const isArticle = jsonldNodes(doc).some((node) =>
    [node["@type"]].flat().some((type) => /^(Article|NewsArticle|BlogPosting|Report|ScholarlyArticle)$/.test(String(type)))
  );
  const thing = isArticle ? undefined : jsonldRecords(doc, base)[0];
  if (thing) {
    const site = doc.querySelector('meta[property="og:site_name"]')?.getAttribute("content")?.trim() ||
      new URL(base).hostname.replace(/^www\./, "");
    return await captureRecord(env, url, site.slice(0, MAX_SITE_NAME), thing, env.page ? "browser" : "http");
  }
  const found = await pageArticle(page.html, url, base, env.log);
  if (found.paid) {
    throw new SiteError("auth", `${url}: the page says it is not free to read; pages behind a paywall are not captured`);
  }
  const rejected = checkBatch({ list: [], items: [found.raw], listedBefore: 0, notModified: false, lengths: [] }).rejected[0];
  if (rejected) {
    if (found.signIn) {
      throw new SiteError("auth", `${url}: the page asks to sign in and shows no article (${rejected.reason}); only public pages are captured`);
    }
    throw new SiteError(
      "program",
      `${url}: no article text in the page (${rejected.reason}).${env.page ? "" : ` ${BROWSER_HINT}`}`,
    );
  }

  const before = previous ? (previous.object.tags ?? []).filter((tag) => !previous.tags.includes(tag)) : [];
  const extra = [...new Set([...before, ...env.tags])];
  let article: Article;
  let stored: CaptureReport["stored"];
  if (previous && sameOriginal(previous, found.raw)) {
    const tagged = new Set(previous.object.tags ?? []);
    if (env.tags.every((tag) => tagged.has(tag))) {
      [article, stored] = [previous, "unchanged"];
    } else {
      [article, stored] = [await retag(bucket, spider, previous, extra), "revised"];
    }
  } else {
    const item: Fetched = { raw: found.raw, fetched_at: now(), images: {}, image_tries: {}, thumb: null };
    await storeImages(bucket, env.net, item, { resize: env.resize, tries: 1, log: env.log });
    article = await writeArticle(bucket, item, {
      spider,
      source: FOUND_SOURCE,
      lang: found.raw.lang ?? "und",
      comments: 0,
      translator: env.translator,
      previous,
      has: () => false,
      tags: extra,
    });
    stored = previous ? "revised" : "new";
  }

  let doomed: { id: string; keys: string[] }[] = [];
  try {
    doomed = await expiredFound(bucket, env.homestation, article.id, now());
  } catch (err) {
    env.log(`clean-up of ${FOUND_SOURCE} skipped: ${(err as Error).message}`);
  }
  const gone = new Set(doomed.map((entry) => entry.id));
  await updateFound(bucket, (feed) => {
    feed.items = [...feed.items.filter((item) => item.id !== article.id && !gone.has(item.id)), listed(article)];
    if (stored !== "unchanged") feed.status.published_at = now();
  }, now());
  const homestation = await toHomeStation(article, found.site, env.page ? "browser" : "http");
  let removed = 0;
  for (const { keys } of doomed) {
    for (const key of keys) {
      try {
        await bucket.remove(key, now());
        removed += 1;
      } catch (err) {
        env.log(`${key}: not removed (${(err as Error).message}); it expires by itself`);
      }
    }
  }
  return { ...report(article, stored, found.site), removed, homestation };
}
