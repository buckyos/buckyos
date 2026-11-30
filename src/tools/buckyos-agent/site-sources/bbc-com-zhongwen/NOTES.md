# bbc-com-zhongwen — BBC News 中文, the front page, simplified characters

Read on 2026-11-29 from California, without a browser and without signing in.

## What this source is

The BBC's Chinese service: world and China news, and many of the BBC's English stories translated. Every reader gets the full text; there are no comments (`comments: 0`). An article is `https://www.bbc.com/zhongwen/articles/<id>/simp`; the same article in traditional characters is `…/<id>/trad`. The originals are kept in simplified characters (`lang: zh-CN`): the site does not translate between two scripts of one language, so a reader of a `zh-CN` site gets them as they are.

The service is not reachable from mainland China. That does not matter to the owner's users (the US, Europe, Japan), but a node in mainland China would see `transient` network failures on every sync.

## How it is read

1. `https://feeds.bbci.co.uk/zhongwen/trad/rss.xml` (RSS 2.0, about 40 entries, no `ETag` or `Last-Modified`): every sync fetches it. The simplified edition's own feed, `…/zhongwen/simp/rss.xml`, answers `301` to this one; the articles are the same. Each `<link>` `…/articles/<id>/trad?at_medium=RSS&at_campaign=rss` becomes `…/articles/<id>/simp` without the tracking parameters. Other entries (`/zhongwen/live/…` live pages, `/zhongwen/resources/…` interactive pieces) are left out.
2. The article page (about 360 KB, server-rendered). The body is `<main role="main">`:
   - its `<h1>` is the headline and is taken out;
   - every `<section role="region">` is taken out: the byline block, the advertisement slot, "热读" (most read) in the middle of the story and the related links at the end;
   - a video (`figure[data-e2e="media-loader__container"]`) is taken out with its still picture: its player does not play here, and "read the original" leads to it;
   - a picture is a `<figure>`: its `<img alt>` becomes the caption (`[data-testid="caption-paragraph"]`) and its `src` the last, largest `srcSet` entry (800 px WebP); then the `<figcaption>` is removed, since it begins with a hidden "图像加注文字，" that `ctx.blocks` would otherwise take as the caption of a picture without one. The picture credit ("图像来源，…") is a `<p>` inside the figure, which `ctx.blocks` does not read. The page writes `srcSet` in React's spelling and the parser keeps that case, so `extract.ts` reads both spellings;
   - tables of figures some articles embed (election results, in traditional characters) stay as tables.

   Title, byline (`author.name`, else "BBC News 中文"), time and summary (`description`) come from the JSON-LD `@graph` node that has a `headline` (`ReportageNewsArticle`, `NewsArticle`, …).

Requests for one new article: 1 page and its pictures (5–8 in the fixtures). `max_new` is 10: a first sync makes 11 page requests, not 41.

## What to check

- `site try . --fixtures --no-translate`: 3 articles in simplified characters, each with paragraphs and pictures with captions, and no "热读" list, byline block or related links in the body.
- Articles translated from English end with a paragraph saying so ("本文原以英文撰写……"); it belongs to the article and stays.

## What goes wrong

- No `<main role="main">` with an `<h1>`: the page was rebuilt and the run fails as `program`.
- Most-read or related headlines showing up in the body: the page no longer marks them as `section[role="region"]`. Find their new container and remove it in `extract.ts`.
- The trad feed stopping, or the simp feed answering by itself again: change `FEED`; the article addresses do not change.
- Video-only pieces have little text and fail the length check (200 characters); that is intended.
- The BBC's feeds are for personal, non-commercial use: a personal reading site is that use. Opening a garden with this source to other people is a question for the owner, not something this package decides.

## Fixtures

`fixtures/` holds the feed cut to the three articles it publishes and one live page (to keep the filter tested), and the three article pages reduced to the JSON-LD scripts and `<main>`, without scripts, styles, SVG, classes, style and tracking attributes. The real pages are about 360 KB each.
