// What HomeStation holds for one Topic, short enough to read in an activation (goal skill topic_desk): the items of
// its Thread (newest first, whether the owner opened them), the Inbox items tagged `topic:<thread id>` and, with
// --query, other Inbox items with those words. `reading.list` answers whole cards; this keeps what choosing needs.
//
//   deno run --no-config -A material.ts <thread id> [--since <ms>] [--limit <n ≤ 50>] [--query "<words>"] [--text]
//
// prints {thread: {id, name, query, follow}, items: [...], inbox: [...]}; an item is
// {obj_id, title, summary, source, url, joined, opened_at?, published_at?, pictures?, tags?, text?}:
// `joined` when it came into the Thread or the Inbox (ms), `pictures` the picture objects it carries
// (`{object: cyfile:…, width?, height?}`, the size when HomeStation keeps the file), `text` (with --text) the first
// 3000 characters of its body.

import { connect } from "./hs.ts";

// deno-lint-ignore no-explicit-any
type Json = any;

const clip = (value: unknown, max: number) => String(value ?? "").replace(/\s+/g, " ").trim().slice(0, max);

export function compactCard(card: Json, meta: Json, withText: boolean): Record<string, unknown> {
  const item = card?.item ?? {};
  const object = item.object ?? {};
  const content = object.content ?? {};
  const pictures: { object: string; width?: number; height?: number }[] = [];
  for (const part of [item.cover, ...(Array.isArray(item.media) ? item.media : [])]) {
    if (typeof part?.object !== "string" || !part.object || pictures.some((p) => p.object === part.object)) continue;
    const file = part.file ?? {};
    pictures.push({ object: part.object, ...(Number(file.width) > 0 ? { width: Number(file.width), height: Number(file.height) || undefined } : {}) });
  }
  const out: Record<string, unknown> = {
    obj_id: item.objId,
    title: clip(content.title ?? content.text, 200),
    summary: clip(content.summary, 400),
    source: item.sourceName ?? object.source?.name ?? item.capturedFrom ?? null,
    url: object.source?.original_url ?? object.link ?? null,
    joined: meta?.admitted_at ?? null,
  };
  if (meta?.opened_at) out.opened_at = meta.opened_at;
  if (item.createdAt) out.published_at = item.createdAt;
  if (pictures.length) out.pictures = pictures;
  if (Array.isArray(object.tags) && object.tags.length) out.tags = object.tags;
  if (withText && content.text) out.text = String(content.text).slice(0, 3000);
  return out;
}

function compactInbox(item: Json): Record<string, unknown> {
  return {
    obj_id: item.obj_id,
    title: clip(item.title, 200),
    summary: clip(item.summary, 400),
    source: item.source_title ?? item.source ?? null,
    url: item.url ?? null,
    joined: item.at ?? null,
    ...(item.published_at ? { published_at: item.published_at } : {}),
    ...(Array.isArray(item.tags) && item.tags.length ? { tags: item.tags } : {}),
  };
}

export async function material(
  call: (method: string, params: Record<string, unknown>) => Promise<unknown>,
  thread: string,
  opts: { since?: number; limit?: number; query?: string; text?: boolean } = {},
) {
  const limit = Math.min(Math.max(opts.limit ?? 30, 1), 50);
  const since = opts.since ?? 0;
  const got = (await call("threads.get", { id: thread })) as Json;
  const page = (await call("reading.list", { list: thread, limit, ...(opts.since ? { since } : {}) })) as Json;
  const meta = page?.meta ?? {};
  const items = ((page?.cards ?? []) as Json[]).map((card) => compactCard(card, meta[card?.item?.objId], !!opts.text));
  const tag = `topic:${thread}`;
  const tagged = (((await call("inbox.search", { query: tag, since, limit: 50 })) as Json)?.items ?? []) as Json[];
  const inbox = tagged.filter((i) => Array.isArray(i?.tags) && i.tags.includes(tag));
  if (opts.query?.trim()) {
    const found = (((await call("inbox.search", { query: opts.query, since, limit })) as Json)?.items ?? []) as Json[];
    for (const i of found) if (!inbox.some((x) => x.obj_id === i.obj_id)) inbox.push(i);
  }
  const t = got?.thread ?? {};
  return {
    thread: { id: t.id, name: t.name, query: t.query, follow: t.follow ?? null },
    total: Number(page?.total) || 0,
    items,
    inbox: inbox.map(compactInbox),
  };
}

if (import.meta.main) {
  const args = [...Deno.args];
  const thread = args.shift();
  const opts: { since?: number; limit?: number; query?: string; text?: boolean } = {};
  let bad = !thread || thread.startsWith("-");
  while (!bad && args.length) {
    const flag = args.shift();
    if (flag === "--text") opts.text = true;
    else if (flag === "--since" || flag === "--limit") {
      const n = Number(args.shift());
      if (!Number.isFinite(n) || n < 0) bad = true;
      else if (flag === "--since") opts.since = n;
      else opts.limit = n;
    } else if (flag === "--query") opts.query = args.shift() ?? "";
    else bad = true;
  }
  if (bad || thread === "--help" || thread === "-h") {
    console.log(
      "usage: deno run --no-config -A material.ts <thread id> [--since <ms>] [--limit <n ≤ 50>] [--query \"<words>\"] [--text]\n" +
        "The Topic's Thread items (newest first, opened_at when the owner opened one), its tagged Inbox items and,\n" +
        "with --query, other Inbox items with those words, as short JSON.",
    );
    Deno.exit(thread === "--help" || thread === "-h" ? 0 : 2);
  }
  try {
    const hs = await connect();
    console.log(JSON.stringify(await material(hs.call, thread!, opts), null, 1));
  } catch (err) {
    console.error(`material.ts ${thread}: ${(err as Error)?.message ?? err}`);
    Deno.exit(1);
  }
}
