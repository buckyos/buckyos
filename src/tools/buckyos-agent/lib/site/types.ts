// The data of the Spider library, as the Spider Library Protocol
// (design/opendan/protocol/Personal Site Protocol.md) states it. Samples: test/opendan/fixtures/site/.

export const SPIDER_SCHEMA = "buckyos.spider/1";
export const FEED_SCHEMA = "buckyos.site.feed/1";
export const ARTICLE_SCHEMA = "buckyos.site.article/1";
export const READING_SCHEMA = "buckyos.site.reading/1";
export const SOURCE_SCHEMA = "buckyos.site.source/1";
export const RECORD_SCHEMA = "buckyos.site.record/1";
export const PRE_RELEASE_DATA_HINT =
  "Incompatible data: it was written by a pre-release build of BuckyOS. Uninstall BuckyOS completely, including its data, then install the official release.";

/** The bucket `user/homestation/<user>/spider`, declared by HomeStation (§2). */
export const SPIDER_APP = "homestation";
export const SPIDER_BUCKET = "spider";
export const spiderBucketId = (ownerUserId: string) => `user/${SPIDER_APP}/${ownerUserId}/${SPIDER_BUCKET}`;

export const SPIDER_KEY = "_data/spider.json";
export const READING_KEY = "_data/reading.json";
export const feedKey = (source: string) => `_data/feed/${source}.json`;
export const articleKey = (article: string) => `_data/a/${article}.json`;
export const markdownKey = (article: string) => `_data/md/${article}.md`;
export const imageKey = (sha256: string, ext: string) => `_data/img/${sha256}.${ext}`;
/** The record of one thing (§3.6): `id` is the first 16 hex characters of SHA-256 of its identity key. */
export const recordFileKey = (type: RecordType, id: string) => `_data/r/${type}/${id}.json`;
/**
 * A file a record holds (a picture, a description, a mail's original or attachment, an order's document), named
 * after its content: `dir` is the record's id (a mail without a Message-ID: its original's), `name` `<sha16>.<ext>`.
 */
export const recordAssetKey = (type: RecordType, dir: string, name: string) => `_data/rf/${type}/${dir}/${name}`;
export const sourcePrefix = (source: string, version?: string) =>
  version ? `_src/${source}/${version}/` : `_src/${source}/`;
export const READ_PREFIX = "_read/";
/** The reserved source of the pages `site capture` took in, found outside the sources (§5.7). */
export const FOUND_SOURCE = "_found";

export type FailureKind = "auth" | "transient" | "program";

/** What an extractor, or a step of the pipeline, throws to say how it failed. */
export class SiteError extends Error {
  constructor(readonly kind: FailureKind | "config" | "budget" | "invalid", message: string) {
    super(message);
    this.name = "SiteError";
  }
}

// ── §3.1 spider.json ───────────────────────────────────────────────────────

export interface MatchRule {
  host: string;
  path?: string;
}

export type SourceKind = "news" | "blog" | "forum";
export type SourceNeeds = "http" | "browser" | "login";
export type SourceState = "preparing" | "active" | "paused" | "failed";

export interface SourceEntry {
  id: string;
  title: string;
  home_url: string;
  match: MatchRule[];
  lang: string;
  kind: SourceKind;
  needs: SourceNeeds;
  job: string;
  version: string | null;
  every_secs: number;
  max_new: number;
  keep_days: number;
  comments: number;
  state: SourceState;
  note: string | null;
  added_at: number;
  added_by: string;
  added_for?: string;
}

export interface Upgrade {
  id: string;
  source?: string;
  title: string;
  summary: string;
  file: string;
  goal_id: string;
  opened_at: number;
  state: "open" | "accepted" | "dismissed" | "closed";
  decided_at?: number;
}

/** What a garden App may read, by its AppInstanceId (§3.1). */
export interface Garden {
  title: string;
  sources: string[];
  login: boolean;
  granted_at: number;
  granted_by: string;
}

export interface Spider {
  schema: typeof SPIDER_SCHEMA;
  language: string;
  owner_did: string;
  topics: string[];
  sources: SourceEntry[];
  upgrades: Upgrade[];
  reading: { enabled: boolean };
  limits: { model_tokens_per_day: number };
  maintainer: { agent: string; goal_id: string } | null;
  gardens: Record<string, Garden>;
  updated_at: number;
  updated_by: string;
}

// ── §3.2 feed ──────────────────────────────────────────────────────────────

export type FeedState = "preparing" | "ok" | "failed" | "needs_login";
/** What a source shows as, composed from spider.json, its upgrades and its feed (§3.1). */
export type DisplayState = FeedState | "paused" | "needs_upgrade";

export interface FeedStatus {
  state: FeedState;
  checked_at: number | null;
  published_at: number | null;
  error: { kind: FailureKind | "config"; message: string; at: number } | null;
  pending: {
    count: number;
    reason: "translate_budget" | "translate_config" | "translate_failed" | "time" | "images";
    message: string;
  } | null;
  login_url: string | null;
}

export interface FeedItem {
  /** The article id; for a record the id of its chain here (16 hex of SHA-256 of `<section>\n<identity key>`). */
  id: string;
  /** `article`, or the type of the record. */
  type: "article" | RecordType;
  act: FeedAct;
  /** The record file's id (`_data/r/<type>/<record>.json`) of a record. */
  record?: string;
  /** Where in the source a record was seen. */
  section?: RecordSection;
  object_id: string;
  url: string;
  title: string;
  summary: string;
  image: string | null;
  tags: string[];
  published_at: number | null;
  fetched_at: number;
  rev: number;
}

export interface Feed {
  schema: typeof FEED_SCHEMA;
  source: string;
  status: FeedStatus;
  items: FeedItem[];
  updated_at: number;
}

// ── §3.3 article ───────────────────────────────────────────────────────────

/** Original and translation; equal when the source is in the site's language. */
export interface Bi {
  o: string;
  t: string;
}

export type TextBlockType = "p" | "h2" | "h3" | "quote" | "li" | "code";

export type Block =
  | { type: TextBlockType; text: Bi }
  | {
    type: "img";
    src: string | null;
    object: string | null;
    alt: Bi;
    w: number;
    h: number;
    missing?: true;
  }
  | { type: "table"; rows: Bi[][] };

export interface Article {
  schema: typeof ARTICLE_SCHEMA;
  id: string;
  source: string;
  url: string;
  lang: string;
  published_at: number | null;
  fetched_at: number;
  rev: number;
  object_id: string;
  object: FeedObject;
  title: Bi;
  summary: Bi;
  byline: string;
  tags: string[];
  blocks: Block[];
  comments: { author: string; at: number | null; text: Bi }[];
  links: { url: string; text: Bi; article?: string }[];
  images: Record<string, { key: string; w: number; h: number }>;
  thumb: string | null;
}

// ── §3.4 the FeedObject shell ──────────────────────────────────────────────

/** `act` of a FeedObject (CYFS 标准对象 §18.2): what happened to the thing it wraps. */
export type FeedAct = "added" | "changed" | "removed";

/**
 * The FeedObject the Spider writes (cyfs-ndn `CYFS 标准对象` §18, websdk `ndn.FeedObject`): checked by
 * `ndn.feedObjectFromJsonChecked` before it is stored.
 */
export interface FeedObject {
  kind: "post";
  publisher: string;
  iat: number;
  content: {
    type: "article" | "product" | "order" | "event" | "email";
    title?: string;
    summary?: string;
    cover?: string;
    media?: { object: string; alt?: string }[];
  };
  wraps?: string;
  tags?: string[];
  link?: string;
  source?: {
    kind: "web";
    original_url: string;
    original_author?: string;
    name?: string;
    captured_at_ms: number;
    section?: RecordSection;
  };
  act?: FeedAct;
  base_on?: string;
}

// ── §3.5 reading ───────────────────────────────────────────────────────────

export interface ReadRecord {
  article: string;
  source: string;
  opened_at: number;
  dwell_ms: number;
  max_scroll: number;
}

export interface Reading {
  schema: typeof READING_SCHEMA;
  updated_at: number;
  since: number;
  articles: Record<
    string,
    { source: string; opens: number; dwell_ms: number; max_scroll: number; last_opened_at: number }
  >;
  sources: Record<string, { opens: number; dwell_ms: number; last_opened_at: number }>;
  tags: Record<string, { opens: number; dwell_ms: number }>;
}

// ── §4 the source package ──────────────────────────────────────────────────

export interface SourceDef {
  schema: typeof SOURCE_SCHEMA;
  id: string;
  title: string;
  home_url: string;
  match: MatchRule[];
  lang: string;
  kind: SourceKind;
  needs: SourceNeeds;
  every_secs?: number;
  max_new?: number;
  keep_days?: number;
  comments?: number;
  check?: { min_chars?: number; median_ratio?: number; max_replacement?: number };
}

export type RawBlock =
  | { type: TextBlockType; text: string }
  | { type: "img"; url: string; alt?: string }
  | { type: "table"; rows: string[][] };

export interface RawLink {
  url: string;
  text: string;
}

export interface RawArticle {
  url: string;
  title: string;
  lang?: string;
  published_at?: number;
  byline?: string;
  summary?: string;
  blocks: RawBlock[];
  comments?: { author?: string; at?: number; text: string }[];
  links?: RawLink[];
}

export interface ListEntry {
  url: string;
  title: string;
  published_at?: number;
  summary?: string;
  image?: string;
}

export interface FeedEntry extends ListEntry {
  content_html?: string;
  /** RSS `<comments>`: the page where the entry is discussed. */
  comments_url?: string;
}

// ── §4.2 records ───────────────────────────────────────────────────────────

export type RecordType = "product" | "order" | "event" | "email";
export const RECORD_TYPES: RecordType[] = ["product", "order", "event", "email"];
/** The noun object of each record type (CYFS 标准对象 §20–§23). */
export const RECORD_OBJ_TYPES: Record<RecordType, string> = {
  product: "cyprod",
  order: "cyorder",
  event: "cyevent",
  email: "cymail",
};
export type RecordSection =
  | "page"
  | "search"
  | "cart"
  | "wishlist"
  | "orders"
  | "calendar"
  | "listing"
  | "inbox"
  | "sent";
export const RECORD_SECTIONS: RecordSection[] = [
  "page",
  "search",
  "cart",
  "wishlist",
  "orders",
  "calendar",
  "listing",
  "inbox",
  "sent",
];
/** How this version was read: structured data, a calendar file, a mail's original, the page's DOM, a model. */
export type RecordVia = "jsonld" | "ics" | "mime" | "dom" | "model";
export const RECORD_VIAS: RecordVia[] = ["jsonld", "ics", "mime", "dom", "model"];

/** A document of an order as the page offers it: a file to download, or a page saved as one (MHTML). */
export interface RawDocument {
  kind: string;
  number?: string;
  issued_on?: string;
  name?: string;
  /** Where the file is downloaded from. */
  url?: string;
  /** Or the file itself (base64), e.g. a page snapshot a browser script took. */
  content_base64?: string;
  mime?: string;
}

/**
 * One thing an extractor saw (§4.2). `data` is the noun object's JSON with pictures, the description and
 * attachments still as URLs or text: the pipeline fetches them, stores them as files and fills their ObjIds in.
 */
export interface RawRecord {
  type: RecordType;
  section: RecordSection;
  data: Record<string, unknown>;
  /** Pictures (URLs) for the object's `images`. */
  images?: string[];
  /** A long description (an event's `body`), as the blocks of an article. */
  body_blocks?: RawBlock[];
  /** A mail's original (RFC 5322). */
  raw?: string;
  /** An order's invoices, receipts and the like. */
  documents?: RawDocument[];
  /** The source says it is gone (404, delisted, shown as deleted). */
  gone?: boolean;
  /** Filled by the helper that made it (`ctx.jsonld`, `ctx.ics`, `ctx.mail`, `ctx.read`); `dom` when absent. */
  via?: RecordVia;
}

/** What a helper returns: a record without the place it was seen in. */
export type RecordDraft = Omit<RawRecord, "section">;

/** A section listed completely this time: its chains not seen now are `removed` (§6.3). */
export interface SectionSeen {
  section: RecordSection;
  complete: true;
  /** A calendar's window (`YYYY-MM-DD`, inclusive): only events whose last version starts in it are judged. */
  window?: { from: string; to: string };
}

export interface Extracted {
  list: ListEntry[];
  items: RawArticle[];
  state?: unknown;
  records?: RawRecord[];
  sections?: SectionSeen[];
}

export interface FetchResult {
  status: number;
  url: string;
  text: string;
  notModified: boolean;
  headers: Headers;
}

export interface ExtractCtx {
  source: SourceDef;
  state: unknown;
  limit: number;
  known(url: string): boolean;
  log(message: string): void;
  fetch(
    url: string,
    init?: { conditional?: boolean; headers?: Record<string, string> },
  ): Promise<FetchResult>;
  html(text: string): Document;
  xml(text: string): Document;
  feed(text: string): FeedEntry[];
  blocks(root: Element, base: string): { blocks: RawBlock[]; links: RawLink[] };
  browser<T>(url: string | null, script: string, args?: unknown): Promise<T>;
  /** The schema.org `Product` and `Event` nodes of a page as records (`via: jsonld`). */
  jsonld(doc: Document, base?: string): RecordDraft[];
  /** The events of an iCalendar file (`via: ics`). */
  ics(text: string): RecordDraft[];
  /** A mail from its original (`via: mime`). */
  mail(raw: string): Promise<RecordDraft>;
  /** A model reads one thing of this type from a part of a page (`via: model`); throws `budget` when the day's tokens are used. */
  read(type: RecordType, root: Element | string): Promise<RecordDraft>;
}

export type Extract = (ctx: ExtractCtx) => Promise<Extracted>;

/** The last stdout line of `site sync` run as a goal job (Agent State Protocol §9.9). */
export interface JobResult {
  summary: string;
  kind?: "transient" | "auth" | "program" | "budget";
  metrics: {
    listed: number;
    new: number;
    published: number;
    rejected: number;
    images: number;
    tokens: number;
    ms: number;
    /** Articles that were fetched and are not published yet, and why (the feed's `pending.reason`). */
    pending: number;
    pending_reason: NonNullable<FeedStatus["pending"]>["reason"] | null;
    /** Articles handed to the owner's HomeStation in this run, and those still waiting to be (§5.4). */
    hs_sent: number;
    hs_pending: number;
    /** FeedObjects of records written in this run. */
    records: number;
    /** Model tokens `ctx.read` used in this run. */
    read_tokens: number;
  };
}
