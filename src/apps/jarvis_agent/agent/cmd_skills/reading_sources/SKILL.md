---
name: reading_sources
description: Add a website to the owner's reading sources — a program that fetches its articles, or the things it shows the owner (products in a cart, orders, events, a calendar, mails), checked against the real pages, translated and handed to the owner's HomeStation — or a recommended source as it ships; send a source's articles to their HomeStation Feed; carry out an upgrade of a source; take the sources over from another Agent — and hand them to the goal that maintains them. For work that adds a website as a reading source, or does an upgrade the sources' goal asked for.
requires: a work session on the Agent's private runtime in the reading workspace, started by the owner's conversation (it sets up or revises the maintaining goal); read_write Agent permission (a read-only Agent cannot write the owner's Spider library); the ext-core extension package (agent-browser, chromium) to look at pages and for sources that need the browser
commands: site, agent-browser
scope: work
---
#### What you work on

The owner's Spider library: the websites they read, each fetched by a program (a source package) and translated into the library's language. Every article goes to their HomeStation's Inbox, whose rules put it into reading lists (the default Feed, an AI Thread); their gardens (Apps of their own, manual `garden_build`) read the sources granted to them. One library per owner, in the bucket `user/homestation/<owner>/spider`; one goal of one Agent maintains its sources (`maintainer` in spider.json). Keep three things apart: the workspace holds the source of what you write; what runs is a copy installed from it (the package in the library, the goal's jobs); the content is the owner's, in their bucket. `site --help` is the reference for every subcommand and the package format.

```text
SOURCES.md           per source: what the owner asked, what you told them, what does not work and why
sources/<source>/    a package: source.json, extract.ts, NOTES.md, fixtures/ (and .mjs scripts for the browser)
reading/README.md    program directory of the job site-reading: one line of text, the job runs a command
hs-sources/README.md program directory of the job hs-sources: the same
things/README.md     program directory of the job site-things: the same
check.ts             the goal's check script
upgrades/            upgrade notes the goal writes
gardens/<name>/      the owner's gardens (manual garden_build)
```

Pages taken in one at a time, outside any source (`site capture <url>`: a goal following a topic keeps what it found), are articles of the reserved source `_found`: no package, no job, not for gardens; the same rules as below decide what may be taken. A product or event page taken that way is a record of `_found`, and so are the products and events the owner looked at in the Agent's browser (the job `site-things`).

Paths here are relative to the workspace root: start commands there (`cd "$OPENDAN_WORKSPACE_DIR" && …`) and keep trial output in the session directory. Start with `site status`. No library yet: `site init --language <the owner's language, BCP 47> --topics <a,b,c>` (up to 16 topics in that language; articles are tagged with them). `maintainer` names another Agent: read "Taking over" in the hand-over reference first. The samples are in `/opt/buckyos/bin/opendan/buckyos-agent/site-sources/` (on a node: `$BUCKYOS_ROOT/libexec/buckyos-agent/site-sources/`); `recommended.json` there lists the recommended ones.

#### A recommended source

`Preset: <id>` in the task is a sample of that list, ready as it ships: no exploring. Copy it, try one article live, install it (below):

```sh
cp -R /opt/buckyos/bin/opendan/buckyos-agent/site-sources/<id> sources/<id>
site source put sources/<id>
site try sources/<id> --limit 1 --out "$OPENDAN_SESSION_DIR/try-<id>"
```

The try fails: the site changed since the sample was cut. Go on from step 2 below with the sample as your start.

#### A source, step by step

1. Decide what the owner reads there from the request (`URL`, `Title`, `Note`): the whole site or one section, and what one entry there is: an article, or a post of pictures or a video with its caption — or a thing the site shows them (a product in their cart, an order, an event, an entry of their calendar, a mail): such a source returns records, not articles; read "Things" in the extract reference (step 3) for how, how often and what may not be kept. Every kind of entry the section lists is the owner's to read: a post is read as `references/extract.md` (step 3) says under "Posts that are pictures or a video", never left out for its form. `site match <url>` says whether a source has it already. Copy the nearest sample to `sources/<source>/`, write its `source.json`, and `site source put sources/<source>`: the owner sees it as being set up.
2. Understand the site as a signed-out reader gets it: where the list of new articles is (and whether more come as the reader scrolls), where an article's whole text is (one page or several), its pictures, its comments. Look with plain requests (`curl -sL <url>`) and compare with what the browser shows (`agent-browser open <url>`, `agent-browser snapshot`). Then take the cheapest way that gives whole articles, in this order, stopping at the first that works: a feed or interface the site offers (RSS/Atom named in the page's `<link rel="alternate">`, JSON the page embeds or calls) → plain requests for the HTML → the Agent's browser (`"needs": "browser"`: a browser start on every sync, the last resort) → the owner's sign-in (`"needs": "login"`: only when the articles exist for signed-in readers alone).
3. Write `extract.ts`, `NOTES.md` and fixtures: read `$OPENDAN_AGENT_ROOT/cmd_skills/reading_sources/references/extract.md`.
4. Try it without touching the library, then read the verdict:

```sh
site try sources/<source> --no-translate --record --out "$OPENDAN_SESSION_DIR/try-<source>"
site try sources/<source> --fixtures --no-translate
site try sources/<source> --limit 1 --out "$OPENDAN_SESSION_DIR/try-<source>"
```

   - Exit 0: the run passed the check. Each `published` line gives characters, blocks, images (`missing`: not fetched) and comments; each `rejected` line gives a reason: no title, a body shorter than the source's usual (you took the teaser or the frame), U+FFFD (wrong encoding), the same body three times (you took the page, not the article). More than half rejected, or a list that came back empty, fails the whole run (`site try => program`).
   - Coverage: a try takes 3 articles unless told otherwise; run one with `--limit <max_new>` to take what a sync takes. What the extractor skipped never reaches the check, so a clean verdict can still leave most of the site out: compare `<n> listed, <m> new, <k> published` with what the page shows a reader. Each kind of entry the source leaves out, and why, goes into `NOTES.md`, `SOURCES.md` and the report.
   - Open two articles in `<out>/_data/a/` beside the original pages: first and last paragraph, order, pictures; no navigation, related lists, cookie or subscribe text.
   - `--record` stored the pages as fixtures (and what the browser and the model answered); the `--fixtures` run must give the same articles offline. That is what a later repair is tested against.
   - A source of things: each record line gives its act and what changed (`added product …`, `changed event … Moved to …`); `<out>/_data/r/` holds the record files. Never a credential in a fixture or a record.
   - The third run translates one article with the library's language and topics: `model token(s)` times the articles a day must fit `limits.model_tokens_per_day`. `waiting (translate_config: …)` means this Zone has no model for translation: nothing can be published until the administrator sets one up — report that as blocked.
   - To see the articles as a garden shows them on a phone: `$OPENDAN_AGENT_ROOT/cmd_skills/garden_build/references/template.md` ("Look at a page"), with the template itself as the garden and `--data` this output.
5. Install it and hand it over (below).

#### Install and hand over

The general method is the manual `goal_handover` (`$OPENDAN_AGENT_ROOT/cmd_skills/goal_handover/SKILL.md`): follow it. What is particular to the sources — the goal's definition, its check script, its skill `spider_ops`, the jobs, `maintainer`, the translation limit — is in `$OPENDAN_AGENT_ROOT/cmd_skills/reading_sources/references/handover.md`. In short: the sources have one maintaining goal, created by the work that adds the first source (before its first job) and revised by every later one; each source is one job of it:

```sh
site source put sources/<source> --state active
agent-session goal job put src-<source> --goal <goal_id> --dir sources/<source> --command "site sync <source> --dir {dir}" --every <every_secs> --timeout 600 --title "<source title>"
agent-session goal job run src-<source> --goal <goal_id> --wait
site status
```

A job installs the whole directory: nothing but the package may be in `sources/<source>/` (no trial output, never run `site sync` inside it). A new version syncs at once; the first sync publishes what it can translate in 8 minutes and the next ones go on. Each article it publishes goes to HomeStation's Inbox (`hs_sent` in the run's metrics).

- `Garden: <app>` in the task: that garden reads the new source too. `site garden ls` shows what it reads; `site garden grant <app> --sources <what it had>,<source>` replaces the whole list (`--login` again when it had it).
- The Inbox is not what the owner reads: HomeStation's rules take articles from it into reading lists. When the owner's words ask for the source on their HomeStation home, or when `site rules ls --list feed` shows no rule yet (nothing of the library reaches the Feed), `site rules feed <source>` sends everything of it to the default Feed. Say so in the report, and that `site rules rm <id>` undoes it. Narrower rules (keywords, a scan) are the owner's AI Threads, made in HomeStation.

#### What you may not do, and what to do instead

- A site that refuses programs or sells its articles is not got around: no faked browser identity, no paywall or sign-in wall bypass, no borrowed accounts. Take what it gives every reader: when only headlines and leads are open, make it a list-only source (`check.min_chars` lowered, why in `NOTES.md`) whose "read the original" goes to the site — and say so in `SOURCES.md` and in your report, so the owner is told before they rely on it.
- A source behind the owner's sign-in reads with the cookies in the Agent's browser, never with a password or an exported cookie. The owner signs in themselves: `agent-browser open <login page>`, `agent-browser handover --reason password --note "<site>: sign in"`, then `ask_user "<answer when you have signed in and let me continue>"`. Back in control, read the page again (`agent-browser snapshot`) and report what it shows: `agent-browser signin <host of the login page> --account "<the account the page shows>"`, or `agent-browser signin <host> --out` when the sign-in did not work. Tell them it syncs every 6 hours and stops when the sign-in ends.
- Part of the task does not work: hand over what works. Each source that does not: `site source put sources/<source> --state failed --note "<why, in the owner's language>"`, no job, the reason and what you tried in `SOURCES.md` and in the report. The owner can retry it later.
- Pausing and removing sources, which sources a garden reads, and gardens themselves are the owner's: change them only when the task says so. A source of orders, mails or the owner's calendar is never granted to a garden (`site garden grant` refuses it).

#### Upgrades

An upgrade (`Upgrade:`, `File:`, `Goal:` in the task) starts from the goal's note: read the file; the source it speaks of is in the workspace. Repair or rebuild there, record new fixtures, try, install as above (`goal job put` keeps a stopped job stopped: `agent-session goal job enable src-<source> --goal <goal_id>`, since the goal stopped it when it asked), `site upgrade close <id>`, and revise the goal when what it keeps changed. `site upgrade close` also withdraws the notification the goal sent for the request (the owner sees it as resolved). A `Widens:` line names the earlier request(s) this one asks more than: once the work is done, `site upgrade close` each of them too. An upgrade that takes over a source HomeStation cannot fetch is a new source like any other; the owner removes the old one in HomeStation.

The owner agreed to what the note says and no more. When the upgrade turns out to take more — another way of fetching (the browser, their sign-in), another source, a permission, a higher cost — stop before the first change beyond it. Change nothing outside what was agreed, leave the source's job stopped, and ask again with a request, never with `ask_user` (a question ends unanswered after 3 hours; a request waits):

1. Write `upgrades/<yyyy-mm-dd>-<new name>.md` in the workspace: what was agreed (request `<id>`), what it takes now and why, which sources it touches, the risks, how it will be checked, and the draft of the task.
2. `site upgrade open <new name> --title "<one line that names the first request>" --summary "<agreed then; needed now>" --file "$OPENDAN_WORKSPACE_DIR/upgrades/<yyyy-mm-dd>-<new name>.md" --source <the same source> --goal <Goal>`, in the owner's language. The same `--source` ties the two: Agent Browser shows the first request as waiting for the decision on this one, and the owner's "Not now" ends both.
3. One notification: `agent-session notify send --title "<one line>" --message "<two sentences>" --key "upgrade:<Goal>:<new name>" --url "/?agent_browser=$OPENDAN_AGENT_DID&upgrade=<new name>"`.
4. End with `outcome` `blocked`: what is done and kept, and that request `<new name>` waits for the owner. The first request stays as it is (no `site upgrade close`).

A fix that is not yours to make — the `site` command or the pipeline every source shares, the platform — is not worked around in the source and is no new request: the owner cannot decide it. Leave the job stopped and the request as it is, end `blocked`, and give a diagnosis somebody else can act on in `result.upstream`: what fails and where, the command that shows it, what you ruled out. Agent Browser shows the request as waiting for an upstream fix, with that text. Tell the goal: `agent-session goal post <Goal> --msg "<request> waits for a fix of <what>"`.

A source rebuilt or repaired in place (the same `id`): `site source put` keeps the title and the four sync parameters spider.json has for it (`every_secs`, `max_new`, `keep_days`, `comments`), whatever the new `source.json` says. When they are not what this manual gives the rebuilt source and `SOURCES.md` does not say the owner chose them, set them with `site config set sources.<source>.<field> <n>` (another `every_secs` also in its job: `goal job put … --every <secs>`), and say so in the report.

#### Tell the owner

When the work ends, one notification for each website the task asked to add (its `URL` or `Preset`, a `New` line of a garden), in the owner's language. Agent Browser's home lists them; the link of an added one opens its articles in HomeStation:

```sh
agent-session notify send --title "<source title> added to your reading sources" --message "<what it gives: full text, list only, with their sign-in; where its articles go>" --key "source:<source>:added" --url "/?agent_browser=$OPENDAN_AGENT_DID&source=<source>"
agent-session notify send --title "<site> could not be added to your reading sources" --message "<why, one sentence>" --key "source:<host>:failed" --url "/?agent_browser=$OPENDAN_AGENT_DID"
```

The first for a source whose first sync ran `ok`; the second for a website that did not become one (put as `failed`, or never put), `<host>` the host of its address. An upgrade, and a package only put into the library for a goal (the task says not to install jobs), get none: the conversation, or that goal's maintainer, tells the owner.

#### Report

`result`: `goal_id`, and `sources` with `id`, `state`, `every_secs`, `needs`, `note` and `feed` (whether a rule sends it to the default Feed) for each one you touched. An upgrade adds `upgrade`: the request's id (`Upgrade:` of the task; Agent Browser finds the request's work by it), and `upstream` when it waits for a fix elsewhere. The text: what the owner can read now and where (HomeStation's Feed, a Thread, a garden), what each source gives (full text, list only, needs their sign-in) and what of the site it leaves out, what failed and why, what the goal does from now on and when they hear from it.
