# Writing a source package

A package is the directory `sources/<source>/`: `source.json` (what the source is), `extract.ts` (how its articles, or the things it shows, are fetched), `NOTES.md` (for whoever repairs it), `fixtures/` (real pages to test against). Everything after fetching — checking, pictures, translation, publishing, handing to HomeStation, clean-up — is the `site` command's and the same for all sources. `site --help` has every field and the whole `ctx`.

Start from the nearest sample in `/opt/buckyos/bin/opendan/buckyos-agent/site-sources/` (on a node `$BUCKYOS_ROOT/libexec/buckyos-agent/site-sources/`), and read its `NOTES.md` as the model for yours:

| Sample | Shows |
| --- | --- |
| `news-yahoo-co-jp` | a feed, then article pages that embed their data as JSON; articles over several pages; comments on a page of their own |
| `news-ycombinator-com` | a forum: a feed, the discussion page for the comments, the linked page's text through `ctx.blocks`; skipping what is not text and remembering it in `state` |
| `news-web-nhk` | a site that gives every reader the lead only: a list-only source with `check.min_chars` lowered |
| `npr-org` | a feed with teasers only, then the story page: removing the page's own furniture (captions, players, notices) before `ctx.blocks`; title, byline and time from the page's JSON-LD |
| `bbc-com-zhongwen` | a section of a large site (`match` with a `path`); feed links rewritten to the edition read, without tracking parameters; pictures from the largest `srcSet` entry |
| `solidot-org` | short stories in Chinese: `check.min_chars` lowered for them, source addresses at the end of the text turned into the article's links |
| `shop-example` | things behind the owner's sign-in: the cart (products, from JSON-LD or the DOM), the orders (status, address, payment, shipments, the invoice as a file); `sections` for the cart |
| `www-eventbrite-com` | the public events of an organizer: its listing, each event's JSON-LD, the description as `body_blocks` |
| `calendar-google-com` | the owner's calendar from its private iCal address, found once in the browser and kept in `state` only |
| `calendar-google-com-week` | the same calendar from its week pages, each event read by the model (`ctx.read`), answers kept in `state` |
| `mail-google-com` | mails from their originals ("Show original"): files stored, remote pictures never fetched |

#### source.json: what to decide

- `id`: the host with dots as dashes (`news.example.com` → `news-example-com`), plus a word for one section of a site. It names the job (`src-<id>`), the feed and the directory: never change it later.
- `match`: the addresses that belong to this source — exact lower-case hosts (the apex and `www.` are different hosts) and an optional `path` pattern with `*`. Agent Browser marks a tab at a matching address as that source, and its + then opens the source's articles instead of adding the website again.
- `lang` (BCP 47 of the originals), `kind` (`news` 30 minutes, `blog` 6 hours, `forum` 1 hour between syncs), `needs` (`http`; `browser`; `login`, 6 hours). Choose `kind` by how fast the list renews, not by what the site calls itself: a list that is new again within the hour is `news`, within a few hours `forum`, a few entries a day `blog`.
- `every_secs`, `max_new` (20), `keep_days` (30), `comments` (10): leave them out for the defaults. `comments: 0` when the site has none or the owner does not want them. Never sync more often than the kind's default unless the owner asked.
- `max_new` is how many new articles one sync takes. Never lower it to keep a source small or a trial short: the owner reads what the site lists, and `limits.model_tokens_per_day` already bounds what it costs. Lower it only as far as a measured sync needs to fit its job (below), with the measurement in `NOTES.md`.
- `check`: only when the defaults reject what is right for this source, with the reason in `NOTES.md`.

#### extract.ts

```ts
// Example News, the front page. How it is read and what breaks: NOTES.md.

declare class SiteError extends Error {
  constructor(kind: "auth" | "transient" | "program", message: string);
}

const FEED = "https://news.example.com/feed.xml";

// deno-lint-ignore no-explicit-any
export default async function extract(ctx: any) {
  const feed = await ctx.fetch(FEED, { conditional: true });
  if (feed.notModified) return { list: [], items: [], state: ctx.state };
  if (feed.status !== 200) throw new SiteError("program", `${FEED}: HTTP ${feed.status}`);

  const entries = ctx.feed(feed.text);
  // deno-lint-ignore no-explicit-any
  const list = entries.map((entry: any) => ({ url: entry.url, title: entry.title, published_at: entry.published_at }));
  const items = [];
  for (const entry of entries) {
    if (items.length >= ctx.limit) break;
    if (ctx.known(entry.url)) continue;
    const page = await ctx.fetch(entry.url);
    if (page.status !== 200) throw new SiteError("program", `${entry.url}: HTTP ${page.status}`);
    const doc = ctx.html(page.text);
    const body = doc.querySelector("article .article-body");
    if (!body) throw new SiteError("program", `${entry.url}: no "article .article-body" in the page`);
    const { blocks, links } = ctx.blocks(body, page.url);
    items.push({
      url: entry.url,
      title: doc.querySelector("article h1")?.textContent.trim() || entry.title,
      published_at: entry.published_at,
      byline: doc.querySelector('meta[name="author"]')?.getAttribute("content") ?? "",
      summary: entry.summary,
      blocks,
      links: links.slice(0, 20),
    });
  }
  return { list, items, state: null };
}
```

- `list` is every entry the source lists now, the ones the site has included; `items` are the new ones only (`!ctx.known(url)`), at most `ctx.limit`. An article's `url` is its key: the address the owner would open, stable, without tracking parameters. Open one in a new tab: it must show the post. When the site shows a post only with a parameter that changes from visit to visit, keep the stable address and say in `NOTES.md` and the report that the link opens from the site's own list only.
- Nothing new: `{ list: [], items: [], state: ctx.state }`, and only after a conditional request answered "not modified". An empty list otherwise fails the run, on purpose.
- Fetch only with `ctx.fetch` (one request a second per host, 30 seconds, one user agent; fixtures and recording go through it). Parse only with `ctx.html`, `ctx.xml`, `ctx.feed`, `ctx.blocks`. Import nothing but files of the package.
- `ctx.blocks(element, baseUrl)` turns an article's element into paragraphs, headings, quotes, list items, code, images and tables and collects its links; navigation, forms, hidden elements, video and audio are left out. Give it the narrowest element that holds the whole article. When the page embeds its data, build the blocks from it yourself: `{ type: "p", text }`, `{ type: "img", url, alt }`.
- Text is text, never markup. Pictures by absolute address, the largest the page gives every reader. Comments are `{ author, at, text }`: the first `ctx.source.comments` in the site's own order.
- Say how it failed: `throw new SiteError("program", "<address>: <what was expected and is not there>")` names the selector or field, so a repair knows where to look. Network errors, 429 and 5xx are `transient` already. `auth` only when the owner signing in would fix it: 401 or 403 on a source without sign-in is `program` — the site began to refuse programs, which is not worked around.
- `state` (at most 64 KiB) comes back as `ctx.state`: what was skipped for good, a cursor. Conditional requests keep their ETag by themselves.
- An article over several pages or comments on another page mean more requests: write the number per article into `NOTES.md`. A sync publishes until 8 minutes after it started (its job is stopped at 600 seconds), and what it fetched and could not publish by then waits for the next sync: fetching that takes most of that time leaves little to publish. `site try` prints the run's time: when fetching `max_new` articles takes more than a few minutes, lower it to what does.

#### Posts that are pictures or a video

On many sites an entry is a post, a picture set or a video with a caption, not an article. Each is an article all the same: leaving them out can leave out most of the site. Its article is what a reader gets without playing anything:

- `title`: the post's own title; without one, the caption's first line, cut at a sentence end (about 100 characters at most).
- `blocks`: the caption or description, whole, as `p` blocks; the cover and every picture of a set as `img` blocks, the largest each; text the site itself shows with a video (a description, chapters, a transcript it publishes) as `p`. Never the video or audio file or its stream, and no transcript of your own.
- `url`: the post's page, where the owner plays the video. `byline`: the author.
- The check counts text only: set `check.min_chars` to what a short caption has and `check.median_ratio` low, the reason in `NOTES.md`. A post with no text at all has nothing to read: leave it out and count it.

#### A source that needs the browser

`ctx.browser(url | null, "<script>.mjs", args?)` runs a script of the package in a background tab of the Agent's browser: a tab of its own that disturbs neither the owner nor a session at work. Runs go one at a time; each call is one run of at most 60 seconds, and a sync makes as many calls as it needs. The script's default export gets `{ page, request, save, url, args }` and returns JSON. Keep the script dumb and every selector in `extract.ts`, passed in `args`: then a changed page fails there as `program`, by name, and not as a timeout of the browser.

Pages their own script draws (`"needs": "browser"`). Wait for the element you read, never for `networkidle`: a page that plays video or keeps a connection open may never go idle, and that wait ends the run as `program`.

```js
// render.mjs: the tab is at the page already; wait for what extract.ts reads, hand back the page.
export default async ({ page, args }) => {
  await page.locator(args.ready).first().waitFor({ timeout: 15000 }).catch(() => {});
  return { url: page.url(), html: await page.content() };
};
```

```ts
const page = await ctx.browser(url, "render.mjs", { ready: "article" });
const doc = ctx.html(page.html);
if (!doc.querySelector("article")) throw new SiteError("program", `${url}: no "article" in the page`);
```

A list its script draws often shows a first screen only and grows as the reader scrolls; a long one may drop entries scrolled past. Scroll until it holds enough entries or stops growing, and keep each entry as it passes:

```js
// list.mjs: the tab is at the list; hand back the markup of every entry (args.entry) seen while scrolling.
export default async ({ page, args }) => {
  const entries = page.locator(args.entry);
  await entries.first().waitFor({ timeout: 15000 }).catch(() => {});
  const seen = new Set();
  for (let round = 0; round <= args.scrolls; round++) {
    const before = seen.size;
    for (const html of await entries.evaluateAll((all) => all.map((e) => e.outerHTML))) seen.add(html);
    if (seen.size >= args.want || (round > 0 && seen.size === before)) break;
    await entries.last().evaluate((e) => e.scrollIntoView({ block: "start" })).catch(() => {});
    await page.waitForTimeout(1500);
  }
  return { url: page.url(), entries: [...seen] };
};
```

```ts
const got = await ctx.browser(home, "list.mjs", { entry: ".post-card", want: ctx.limit * 3, scrolls: 10 });
const cards = [...ctx.html(got.entries.join("\n")).querySelectorAll(".post-card")];
if (!cards.length) throw new SiteError("program", `${home}: no ".post-card" in the list`);
```

Then each new article in a call of its own (`render.mjs` above), never all of them in the list's call: one run that visits many pages runs out of its 60 seconds, and cutting `max_new` to make it fit cuts the source.

Pages for signed-in readers (`"needs": "login"`): the browser's cookies, nothing rendered.

```js
// fetch.mjs: a page that sends the reader to sign in ends the run as "auth".
export default async ({ request, args }) => {
  const response = await request.get(args.url, { maxRedirects: 0 });
  const status = response.status();
  if (status === 401 || status === 403 || (status >= 300 && status < 400)) {
    throw Object.assign(new Error(`${args.url} asks to sign in (HTTP ${status})`), { code: 'auth' });
  }
  return { status, url: response.url(), html: await response.text() };
};
```

```ts
const got = await ctx.browser(null, "fetch.mjs", { url });
if (got.status !== 200) throw new SiteError("program", `${url}: HTTP ${got.status}`);
const doc = ctx.html(got.html);
```

- A site that answers a signed-out reader with 200 and a sign-in form: recognise the form in `extract.ts` and `throw new SiteError("auth", …)`.
- On `auth` the source shows "sign-in needed" with a link to `home_url`, the goal's check tells the owner once, and the job goes on trying and recovers by itself after the sign-in. So `home_url` must lead a signed-out reader to the sign-in page.
- A script uses the one tab it was given; several addresses in one call are fetched with `request`, within its 60 seconds.
- `site try --record` on such a source uses this runtime's browser (`agent-browser status` must not say unavailable) and keeps what each call returned in `fixtures/browser/`; `--fixtures` answers the same calls (same script, address and `args`) from there, so keep `args` free of today's date or anything else that changes from run to run.
- A file the site gives only to the signed-in reader (an invoice, a receipt) comes back through the script: fetch it with `request`, return its bytes as base64 (`Buffer.from(await response.body()).toString("base64")`); a page to keep whole as MHTML (`const cdp = await page.context().newCDPSession(page); (await cdp.send("Page.captureSnapshot", { format: "mhtml" })).data`). All of one call stays under 8 MiB.

#### Things: products, orders, events, mails

Some sources are not read as articles: a shop's cart and orders, an organizer's events, the owner's calendar or mailbox. Each thing seen is a record — a product, order, event or email, the CYFS standard objects `cyprod`, `cyorder`, `cyevent`, `cymail` — and the library writes what happened to it: `added`, `changed` (a price cut, a new date, delivered), `removed` (out of the cart, gone from the calendar). `extract.ts` returns them in `records` beside `list` and `items` (which stay empty for such a source); `site --help` gives every field.

```ts
const got = await ctx.browser(null, "fetch.mjs", { url: CART });
const doc = ctx.html(got.html);
const records = [];
for (const link of doc.querySelectorAll(".cart a.product")) {
  const url = new URL(link.getAttribute("href"), CART).href;
  const [product] = ctx.jsonld(ctx.html((await ctx.fetch(url)).text), url);
  if (!product) throw new SiteError("program", `${url}: no Product in the page's JSON-LD`);
  records.push({ ...product, section: "cart" });
}
return { list: [], items: [], records, sections: [{ section: "cart", complete: true }] };
```

- Where the data comes from, cheapest first: the page's JSON-LD (`ctx.jsonld(doc, url)`: products and events, money in minor units), a file the site offers (`ctx.ics(text)` for a calendar, `ctx.mail(raw)` for a mail's original), the page's own elements (build `data` yourself, the noun's fields as `site --help` lists them), and last the model (`ctx.read("event", element)`: one thing per call, it costs tokens every sync — keep its answers in `state` keyed by the text you gave it and ask again only for text you have not seen).
- `section` is where it was seen: `page`, `search`, `cart`, `wishlist`, `orders`, `calendar`, `listing`, `inbox`, `sent`. Only what you return in `sections` as listed completely this time can make a thing `removed`; return a section only when you read all of it. A calendar gives its `window` (`{ from, to }`, `YYYY-MM-DD`): only events starting in it are judged. `gone: true` when the site says a thing is gone (404, delisted, deleted).
- Leave out of `data` what changes on every visit (views, "12 left", a time shown as "3 hours ago"): when more than half the things change in one same field, the run fails as `program` naming that field.
- Pictures go in `images` as addresses, a long description as `body_blocks` (blocks as for an article), a mail's original as `raw`, an order's invoices and receipts as `documents` (`{ kind, url }` fetched by the library, or `{ kind, content_base64, mime }` from a browser script). The library stores them and puts their file ids into the noun. A mail's HTML is kept as it came; its remote pictures are never fetched.
- No credential goes into a record or a fixture: a calendar's private iCal address, a token in a link, stay in `state` only (the samples' `NOTES.md` show how). Orders, mails and the owner's calendar cannot be granted to a garden; products and events go to HomeStation like articles, orders and mails stay in the library.
- How often (`every_secs`; `kind` alone does not fit such sources). A source that calls `ctx.read` uses the right-hand column:

| What it follows | Without the model | With the model |
| --- | --- | --- |
| a cart, a wishlist | every day | every 3 days |
| products the owner asked to watch | every day | every 3 days |
| the owner's calendar | iCal every 30 minutes; calendar pages every 2 hours | every 6 hours |
| public events followed (until 7 days after each ends) | every day | every 3 days |
| orders not yet delivered, cancelled, returned or refunded (last 90 days) | every day | every 3 days |
| mail (new ones only) | every 15 minutes | every hour |

- Products and events the owner merely looked at in the Agent's browser are not a source: the job `site-things` (hand-over reference) takes them in.
- `site try` prints each record's act; `<out>/_data/r/<type>/` holds the record files. Test changes with pages you edit by hand in `fixtures/variants/` (a lower price, a cancelled event, a cart with one thing less): put one in place of the original, `site try --fixtures`, and the act must be the one you meant.

#### NOTES.md

Whoever repairs this later has not seen the site. Give them, as the samples do:

- what the source is: which section, what one article is here, full text or list only or behind the owner's sign-in, and the day you read it;
- what it leaves out of what the list shows: each kind of entry it skips (advertisements, posts without text), why, and about how many of a usual list;
- how it is read: every request (or browser call) in order, the fields and selectors taken, the requests one new article costs, the time a sync took;
- what to check: the `site try` command and what it must show;
- what goes wrong: each failure you met or expect, what it means, and whether it is a repair, an upgrade or nothing to do;
- what the owner was told: list only, sign-in, comments left out;
- the fixtures: what they are and how they were cut.

#### Fixtures

`site try <dir> --record` writes every page it fetched to `fixtures/` and their addresses to `fixtures/index.json`, what each `ctx.browser` call returned to `fixtures/browser/` and what `ctx.read` answered to `fixtures/read/`; strip from those answers anything private before the package is put into the library. Keep the feed and three articles of different shape (short, long, with pictures or a table), and cut large pages down to the part the extractor reads: a package holds at most 200 files and 20 MiB and is copied into its job. After cutting, `site try <dir> --fixtures --no-translate` must still publish the same articles.
