// The FeedObject of an article and the Markdown it wraps: Personal Site Protocol
// §3.4. The FeedObject is the CYFS standard object (cyfs-ndn `CYFS 标准对象` §18):
// websdk's `ndn.feedObjectFromJsonChecked` checks it as HomeStation does.

import { ndn } from "buckyos";
import { SiteError } from "./types.ts";
import type { Article, Block, FeedObject, RawBlock } from "./types.ts";

const MAX_OBJECT_BYTES = 65536;
const MAX_INLINE_TEXT = 8000;
const MAX_MEDIA_PARTS = 9;

type ArticleBody = Omit<Article, "object" | "object_id">;

// HomeStation counts Unicode scalar values, not UTF-16 units.
const chars = (text: string) => Array.from(text);
const oneLine = (text: string) => text.replace(/\s*\n\s*/g, " ").trim();

// ── Markdown ───────────────────────────────────────────────────────────────

// The text comes from a web page: nothing in it may act as Markdown or HTML.
function escapeText(text: string): string {
  return text
    .replace(/^[ \t]+/gm, "")
    .replace(/[\\`*_[\]<>&|~]/g, "\\$&")
    .replace(/^[#+=-]/gm, "\\$&")
    .replace(/^(\d+)([.)])(?=\s|$)/gm, "$1\\$2");
}

function blockMarkdown(block: Block): string | null {
  switch (block.type) {
    case "img":
      return block.object ? `![${escapeText(oneLine(block.alt.t))}](${block.object})` : null;
    case "table": {
      const width = Math.max(0, ...block.rows.map((row) => row.length));
      if (!width) return null;
      const line = (cells: string[]) =>
        `| ${Array.from({ length: width }, (_, i) => cells[i] ?? "").join(" | ")} |`;
      const lines = block.rows.map((row) => line(row.map((cell) => escapeText(oneLine(cell.t)))));
      lines.splice(1, 0, line(Array(width).fill("---")));
      return lines.join("\n");
    }
  }
  const text = block.text.t;
  if (!text.trim()) return null;
  switch (block.type) {
    case "h2":
      return `## ${escapeText(oneLine(text))}`;
    case "h3":
      return `### ${escapeText(oneLine(text))}`;
    case "quote":
      return escapeText(text).replace(/^/gm, "> ");
    case "li":
      return `- ${escapeText(text).replace(/\n/g, "\n  ")}`;
    case "code": {
      const fence = "`".repeat(
        Math.max(3, ...Array.from(text.matchAll(/`+/g), (run) => run[0].length + 1)),
      );
      return `${fence}\n${text}\n${fence}`;
    }
    default:
      return escapeText(text);
  }
}

/** Blocks as an extractor wrote them (an event's description) as Markdown; pictures are left out. */
export function rawBlocksMarkdown(blocks: RawBlock[]): string {
  let out = "";
  let previous: RawBlock["type"] | undefined;
  for (const raw of blocks) {
    if (raw.type === "img") continue;
    const block: Block = raw.type === "table"
      ? { type: "table", rows: raw.rows.map((row) => row.map((cell) => ({ o: cell, t: cell }))) }
      : { type: raw.type, text: { o: raw.text, t: raw.text } };
    const text = blockMarkdown(block);
    if (text === null) continue;
    out += `${out && !(previous === "li" && raw.type === "li") ? "\n" : ""}${text}\n`;
    previous = raw.type;
  }
  return out;
}

/** The translation of an article as the Markdown file its FeedObject wraps. */
export function articleMarkdown(article: ArticleBody): string {
  let out = `# ${escapeText(oneLine(article.title.t))}\n\n原文：${article.url}\n`;
  let previous: Block["type"] | undefined;
  for (const block of article.blocks) {
    const text = blockMarkdown(block);
    if (text === null) continue;
    out += `${previous === "li" && block.type === "li" ? "" : "\n"}${text}\n`;
    previous = block.type;
  }
  return out;
}

// ── FeedObject ─────────────────────────────────────────────────────────────

/** The message of a websdk `NdnError` without its kind. */
export const ndnMessage = (err: unknown) => (err as Error).message.replace(/^(InvalidData|DecodeError): /, "");

/** What is wrong with a FeedObject the Spider writes (CYFS 标准对象 §18); `null` when it is valid. */
export function feedObjectProblem(object: unknown): string | null {
  try {
    ndn.feedObjectFromJsonChecked(object);
    return null;
  } catch (err) {
    return ndnMessage(err);
  }
}

/** The ObjId of a valid FeedObject, `cyfeed:<hex>`; a SiteError `invalid` names what is wrong with another. */
export function checkedFeedObject(object: FeedObject): string {
  let id: string;
  try {
    id = String(ndn.feedObjectFromJsonChecked(object)[1]);
  } catch (err) {
    throw new SiteError("invalid", ndnMessage(err));
  }
  if (new TextEncoder().encode(JSON.stringify(object)).length > MAX_OBJECT_BYTES) {
    throw new SiteError("invalid", "object too large");
  }
  return id;
}

function withoutEmpty<T extends object>(value: T): T {
  return Object.fromEntries(
    Object.entries(value).filter(([, field]) =>
      field != null && field !== "" && !(Array.isArray(field) && !field.length)
    ),
  ) as T;
}

/**
 * The shell of an article whose Markdown is stored as `wraps`; `baseOn` is the one it corrects, `tags` go into the
 * shell after the article's own.
 */
export function buildFeedObject(
  article: ArticleBody,
  opts: { ownerDid: string; wraps: string; baseOn?: string; tags?: string[] },
): { object: FeedObject; object_id: string } {
  const media: NonNullable<FeedObject["content"]["media"]> = [];
  for (const block of article.blocks) {
    if (block.type !== "img" || !block.object) continue;
    if (media.some((part) => part.object === block.object)) continue;
    if (media.length === MAX_MEDIA_PARTS) break;
    media.push(withoutEmpty({ object: block.object, alt: block.alt.t }));
  }
  const title = article.title.t;
  let summary = article.summary.t;
  const room = MAX_INLINE_TEXT - chars(title).length;
  if (chars(summary).length > room) {
    summary = room > 0 ? `${chars(summary).slice(0, room - 1).join("")}…` : "";
  }
  const object: FeedObject = {
    kind: "post",
    publisher: opts.ownerDid,
    iat: Math.floor(article.fetched_at / 1000),
    content: withoutEmpty({ type: "article", title, summary, cover: media[0]?.object, media }),
    wraps: opts.wraps,
    ...withoutEmpty({ tags: [...new Set([...article.tags, ...opts.tags ?? []])], link: article.url }),
    source: withoutEmpty({
      kind: "web" as const,
      original_url: article.url,
      original_author: article.byline,
      captured_at_ms: article.fetched_at,
      section: "listing" as const,
    }),
    act: opts.baseOn ? "changed" : "added",
    ...withoutEmpty({ base_on: opts.baseOn }),
  };
  return { object, object_id: checkedFeedObject(object) };
}
