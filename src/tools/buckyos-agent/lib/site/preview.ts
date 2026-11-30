// `site preview`: a garden App (garden-template/README.md) on this machine, with the data the Zone's read API gives a
// garden (HomeStation `/home/<user>/garden/<app>/…`, spider-garden TODO §3.12 K10, K13).
//
// - `/` is `<gardenDir>/web/`; its `garden.json` is served with `home` set to this server's own base.
// - `/home/<user>/garden/<app>/` (the user and the App of that garden.json) is the read API: `sources.json`,
//   `feed/<source>.json`, `a/<article>.json`, `img/<sha256>.<ext>`, `events.json` and `POST _read`.
//   - With `dataDir` (what `site try --out` writes, laid out like the Spider bucket) every source with a feed in
//     `_data/feed/` or a line in `_data/spider.json` is the garden's, and `events.json` is `<dataDir>/events.json`.
//   - Without it the Spider bucket is read through `bucket`: the sources are those of `spider.json` that the columns of
//     garden.json name, and there are no events (they are HomeStation's).
// - `POST /sso_refresh` answers as the browser session of the garden's owner. Whom the read API serves is not judged,
//   except as the Zone does for reading records: `sources.json` says `reading: true` only to the owner's token while
//   `spider.json` has them on, and `_read` takes only that token. With `dataDir` the reports land in
//   `<dataDir>/_read/<yyyymmdd>/<ulid>.json` as they would in the bucket (none while records are off); without it they
//   are dropped, the bucket is never written.

import { contentTypeOf } from "../reflow.ts";

/** The one call the preview makes on the Spider library: a `SiteBucket` of store.ts has it. */
export interface PreviewBucket {
  read(key: string): Promise<{ bytes: Uint8Array; etag: string | null } | null>;
}

export interface PreviewOptions {
  gardenDir: string;
  dataDir?: string;
  port?: number;
  bucket?: PreviewBucket;
  hostname?: string;
}

export interface Preview {
  /** The garden's page. */
  url: string;
  port: number;
  finished: Promise<void>;
  shutdown(): Promise<void>;
}

/** What is wrong with the garden directory or the options. */
export class PreviewError extends Error {
  constructor(message: string) {
    super(message);
    this.name = "PreviewError";
  }
}

export const GARDEN_SCHEMA = "buckyos.garden/1";
export const GARDEN_SOURCES_SCHEMA = "buckyos.garden.sources/1";
export const GARDEN_EVENTS_SCHEMA = "buckyos.garden.events/1";
const READ_BODY_BYTES = 16 << 10;
const MAX_READ_RECORDS = 50;
const IMAGE_CACHE = "private, max-age=31536000, immutable";
const SOURCE_ID = /^[a-z0-9](?:[a-z0-9-]{0,46}[a-z0-9])?$/;
const ARTICLE_ID = /^[0-9a-f]{16}$/;
const EVENT_ID = /^[a-z0-9_-]{1,64}$/;
const IMAGE_NAME = /^[0-9a-f]{64}\.[a-z0-9]{1,5}$/;
const STORED_IMAGE = /^_data\/img\/([0-9a-f]{64}\.[a-z0-9]{1,5})$/;
const CROCKFORD = "0123456789ABCDEFGHJKMNPQRSTVWXYZ";

type Json = Record<string, unknown>;

interface Garden extends Json {
  user: string;
  app: string;
  title?: unknown;
  language?: unknown;
  columns?: unknown;
}

const isRecord = (value: unknown): value is Json => !!value && typeof value === "object" && !Array.isArray(value);
const arr = (value: unknown): unknown[] => (Array.isArray(value) ? value : []);
const str = (value: unknown): string | null => (typeof value === "string" && value ? value : null);
const num = (value: unknown): number | null => (Number.isFinite(value) ? value as number : null);

async function sha256Hex(bytes: Uint8Array): Promise<string> {
  const digest = await crypto.subtle.digest("SHA-256", bytes as BufferSource);
  return Array.from(new Uint8Array(digest), (b) => b.toString(16).padStart(2, "0")).join("");
}

function ulid(now: number): string {
  let time = "";
  for (let t = now, i = 0; i < 10; i++, t = Math.floor(t / 32)) time = CROCKFORD[t % 32] + time;
  return time + Array.from(crypto.getRandomValues(new Uint8Array(16)), (b) => CROCKFORD[b % 32]).join("");
}

function parse(bytes: Uint8Array | null): Json | null {
  if (!bytes) return null;
  try {
    const value = JSON.parse(new TextDecoder().decode(bytes));
    return isRecord(value) ? value : null;
  } catch {
    return null;
  }
}

async function readFile(path: string): Promise<Uint8Array | null> {
  try {
    return await Deno.readFile(path);
  } catch (err) {
    if (err instanceof Deno.errors.NotFound || err instanceof Deno.errors.IsADirectory) return null;
    throw err;
  }
}

async function readGarden(gardenDir: string): Promise<Garden> {
  const bytes = await readFile(`${gardenDir}/web/garden.json`);
  if (!bytes) throw new PreviewError(`${gardenDir}/web/garden.json is missing: a garden is a copy of garden-template/`);
  const garden = parse(bytes);
  if (!garden) throw new PreviewError(`${gardenDir}/web/garden.json is not a JSON object`);
  const problems = [
    garden.schema !== GARDEN_SCHEMA && `schema is not ${GARDEN_SCHEMA}`,
    !str(garden.user) && "user (the owner's user name) is not set",
    !str(garden.app) && "app (the AppInstanceId) is not set",
  ].filter(Boolean);
  if (problems.length) throw new PreviewError(`${gardenDir}/web/garden.json: ${problems.join("; ")}`);
  return garden as Garden;
}

/** `_data/img/<name>` of the Spider bucket as the read API names it: `img/<name>`. */
const imageOf = (key: unknown) => {
  const match = STORED_IMAGE.exec(typeof key === "string" ? key : "");
  return match ? `img/${match[1]}` : null;
};

/** PSP §3.1: the first of paused, an open upgrade, preparing / failed in spider.json, then the feed's own state. */
function displayState(entry: Json | undefined, upgrades: unknown[], feed: Json | null): string {
  const id = entry?.id;
  if (entry?.state === "paused") return "paused";
  if (id && upgrades.some((upgrade) => isRecord(upgrade) && upgrade.state === "open" && upgrade.source === id)) {
    return "needs_upgrade";
  }
  if (entry?.state === "preparing" || entry?.state === "failed") return entry.state;
  if (!feed) return "preparing";
  return str(isRecord(feed.status) ? feed.status.state : null) ?? "preparing";
}

function isReadBatch(bytes: Uint8Array): boolean {
  let records: unknown;
  try {
    records = JSON.parse(new TextDecoder().decode(bytes));
  } catch {
    return false;
  }
  const count = (value: unknown) => Number.isSafeInteger(value) && (value as number) >= 0;
  return Array.isArray(records) && records.length >= 1 && records.length <= MAX_READ_RECORDS && records.every((r) =>
    isRecord(r) && Object.keys(r).length === 5 && typeof r.article === "string" && ARTICLE_ID.test(r.article) &&
    typeof r.source === "string" && SOURCE_ID.test(r.source) && count(r.opened_at) &&
    count(r.dwell_ms) && count(r.max_scroll) && (r.max_scroll as number) <= 100
  );
}

/** The handler of the preview server; `servePreview` puts it on a port. */
export async function previewHandler(options: PreviewOptions): Promise<(request: Request) => Promise<Response>> {
  const { gardenDir, dataDir, bucket } = options;
  try {
    if (!(await Deno.stat(`${gardenDir}/web/index.html`)).isFile) throw new Deno.errors.NotFound();
  } catch {
    throw new PreviewError(`${gardenDir}/web/index.html is missing: a garden is a copy of garden-template/`);
  }
  await readGarden(gardenDir);
  if (dataDir !== undefined) {
    const found = await Deno.stat(dataDir).catch(() => null);
    if (!found?.isDirectory) throw new PreviewError(`--data ${dataDir} is not a directory (site try --out writes one)`);
  } else if (!bucket) {
    throw new PreviewError("the preview needs either a data directory or the Spider bucket");
  }
  const ownerToken = `preview-${crypto.randomUUID()}`;

  const readKey = async (key: string): Promise<Uint8Array | null> =>
    dataDir !== undefined ? await readFile(`${dataDir}/${key}`) : (await bucket!.read(key))?.bytes ?? null;

  async function feedIds(): Promise<string[]> {
    if (dataDir === undefined) return [];
    const ids: string[] = [];
    try {
      for await (const entry of Deno.readDir(`${dataDir}/_data/feed`)) {
        const id = entry.isFile && entry.name.endsWith(".json") ? entry.name.slice(0, -5) : "";
        if (SOURCE_ID.test(id)) ids.push(id);
      }
    } catch (err) {
      if (!(err instanceof Deno.errors.NotFound)) throw err;
    }
    return ids;
  }

  /** The sources this garden is given, in order, with their line of spider.json when there is one. */
  async function granted(garden: Garden): Promise<{ spider: Json | null; sources: Map<string, Json | undefined> }> {
    const spider = parse(await readKey("_data/spider.json"));
    const entries = new Map<string, Json>();
    for (const entry of arr(spider?.sources)) if (isRecord(entry) && SOURCE_ID.test(String(entry.id))) entries.set(String(entry.id), entry);
    const sources = new Map<string, Json | undefined>();
    if (dataDir !== undefined) {
      for (const id of [...entries.keys(), ...(await feedIds()).sort()]) sources.set(id, entries.get(id));
    } else {
      const named = arr(garden.columns).flatMap((column) => (isRecord(column) ? arr(column.sources) : []));
      for (const id of named) if (typeof id === "string" && entries.has(id)) sources.set(id, entries.get(id));
    }
    return { spider, sources };
  }

  const isOwner = (request: Request) => request.headers.get("authorization") === `Bearer ${ownerToken}`;
  /** PSP §3.6: reading records are on unless spider.json turns them off. */
  const recording = (spider: Json | null) => !(isRecord(spider?.reading) && spider.reading.enabled === false);

  async function sourcesJson(request: Request, garden: Garden) {
    const { spider, sources } = await granted(garden);
    const upgrades = arr(spider?.upgrades);
    const out = [];
    let updated = num(spider?.updated_at) ?? 0;
    for (const [id, entry] of sources) {
      const feed = parse(await readKey(`_data/feed/${id}.json`));
      const status = isRecord(feed?.status) ? feed.status : null;
      updated = Math.max(updated, num(feed?.updated_at) ?? 0);
      out.push({
        id,
        title: str(entry?.title) ?? id,
        home_url: str(entry?.home_url),
        lang: str(entry?.lang),
        kind: str(entry?.kind),
        state: displayState(entry, upgrades, feed),
        checked_at: num(status?.checked_at),
      });
    }
    return {
      schema: GARDEN_SOURCES_SCHEMA,
      title: str(garden.title) ?? "",
      language: str(spider?.language) ?? str(garden.language),
      reading: isOwner(request) && recording(spider),
      sources: out,
      updated_at: updated,
    };
  }

  async function eventsJson(sources: Map<string, unknown>) {
    const kept = dataDir !== undefined ? parse(await readFile(`${dataDir}/events.json`)) : null;
    const events = arr(kept?.events).filter(isRecord).map((event) => ({
      id: str(event.id),
      title: str(event.title) ?? "",
      summary: str(event.summary) ?? "",
      articles: arr(event.articles).filter((one): one is Json =>
        isRecord(one) && ARTICLE_ID.test(String(one.id)) && sources.has(String(one.source))
      ).map((one) => ({ id: one.id, adds: str(one.adds) ?? "", title: str(one.title) ?? "", source: one.source, at: num(one.at) })),
      updated_at: num(event.updated_at) ?? 0,
    })).filter((event) => event.id && EVENT_ID.test(event.id) && event.articles.length);
    return { schema: GARDEN_EVENTS_SCHEMA, events, updated_at: num(kept?.updated_at) ?? 0 };
  }

  async function reported(request: Request): Promise<Response> {
    const auth = request.headers.get("authorization") ?? "";
    if (!auth.startsWith("Bearer ")) return text(401, "reading records are taken from the owner's session");
    if (auth.slice(7).trim() !== ownerToken) return text(403, "only the owner's reading is recorded");
    const bytes = new Uint8Array(await request.arrayBuffer());
    if (bytes.length > READ_BODY_BYTES) return text(413, "a reading report is at most 16 KiB");
    if (!isReadBatch(bytes)) return text(400, "a reading report is a JSON array of 1 to 50 reading records");
    // records that are off are taken and dropped, as the Zone does
    if (dataDir !== undefined && recording(parse(await readKey("_data/spider.json")))) {
      const now = Date.now();
      const day = new Date(now).toISOString().slice(0, 10).replaceAll("-", "");
      await Deno.mkdir(`${dataDir}/_read/${day}`, { recursive: true });
      await Deno.writeFile(`${dataDir}/_read/${day}/${ulid(now)}.json`, bytes);
    }
    return new Response(null, { status: 204 });
  }

  /** The read API at `rest` (what follows the base). */
  async function api(request: Request, rest: string, garden: Garden): Promise<Response> {
    if (rest === "_read") return request.method === "POST" ? await reported(request) : text(405, "POST");
    if (request.method !== "GET" && request.method !== "HEAD") return text(405, "the read API is read with GET");
    if (rest === "sources.json") return await json(request, await sourcesJson(request, garden));
    const { sources } = await granted(garden);
    if (rest === "events.json") return await json(request, await eventsJson(sources));
    let match = /^feed\/([^/]+)\.json$/.exec(rest);
    if (match) {
      if (!sources.has(match[1])) return text(404, "not found");
      const feed = parse(await readKey(`_data/feed/${match[1]}.json`));
      if (!feed) return text(404, "not found");
      feed.items = arr(feed.items).map((item) => (isRecord(item) ? { ...item, image: imageOf(item.image) } : item));
      return await json(request, feed);
    }
    match = /^a\/([0-9a-f]{16})\.json$/.exec(rest);
    if (match) {
      const article = parse(await readKey(`_data/a/${match[1]}.json`));
      if (!article || !sources.has(String(article.source))) return text(404, "not found");
      article.blocks = arr(article.blocks).map((block) =>
        isRecord(block) && block.type === "img" ? { ...block, src: imageOf(block.src) } : block
      );
      article.thumb = imageOf(article.thumb);
      if (isRecord(article.images)) {
        for (const [id, one] of Object.entries(article.images)) {
          if (isRecord(one)) article.images[id] = { ...one, key: imageOf(one.key) };
        }
      }
      return await json(request, article);
    }
    match = /^img\/([^/]+)$/.exec(rest);
    if (match && IMAGE_NAME.test(match[1]) && sources.size) {
      const bytes = await readKey(`_data/img/${match[1]}`);
      if (bytes) {
        return new Response(request.method === "HEAD" ? null : bytes as BodyInit, {
          headers: { "content-type": contentTypeOf(match[1]), "cache-control": IMAGE_CACHE },
        });
      }
    }
    return text(404, "not found");
  }

  async function page(path: string, origin: string, base: (garden: Garden) => string): Promise<Response> {
    const name = path === "/" ? "index.html" : path.slice(1);
    if (name === "garden.json") {
      const garden = await readGarden(gardenDir);
      return file(JSON.stringify({ ...garden, home: `${origin}${base(garden)}` }, null, 2), "application/json");
    }
    const bytes = await readFile(`${gardenDir}/web/${name}`);
    return bytes ? file(bytes, contentTypeOf(name)) : text(404, "not found");
  }

  return async (request: Request): Promise<Response> => {
    const url = new URL(request.url);
    let path: string;
    try {
      path = decodeURIComponent(url.pathname);
    } catch {
      return text(400, "not a path");
    }
    if (path.split("/").some((part) => part === ".." || part === ".")) return text(404, "not found");
    if (path === "/sso_refresh") {
      if (request.method !== "POST") return text(405, "POST");
      const garden = await readGarden(gardenDir);
      return new Response(
        JSON.stringify({
          session_token: ownerToken,
          identity: {
            kind: "account",
            user_id: garden.user,
            did: `did:bns:${garden.user}`,
            user_type: "user",
            show_name: garden.user,
            zone_host: url.host,
            restricted: false,
            password_set: true,
          },
        }),
        { headers: { "content-type": "application/json", "cache-control": "no-store" } },
      );
    }
    const base = (garden: Garden) =>
      `/home/${encodeURIComponent(garden.user)}/garden/${encodeURIComponent(garden.app)}/`;
    if (path.startsWith("/home/")) {
      const garden = await readGarden(gardenDir);
      const prefix = `/home/${garden.user}/garden/${garden.app}/`;
      const cors = corsOf(request);
      if (request.method === "OPTIONS") return new Response(null, { status: 204, headers: { ...cors, ...PREFLIGHT } });
      const answer = path.startsWith(prefix) ? await api(request, path.slice(prefix.length), garden) : text(404, "not found");
      for (const [name, value] of Object.entries(cors)) answer.headers.set(name, value);
      return answer;
    }
    if (request.method !== "GET" && request.method !== "HEAD") return text(405, "the garden's files are read with GET");
    return await page(path, url.origin, base);
  };
}

const PREFLIGHT = {
  "access-control-allow-methods": "GET, HEAD, POST",
  "access-control-allow-headers": "Authorization, Content-Type",
  "access-control-max-age": "600",
};

/** K10: an `Origin` is answered with itself (the preview takes any page; the Zone only the App's own host). */
function corsOf(request: Request): Record<string, string> {
  const origin = request.headers.get("origin");
  return origin
    ? { "access-control-allow-origin": origin, "access-control-allow-credentials": "true", vary: "Origin" }
    : {};
}

function text(status: number, body: string): Response {
  return new Response(body, { status, headers: { "content-type": "text/plain; charset=utf-8", "cache-control": "no-store" } });
}

function file(body: Uint8Array | string, type: string): Response {
  return new Response(body as BodyInit, { headers: { "content-type": type, "cache-control": "no-store" } });
}

async function json(request: Request, value: unknown): Promise<Response> {
  const bytes = new TextEncoder().encode(JSON.stringify(value));
  const etag = `"${(await sha256Hex(bytes)).slice(0, 32)}"`;
  const headers = { "content-type": "application/json", "cache-control": "no-cache", etag };
  if (request.headers.get("if-none-match") === etag) return new Response(null, { status: 304, headers });
  return new Response(request.method === "HEAD" ? null : bytes as BodyInit, { headers });
}

/** Serves the garden in `gardenDir` (§3.12 K13) until `shutdown()`. */
export async function servePreview(options: PreviewOptions): Promise<Preview> {
  const handler = await previewHandler(options);
  const hostname = options.hostname ?? "127.0.0.1";
  const server = Deno.serve({ hostname, port: options.port ?? 0, onListen: () => {} }, async (request) => {
    try {
      return await handler(request);
    } catch (err) {
      return text(500, err instanceof Error ? err.message : String(err));
    }
  });
  const { port } = server.addr as Deno.NetAddr;
  return {
    url: `http://${hostname.includes(":") ? `[${hostname}]` : hostname}:${port}/`,
    port,
    finished: server.finished,
    shutdown: () => server.shutdown(),
  };
}
