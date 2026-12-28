// NPR News, the top stories of npr.org. How it is read and what breaks: NOTES.md.

declare class SiteError extends Error {
  constructor(kind: "auth" | "transient" | "program", message: string);
}

const FEED = "https://feeds.npr.org/1001/rss.xml";
const HOST = "www.npr.org";
// What #storytext holds besides the story: picture captions (the <img> alt has the caption), a notice, and
// the other kinds of bucket (audio player, related story, embeds).
const FURNITURE = ".credit-caption, .anti-fraud-message, .bucketwrap:not(.image)";

// deno-lint-ignore no-explicit-any
type Json = any;

// The NewsArticle of the page's JSON-LD.
// deno-lint-ignore no-explicit-any
function newsArticle(doc: any): Json | null {
  for (const script of doc.querySelectorAll('script[type="application/ld+json"]')) {
    try {
      const data = JSON.parse(script.textContent ?? "");
      if (data?.["@type"] === "NewsArticle") return data;
    } catch {
      // another script's JSON
    }
  }
  return null;
}

const authors = (author: Json): string =>
  (Array.isArray(author) ? author : [author]).map((one) => one?.name).filter(Boolean).join(", ");

// deno-lint-ignore no-explicit-any
export default async function extract(ctx: any) {
  const feed = await ctx.fetch(FEED);
  if (feed.status !== 200) throw new SiteError("program", `${FEED}: HTTP ${feed.status}`);
  const entries = ctx.feed(feed.text).filter((entry: Json) => new URL(entry.url).host === HOST);
  const list = entries.map((entry: Json) => ({
    url: entry.url,
    title: entry.title,
    published_at: entry.published_at,
    summary: entry.summary,
  }));

  const items = [];
  for (const entry of entries) {
    if (items.length >= ctx.limit) break;
    if (ctx.known(entry.url)) continue;
    const page = await ctx.fetch(entry.url);
    if (page.status !== 200) throw new SiteError("program", `${entry.url}: HTTP ${page.status}`);
    const doc = ctx.html(page.text);
    const story = doc.querySelector("#storytext");
    if (!story) throw new SiteError("program", `${entry.url}: no #storytext in the page`);
    for (const node of story.querySelectorAll(FURNITURE)) node.remove();
    // A subheading is a paragraph that is all bold.
    for (const paragraph of story.querySelectorAll("p")) {
      const bold = paragraph.querySelector("strong");
      const text = paragraph.textContent.trim();
      if (!bold || !text || bold.textContent.trim() !== text) continue;
      const heading = doc.createElement("h3");
      heading.textContent = text;
      paragraph.replaceWith(heading);
    }
    const { blocks, links } = ctx.blocks(story, entry.url);

    const article = newsArticle(doc);
    const published = Date.parse(article?.datePublished ?? "");
    items.push({
      url: entry.url,
      title: article?.headline || entry.title,
      lang: "en",
      published_at: Number.isFinite(published) ? published : entry.published_at,
      byline: authors(article?.author) || "NPR",
      summary: entry.summary ?? "",
      blocks,
      links: links.slice(0, 20),
    });
  }
  return { list, items, state: null };
}
