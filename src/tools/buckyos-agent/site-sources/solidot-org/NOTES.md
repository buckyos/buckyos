# solidot-org — Solidot (奇客), technology and science news in Chinese

Read on 2026-11-29 from California, without a browser and without signing in.

## What this source is

Solidot has been publishing short technology and science news in Chinese since 2008: some 15 stories a day, each one or two paragraphs written from an English source, with the source's address at the end. An article is one story, `https://www.solidot.org/story?sid=<n>`; its links are the addresses it was written from. The site has comments but few, so they are left out (`comments: 0`).

## How it is read

1. `https://www.solidot.org/index.rss` (RSS 2.0, the last 15 stories, no `ETag` or `Last-Modified`): every sync fetches it. `<description>` holds the story's text but not its source addresses.
2. The story page (about 17 KB): `.ct_tittle h2` (title), `.talk_time a[href^="/~"]` (the editor), `.p_mainnew` (the text). The text ends with the source addresses as bare text after `<!--more-->`; a block that is nothing but addresses becomes the article's links instead of a paragraph. The time is the feed's `<pubDate>` (`+0800`).

Requests for one new story: 1 page; stories rarely have pictures. `every_secs` is 3600: there is seldom more than one new story an hour.

`check.min_chars` is 100 in `source.json`: a story is 200–550 characters, and the default of 200 would reject the short ones.

## What to check

- `site try . --fixtures --no-translate`: 3 stories, each with its text and at least one link to where it came from.

## What goes wrong

- No `.p_mainnew`: the page was rebuilt and the run fails as `program`. The feed's `<description>` still has the text; look for it in the new markup first.
- Source addresses showing up as paragraphs: they are no longer alone in their block (text before them, or several on a line with other text). Adjust the address rule in `extract.ts`.
- The site is hosted in mainland China; from the US it answered in about a second.

## Fixtures

`fixtures/` holds the feed cut to the three stories it publishes, and the three story pages reduced to `.block_m.articles` (title, editor, text), without scripts, the share buttons and classes the extractor does not read. The real pages are about 17 KB each.
