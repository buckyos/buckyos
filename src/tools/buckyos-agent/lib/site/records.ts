// The records of one sync (Agent browser capture TODO §6.3–§6.5): what an extractor saw as products, orders,
// events and mails. Each one's files are stored and filled in, the noun is checked (cyfs-ndn `CYFS 标准对象`
// §20–§23 through websdk), and a chain — (source, section, identity key) — decides mechanically what happened:
// `added`, `changed` or `removed`. Each act is a FeedObject that wraps the noun; nothing that stayed the same
// makes one. A record file per thing keeps its chains and its versions.

import { ndn } from "buckyos";
import { checkedFeedObject, ndnMessage, rawBlocksMarkdown } from "./feed.ts";
import { downloadImage, NotAPicture, prepareImage } from "./images.ts";
import type { Resize } from "./images.ts";
import { mailParts } from "./mail.ts";
import type { Net } from "./extract.ts";
import { invalid, type SiteBucket } from "./store.ts";
import {
  PRE_RELEASE_DATA_HINT,
  RECORD_OBJ_TYPES,
  RECORD_SCHEMA,
  recordAssetKey,
  recordFileKey,
  SiteError,
} from "./types.ts";
import type {
  FeedAct,
  FeedItem,
  FeedObject,
  RawRecord,
  RecordSection,
  RecordType,
  RecordVia,
  SectionSeen,
  SourceDef,
  SourceEntry,
  Spider,
} from "./types.ts";

export const MAX_HISTORY = 200;
const MAX_IMAGES = 9;
/** Sections whose complete listing says a thing is gone; the others never do (§3.2). */
const JUDGED: RecordSection[] = ["page", "cart", "wishlist", "calendar", "listing"];
/** The guard of §6.3 looks at a batch only with at least this many chains seen before. */
const GUARD_MIN_CHAINS = 4;
const CONTENT_TYPE: Record<RecordType, string> = { product: "product", order: "order", event: "event", email: "email" };

// deno-lint-ignore no-explicit-any
type Json = any;

interface Chain {
  feed_id: string;
  object_id: string;
  first_seen_at: number;
  last_seen_at: number;
  removed: boolean;
}

interface HistoryEntry {
  at: number;
  source: string;
  section: RecordSection;
  act: FeedAct;
  via: RecordVia;
  feed_id: string;
  object_id: string;
  object: Json;
  feed: FeedObject;
}

/** `_data/r/<type>/<id>.json`. */
export interface RecordFile {
  schema: typeof RECORD_SCHEMA;
  type: RecordType;
  key: string;
  /** By `<source>/<section>`. */
  chains: Record<string, Chain>;
  /** The latest version seen. */
  object: Json;
  object_id: string;
  history: HistoryEntry[];
  /** The files stored for it, by where they came from (a picture's URL, `raw`, `doc:<url>`); for reuse and clean-up. */
  files: Record<string, { key: string; object: string; thumb?: string }>;
}

/** One chain of this source as the job's `data/records.json` keeps it, by the chain's id. */
export interface ChainEntry {
  type: RecordType;
  record: string;
  section: RecordSection;
  last_seen_at: number;
  removed: boolean;
  /** An event's first day (`YYYY-MM-DD`): the calendar's window is judged by it. */
  starts?: string;
  /** An event's last day: it is kept a year after it. */
  ends?: string;
}
export type ChainIndex = Record<string, ChainEntry>;

/** One act of this sync, ready to be listed and handed over. */
export interface RecordAct {
  item: FeedItem;
  feed: FeedObject;
  type: RecordType;
  record: string;
  section: RecordSection;
  act: FeedAct;
  /** The noun the FeedObject wraps. */
  object: Json;
  title: string;
}

export interface RecordsOutcome {
  acts: RecordAct[];
  rejected: { url: string; title: string; reason: string }[];
  unchanged: number;
  /** Files stored in this sync. */
  stored: number;
}

export async function sha256Hex(data: Uint8Array | string): Promise<string> {
  const bytes = typeof data === "string" ? new TextEncoder().encode(data) : data;
  const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}
const sha16 = async (data: Uint8Array | string) => (await sha256Hex(data)).slice(0, 16);

/** The id of a record file: the first 16 hex characters of SHA-256 of the identity key. */
export const recordId = (key: string) => sha16(key);
/** The id of a chain in a source's feed. */
export const chainId = (section: string, key: string) => sha16(`${section}\n${key}`);

export async function readRecordFile(bucket: SiteBucket, type: RecordType, id: string): Promise<RecordFile | null> {
  const key = recordFileKey(type, id);
  const found = await bucket.readJson(key);
  if (!found) return null;
  const schema = (found.value as { schema?: unknown } | null)?.schema;
  if (schema !== RECORD_SCHEMA) {
    throw invalid(`${key} in the bucket`, [
      `schema must be "${RECORD_SCHEMA}", found ${JSON.stringify(schema) ?? "none"}. ${PRE_RELEASE_DATA_HINT}`,
    ]);
  }
  return found.value as RecordFile;
}

export async function writeRecordFile(bucket: SiteBucket, id: string, file: RecordFile): Promise<void> {
  await bucket.write(recordFileKey(file.type, id), JSON.stringify(file));
}

/** The leaf fields two versions differ in (`offer.price.amount`, `images`): lists count as one field. */
export function diffPaths(a: Json, b: Json, prefix = ""): string[] {
  const isObject = (v: Json) => !!v && typeof v === "object" && !Array.isArray(v);
  if (!isObject(a) || !isObject(b)) return JSON.stringify(a) === JSON.stringify(b) ? [] : [prefix || "(object)"];
  const keys = new Set([...Object.keys(a), ...Object.keys(b)]);
  return [...keys].sort().flatMap((key) => diffPaths(a[key], b[key], prefix ? `${prefix}.${key}` : key));
}

// ── the words of a FeedObject: the thing's name, and what happened in the library's language ──────────

type Lang = "en" | "zh" | "ja";
const WORDS: Record<Lang, Record<string, string>> = {
  en: {
    order: "Order {id}",
    no_subject: "(no subject)",
    items: "{n} item(s)",
    from: "From {name}",
    moved: "Moved to {when}",
    at: "Now at {place}",
    updated: "Updated",
    removed_cart: "Removed from the cart",
    removed_wishlist: "Removed from the wishlist",
    removed_calendar: "Removed from the calendar",
    removed_listing: "No longer listed",
    removed_page: "No longer available",
    removed: "Removed",
    in_stock: "In stock",
    out_of_stock: "Out of stock",
    preorder: "Pre-order",
    backorder: "Backorder",
    limited: "Limited",
    discontinued: "Discontinued",
    placed: "Ordered",
    processing: "Processing",
    shipped: "Shipped",
    delivered: "Delivered",
    cancelled: "Cancelled",
    returned: "Returned",
    refunded: "Refunded",
    confirmed: "Confirmed",
    tentative: "Tentative",
    postponed: "Postponed",
  },
  zh: {
    order: "订单 {id}",
    no_subject: "（无主题）",
    items: "{n} 件",
    from: "来自 {name}",
    moved: "改到 {when}",
    at: "地点改为 {place}",
    updated: "有更新",
    removed_cart: "已从购物车拿掉",
    removed_wishlist: "已从心愿单拿掉",
    removed_calendar: "已从日历删除",
    removed_listing: "已不在列表里",
    removed_page: "页面已没有了",
    removed: "已没有了",
    in_stock: "有货",
    out_of_stock: "缺货",
    preorder: "预售",
    backorder: "需等补货",
    limited: "库存不多",
    discontinued: "已停售",
    placed: "已下单",
    processing: "处理中",
    shipped: "已发货",
    delivered: "已送达",
    cancelled: "已取消",
    returned: "已退货",
    refunded: "已退款",
    confirmed: "已确定",
    tentative: "待定",
    postponed: "已延期",
  },
  ja: {
    order: "注文 {id}",
    no_subject: "（件名なし）",
    items: "{n} 点",
    from: "{name} から",
    moved: "{when} に変更",
    at: "会場が {place} に変更",
    updated: "更新あり",
    removed_cart: "カートから削除",
    removed_wishlist: "ほしい物リストから削除",
    removed_calendar: "カレンダーから削除",
    removed_listing: "一覧から消えた",
    removed_page: "ページがなくなった",
    removed: "なくなった",
    in_stock: "在庫あり",
    out_of_stock: "在庫切れ",
    preorder: "予約受付中",
    backorder: "取り寄せ",
    limited: "残りわずか",
    discontinued: "販売終了",
    placed: "注文済み",
    processing: "処理中",
    shipped: "発送済み",
    delivered: "配達済み",
    cancelled: "キャンセル",
    returned: "返品済み",
    refunded: "返金済み",
    confirmed: "確定",
    tentative: "仮",
    postponed: "延期",
  },
};

function words(language: string) {
  const primary = language.toLowerCase().split(/[-_]/)[0] as Lang;
  const lang: Lang = primary in WORDS ? primary : "en";
  const say = (key: string, vars: Record<string, string | number> = {}) =>
    (WORDS[lang][key] ?? WORDS.en[key] ?? key).replace(/\{(\w+)\}/g, (_, name) => String(vars[name] ?? ""));
  const money = (m: Json) => {
    if (!m) return "";
    const units = ndn.currencyMinorUnits(m.currency);
    try {
      return new Intl.NumberFormat(language, { style: "currency", currency: m.currency }).format(m.amount / 10 ** units);
    } catch {
      return `${(m.amount / 10 ** units).toFixed(units)} ${m.currency}`;
    }
  };
  // The wall clock as written: formatted in UTC so that no zone moves it.
  const when = (e: Json) => {
    const dateOnly = e.all_day || !e.start;
    const at = dateOnly ? `${e.start_date}T00:00:00Z` : `${e.start}Z`;
    const options: Intl.DateTimeFormatOptions = dateOnly
      ? { dateStyle: "medium", timeZone: "UTC" }
      : { dateStyle: "medium", timeStyle: "short", timeZone: "UTC" };
    try {
      return new Intl.DateTimeFormat(language, options).format(new Date(at));
    } catch {
      return dateOnly ? e.start_date : e.start.replace("T", " ").slice(0, 16);
    }
  };
  return { say, money, when };
}

const priceOf = (o: Json, money: (m: Json) => string) =>
  o?.price ? money(o.price) : o?.low_price || o?.high_price ? `${money(o.low_price)}–${money(o.high_price)}` : "";
const placeOf = (e: Json) => e.place?.name ?? e.place?.address ?? (e.online_url ? new URL(e.online_url).host : "");

/** The title and summary of an act, made from the noun without a model (§3.2). */
export function recordWords(
  language: string,
  type: RecordType,
  act: FeedAct,
  section: RecordSection,
  object: Json,
  previous: Json | null,
): { title: string; summary: string } {
  const { say, money, when } = words(language);
  const line = (parts: (string | undefined)[]) => parts.filter((p) => p).join(" · ");
  let title: string;
  let added: string;
  switch (type) {
    case "product":
      title = object.name;
      added = line([priceOf(object.offer, money), object.offer?.availability && object.offer.availability !== "in_stock" ? say(object.offer.availability) : ""]);
      break;
    case "order": {
      const first = object.items?.[0]?.name;
      title = first ? `${say("order", { id: object.order_id })} · ${first}` : say("order", { id: object.order_id });
      added = line([say(object.status), say("items", { n: object.items?.length ?? 0 }), money(object.total)]);
      break;
    }
    case "event":
      title = object.title;
      added = line([object.status && object.status !== "confirmed" ? say(object.status) : "", when(object), placeOf(object)]);
      break;
    case "email":
      title = object.subject ?? say("no_subject");
      added = line([say("from", { name: object.from?.name ?? object.from?.email ?? "" }), ndn.cleanLine(object.text, 160)]);
      break;
  }
  let summary = added;
  if (act === "removed") {
    summary = say(`removed_${section}`) === `removed_${section}` ? say("removed") : say(`removed_${section}`);
  } else if (act === "changed" && previous) {
    const changes: string[] = [];
    if (type === "product") {
      const [was, now] = [priceOf(previous.offer, money), priceOf(object.offer, money)];
      if (was !== now && was && now) changes.push(`${was} → ${now}`);
      const [a, b] = [previous.offer?.availability, object.offer?.availability];
      if (a !== b && b) changes.push(a ? `${say(a)} → ${say(b)}` : say(b));
    } else if (type === "event") {
      if (object.status !== previous.status && object.status) changes.push(say(object.status));
      if (when(object) !== when(previous)) changes.push(say("moved", { when: when(object) }));
      if (placeOf(object) !== placeOf(previous) && placeOf(object)) changes.push(say("at", { place: placeOf(object) }));
    } else if (type === "order") {
      if (object.status !== previous.status) {
        const shipment = (object.shipments ?? []).at(-1);
        changes.push(line([say(object.status), shipment?.carrier]));
      }
    }
    summary = changes.length ? changes.join(" · ") : say("updated");
  }
  return { title: ndn.cleanLine(title, 300) ?? "", summary: ndn.cleanLine(summary, 1000) ?? "" };
}

// ── one sync ────────────────────────────────────────────────────────────────

export interface RecordsEnv {
  bucket: SiteBucket;
  net: Net;
  spider: Spider;
  source: SourceEntry;
  def: SourceDef;
  records: RawRecord[];
  sections: SectionSeen[];
  /** The job's `data/records.json`; changed in place. */
  chains: ChainIndex;
  now: number;
  resize: Resize | null;
  log: (message: string) => void;
}

interface Prepared {
  raw: RawRecord;
  objType: string;
  object: Json;
  objectId: string;
  key: string;
  id: string;
  file: RecordFile;
  /** The files stored for this version, merged into the record file when it is written. */
  files: RecordFile["files"];
  via: RecordVia;
}

interface Plan {
  prepared: Prepared;
  act: FeedAct | null;
  chain: Chain | undefined;
  /** The version the FeedObject wraps and the one before it. */
  object: Json;
  objectId: string;
  previous: Json | null;
}

const isHttp = (url: unknown): url is string => typeof url === "string" && /^https?:\/\//i.test(url);
const extOf = (name: string | undefined, mime: string | undefined, fallback: string) => {
  const fromName = name && /\.([A-Za-z0-9]{1,8})$/.exec(name)?.[1].toLowerCase();
  if (fromName) return fromName;
  const known: Record<string, string> = { "application/pdf": "pdf", "text/html": "html", "image/png": "png", "image/jpeg": "jpg" };
  return (mime && known[mime.split(";")[0].trim()]) || fallback;
};

export async function processRecords(env: RecordsEnv): Promise<RecordsOutcome> {
  const { bucket, net, source, now, log } = env;
  const outcome: RecordsOutcome = { acts: [], rejected: [], unchanged: 0, stored: 0 };
  const files = new Map<string, RecordFile>();
  const fileOf = async (type: RecordType, id: string, key: string): Promise<RecordFile> => {
    const cached = files.get(`${type}/${id}`);
    if (cached) return cached;
    const file = await readRecordFile(bucket, type, id) ??
      { schema: RECORD_SCHEMA, type, key, chains: {}, object: null, object_id: "", history: [], files: {} };
    files.set(`${type}/${id}`, file);
    return file;
  };
  const store = async (type: RecordType, dir: string, bytes: Uint8Array, ext: string) => {
    const key = recordAssetKey(type, dir, `${await sha16(bytes)}.${ext}`);
    const object = await bucket.writeImmutable(key, bytes);
    outcome.stored += 1;
    return { key, object };
  };

  // ── files and the check ───────────────────────────────────────────────────
  const prepared: Prepared[] = [];
  for (const raw of env.records) {
    const objType = RECORD_OBJ_TYPES[raw.type];
    const data: Json = structuredClone(raw.data);
    const label = String(data.name ?? data.title ?? data.subject ?? data.order_id ?? data.url ?? raw.type);
    const url = isHttp(data.url) ? data.url : env.def.home_url;
    const reject = (reason: string) => outcome.rejected.push({ url, title: label, reason: `${raw.type}: ${reason}` });
    try {
      let parts: Awaited<ReturnType<typeof mailParts>> | null = null;
      if (raw.type === "email" && raw.raw) {
        parts = await mailParts(raw.raw);
        Object.keys(data).forEach((k) => delete data[k]);
        Object.assign(data, parts.data);
      }
      if ((raw.type === "product" || raw.type === "order") && !data.site) {
        data.site = ndn.recordSiteOf(isHttp(data.url) ? data.url : env.def.home_url);
      }
      const dir = raw.type === "email" && raw.raw && !data.message_id
        ? await sha16(raw.raw)
        : await recordId(ndn.recordKey(objType, data));
      const previousFile = await fileOf(raw.type, dir, "");
      const cache = previousFile.files;
      const used: RecordFile["files"] = {};
      let missing = false;

      // An order's pictures are those of its items (`items[].image`, an address until it is stored).
      const pictures: string[] = raw.type === "order"
        ? (data.items ?? []).map((item: Json) => item?.image).filter(isHttp)
        : raw.images ?? [];
      if (pictures.length) {
        const referer = isHttp(data.url) ? data.url : env.def.home_url;
        const images: string[] = [];
        for (const imageUrl of [...new Set(pictures)].slice(0, raw.type === "order" ? 50 : MAX_IMAGES)) {
          let kept = cache[imageUrl];
          if (!kept) {
            try {
              const picture = await prepareImage(await downloadImage(net, imageUrl, referer), env.resize, images.length === 0);
              const full = await store(raw.type, dir, picture.full.bytes, picture.full.ext);
              const thumb = picture.thumb && picture.thumb !== picture.full
                ? (await store(raw.type, dir, picture.thumb.bytes, picture.thumb.ext)).key
                : picture.thumb ? full.key : undefined;
              kept = { ...full, ...(thumb ? { thumb } : {}) };
            } catch (err) {
              log(`${raw.type} ${label}: picture ${imageUrl}: ${(err as Error).message}`);
              if (!(err instanceof NotAPicture)) missing = true;
              continue;
            }
          }
          used[imageUrl] = kept;
          images.push(kept.object);
        }
        if (raw.type === "order") {
          data.items.forEach((item: Json, i: number) => {
            if (!isHttp(item?.image)) return;
            const kept = used[item.image]?.object ?? (missing ? previousFile.object?.items?.[i]?.image : undefined);
            if (kept) item.image = kept;
            else delete item.image;
          });
        } else {
          if (images.length) data.images = images;
          // A picture that did not come this time is no change of the thing: the version before keeps its pictures.
          if (missing && previousFile.object?.images) data.images = previousFile.object.images;
        }
      }
      if (raw.body_blocks?.length) {
        const text = rawBlocksMarkdown(raw.body_blocks);
        if (text.trim()) {
          const body = await store(raw.type, dir, new TextEncoder().encode(text), "md");
          used.body = body;
          data.body = body.object;
        }
      }
      if (raw.documents?.length) {
        const documents: Json[] = [];
        for (const doc of raw.documents) {
          const where = doc.url ? `doc:${doc.url}` : `doc:${await sha16(doc.content_base64 ?? "")}`;
          let kept = cache[where];
          if (!kept) {
            try {
              let bytes: Uint8Array;
              if (doc.content_base64) {
                bytes = Uint8Array.from(atob(doc.content_base64), (c) => c.charCodeAt(0));
              } else {
                const response = await net.get(doc.url!, { maxBytes: 32 * 1024 * 1024 });
                if (response.status !== 200) throw new Error(`HTTP ${response.status}`);
                bytes = response.bytes;
              }
              kept = await store(raw.type, dir, bytes, extOf(doc.name ?? doc.url, doc.mime, "bin"));
            } catch (err) {
              log(`order ${label}: document ${doc.url ?? doc.name ?? doc.kind}: ${(err as Error).message}`);
              missing = true;
              continue;
            }
          }
          used[where] = kept;
          documents.push({
            kind: (ndn.ORDER_DOCUMENT_KIND as readonly string[]).includes(doc.kind) ? doc.kind : "other",
            number: ndn.cleanLine(doc.number, 128),
            issued_on: doc.issued_on,
            name: ndn.cleanLine(doc.name, 255),
            object: kept.object,
          });
        }
        if (documents.length) data.documents = documents;
        if (missing && previousFile.object?.documents) data.documents = previousFile.object.documents;
      }
      if (parts) {
        const original = used.raw = cache.raw ?? await store("email", dir, new TextEncoder().encode(raw.raw!), "eml");
        data.raw = original.object;
        if (parts.html) data.html = (used.html = await store("email", dir, new TextEncoder().encode(parts.html), "html")).object;
        if (parts.full_text) data.body = (used.text = await store("email", dir, new TextEncoder().encode(parts.full_text), "txt")).object;
        data.attachments = [];
        for (const a of parts.attachments) {
          const entry: Json = { name: a.name, mime: a.mime, size: a.size, cid: a.cid };
          if (a.bytes) {
            const kept = await store("email", dir, a.bytes, extOf(a.name, a.mime, "bin"));
            used[`attachment:${kept.key}`] = kept;
            entry.object = kept.object;
          }
          data.attachments.push(entry);
        }
      }

      let checked: Json[];
      try {
        checked = ndn.recordObjectFromJsonChecked(objType, ndn.pruneEmpty(data));
      } catch (err) {
        reject(ndnMessage(err));
        continue;
      }
      const [object, objId] = checked;
      const key: string = ndn.recordKey(objType, object);
      const id = await recordId(key);
      const file = await fileOf(raw.type, id, key);
      if (!file.key) file.key = key;
      prepared.push({
        raw,
        objType,
        object,
        objectId: String(objId),
        key,
        id,
        file,
        files: used,
        via: raw.via ?? "dom",
      });
    } catch (err) {
      if (err instanceof SiteError && (err.kind === "transient" || err.kind === "auth" || err.kind === "budget")) throw err;
      reject((err as Error).message);
    }
  }
  if (outcome.rejected.length >= 2 && outcome.rejected.length * 2 > env.records.length) {
    throw new SiteError(
      "program",
      `${outcome.rejected.length} of ${env.records.length} records did not pass the check: ${
        outcome.rejected.slice(0, 3).map((r) => `${r.title} (${r.reason})`).join("; ")
      }`,
    );
  }

  // ── acts (§6.3) ───────────────────────────────────────────────────────────
  const plans: Plan[] = [];
  const seen = new Set<string>();
  for (const p of prepared) {
    const chainKey = `${source.id}/${p.raw.section}`;
    seen.add(`${p.raw.section}\n${p.key}`);
    const chain = p.file.chains[chainKey];
    const last = chain ? p.file.history.findLast((h) => h.object_id === chain.object_id)?.object ?? null : null;
    let act: FeedAct | null;
    if (p.raw.gone) act = chain && !chain.removed ? "removed" : null;
    else if (!chain || chain.removed) act = "added";
    else act = chain.object_id === p.objectId ? null : "changed";
    const wrapsLast = act === "removed";
    plans.push({
      prepared: p,
      act,
      chain,
      object: wrapsLast ? last ?? p.object : p.object,
      objectId: wrapsLast ? chain!.object_id : p.objectId,
      previous: last,
    });
  }
  const existing = plans.filter((p) => p.chain && !p.chain.removed && !p.prepared.raw.gone);
  const changed = plans.filter((p) => p.act === "changed");
  if (existing.length >= GUARD_MIN_CHAINS && changed.length * 2 > existing.length) {
    const fields = changed.map((p) => diffPaths(p.previous, p.object));
    if (fields.every((f) => f.length === 1 && f[0] === fields[0][0])) {
      throw new SiteError(
        "program",
        `${changed.length} of ${existing.length} records changed only in ${fields[0][0]}: that field is likely volatile (a counter, a time, a tracking parameter) — leave it out in extract.ts`,
      );
    }
  }

  // Chains of a section listed completely this time that did not show up are gone.
  for (const section of env.sections) {
    if (!JUDGED.includes(section.section)) continue;
    for (const [, entry] of Object.entries(env.chains)) {
      if (entry.section !== section.section || entry.removed) continue;
      const file = await fileOf(entry.type, entry.record, "");
      if (!file.key) continue;
      if (seen.has(`${entry.section}\n${file.key}`)) continue;
      if (section.window && entry.type === "event") {
        if (!entry.starts || entry.starts < section.window.from || entry.starts > section.window.to) continue;
      }
      const chain = file.chains[`${source.id}/${entry.section}`];
      if (!chain || chain.removed) continue;
      const last = file.history.findLast((h) => h.object_id === chain.object_id);
      if (!last) continue;
      plans.push({
        prepared: {
          raw: { type: entry.type, section: entry.section, data: {}, gone: true },
          objType: RECORD_OBJ_TYPES[entry.type],
          object: last.object,
          objectId: chain.object_id,
          key: file.key,
          id: entry.record,
          file,
          files: {},
          via: last.via,
        },
        act: "removed",
        chain,
        object: last.object,
        objectId: chain.object_id,
        previous: last.object,
      });
    }
  }

  // ── FeedObjects and record files ──────────────────────────────────────────
  const touched = new Map<string, Prepared>();
  for (const plan of plans) {
    const p = plan.prepared;
    const { type, section } = p.raw;
    const chainKey = `${source.id}/${section}`;
    const id = await chainId(section, p.key);
    // A thing the source says is gone and that never was here, or is gone already: nothing to say.
    if (!plan.act && (!plan.chain || plan.chain.removed || p.raw.gone)) continue;
    Object.assign(p.file.files, p.files);
    touched.set(`${type}/${p.id}`, p);
    const dates = type === "event"
      ? {
        starts: (plan.object.start_date ?? plan.object.start ?? "").slice(0, 10) || undefined,
        ends: (plan.object.end_date ?? plan.object.end ?? plan.object.start_date ?? plan.object.start ?? "").slice(0, 10) || undefined,
      }
      : {};
    env.chains[id] = { type, record: p.id, section, last_seen_at: now, removed: plan.act === "removed", ...dates };
    if (!plan.act) {
      p.file.chains[chainKey].last_seen_at = now;
      outcome.unchanged += 1;
      continue;
    }
    const { title, summary } = recordWords(env.spider.language, type, plan.act, section, plan.object, plan.previous);
    const cover = plan.object.images?.[0] ?? plan.object.items?.find((item: Json) => item.image)?.image;
    const link = isHttp(plan.object.url) ? plan.object.url : undefined;
    const feed: FeedObject = {
      kind: "post",
      publisher: env.spider.owner_did,
      iat: Math.floor(now / 1000),
      content: ndn.pruneEmpty({ type: CONTENT_TYPE[type], title, summary, cover }),
      wraps: plan.objectId,
      ...(link ? { link } : {}),
      source: ndn.pruneEmpty({
        kind: "web",
        original_url: link ?? env.def.home_url,
        name: ndn.cleanLine(source.title, 120),
        captured_at_ms: now,
        section,
      }),
      act: plan.act,
      ...(plan.chain ? { base_on: plan.chain.feed_id } : {}),
    } as FeedObject;
    const feedId = checkedFeedObject(feed);
    p.file.chains[chainKey] = {
      feed_id: feedId,
      object_id: plan.objectId,
      first_seen_at: plan.chain?.first_seen_at ?? now,
      last_seen_at: now,
      removed: plan.act === "removed",
    };
    if (plan.act !== "removed") {
      p.file.object = plan.object;
      p.file.object_id = plan.objectId;
    }
    p.file.history.push({ at: now, source: source.id, section, act: plan.act, via: p.via, feed_id: feedId, object_id: plan.objectId, object: plan.object, feed });
    p.file.history = p.file.history.slice(-MAX_HISTORY);
    const rev = p.file.history.filter((h) => h.source === source.id && h.section === section).length;
    const image = cover ? Object.values(p.file.files).find((f) => f.object === cover)?.thumb ?? null : null;
    outcome.acts.push({
      type,
      record: p.id,
      section,
      act: plan.act,
      object: plan.object,
      title,
      feed,
      item: {
        id,
        type,
        act: plan.act,
        record: p.id,
        section,
        object_id: feedId,
        url: link ?? env.def.home_url,
        title,
        summary,
        image,
        tags: [],
        published_at: null,
        fetched_at: now,
        rev,
      },
    });
  }
  for (const [, p] of touched) await writeRecordFile(bucket, p.id, p.file);
  return outcome;
}

/** Days a record is kept after it was last seen (an event: after its last day), by type (§S7, Q10). */
export const KEEP_RECORD_DAYS: Record<RecordType, number> = { product: 180, order: 730, event: 365, email: 365 };

/** The chains of this job that are past their keeping time at `now`. */
export function expiredChains(chains: ChainIndex, now: number): string[] {
  const day = 86_400_000;
  return Object.entries(chains).filter(([, entry]) => {
    const ended = entry.type === "event" && entry.ends ? Date.parse(`${entry.ends}T00:00:00Z`) : NaN;
    return now - (Number.isFinite(ended) ? ended : entry.last_seen_at) > KEEP_RECORD_DAYS[entry.type] * day;
  }).map(([id]) => id);
}

/**
 * Drops expired chains of this source from their record files; a record left without chains goes with its files.
 * `held` says which objects HomeStation still holds: the chains that made a FeedObject of them stay, and so does the
 * last chain of a record while a card shows the record or one of its files. The chain ids dropped and the number of
 * keys removed.
 */
export async function cleanRecords(
  bucket: SiteBucket,
  source: string,
  chains: ChainIndex,
  expired: string[],
  held: ((objIds: string[]) => Promise<string[]>) | null,
  now: number,
  log: (message: string) => void,
): Promise<{ dropped: string[]; removed: number }> {
  const found: { id: string; entry: ChainEntry; file: RecordFile | null; feeds: string[]; shown: string[] }[] = [];
  const files = new Map<string, RecordFile | null>();
  for (const id of expired) {
    const entry = chains[id];
    const key = recordFileKey(entry.type, entry.record);
    const file = files.get(key) ?? await readRecordFile(bucket, entry.type, entry.record);
    files.set(key, file);
    const feeds = file?.history.filter((h) => h.source === source && h.section === entry.section).map((h) => h.feed_id) ?? [];
    const shown = file?.history.map((h) => h.object_id) ?? [];
    for (const stored of Object.values(file?.files ?? {})) {
      const thumb = held && stored.thumb && stored.thumb !== stored.key ? await bucket.objectOf(stored.thumb) : null;
      shown.push(stored.object, ...(thumb ? [thumb] : []));
    }
    found.push({ id, entry, file, feeds, shown });
  }
  const asked = [...new Set(found.flatMap((f) => [...f.feeds, ...f.shown]))];
  const kept = new Set(held && asked.length ? await held(asked) : []);
  const dropped: string[] = [];
  let removed = 0;
  for (const { id, entry, file, feeds, shown } of found) {
    if (feeds.some((f) => kept.has(f))) continue;
    if (file && Object.keys(file.chains).length === 1 && shown.some((object) => kept.has(object))) continue;
    delete chains[id];
    dropped.push(id);
    if (!file) continue;
    delete file.chains[`${source}/${entry.section}`];
    if (Object.keys(file.chains).length) {
      file.history = file.history.filter((h) => !(h.source === source && h.section === entry.section));
      await writeRecordFile(bucket, entry.record, file);
      continue;
    }
    const keys = [
      ...new Set(Object.values(file.files).flatMap((f) => [f.key, ...(f.thumb ? [f.thumb] : [])])),
      recordFileKey(entry.type, entry.record),
    ];
    for (const key of keys) {
      try {
        await bucket.remove(key, now);
        removed += 1;
      } catch (err) {
        log(`${key}: not removed (${(err as Error).message})`);
      }
    }
  }
  return { dropped, removed };
}
