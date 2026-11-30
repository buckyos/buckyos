// Solidot (奇客), short technology and science news in Chinese. How it is read and what breaks: NOTES.md.

declare class SiteError extends Error {
  constructor(kind: "auth" | "transient" | "program", message: string);
}

const FEED = "https://www.solidot.org/index.rss";
const STORY = /^https:\/\/www\.solidot\.org\/story\?sid=\d+$/;
const ADDRESS = /^https?:\/\/\S+$/;

// deno-lint-ignore no-explicit-any
type Json = any;

// deno-lint-ignore no-explicit-any
export default async function extract(ctx: any) {
  const feed = await ctx.fetch(FEED);
  if (feed.status !== 200) throw new SiteError("program", `${FEED}: HTTP ${feed.status}`);
  const entries = ctx.feed(feed.text).filter((entry: Json) => STORY.test(entry.url));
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
    const story = doc.querySelector(".p_mainnew");
    if (!story) throw new SiteError("program", `${entry.url}: no .p_mainnew in the page`);

    // The story ends with the addresses it was written from, as bare text: those become its links.
    const blocks = [];
    const links = [];
    const found = ctx.blocks(story, entry.url);
    for (const block of found.blocks) {
      const lines = typeof block.text === "string" ? block.text.split("\n").map((line: string) => line.trim()) : [];
      if (lines.length && lines.every((line: string) => ADDRESS.test(line))) {
        links.push(...lines.map((url: string) => ({ url, text: url })));
      } else {
        blocks.push(block);
      }
    }
    links.push(...found.links);

    items.push({
      url: entry.url,
      title: doc.querySelector(".ct_tittle h2")?.textContent.trim() || entry.title,
      lang: "zh-CN",
      published_at: entry.published_at,
      byline: doc.querySelector('.talk_time a[href^="/~"]')?.textContent.trim() ?? "",
      blocks,
      links: links.slice(0, 20),
    });
  }
  return { list, items, state: null };
}
