// BBC News 中文, the front page, in simplified characters. How it is read and what breaks: NOTES.md.

declare class SiteError extends Error {
  constructor(kind: "auth" | "transient" | "program", message: string);
}

// The simplified edition's feed (/zhongwen/simp/rss.xml) answers with a redirect to this one. Both editions
// carry the same articles; an article is at /zhongwen/articles/<id>/simp and /trad.
const FEED = "https://feeds.bbci.co.uk/zhongwen/trad/rss.xml";
const ARTICLE = /^https:\/\/www\.bbc\.com\/zhongwen\/articles\/([a-z0-9]+)\/(?:trad|simp)(?:[?#]|$)/;
const simplified = (id: string) => `https://www.bbc.com/zhongwen/articles/${id}/simp`;

// deno-lint-ignore no-explicit-any
type Json = any;

// The article node of the page's JSON-LD (`@graph`): ReportageNewsArticle, NewsArticle, AnalysisNewsArticle …
// deno-lint-ignore no-explicit-any
function articleData(doc: any): Json | null {
  for (const script of doc.querySelectorAll('script[type="application/ld+json"]')) {
    try {
      const data = JSON.parse(script.textContent ?? "");
      const found = (data?.["@graph"] ?? [data]).find((node: Json) => node?.headline);
      if (found) return found;
    } catch {
      // another script's JSON
    }
  }
  return null;
}

// deno-lint-ignore no-explicit-any
export default async function extract(ctx: any) {
  const feed = await ctx.fetch(FEED);
  if (feed.status !== 200) throw new SiteError("program", `${FEED}: HTTP ${feed.status}`);
  // Live pages and interactive pieces (/zhongwen/live/…, /zhongwen/resources/…) are not articles.
  const entries = ctx.feed(feed.text).flatMap((entry: Json) => {
    const id = ARTICLE.exec(entry.url)?.[1];
    return id ? [{ ...entry, url: simplified(id) }] : [];
  });
  const list = entries.map((entry: Json) => ({ url: entry.url, title: entry.title, published_at: entry.published_at }));

  const items = [];
  for (const entry of entries) {
    if (items.length >= ctx.limit) break;
    if (ctx.known(entry.url)) continue;
    const page = await ctx.fetch(entry.url);
    if (page.status !== 200) throw new SiteError("program", `${entry.url}: HTTP ${page.status}`);
    const doc = ctx.html(page.text);
    const main = doc.querySelector('main[role="main"]');
    if (!main?.querySelector("h1")) {
      throw new SiteError("program", `${entry.url}: no <main role="main"> with an <h1> in the page`);
    }

    // The headline is the title; the regions are the byline, advertisements, "most read" and related links.
    const headline = main.querySelector("h1").textContent.trim();
    main.querySelector("h1").remove();
    for (const region of main.querySelectorAll('section[role="region"]')) region.remove();
    // A video's player cannot play here: its figure goes, still picture and all.
    for (const video of main.querySelectorAll('figure[data-e2e="media-loader__container"]')) video.remove();
    // A picture: its caption, not its description, and the largest rendition it lists. The figcaption goes
    // after it has been read: it starts with a hidden "图像加注文字，" that would become the text otherwise.
    for (const figure of main.querySelectorAll("figure")) {
      const image = figure.querySelector("img");
      if (!image) continue;
      const caption = figure.querySelector('[data-testid="caption-paragraph"]')?.textContent.trim();
      if (caption) image.setAttribute("alt", caption);
      figure.querySelector("figcaption")?.remove();
      // React writes the attribute as srcSet, and the parser keeps its case.
      const largest = (image.getAttribute("srcSet") ?? image.getAttribute("srcset") ?? "").split(",").at(-1)?.trim()
        .split(/\s+/)[0];
      if (largest) image.setAttribute("src", largest);
    }
    const { blocks, links } = ctx.blocks(main, entry.url);

    const article = articleData(doc);
    const published = Date.parse(article?.datePublished ?? "");
    items.push({
      url: entry.url,
      title: article?.headline || headline,
      lang: "zh-CN",
      published_at: Number.isFinite(published) ? published : entry.published_at,
      byline: article?.author?.name || "BBC News 中文",
      summary: article?.description ?? "",
      blocks,
      links: links.slice(0, 20),
    });
  }
  return { list, items, state: null };
}
