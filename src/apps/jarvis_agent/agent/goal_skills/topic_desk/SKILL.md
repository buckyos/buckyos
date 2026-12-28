---
name: topic_desk
description: Duty `topics` of the HomeStation goal — follow up the Topics the owner handed to this Agent (an AI Thread whose `follow` is set) as pictorials on AI Workspace canvases — a new canvas per issue at its time, or one canvas kept up to date with the news — gathering material from what HomeStation holds, sources synced now or added for the Topic, and a few one-off web searches captured into the Inbox; choosing and summing it up for this owner; writing it with `buckyos aiws` from the `paper` templates; recording it on the desk; telling the owner once; and skipping an issue that has nothing worth reading. Read it whole when a reason names `topics`.
requires: the goal's own commands (`agent-session goal job|show`, `agent-session notify send`), `buckyos aiws`, the `site` command, `agent_tool xllm`, `agent-browser` and `deno` on the Agent's private runtime; read_write Agent permission
---
# Following a Topic

A Topic is an AI Thread of the owner's HomeStation (one sentence, its rules, its reading list `th-<id>`) that they handed to this Agent: its `follow` is set. Following it means making its paper: AI Workspace canvases that the owner, the friends they share it with and you keep together.

- `follow.mode`: `issue` — a new canvas per issue, at the times of `follow.schedule` (`cron` on the wall clock of `timezone`); old issues stay as they were, with the material and the notes of their day. `living` — one canvas for the Topic; every update adds a dated section and rewrites the "latest" part at its top.
- `follow.template` (`morning`, `season`) and `follow.kind` (`reading`, `work`, `private`): the template of the `paper` package and the kind of paper workspace. `follow.prefs`: what the owner added in their words. `follow.paper` `{workspace_id, folder}` and `follow.last` `{at, key, canvas_id, url, title}`: what you wrote back; `follow.since`: when following began.
- The owner changes or stops following in HomeStation; you see it at the next look. A Topic whose `follow` is gone is not written again (its papers stay).

You are woken for one Topic at a time. The job `topic-scan` looks at every Topic each 15 minutes without a model, and your check turns its result into a reason:

| reason | what to do |
| --- | --- |
| `topics: <thread> issue <key> (<template>) is due since <time>: <n> new, <n> unread …` | make issue `<key>`, or skip it (below) |
| `topics: <thread> living: <n> new since … (key <key>)` / `living: first update (key <key>) …` | update the canvas with update `<key>`, or skip it |
| `topics: <thread> notes: <n> new note(s) on its paper …` | read the comments people wrote ("Notes") |
| `…; the activation woken for it did not finish it (try 2)` | the same issue or update again: finish what is missing, never twice what is done |
| `… (missed, not made up for: <keys>)` | issues whose time passed while nothing could be done: never made up for; say so in your report |
| `topics: job topic-scan v<n> failed …` | `agent-session goal job log topic-scan`; as for the scan job in goal skill inbox_scan |

The job's whole look at a Topic is its line in `agent-session goal job show topic-scan --runs 1` (`runs[0].metrics.topics[]`): `thread`, `mode`, `template`, `paper`, `last_at`, `keys` (issues and updates done or skipped), `new`, `unread`, `items`, `notes`, `due` / `next` (`{key, at}`), `key`, `error`. Its source is `$OPENDAN_AGENT_ROOT/goal_jobs/topic_scan/` (`topics.ts` says what each number counts); the check's thresholds are at the top of your check (`agent-session goal check show`).

## The desk and the tools

```sh
T=<thread id>                                    # from the reason; the Topic's folder on its paper has this id too
WS=<follow.paper.workspace_id>                   # once there is a paper
DESKS="$OPENDAN_AGENT_ROOT/state/goals/$OPENDAN_GOAL_ID/jobs/topic-scan/data/topics"
DESK="$DESKS/$T"; mkdir -p "$DESK/issues"
TS="$OPENDAN_AGENT_ROOT/goal_jobs/topic_scan"
HS="deno run --no-config -A $TS/hs.ts"           # a HomeStation method as this Agent for the owner: $HS <method> '<params JSON>'
MAT="deno run --no-config -A $TS/material.ts"    # $MAT $T [--since <ms>] [--limit n] [--query "<words>"] [--text]
get() { deno eval -q "const v = JSON.parse(await new Response(Deno.stdin.readable).text()); console.log(v.data$1)"; }
                                                 # buckyos aiws … | get .workspace_id
```

Every shell command starts afresh: put the lines you need of these at its top. The desk is the job's working directory, so the job reads what you record there; it survives restarts and new versions of the job (never remove the job `topic-scan`: its `data/` is the desk). Per Topic:

- `TOPIC.md` — yours to keep short: the Topic's sentence, `prefs`, what the owner said about it since (in notes, in a message to this goal), the paper (`workspace_id`, folder id, the rule you added), sources tried, what searches worked.
- `issues/<key>.md` — the working draft of an issue or update (step 3).
- `log.jsonl` — one line per issue or update made or skipped, and per look at the notes alone; the job reads `key`, `at` and `mode`:

```json
{"key":"20261130-0700","at":1796051400000,"mode":"issue","canvas":"<root_id>","url":"<url>","objects":["cyfeed:…"],"searches":1,"captured":["cyfeed:…"],"sources_added":[],"notes_seen":2}
{"key":"20261201-0700","at":1796137500000,"mode":"issue","skipped":"<why, one sentence>","searches":2}
{"at":1796090000000,"mode":"notes","notes_seen":1,"answer":"next issue"}
```

`at` is now in ms (`date +%s%3N`). A line with the key of the reason means it is done: never append a key twice. `$DESKS/sources.jsonl` (all Topics): one line per source you added, `{"at":…,"source":"<id>","for":"<thread>"}`.

`material.ts` prints the Topic's Thread items (newest first; `opened_at` when the owner opened one; `pictures` with their width when known), the Inbox items tagged `topic:<thread>` and, with `--query`, other Inbox items with those words. Use it instead of `$HS reading.list`, whose cards are long. `$TS/search.mjs` and `$TS/page.mjs` are the browser scripts of step 2. `buckyos` prints `{ok, data, …}`: `get` takes a field of `data`. `$HS` answers any method the Agent may call: `threads.get`, `threads.set_follow`, `reading.list`, `inbox.search`, `rules.list|test|put`.

## One update, in order

### 1. Where it stands

Read `TOPIC.md`, `tail -n 5 "$DESK/log.jsonl"`, the Topic's metrics line and `$MAT $T --since <last_at, or follow.since>` (it starts with the Thread: its sentence and `follow`). A first look at a Topic (no `TOPIC.md`): write `TOPIC.md`, and give the Thread a rule that takes in what you capture for it, unless one of its rules (`$HS rules.list '{"list":"'$T'"}'`) already has `"tags_any":["topic:<thread>"]` — the owner's rules are other rules and stay as they are: `$HS rules.put '{"rule":{"list":"'$T'","when":{"tags_any":["topic:'$T'"]}}}'` (note the rule's id it answers in `TOPIC.md`).

Decide:

- **Issue.** Go on when there are new items the owner has not opened, or a search may find two worth reading. When after step 2 fewer than `ENOUGH` items are worth this issue: skip it. Step 2 includes its searches: never skip an issue for want of material without having searched (unless both ways of searching are blocked, as below), and when a comment asks a question, search for its answer first; what you find for it is material too.
- **Living.** Go on only for real news: a development, a result, a decision. New reports of what the canvas already says are no update: skip.
- **Skipping** (both): no canvas, no notification; one line `{"key":"<key>","at":…,"mode":…,"skipped":"<why>"}` in `log.jsonl`, and the same sentence in your report.

### 2. Material, cheapest first; stop when there is enough

1. **What HomeStation holds.** The Thread's items from `$MAT`: those not opened first; ones already read only to explain what led to the news. They are what the owner's sources published: use them as they are, naming their source; they need no checking on the web, and a search is only for what they lack. `$MAT $T --query "<two or three words of the Topic>"` finds Inbox items no rule took yet. A source's full text: open its `url` only when the summary is not enough to write about it.
2. **Sources.** `site config get maintainer` names the goal that keeps the owner's sources.
   - A source whose items this Topic gets (`site status`: its last sync) has not synced for more than half of the time between issues, and that goal is of this Agent (`maintainer.agent` is `$OPENDAN_AGENT_DID`): `agent-session goal job run src-<source> --goal <maintainer.goal_id> --wait 300`, then `$MAT` again. Another Agent's: wait for its own sync.
   - A website that keeps writing about the Topic and would be worth following for good (a beat reporter, a club's own news) may become a source, `SOURCES_PER_WEEK` at most for all Topics (`$DESKS/sources.jsonl`). Never one the owner removed: one you added that `site source list` no longer has was removed (also a message to this goal says so); mark it in `sources.jsonl` with `"removed":true` and never add it again. Never a site that needs a sign-in or the browser.
     - With a maintainer goal of this Agent: make the package in a work session — `agent-session create-worksession --title "<site> source" --objective "Make a reading source package for <home URL> as the manual reading_sources describes (copy a sample, write extract.ts, site try with fixtures and live), and put it into the library with: site source put <dir> --state active --for \"<Thread name>\" --goal $OPENDAN_GOAL_ID. Do not install jobs." --msg "<why this site, two pages of it you read>" --behavior work_simple --cmd-skill reading_sources --report final`. Its maintainer goal installs it, syncs it and tells the owner; you only add the line to `sources.jsonl` when the work reports it put.
     - Without one: one notification instead, `agent-session notify send --title "Add <site> to your reading?" --message "<why, for <Thread name>; the link opens it in Agent Browser, where + adds it as a reading source>" --url "/?agent_browser=$OPENDAN_AGENT_DID&url=<its home URL, URL-encoded>" --key "suggest-source:$T:<site host>"`.
3. **A one-off search**, `MAX_SEARCHES` at most per update, `MAX_CAPTURES` pages captured at most:
   - First the model's own search: `agent_tool xllm --web-search "Find reports from the last <days> days on <the Topic, in its language>, <what you miss>. List at most 5 pages, one per line: URL, title, date, why it matters."` Exit 1 with `web search unavailable` (or `no_candidate_model`): the model cannot search; do not try it again in this update.
   - Then the browser: `agent-browser run "$TS/search.mjs" --arg url="https://html.duckduckgo.com/html/?q=<words, URL-encoded>"` answers the result links (`results: [{url, title}]`); `https://www.bing.com/search?q=…` when the first gives nothing. No results and a `text` that asks for a captcha or says "unusual traffic": that engine is blocked for this update; never solve a captcha, never hand over for one, try the other engine once, then stop searching. Each results page is a search.
   - Open only public pages; nothing behind a paywall or a sign-in (as the reading_sources manual says).
   - Capture each page you will use, only addresses a search answered or an item named, never one you made up: `site capture "<url>" --tags "topic:$T"`. It reads the page, translates it into the library's language and hands it to the Inbox (your rule then puts it into the Thread); its answer names `detail.object_id`. It fails with `program` (no article text): get the page with the browser (`agent-browser run "$TS/page.mjs" --arg url="<url>" > page.json`) and `site capture "<url>" --file page.json --tags "topic:$T"`. `auth`: behind a sign-in or a paywall, leave it. `transient`: once more later in this update, else leave it. No library yet (`site init` asked for): `site init --language <the owner's language>` once.

When both ways of searching fail, the issue is made of what HomeStation holds, or skipped; say in the log (`"search_blocked":"xllm: <error>; browser: <engine> captcha"`) and in your report which way failed and why. That alone is no reason to tell the owner.

### 3. Choose and sum up

For this owner, not for everybody:

- What they read: items of the Thread they opened, earlier comments on the paper (`buckyos aiws notes "$T" --workspace "$WS" --since <two issues ago>`), `prefs`, what `TOPIC.md` says. A kind of item they never open or said they do not want gets less room, or none; one they asked for gets more.
- Answer the questions people asked in comments: with this issue's material, or "no news on that yet".
- Leave out material from sources the owner reads signed in, those `site source list` marks `needs: login` (a paper may be shared); any other item of the Thread may go on it.
- Never repeat what an earlier issue (living: the canvas) already said; a later development of it says what is new.

Write `issues/<key>.md` (in the owner's language): the lead (two or three sentences), then per section its title and items — for each: `object_id`, title, the two or three sentences you will put on the paper, why it was chosen, the original `url`, the picture you use — and the analysis. Only what you will put on the canvas, and why.

### 4. Put it on the paper

Everything goes through `buckyos aiws`. The `paper` package, its templates, the ids of their Blocks and what each Block takes are in `$OPENDAN_AGENT_ROOT/goal_skills/topic_desk/references/paper.md` — read it before your first issue, and whenever a template or a Block is not what you expect.

- **The package** (`paper.buckyos.bns.did`): before the first issue of an activation, compare the library with the file the commands ship and install it when they differ, as references/paper.md shows; it goes into the owner's library (they see the templates in AI Workspace too). No file there: stop and report it.
- **Workspace and folder** (the first issue of a Topic): `buckyos aiws ws-ensure paper-<kind> --title "<reading / work / private paper, in the owner's language>"` gives `workspace_id`, the same one for every Topic of that kind (the templates' `meta.workspace`). `buckyos aiws new /surfaces --folder --title "<Thread name>" --id "$T" --workspace "$WS"` makes the Topic's folder (its id is the thread id). Write both back: `$HS threads.set_follow '{"id":"'$T'","patch":{"paper":{"workspace_id":"'$WS'","folder":"'$T'"}}}'`.
- **An issue** goes into a folder per month: `buckyos aiws new "$T" --folder --title <yyyy-mm> --id "$T-<yyyymm>" --workspace "$WS"`, then `buckyos aiws template create "paper.buckyos.bns.did#<template>" --workspace "$WS" --parent "$T-<yyyymm>" --seed "$T-<key>" --title "<the issue's title>" --param "topic=…,date=…,edition=…"`. The seed makes it idempotent: the same issue again answers `created: false` with the same `root_id` and `ids`, and you go on filling it. Keep `root_id`, `ids` and `url`.
- **A living canvas** is made once: `template create "paper.buckyos.bns.did#season" --workspace "$WS" --parent "$T" --seed "$T" --title "<Thread name>"`; every update runs the same command first (it answers the same `ids`), then adds its Blocks right below `latest` with ids made from the update's key (`--id "$T-<key>-<n>"`), so that a retry writes nothing twice, and rewrites `latest` and `hd` in place.
- **Filling** (references/paper.md has the commands): `ids.<role>` is a template Block (for `--after` and `rm`), `ids["<role>-d"]` its rich text (`text replace "$(id <role>-d)" <role> --file <md>`); one Markdown block per Block, each written to a file with a quoted heredoc. Give a story's data its headline (`rename`; `add --title` does it for what you add): comments and menus show it. Remove the template's Blocks you do not use, `add` more after the last story of their section. Pictures: only ones `material.ts` gives with `width` 400 or more (the library also holds 36×36 and 96×96 icons and avatars); one without a known width is left out. A picture already in the Zone is referenced (`--asset`), never downloaded again. At the end `buckyos aiws cat "$CANVAS"` shows no placeholder left.
- **Few rounds**: write the commands of one issue into one shell script and run it once (the example below); read its output, then repair what failed.
- **One Topic at a time**: a Topic's commands, titles, Block and data names name nothing of another Topic — whoever a Topic is shared with reads the workspace's history.

Changing what is on the canvas — yours, the owner's, a friend's — is allowed. Prefer rewriting a Block (`text replace`) to deleting it: a comment on a passage of it follows the rewritten text. Deleting a Block (`buckyos aiws rm`) deletes its data too, and its comments are left "target deleted" with their words alone: take in what they say (answer it, keep what they ask for) before. Say in your report what you changed that someone else wrote.

`REVISION_CONFLICT`: someone edits it now. Read it again and change it again; three times in vain: leave it for the next update, keep one line in `pending`, never overwrite.

**Shared Topics**: share a Topic's folder only when the owner asks (`buckyos aiws acl-edit set @<group> "$T" --allow read,comment --workspace "$WS"`, with the group and its members as the aiworkspace_template_dev manual's `references/sharing.md` shows). The entry on the folder also covers the content folders of the canvases in it at that moment (its answer lists them as `linked`), not those of a canvas made later: after every new issue, when `buckyos aiws acl show "$T" --workspace "$WS"` lists entries on the folder, `acl-edit set` each of them again, the same subject and capabilities (it changes nothing that is there, and `linked` then names the new issue's content folder).

### 5. Record and tell

1. `$HS threads.set_follow '{"id":"'$T'","patch":{"last":{"at":<now ms>,"key":"<key>","canvas_id":"<root_id>","url":"<url>","title":"<title>"}}}'`. `homestation.threads.notFollowed`: the owner stopped following meanwhile; record the line, tell nobody, and do no more for this Topic.
2. Append the line to `log.jsonl`.
3. Tell the owner:
   - an issue: one notification, `agent-session notify send --title "<Thread name>: <the issue's title>" --message "<two sentences: what is in it; the answer to a question someone asked>" --url "/?agent_browser=$OPENDAN_AGENT_DID&thread=$T" --key "paper:$T:<key>"`;
   - a living update: only for news that matters to them, and once a day at most: the same with `--key "paper:$T:<yyyymmdd>"`; otherwise nothing (they see it on the canvas).
   The key makes a retry the same notification. The link opens Agent Browser, which lists it among its notifications and opens the Topic's latest canvas.

## Notes

For a `notes:` reason, run `buckyos aiws notes "$T" --workspace "$WS" --since "$LAST_MS"` using the timestamp in milliseconds from the last entry of `log.jsonl`. Check comments on Blocks and selected passages, sticky notes and their text replies. Open a picture-only note through its authorized `image_ref`. A like, checklist change or ballot alone carries no request. Look for questions, preferences and corrections.

- What changes what you choose (prefs, a kind of item, a source): into `TOPIC.md`. "Not this kind": narrow the rule you added, or for the owner's own rule ask them (`$HS rules.test` before any `rules.put`, as goal skill inbox_scan says).
- A question: answered in the next issue; on a living canvas, in an update now when you have the answer.
- A correction of something you wrote: rewrite that Block now.
- Then one line `{"at":…,"mode":"notes","notes_seen":<n>,"answer":"<now | next issue | nothing to do>"}` in `log.jsonl`.

## Constants

| name | value |
| --- | --- |
| `ENOUGH` (items an issue needs) | 2 |
| `MAX_SEARCHES` per update | 3 |
| `MAX_CAPTURES` per update | 3 |
| `SOURCES_PER_WEEK` (all Topics) | 1 |
| notifications | one per issue; living: one a day at most |

The check decides when you are woken (issue window 2 hours, living 3 new or 1 after 24 hours, notes once a day per Topic). What an issue costs is in `agent-session goal stats` (`tokens_per_activation`); `goal_upkeep` says what to do when the period's budget runs short (fewer searches first).

## An issue, as commands

```sh
T=th-1a2b3c4d5e6f7a8b; K=20261130-0700
DESKS="$OPENDAN_AGENT_ROOT/state/goals/$OPENDAN_GOAL_ID/jobs/topic-scan/data/topics"; DESK="$DESKS/$T"; mkdir -p "$DESK/issues"
TS="$OPENDAN_AGENT_ROOT/goal_jobs/topic_scan"; HS="deno run --no-config -A $TS/hs.ts"; MAT="deno run --no-config -A $TS/material.ts"
grep -q "\"key\":\"$K\"" "$DESK/log.jsonl" 2>/dev/null && echo "issue $K is done"
cat "$DESK/TOPIC.md"; tail -n 3 "$DESK/log.jsonl"; agent-session goal job show topic-scan --runs 1
$MAT $T --since 1796051400000                     # last_at of the Topic's metrics line
agent_tool xllm --web-search "…"                  # only when the Thread has too little
site capture "https://news.example.com/a" --tags "topic:$T"
# write $DESK/issues/$K.md and one Markdown file per Block (lead.md, s1-title.md, s1-i1.md, …), then the paper in one script
cat > "$OPENDAN_SESSION_DIR/issue-$K.sh" <<'SH'
set -e
get() { deno eval -q "const v = JSON.parse(await new Response(Deno.stdin.readable).text()); console.log(v.data$1)"; }
PKG=paper.buckyos.bns.did                         # installed as references/paper.md shows
WS=$(buckyos aiws ws-ensure paper-reading --title "阅读画报" | get .workspace_id)
buckyos aiws new /surfaces --folder --title "大谷翔平" --id "$T" --workspace "$WS" > /dev/null
buckyos aiws new "$T" --folder --title 2026-11 --id "$T-202611" --workspace "$WS" > /dev/null
MADE="made-$K.json"
buckyos aiws template create "$PKG#morning" --workspace "$WS" --parent "$T-202611" --seed "$T-$K" \
  --title "大谷翔平早报 · 11月30日" --param "topic=大谷翔平,date=11月30日,edition=早报" > "$MADE"
CANVAS=$(get .root_id < "$MADE"); id() { get ".ids[\"$1\"]" < "$MADE"; }
for r in hd lead s1-title s1-i1 s1-i2 s2-title s2-i1 s2-i2 analysis; do
  buckyos aiws text replace "$(id $r-d)" $r --file $r.md --workspace "$WS" > /dev/null
done
buckyos aiws rename "$(id s1-i1-d)" "大谷翔平获颁银棒奖" --workspace "$WS" > /dev/null    # each story's data: its headline
for r in s1-i3 s2-i3 s3-title s3-i1 s3-i2 s3-i3; do buckyos aiws rm "$(id $r)" --workspace "$WS" > /dev/null; done
buckyos aiws add "$CANVAS" --asset cyfile:… --title "大谷翔平获颁银棒奖" --id "$T-$K-s1-i1p" --after "$(id s1-i1)" --workspace "$WS" > /dev/null
buckyos aiws cat "$CANVAS" --workspace "$WS"
echo "$WS $CANVAS $(get .url < "$MADE")"
SH
cd "$OPENDAN_SESSION_DIR" && T=$T K=$K sh -x "issue-$K.sh"
$HS threads.set_follow '{"id":"'$T'","patch":{"paper":{"workspace_id":"<ws>","folder":"'$T'"},"last":{"at":'$(date +%s%3N)',"key":"'$K'","canvas_id":"<root_id>","url":"<url>","title":"大谷翔平早报 · 11月30日"}}}'
echo '{"key":"'$K'","at":'$(date +%s%3N)',"mode":"issue","canvas":"<root_id>","url":"<url>","objects":["cyfeed:…"],"searches":1,"captured":["cyfeed:…"]}' >> "$DESK/log.jsonl"
agent-session notify send --title "大谷翔平：11月30日早报" --message "<two sentences>" --url "/?agent_browser=$OPENDAN_AGENT_DID&thread=$T" --key "paper:$T:$K"
```

The script runs again as it is: the folders and the canvas come back with `created: false`, a replaced paragraph is replaced by the same text, a Block with an id is written once, a removed one stays removed.

## Before you report

- [ ] The reason's key has exactly one line in `log.jsonl`: made (with `canvas`, `url`, `objects`) or `skipped` with its reason.
- [ ] Made: `follow.last` written back (and `follow.paper` the first time); the canvas read back (`buckyos aiws cat <canvas>`: no placeholder left); one notification with the key `paper:<thread>:<key>` and the link `/?agent_browser=<this Agent>&thread=<thread>` (living: only for news, one a day).
- [ ] Skipped: no canvas, no notification; searched first (or both ways blocked, logged as `search_blocked`).
- [ ] Searches ≤ 3, captures ≤ 3, at most one new source this week, none the owner removed; every capture tagged `topic:<thread>`.
- [ ] Nothing from a source behind the owner's sign-in on the paper; no picture under 400 wide or of unknown width.
- [ ] Nothing of another Topic in this Topic's titles, Blocks or data.
- [ ] A shared Topic's folder entries set again after a new issue.
- [ ] Your report says: the Topic and the key, made or skipped and why, what was searched and how it went, what you changed that someone else wrote, comments answered, missed issues the reason named.
