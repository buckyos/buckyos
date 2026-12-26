// The Spider library in its bucket `user/homestation/<user>/spider`: reading
// and writing every key of the Spider Library Protocol §2, and what is wrong
// with a value that does not follow §3 / §4.1.

import { contentTypeOf, errorCode, normalizeUrl, pageOf, rulesMatch } from "../reflow.ts";
import { feedObjectProblem } from "./feed.ts";
import {
  ARTICLE_SCHEMA,
  articleKey,
  FEED_SCHEMA,
  feedKey,
  FOUND_SOURCE,
  imageKey,
  markdownKey,
  READING_KEY,
  RECORD_SECTIONS,
  RECORD_TYPES,
  SiteError,
  SOURCE_SCHEMA,
  SPIDER_KEY,
  SPIDER_SCHEMA,
} from "./types.ts";
import type {
  Article,
  DisplayState,
  Feed,
  ReadRecord,
  Reading,
  RecordSection,
  RecordType,
  SourceEntry,
  SourceKind,
  SourceNeeds,
  Spider,
} from "./types.ts";

export const IMMUTABLE = "public, max-age=31536000, immutable";
export const MAX_TOPICS = 16;
export const MAX_FEED_ITEMS = 100;
export const MAX_UPGRADES = 50;
export const MAX_GARDENS = 32;
const SPIDER_WRITE_TRIES = 3;
const EXPIRY_MS = 181 * 86_400_000;

/**
 * When the bucket drops an article, its Markdown or an image by itself. The
 * job removes them earlier (keep_days); this is for what is left behind by a
 * source that was removed or a maintainer that changed.
 */
export const expiryOf = (fetchedAt: number) => fetchedAt + EXPIRY_MS;

/** The part of the websdk `BucketClient` the library uses. */
export interface SiteStore {
  listObjects(
    bucketId: string,
    req: { prefix?: string; delimiter?: string; start_after?: string },
  ): Promise<{ items: { key: string }[]; common_prefixes: string[]; next_start_after?: string }>;
  fetchObject(bucketId: string, key: string): Promise<Response>;
  putBytes(
    bucketId: string,
    key: string,
    body: Uint8Array | string,
    options?: { contentType?: string; if_match?: string; if_none_match?: string; expiresAt?: number },
  ): Promise<{ obj_id: string }>;
  /** Binds `key` to an object the store already has; the only way to give a key `http_headers`. */
  put(
    bucketId: string,
    req: {
      key: string;
      obj_id: string;
      content_type?: string;
      http_headers?: Record<string, string>;
      expires_at?: number;
    },
  ): Promise<unknown>;
  get(bucketId: string, key: string): Promise<{ obj_id?: string; expires_at?: number }>;
  delete(bucketId: string, key: string): Promise<unknown>;
}

// ── ids ────────────────────────────────────────────────────────────────────

export function isSourceId(value: unknown): value is string {
  return typeof value === "string" && /^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$/.test(value);
}

/** The source of an article or a feed: a source of spider.json, or `_found` for what `site capture` took in. */
export function isArticleSource(value: unknown): value is string {
  return isSourceId(value) || value === FOUND_SOURCE;
}

export function isArticleId(value: unknown): value is string {
  return typeof value === "string" && /^[0-9a-f]{16}$/.test(value);
}

/** The normalized URL of an article and its id (the `<page>` of phase 1). */
export async function articleAddress(input: string): Promise<{ url: string; id: string }> {
  let url: string;
  try {
    url = normalizeUrl(input).url;
  } catch (err) {
    throw new SiteError("invalid", (err as Error).message);
  }
  return { url, id: await pageOf(url) };
}

/** The first source whose match rules take `url`. */
export function sourceOfUrl(spider: Spider, url: string): SourceEntry | null {
  let address;
  try {
    address = normalizeUrl(url);
  } catch {
    return null;
  }
  return spider.sources.find((source) => rulesMatch(source.match, address)) ?? null;
}

/**
 * An AppInstanceId: `<app id>@<user>`, the AppId being the AppDID as a host name
 * (`did:bns:garden-news.alice` is `garden-news.alice.bns.did`; buckyos-api `app_identity.rs`).
 */
export function isAppInstanceId(value: unknown): value is string {
  if (typeof value !== "string") return false;
  const at = value.lastIndexOf("@");
  const [app, user] = [value.slice(0, at), value.slice(at + 1)];
  return at > 0 && app.length <= 253 && app.includes(".") &&
    app.split(".").every((label) => /^[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?$/.test(label)) &&
    /^[a-z0-9._-]{1,64}$/.test(user);
}

/** What a source shows as (§3.1): composed from spider.json, its upgrades and its feed. */
export function displayState(spider: Spider, source: SourceEntry, feed: Feed | null): DisplayState {
  if (source.state === "paused") return "paused";
  if (spider.upgrades.some((upgrade) => upgrade.state === "open" && upgrade.source === source.id)) {
    return "needs_upgrade";
  }
  if (source.state === "preparing" || source.state === "failed") return source.state;
  return feed ? feed.status.state : "preparing";
}

/** The sync parameters a source of this kind gets when its package states none (§3.1). */
export function sourceDefaults(kind: SourceKind, needs: SourceNeeds) {
  const every = needs === "login" ? 21600 : { news: 1800, blog: 21600, forum: 3600 }[kind];
  return { every_secs: every, max_new: 20, keep_days: 30, comments: 10 };
}

// ── validation ─────────────────────────────────────────────────────────────

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === "object" && !Array.isArray(value);
}

const isText = (value: unknown): value is string => typeof value === "string";
const isName = (value: unknown): value is string => typeof value === "string" && value.trim() !== "";
const isMs = (value: unknown): value is number => Number.isSafeInteger(value) && (value as number) >= 0;
const isMsOrNull = (value: unknown) => value === null || isMs(value);
const isBi = (value: unknown) => isRecord(value) && isText(value.o) && isText(value.t);
const isRecordAssetKey = (value: unknown) =>
  typeof value === "string" && /^_data\/rf\/(product|order|event|email)\/[0-9a-f]{16}\/[0-9a-f]{16}\.(jpg|png|webp|gif|avif)$/.test(value);
const isImageKey = (value: unknown) =>
  typeof value === "string" && /^_data\/img\/[0-9a-f]{64}\.[a-z0-9]+$/.test(value);
const intIn = (value: unknown, min: number, max: number) =>
  Number.isSafeInteger(value) && (value as number) >= min && (value as number) <= max;
const texts = (value: unknown, max = Infinity) =>
  Array.isArray(value) && value.length <= max && value.every(isName) &&
  new Set(value).size === value.length;

function isHttpUrl(value: unknown): value is string {
  try {
    const url = new URL(value as string);
    return (url.protocol === "http:" || url.protocol === "https:") && url.hostname !== "";
  } catch {
    return false;
  }
}

function matchProblems(match: unknown, at: string): string[] {
  if (!Array.isArray(match) || match.length === 0) return [`${at}match must list at least one { host, path }`];
  const problems: string[] = [];
  match.forEach((rule, index) => {
    const where = `${at}match[${index}]`;
    if (
      !isRecord(rule) || !isName(rule.host) || rule.host !== rule.host.toLowerCase() ||
      !/^[a-z0-9._-]+$/.test(rule.host) || rule.host.endsWith(".")
    ) {
      problems.push(`${where}.host must be a lower-case host name without a port`);
    } else if (rule.path !== undefined && (!isText(rule.path) || !rule.path.startsWith("/"))) {
      problems.push(`${where}.path must be a path pattern starting with "/"`);
    }
  });
  return problems;
}

const KINDS = ["news", "blog", "forum"];
const NEEDS = ["http", "browser", "login"];

// The fields source.json and a source entry of spider.json share.
function sourceFieldProblems(value: Record<string, unknown>, at: string, optionalParams: boolean): string[] {
  const problems: string[] = [];
  const param = (name: string, ok: boolean) => {
    if (!(optionalParams && value[name] === undefined) && !ok) problems.push(`${at}${name} is out of range`);
  };
  if (!isSourceId(value.id)) {
    problems.push(`${at}id must be 1-48 of a-z, 0-9 and "-", not starting or ending with "-"`);
  }
  if (!isName(value.title)) problems.push(`${at}title must be text`);
  if (!isHttpUrl(value.home_url)) problems.push(`${at}home_url must be an http(s) URL`);
  problems.push(...matchProblems(value.match, at));
  if (!isName(value.lang)) problems.push(`${at}lang must be a language tag`);
  if (!KINDS.includes(value.kind as string)) problems.push(`${at}kind must be ${KINDS.join(" | ")}`);
  if (!NEEDS.includes(value.needs as string)) problems.push(`${at}needs must be ${NEEDS.join(" | ")}`);
  param("every_secs", intIn(value.every_secs, 300, 30 * 86400));
  param("max_new", intIn(value.max_new, 1, 100));
  param("keep_days", intIn(value.keep_days, 1, 3650));
  param("comments", intIn(value.comments, 0, 10));
  return problems;
}

/** What is wrong with a `source.json`; empty when it is valid. */
export function sourceDefProblems(value: unknown): string[] {
  if (!isRecord(value)) return ["source.json is not a JSON object"];
  const problems: string[] = [];
  if (value.schema !== SOURCE_SCHEMA) problems.push(`schema must be "${SOURCE_SCHEMA}"`);
  problems.push(...sourceFieldProblems(value, "", true));
  if (value.check !== undefined) {
    const check = value.check;
    const ratio = (v: unknown) => v === undefined || (typeof v === "number" && v >= 0 && v <= 1);
    if (
      !isRecord(check) || !(check.min_chars === undefined || intIn(check.min_chars, 0, 1e6)) ||
      !ratio(check.median_ratio) || !ratio(check.max_replacement)
    ) {
      problems.push("check must be { min_chars, median_ratio (0-1), max_replacement (0-1) }, each optional");
    }
  }
  return problems;
}

function sourceEntryProblems(value: unknown, at: string): string[] {
  if (!isRecord(value)) return [`${at} must be an object`];
  const problems = sourceFieldProblems(value, `${at}.`, false);
  if (isSourceId(value.id) && value.job !== `src-${value.id}`) problems.push(`${at}.job must be "src-${value.id}"`);
  if (value.version !== null && !(isText(value.version) && /^s[1-9]\d*$/.test(value.version))) {
    problems.push(`${at}.version must be "s<n>" or null`);
  }
  if (!["preparing", "active", "paused", "failed"].includes(value.state as string)) {
    problems.push(`${at}.state must be preparing | active | paused | failed`);
  }
  if (value.note !== null && !isText(value.note)) problems.push(`${at}.note must be text or null`);
  if (!isMs(value.added_at)) problems.push(`${at}.added_at must be a millisecond timestamp`);
  if (!isName(value.added_by)) problems.push(`${at}.added_by must say who added it`);
  if (value.added_for !== undefined && !isName(value.added_for)) problems.push(`${at}.added_for must be text`);
  return problems;
}

function upgradeProblems(value: unknown, at: string): string[] {
  if (!isRecord(value)) return [`${at} must be an object`];
  const problems: string[] = [];
  if (!isSourceId(value.id)) problems.push(`${at}.id must be a short name of a-z, 0-9 and "-"`);
  if (value.source !== undefined && !isSourceId(value.source)) problems.push(`${at}.source must be a source id`);
  for (const field of ["title", "summary", "file", "goal_id"]) {
    if (!isName(value[field])) problems.push(`${at}.${field} must be text`);
  }
  if (!isMs(value.opened_at)) problems.push(`${at}.opened_at must be a millisecond timestamp`);
  if (!["open", "accepted", "dismissed", "closed"].includes(value.state as string)) {
    problems.push(`${at}.state must be open | accepted | dismissed | closed`);
  }
  if (value.decided_at !== undefined && !isMs(value.decided_at)) {
    problems.push(`${at}.decided_at must be a millisecond timestamp`);
  }
  return problems;
}

function gardenProblems(value: unknown, sources: Set<string>): string[] {
  if (!isRecord(value)) return ["gardens must map AppInstanceIds to grants"];
  const problems: string[] = [];
  const ids = Object.keys(value);
  if (ids.length > MAX_GARDENS) problems.push(`gardens has at most ${MAX_GARDENS} entries`);
  for (const id of ids) {
    const at = `gardens["${id}"]`;
    const garden = value[id];
    if (!isAppInstanceId(id)) problems.push(`${at}: the key must be an AppInstanceId, <app id>@<user>`);
    if (!isRecord(garden)) {
      problems.push(`${at} must be { title, sources, login, granted_at, granted_by }`);
      continue;
    }
    if (!isName(garden.title)) problems.push(`${at}.title must be text`);
    if (!texts(garden.sources)) {
      problems.push(`${at}.sources must list source ids`);
    } else {
      for (const source of garden.sources as string[]) {
        if (!sources.has(source)) problems.push(`${at}.sources: ${source} is not a source of the library`);
      }
    }
    if (typeof garden.login !== "boolean") problems.push(`${at}.login must be true or false`);
    if (!isMs(garden.granted_at)) problems.push(`${at}.granted_at must be a millisecond timestamp`);
    if (!isName(garden.granted_by)) problems.push(`${at}.granted_by must say who granted it`);
  }
  return problems;
}

/** What is wrong with a `_data/spider.json`; empty when it is valid. */
export function spiderProblems(value: unknown): string[] {
  if (!isRecord(value)) return ["spider.json is not a JSON object"];
  const problems: string[] = [];
  if (value.schema !== SPIDER_SCHEMA) problems.push(`schema must be "${SPIDER_SCHEMA}"`);
  if (!isName(value.language)) problems.push("language must be a BCP 47 tag");
  if (!isText(value.owner_did) || !value.owner_did.startsWith("did:")) problems.push("owner_did must be a DID");
  if (!texts(value.topics, MAX_TOPICS)) problems.push(`topics must list at most ${MAX_TOPICS} distinct names`);

  const ids = new Set<string>();
  if (!Array.isArray(value.sources)) {
    problems.push("sources must be a list");
  } else {
    value.sources.forEach((source, index) => {
      problems.push(...sourceEntryProblems(source, `sources[${index}]`));
      const id = isRecord(source) ? source.id : undefined;
      if (isText(id)) {
        if (ids.has(id)) problems.push(`sources[${index}].id "${id}" is listed twice`);
        ids.add(id);
      }
    });
  }
  if (!Array.isArray(value.upgrades) || value.upgrades.length > MAX_UPGRADES) {
    problems.push(`upgrades must list at most ${MAX_UPGRADES} requests`);
  } else {
    value.upgrades.forEach((upgrade, index) => problems.push(...upgradeProblems(upgrade, `upgrades[${index}]`)));
  }
  if (!isRecord(value.reading) || typeof value.reading.enabled !== "boolean") {
    problems.push("reading.enabled must be true or false");
  }
  if (!isRecord(value.limits) || !isMs(value.limits.model_tokens_per_day)) {
    problems.push("limits.model_tokens_per_day must be a token count");
  }
  const maintainer = value.maintainer;
  if (maintainer !== null && !(isRecord(maintainer) && isName(maintainer.agent) && isName(maintainer.goal_id))) {
    problems.push("maintainer must be { agent, goal_id } or null");
  }
  problems.push(...gardenProblems(value.gardens, ids));
  if (!isMs(value.updated_at)) problems.push("updated_at must be a millisecond timestamp");
  if (!isName(value.updated_by)) problems.push("updated_by must say who wrote it");
  return problems;
}

/** What is wrong with a `_data/feed/<source>.json`; empty when it is valid. */
export function feedProblems(value: unknown): string[] {
  if (!isRecord(value)) return ["a feed is a JSON object"];
  const problems: string[] = [];
  if (value.schema !== FEED_SCHEMA) problems.push(`schema must be "${FEED_SCHEMA}"`);
  if (!isArticleSource(value.source)) problems.push(`source must be a source id or ${FOUND_SOURCE}`);
  const status = value.status;
  if (!isRecord(status)) {
    problems.push("status must be an object");
  } else {
    if (!["preparing", "ok", "failed", "needs_login"].includes(status.state as string)) {
      problems.push("status.state must be preparing | ok | failed | needs_login");
    }
    if (!isMsOrNull(status.checked_at)) problems.push("status.checked_at must be a timestamp or null");
    if (!isMsOrNull(status.published_at)) problems.push("status.published_at must be a timestamp or null");
    const error = status.error;
    if (
      error !== null && !(isRecord(error) && isText(error.message) && isMs(error.at) &&
        ["transient", "auth", "program", "config"].includes(error.kind as string))
    ) {
      problems.push("status.error must be { kind: transient | auth | program | config, message, at } or null");
    }
    const pending = status.pending;
    if (
      pending !== null && !(isRecord(pending) && intIn(pending.count, 1, 1e6) && isText(pending.message) &&
        ["translate_budget", "translate_config", "translate_failed", "time", "images"].includes(
          pending.reason as string,
        ))
    ) {
      problems.push(
        "status.pending must be { count, reason: translate_budget | translate_config | translate_failed | time | images, message } or null",
      );
    }
    if (status.login_url !== null && !isHttpUrl(status.login_url)) {
      problems.push("status.login_url must be an http(s) URL or null");
    }
    if ((status.state === "needs_login") !== (status.login_url !== null)) {
      problems.push("status.login_url goes with the state needs_login");
    }
  }
  if (!Array.isArray(value.items) || value.items.length > MAX_FEED_ITEMS) {
    problems.push(`items must list at most ${MAX_FEED_ITEMS} entries`);
  } else {
    value.items.forEach((item, index) => {
      const at = `items[${index}]`;
      if (!isRecord(item)) {
        problems.push(`${at} must be an object`);
        return;
      }
      if (!isArticleId(item.id)) problems.push(`${at}.id must be 16 hex characters`);
      const isArticle = item.type === "article";
      if (!isArticle && !RECORD_TYPES.includes(item.type as RecordType)) {
        problems.push(`${at}.type must be article | ${RECORD_TYPES.join(" | ")}`);
      }
      if (!["added", "changed", "removed"].includes(item.act as string)) problems.push(`${at}.act must be added | changed | removed`);
      if (!isArticle && (!isArticleId(item.record) || !RECORD_SECTIONS.includes(item.section as RecordSection))) {
        problems.push(`${at}: a record's entry has record (16 hex characters) and section`);
      }
      if (isArticle && (item.record !== undefined || item.section !== undefined)) problems.push(`${at}: an article has no record or section`);
      if (!isText(item.object_id) || !item.object_id.startsWith("cyfeed:")) problems.push(`${at}.object_id must be a cyfeed id`);
      if (!isHttpUrl(item.url)) problems.push(`${at}.url must be an http(s) URL`);
      if (!isText(item.title) || !isText(item.summary)) problems.push(`${at}.title and summary must be text`);
      if (item.image !== null && !(isArticle ? isImageKey(item.image) : isRecordAssetKey(item.image))) {
        problems.push(`${at}.image must be a ${isArticle ? "_data/img/" : "_data/rf/"} key or null`);
      }
      if (!texts(item.tags, 3)) problems.push(`${at}.tags must list at most 3 topics`);
      if (!isMsOrNull(item.published_at)) problems.push(`${at}.published_at must be a timestamp or null`);
      if (!isMs(item.fetched_at)) problems.push(`${at}.fetched_at must be a timestamp`);
      if (!intIn(item.rev, 1, 1e6)) problems.push(`${at}.rev must start at 1`);
    });
  }
  if (!isMs(value.updated_at)) problems.push("updated_at must be a millisecond timestamp");
  return problems;
}

const TEXT_BLOCKS = ["p", "h2", "h3", "quote", "li", "code"];

function blockProblem(block: unknown): string | null {
  if (!isRecord(block)) return "must be an object";
  if (TEXT_BLOCKS.includes(block.type as string)) return isBi(block.text) ? null : "text must be { o, t }";
  if (block.type === "table") {
    const ok = Array.isArray(block.rows) && block.rows.every((row) => Array.isArray(row) && row.every(isBi));
    return ok ? null : "rows must be rows of { o, t }";
  }
  if (block.type !== "img") return `unknown type ${JSON.stringify(block.type)}`;
  if (!isBi(block.alt) || !isMs(block.w) || !isMs(block.h)) return "an img has alt { o, t }, w and h";
  if (block.missing === true) return block.src === null && block.object === null ? null : "a missing img has no src and object";
  if (block.missing !== undefined) return "missing is true or absent";
  return isImageKey(block.src) && isText(block.object) && block.object.startsWith("cyfile:")
    ? null
    : "an img has src (a _data/img/ key) and object (a cyfile id)";
}

/** What is wrong with a `_data/a/<article>.json`; empty when it is valid. */
export function articleProblems(value: unknown): string[] {
  if (!isRecord(value)) return ["an article is a JSON object"];
  const problems: string[] = [];
  if (value.schema !== ARTICLE_SCHEMA) problems.push(`schema must be "${ARTICLE_SCHEMA}"`);
  if (!isArticleId(value.id)) problems.push("id must be 16 hex characters");
  if (!isArticleSource(value.source)) problems.push(`source must be a source id or ${FOUND_SOURCE}`);
  if (!isHttpUrl(value.url)) problems.push("url must be an http(s) URL");
  if (!isName(value.lang)) problems.push("lang must be a language tag");
  if (!isMsOrNull(value.published_at)) problems.push("published_at must be a timestamp or null");
  if (!isMs(value.fetched_at)) problems.push("fetched_at must be a timestamp");
  if (!intIn(value.rev, 1, 1e6)) problems.push("rev must start at 1");
  if (!isText(value.object_id) || !value.object_id.startsWith("cyfeed:")) problems.push("object_id must be a cyfeed id");
  const shell = feedObjectProblem(value.object);
  if (shell) problems.push(`object: ${shell}`);
  if (!isBi(value.title) || !isBi(value.summary)) problems.push("title and summary must be { o, t }");
  if (!isText(value.byline)) problems.push("byline must be text");
  if (!texts(value.tags, 3)) problems.push("tags must list at most 3 topics");
  if (!Array.isArray(value.blocks)) {
    problems.push("blocks must be a list");
  } else {
    value.blocks.forEach((block, index) => {
      const problem = blockProblem(block);
      if (problem) problems.push(`blocks[${index}]: ${problem}`);
    });
  }
  const comments = value.comments;
  if (
    !Array.isArray(comments) ||
    !comments.every((c) => isRecord(c) && isText(c.author) && isMsOrNull(c.at) && isBi(c.text))
  ) {
    problems.push("comments must list { author, at, text: { o, t } }");
  }
  const links = value.links;
  if (
    !Array.isArray(links) ||
    !links.every((l) =>
      isRecord(l) && isHttpUrl(l.url) && isBi(l.text) && (l.article === undefined || isArticleId(l.article))
    )
  ) {
    problems.push("links must list { url, text: { o, t }, article? }");
  }
  const images = value.images;
  if (
    !isRecord(images) ||
    !Object.entries(images).every(([id, image]) =>
      id.startsWith("cyfile:") && isRecord(image) && isImageKey(image.key) && isMs(image.w) && isMs(image.h)
    )
  ) {
    problems.push("images must map cyfile ids to { key, w, h }");
  }
  if (value.thumb !== null && !isImageKey(value.thumb)) problems.push("thumb must be a _data/img/ key or null");
  return problems;
}

/** One reading record a garden page reported (§3.6). */
export function isReadRecord(value: unknown): value is ReadRecord {
  return isRecord(value) && isArticleId(value.article) && isSourceId(value.source) && isMs(value.opened_at) &&
    isMs(value.dwell_ms) && intIn(value.max_scroll, 0, 100);
}

// ── the bucket ─────────────────────────────────────────────────────────────

export function invalid(what: string, problems: string[]): SiteError {
  return Object.assign(new SiteError("invalid", `${what} is not valid: ${problems.join("; ")}`), { problems });
}

const json = (value: unknown) => JSON.stringify(value, null, 2);

/** The library: a store and the bucket it is in. */
export class SiteBucket {
  constructor(readonly store: SiteStore, readonly bucketId: string) {}

  /** The bytes of a key and its ETag; `null` when the key does not exist. */
  async read(key: string): Promise<{ bytes: Uint8Array; etag: string | null } | null> {
    let response: Response;
    try {
      response = await this.store.fetchObject(this.bucketId, key);
    } catch (err) {
      if (errorCode(err) === "no_such_key") return null;
      throw err;
    }
    return { bytes: new Uint8Array(await response.arrayBuffer()), etag: response.headers.get("etag") };
  }

  async readJson(key: string): Promise<{ value: unknown; etag: string | null } | null> {
    const found = await this.read(key);
    if (!found) return null;
    try {
      return { value: JSON.parse(new TextDecoder().decode(found.bytes)), etag: found.etag };
    } catch {
      throw new SiteError("invalid", `${key} in the bucket is not JSON`);
    }
  }

  private async checked<T>(key: string, problemsOf: (value: unknown) => string[]): Promise<T | null> {
    const found = await this.readJson(key);
    if (!found) return null;
    const problems = problemsOf(found.value);
    if (problems.length) throw invalid(`${key} in the bucket`, problems);
    return found.value as T;
  }

  async write(
    key: string,
    body: Uint8Array | string,
    options: { if_match?: string; if_none_match?: string; expiresAt?: number } = {},
  ): Promise<string> {
    const put = await this.store.putBytes(this.bucketId, key, body, { contentType: contentTypeOf(key), ...options });
    return put.obj_id;
  }

  /**
   * Writes a key that never changes: kept when it is there already, served as
   * `immutable`. With `expiresAt` the key expires then, and one that is there
   * already and would expire earlier is given the later time.
   */
  async writeImmutable(key: string, body: Uint8Array | string, expiresAt?: number): Promise<string> {
    const expiry = expiresAt === undefined ? {} : { expires_at: expiresAt };
    let objId: string;
    try {
      objId = await this.write(key, body, { if_none_match: "*", ...(expiresAt === undefined ? {} : { expiresAt }) });
    } catch (err) {
      if (errorCode(err) !== "precondition_failed") throw err;
      const existing = await this.store.get(this.bucketId, key);
      if (!existing.obj_id) throw new Error(`${key} binds no object`);
      if (expiresAt === undefined || (existing.expires_at ?? 0) >= expiresAt) return existing.obj_id;
      objId = existing.obj_id;
    }
    await this.store.put(this.bucketId, {
      key,
      obj_id: objId,
      content_type: contentTypeOf(key),
      http_headers: { "cache-control": IMMUTABLE },
      ...expiry,
    });
    return objId;
  }

  async keys(prefix: string): Promise<string[]> {
    const keys: string[] = [];
    let startAfter: string | undefined;
    do {
      const page = await this.store.listObjects(this.bucketId, {
        prefix,
        ...(startAfter ? { start_after: startAfter } : {}),
      });
      keys.push(...page.items.map((item) => item.key));
      startAfter = page.next_start_after;
    } while (startAfter);
    return keys;
  }

  /** The names directly under `prefix` that have keys below them. */
  async folders(prefix: string): Promise<string[]> {
    const names: string[] = [];
    let startAfter: string | undefined;
    do {
      const page = await this.store.listObjects(this.bucketId, {
        prefix,
        delimiter: "/",
        ...(startAfter ? { start_after: startAfter } : {}),
      });
      names.push(...page.common_prefixes.map((folder) => folder.slice(prefix.length, -1)));
      startAfter = page.next_start_after;
    } while (startAfter);
    return names;
  }

  /**
   * Deletes a key. One the caller may not delete (an Agent has no delete right
   * in the owner's buckets) is set to expire now instead, so the bucket drops it.
   */
  async remove(key: string, now: number = Date.now()): Promise<void> {
    try {
      await this.store.delete(this.bucketId, key);
      return;
    } catch (err) {
      const code = errorCode(err);
      if (code === "no_such_key") return;
      if (code !== "permission_denied") throw err;
    }
    let found;
    try {
      found = await this.store.get(this.bucketId, key);
    } catch (err) {
      if (errorCode(err) === "no_such_key") return;
      throw err;
    }
    if (found.obj_id) await this.store.put(this.bucketId, { key, obj_id: found.obj_id, expires_at: now });
  }

  /** The object `key` binds; `null` when there is no such key. */
  async objectOf(key: string): Promise<string | null> {
    try {
      return (await this.store.get(this.bucketId, key)).obj_id ?? null;
    } catch (err) {
      if (errorCode(err) === "no_such_key") return null;
      throw err;
    }
  }

  // ── spider.json ──────────────────────────────────────────────────────────

  async spider(): Promise<{ spider: Spider; etag: string | null } | null> {
    const found = await this.readJson(SPIDER_KEY);
    if (!found) return null;
    const problems = spiderProblems(found.value);
    if (problems.length) throw invalid(`${SPIDER_KEY} in the bucket`, problems);
    return { spider: found.value as Spider, etag: found.etag };
  }

  /** The library, or the failure that tells to make one. */
  async requireSpider(): Promise<Spider> {
    const found = await this.spider();
    if (!found) throw new SiteError("invalid", "there is no Spider library yet: run `site init` first");
    return found.spider;
  }

  /** Writes the first spider.json; `false` when the bucket has one already. */
  async createSpider(spider: Spider): Promise<boolean> {
    const problems = spiderProblems(spider);
    if (problems.length) throw invalid("spider.json", problems);
    try {
      await this.write(SPIDER_KEY, json(spider), { if_none_match: "*" });
      return true;
    } catch (err) {
      if (errorCode(err) === "precondition_failed") return false;
      throw err;
    }
  }

  /**
   * Changes spider.json: `change` edits the library it is given, the result is
   * checked and written with If-Match; when somebody else wrote in between it
   * is read again and changed again, three times at most.
   */
  async updateSpider(change: (spider: Spider) => void, by: string, now: number = Date.now()): Promise<Spider> {
    for (let attempt = 1;; attempt += 1) {
      const found = await this.spider();
      if (!found) throw new SiteError("invalid", "there is no Spider library yet: run `site init` first");
      const spider = found.spider;
      change(spider);
      spider.updated_at = now;
      spider.updated_by = by;
      const problems = spiderProblems(spider);
      if (problems.length) throw invalid("the changed spider.json", problems);
      try {
        await this.write(SPIDER_KEY, json(spider), found.etag ? { if_match: found.etag } : {});
        return spider;
      } catch (err) {
        if (errorCode(err) !== "precondition_failed") throw err;
        if (attempt === SPIDER_WRITE_TRIES) {
          throw Object.assign(
            new Error(`${SPIDER_KEY} was changed by somebody else ${SPIDER_WRITE_TRIES} times in a row; try again`),
            { code: "precondition_failed" },
          );
        }
      }
    }
  }

  // ── feed, articles, images ───────────────────────────────────────────────

  feed(source: string): Promise<Feed | null> {
    return this.checked<Feed>(feedKey(source), feedProblems);
  }

  async writeFeed(feed: Feed): Promise<void> {
    const problems = feedProblems(feed);
    if (problems.length) throw invalid(`the feed of ${feed.source}`, problems);
    await this.write(feedKey(feed.source), json(feed));
  }

  article(id: string): Promise<Article | null> {
    return this.checked<Article>(articleKey(id), articleProblems);
  }

  async writeArticle(article: Article): Promise<void> {
    const problems = articleProblems(article);
    if (problems.length) throw invalid(`the article ${article.url}`, problems);
    await this.write(articleKey(article.id), json(article), { expiresAt: expiryOf(article.fetched_at) });
  }

  /** Stores the Markdown a FeedObject wraps; its `cyfile` id. */
  writeMarkdown(id: string, text: string, fetchedAt: number): Promise<string> {
    return this.write(markdownKey(id), text, { expiresAt: expiryOf(fetchedAt) });
  }

  /**
   * Stores an image of an article fetched at `fetchedAt` under the SHA-256 of
   * its bytes; its key and `cyfile` id.
   */
  async writeImage(bytes: Uint8Array, ext: string, fetchedAt: number): Promise<{ key: string; object: string }> {
    const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
    const hex = Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
    const key = imageKey(hex, ext);
    return { key, object: await this.writeImmutable(key, bytes, expiryOf(fetchedAt)) };
  }

  async reading(): Promise<Reading | null> {
    const found = await this.readJson(READING_KEY);
    return found ? found.value as Reading : null;
  }

  async writeReading(reading: Reading): Promise<void> {
    await this.write(READING_KEY, json(reading));
  }
}
