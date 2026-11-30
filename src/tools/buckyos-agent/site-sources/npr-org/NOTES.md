# npr-org — NPR News, the top stories

Read on 2026-11-29 from California, without a browser and without signing in.

## What this source is

NPR's "News" topic: the top national and world stories of npr.org, about 10 at a time. Every reader gets the full text; the site has no comments (`comments: 0`). An article is one story page, `https://www.npr.org/<yyyy>/<mm>/<dd>/<id>/<slug>`.

## How it is read

1. `https://feeds.npr.org/1001/rss.xml` (RSS 2.0, 10 entries, no `ETag` or `Last-Modified`, `max-age` about 4 minutes): every sync fetches it. `<content:encoded>` holds the first picture and the teaser, not the story. Entries not on `www.npr.org` are left out.
2. The story page (about 180 KB). The body is `#storytext`:
   - a picture is a `.bucketwrap.image` whose `<img alt>` is the caption; its `src` is the 1100 px WebP rendition;
   - `.credit-caption` (the caption again, the credit, a "hide caption" toggle), `.anti-fraud-message` (a notice at the end) and every other `.bucketwrap` (audio player, related story, embeds) are removed before `ctx.blocks`; the advertisement `<aside>`s are left out by `ctx.blocks` itself;
   - a `<p>` that is all `<strong>` is a subheading and becomes `h3`.

   Title, byline (`author`, one person or a list) and time come from the page's JSON-LD `NewsArticle`; the feed's title and time when it has none.

Requests for one new story: 1 page and its pictures (1–3 as a rule). A first sync of the 10 entries makes 11 page requests.

## What to check

- `site try . --fixtures --no-translate`: 3 stories, each with paragraphs and pictures with captions; the first has a subheading.
- The first block of a story with a lead picture is that picture.

## What goes wrong

- No `#storytext`: the page was rebuilt and the run fails as `program`. The JSON-LD `NewsArticle` still names the story; look for the paragraphs in the new markup.
- A story that is mostly audio (a radio piece with a few lines on the web) is shorter than the length check (200 characters) and is left out; that is intended. Transcripts are on pages of their own and are not read.
- New `.bucketwrap` kinds that carry text of the story (a pull quote, a list) are removed with the others; if stories read short, look at which kinds the page has.
- The feed says "For Personal Use Only": a personal reading site is that use. Opening a garden with this source to other people is a question for the owner, not something this package decides.

## Fixtures

`fixtures/` holds the feed cut to the three entries it publishes, and the three story pages reduced to the JSON-LD script and `#storytext`, without scripts, SVG, `<source>` elements, style and tracking attributes, and the classes the extractor does not read. The real pages are about 180 KB each.
