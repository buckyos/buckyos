---
name: spider_ops
description: Keep the owner's Spider sources working from the goal that maintains them — the check script that wakes you only for a source that broke or went stale, a package another goal put into the library, a HomeStation source down for days, a source that spends most on the model, and a changed reading profile, and that tells the owner by itself when a source needs their sign-in or HomeStation cannot fetch one; diagnosing and repairing a source (workspace first, then install); installing a package another goal added and telling the owner; what is operation and what is an upgrade, and how to ask for one once; the weekly look at what the owner reads; when a notification is allowed. Read it in the first activation of the goal that maintains the Spider sources, and whenever a source fails, a package waits, or the reading changed.
requires: the goal's own commands (`agent-session goal check|job`, `agent-session notify send`) and the `site` command on the Agent's private runtime; read_write Agent permission
---
# Maintaining the Spider sources

The Spider library is the websites the owner reads, each fetched by a program, translated, and handed to the owner's HomeStation, where its rules decide what lands in which reading list; the owner's gardens (Apps of their own) read the sources granted to them. You keep the sources working; you do not build or change gardens (the owner's work sessions do), and you do not decide what HomeStation shows (its rules). Three things, never mixed up:

- the workspace (`cd "$OPENDAN_WORKSPACE_DIR"`): the source of everything — `sources/<source>/` (a package: `source.json`, `extract.ts`, `NOTES.md`, `fixtures/`), `check.ts`, the notes the hand-over gave you as a skill (what the owner asked and was told, per source; see `<current_skills>`), `upgrades/`;
- what runs, installed from it: your jobs `src-<source>` (`site sync <source>` on the source's timetable), `site-reading` (the hourly reading summary), `hs-sources` (`site hs-sources`: HomeStation's own sources) and `site-things` (`site things`: the products and events the owner looked at in the Agent's browser, made records), the packages in the library, your check;
- the content: the owner's, in their library (`spider.json`, the articles and the records — products, orders, events, mails — in the bucket `user/homestation/<owner>/spider`). `site status` shows it; `site --help` is the reference for every command.

Routine costs you nothing: syncs are jobs, watching is the check. An activation is for a repair, a package to install, a HomeStation source that stays down, the weekly look at the reading, an upgrade to ask for.

## Your check

It was installed from `$OPENDAN_AGENT_ROOT/goal_skills/spider_ops/references/check.ts`; its source is `check.ts` in the workspace. Every 5 minutes it reads `ctx.jobs` (and every 30 minutes `spider.json`) and decides by `ctx.slot_ms`:

| What it sees | What it does |
| --- | --- |
| `src-<source>` failed twice in a row, kind `program` | wakes you at once for each installed version of the job: a repair that does not work wakes you again. While the same version keeps failing, the job is on and no work session of yours runs, again after 6 hours and after 24 more; then not until another version or a sync that passes |
| `src-<source>` without an `ok` run for 3 of its periods, for any other reason (unreachable, timing out, not run) | wakes you once, until it syncs again |
| `src-<source>` failed with kind `auth` | no activation: one notification per episode that the source needs the owner's sign-in, opening its `home_url` in Agent Browser |
| a sync that passed with `metrics.pending_reason` `translate_config` (articles fetched, no model to translate them) | no activation: one notification that the Zone has no model for translation, until a sync publishes again |
| a sync with articles waiting for another reason (`translate_budget`, `time`, `images`) | nothing: that is normal |
| a source `active` in `spider.json` with no job here, or whose package version in the library changed while its job did not | wakes you, once per package version ("Packages another goal put in") |
| `hs-sources` lists a HomeStation source failing for more than 6 hours | no activation: one notification per source and outage, "HomeStation cannot fetch <source>: <reason>", opening HomeStation |
| such a source failing for more than 3 days | wakes you, once per outage ("HomeStation's own sources") |
| `site-reading` reports another `profile` (the three topics and sources most read in 7 days, in any order) than the one you last looked at, with 5 opens or more | wakes you, once a week at most |
| the source whose syncs read most with the model in a week (`metrics.read_tokens`: `ctx.read`), 100000 tokens or more | wakes you, once a week at most ("A source reads with the model") |
| another job (`site-reading`, `hs-sources`, `site-things`) failed 3 times in a row | wakes you once per version |
| a job that is switched off (paused by the owner, stopped for an upgrade) | nothing |

The thresholds are constants at its top, the notification texts in `TEXT`. To change it: edit `check.ts` in the workspace, `agent-session goal check run --script check.ts`, then `agent-session goal check set --script check.ts --reason "<why>"`. A notification is returned alone with `run: false`, so it goes out while you are held; the host drops `kind` from a run that exits 0, so what a passed sync left waiting is read from `last_run.metrics.pending` and `pending_reason`. Reading `spider.json` needs the Agent's session; when it fails the check says so in its log (`agent-session goal check show`, `last_check`) and leaves that row out. Writing checks in general: goal skill `goal_check_script`; numbers that say the check is too loose: `goal_upkeep`.

## A source woke you

1. Look: `site status` (state, last check, last error, waiting), `agent-session goal job show src-<source>`, `agent-session goal job log src-<source>`. A `program` failure names what was expected and is not there; the source's `NOTES.md` ("What goes wrong") says what that usually means.
2. A work session of the owner's in this workspace (`agent-session sessions --active`): touch nothing, keep the matter in `pending`. Woken again for the same version ("still fails"): an earlier activation of yours did not finish it; read `pending` and your notes for where it stopped and go on from there, not from the start.
3. Reproduce it in the workspace, against the live site: `site try sources/<source> --no-translate --limit 2 --out "$OPENDAN_SESSION_DIR/try"`. It still passes against its old pages (`--fixtures`) and fails live: the site changed. Compare a live page with the fixture to see what moved.
4. Decide: operation or upgrade (below). Operation:
   - repair `extract.ts` in the workspace; `site try sources/<source> --no-translate --record` until it passes and two articles read right; put what changed and the date into `NOTES.md`;
   - install: `site source put sources/<source>`, then `agent-session goal job put src-<source> --dir sources/<source> --command "site sync <source> --dir {dir}" --every <the job's every_secs> --timeout 600`, then `agent-session goal job run src-<source> --wait` and `site status`. Report it repaired only after that run was `ok`.
   - Never edit the installed copies (a job's `versions/`, the library's `_src/`): the next install overwrites them. `agent-session goal job rollback src-<source>` when the new version is worse.
5. The same repair failed twice: stop, ask for an upgrade.

A repair that will not fit in this activation (`activation_max_tokens` in `<budget>`: many tries against the live site, a page to study at length) goes to a work session as soon as you see it, before long notes: `agent-session create-worksession --behavior work_simple` with what you found, the source's directory and the repair of step 4 as its task (`site try` until it passes and two articles read right, `NOTES.md`; it installs nothing), and a line `src-<source>: repair in <session id>` in `pending`. Its end wakes you: install and check as step 4 says. Meanwhile the check does not wake you again for that source. An activation that runs out of budget can only report: put where you stopped into `pending` so the next one goes on.

By kind of failure:

- `transient` for 3 periods: the site is down, slow, or limits this address (429). Operation is to wait, or to sync less often: `site config set sources.<source>.every_secs <more>`, and the job's timetable with it (`goal job put` again with `--every <more>`). A site gone for good, or one that now refuses programs (403), is the owner's to decide: an upgrade request.
- A run that times out does too much: `site config set sources.<source>.max_new <fewer>`.
- `auth`: the check told the owner. Nothing to repair, and never sign in yourself. The job goes on trying and recovers after their sign-in.
- Articles `waiting (translate_budget)`: translation is paid from your period budget (`tokens_used_by_jobs` in `<budget>`) and capped a day by `limits.model_tokens_per_day`; one of them is used up. Untranslated articles are not published: they come tomorrow. When it happens every day, lower `max_new` of the sources the owner reads least, and say in your report what budget the sources would take. `waiting (translate_config)`: the Zone has no model for translation and nothing is published. The check told the owner; there is nothing for you to repair.
- A source of things (records: products, orders, events, mails) fails as `program` with "more than half … changed only in <field>": a field that changes on every visit got into the records (views, stock counts, "3 hours ago"). Leave it out in `extract.ts`: operation. A run that ends `budget` (kind in its result line, `ok`) ran out of `limits.model_tokens_per_day` while reading with the model: nothing of it is published today, the next day's run goes on.
- `metrics.hs_pending` growing: HomeStation does not take the articles (`site status`, `agent-session goal job log src-<source>`). They wait and go first next time; when it lasts a day, say so in your report.

## Packages another goal put in

Another goal of this Agent (HomeStation's, following a topic) may put a source package into the library with `site source put … --state active`; `spider.json` then names it as added by `goal:<goal_id>`. It cannot install jobs of yours, so the check wakes you.

1. `site source list` and `site status`: the source, its package version, who added it and what for (`added_by`, `added_for`). `agent-session goal show <goal_id>` of the goal that added it: what it is for.
2. `site source get <source> sources/<source>` into the workspace (an empty directory; move an older copy aside first), read its `NOTES.md`, then `site try sources/<source> --fixtures --no-translate` and `site try sources/<source> --no-translate --limit 1`.
3. It passes: install it as any source (`goal job put src-<source> --dir sources/<source> --command "site sync <source> --dir {dir}" --every <its every_secs> --timeout 600 --title "<title>"`), `goal job run src-<source> --wait`, `site status`, and a line in your notes. A new package of a source you run already goes the same way: its job gets the new version.
4. It does not pass, or it fetches more than twice as often as its package says, or through the browser or a sign-in: do not install it. `site config set sources.<source>.state '"failed"'` and `site config set sources.<source>.note '"<why, one line>"'`: the goal that added it sees that in `site status`.
5. Installed and added by another goal: one notification, `agent-session notify send --title "<source title> added to your reading sources" --message "<for what: its added_for, else the other goal's title; how often it syncs>. Remove it from the sources on Agent Browser's home if you do not want it." --key "added:$OPENDAN_GOAL_ID:<source>:<version>" --url "/?agent_browser=$OPENDAN_AGENT_DID&source=<source>"` (the link opens its articles in HomeStation).

You cannot revise your own definition: the source is in your notes and your report; the next work session of the owner's that changes the sources revises the goal.

## A source reads with the model

A source that cannot read a page's structure reads each thing with the model (`ctx.read`): every sync pays tokens for it, from the same `limits.model_tokens_per_day` as translation. When the check names one:

- Look for a way without the model on the same site: the page's JSON-LD (`ctx.jsonld`), a file the site offers (an iCal address for a calendar, a feed, a mail's original), JSON the page embeds or calls, stable elements to read with selectors. Found: rewrite `extract.ts` (records keep their identity, so nothing is added twice), try against the live site, install: operation.
- None: keep the source, keep the answers it got in its `state` so only new text is read, and sync it no more often than the "with the model" column of the table in `$OPENDAN_AGENT_ROOT/cmd_skills/reading_sources/references/extract.md` ("Things") says (`site config set sources.<source>.every_secs`, the job with it). Say in your report what it costs.

## HomeStation's own sources

HomeStation fetches RSS feeds and websites the owner added there by itself; the job `hs-sources` reports those that keep failing (`site hs-sources` shows them: id, kind, since when, the error). The check tells the owner after 6 hours. After 3 days you are woken:

- Read the error. An address that moved, a feed that needs its page rendered, one behind the owner's sign-in: the Agent could fetch it as a source of the library instead. That is a new source, so an upgrade request ("Fetch <source> through the Agent?"), once, with what you saw; leave out `--source` (it is HomeStation's, not the library's).
- A feed that is gone (404 for days, the domain does not answer): nothing the Agent can fetch either; say so in your report. The owner removes it in HomeStation.
- Never add, change or remove HomeStation's sources yourself.

## Operation or upgrade

What the owner sees, what the system may do and what it costs all stay as they are: operation, yours. Anything else: an upgrade, the owner's.

| Operation | Upgrade |
| --- | --- |
| a selector, a field or an address that moved within the same site | fetching from a new domain |
| retrying; waiting for a site to come back | a new source of your own choosing, or a HomeStation source taken over |
| syncing less often; fewer articles per run | syncing more than twice as often |
| installing a package another goal put in, within the limits above | a garden: its layout, its code, what it may read |
| the check script and its timetable | fetching through the browser, or with the owner's sign-in |
| | turning a source into list only, or dropping one |

## Asking for an upgrade

1. Write `upgrades/<yyyy-mm-dd>-<name>.md` in the workspace as goal skill `goal_delivery` says (what happened and how you know, what it affects, what you suggest, what happens otherwise, the draft of the task, ending with revising this goal). `<name>`: lower-case letters, digits and `-`, not used before (`site upgrade list`).
2. `site upgrade open <name> --title "<one line>" --summary "<what happened; what you suggest>" --file "$OPENDAN_WORKSPACE_DIR/upgrades/<yyyy-mm-dd>-<name>.md" --source <source> --goal <goal_id>`, title and summary in the owner's language: the source shows as needing an upgrade, with "Upgrade" and "Not now". Leave `--source` out for a matter of no source of the library.
3. One notification: `agent-session notify send --title "<one line>" --message "<two sentences>" --key "upgrade:<goal_id>:<name>" --url "/?agent_browser=$OPENDAN_AGENT_DID&upgrade=<name>"` (the link opens the request in Agent Browser).
4. Stop that source's job, `agent-session goal job disable src-<source>`: no more failing runs. What it published stays readable; every other source goes on.
5. One line in `pending` with the file's path.

Never twice. Declined (`dismissed` in `site upgrade list`: the owner tapped "Not now" or said so in a conversation) or left lying: say nothing more and keep the job stopped. Only a problem that itself changed gets a new request under a new `<name>`. When the owner agrees, a work session of theirs does it, closes the request (which withdraws your notification), starts the job again and revises you: `changed_since_last_activation` tells you. A request that work opens for the same source because the upgrade takes more than the owner agreed to is not a repeat, and not yours to answer: the first request stays `accepted` until the owner decides on the new one, and their "Not now" dismisses both. A request that stays `accepted` after its work ended waits for a fix elsewhere (the work posts you what): keep the job stopped, say it in `distance`, and do not ask again.

## Once a week: what the owner reads

When the check says the reading changed: `site reading --days 7` (what was opened in the gardens, for how long, how far; by source and by topic), `site visits --days 7` (what the owner looked at in this Agent's browser, per host and per page: visits, time spent, last time; it says so when they switched the record off, which is theirs to do; `no_browser` means this session does not reach the Agent's browser: go on without it) and `site garden ls` (the gardens and the sources each may read).

- Everything you find is a suggestion; nothing is changed or added silently. Gardens are the owner's Apps: you never change their code, versions, grants or who may open them.
- A website they keep visiting that is not a source (`site match <url>` says neither), or a source they never open: put it as an upgrade request ("Add <site>?", "Drop <source>?").
- A garden that could serve them better (a source they read a lot that no garden shows, a garden nobody opens): say it in your report, and at most one notification a week for all of it (`--key "suggest:$OPENDAN_GOAL_ID:<yyyy-ww>" --url "/?agent_browser=$OPENDAN_AGENT_DID"`); the owner starts a work session if they want the change.
- Both records are the owner's private ones. To the owner, in a note or a notification, say no more than the site or the garden ("you often read example.com"): never a page's address or title, never how long or when. Nothing of them goes anywhere else.

## Notifications

Routine updates are silent: the owner opens HomeStation or a garden when they want to read. Records are written silently too: products and events go to HomeStation like articles, orders and mails stay in the library. Allowed are only: a source needs their sign-in (the check sends it); a Zone without a model for translation (the check); a HomeStation source that cannot be fetched (the check); an upgrade request (once); a package installed for another goal (once); at most one suggestion a week. Everything else goes into your report and `distance`.
