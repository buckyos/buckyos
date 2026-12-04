# Handing the reading sources to their goal

The method is the manual `goal_handover` (`$OPENDAN_AGENT_ROOT/cmd_skills/goal_handover/SKILL.md`): look at the goals there are, try the check before there is a goal, create or revise, see it work, report. This file adds only what the Spider library fixes.

#### One library, one goal

`site config get maintainer` and `agent-session goal list` decide what you do:

| `maintainer` | Do |
| --- | --- |
| `null`, or a goal of this Agent that is archived or gone | create the goal (below) and enter it as maintainer |
| a live goal of this Agent | revise it: the new source in its objective, the source's job added |
| a goal of another Agent | "Taking over" below |

Never a second goal for the sources, never a goal per source. The HomeStation goal (built in, in the owner's main Agent) scans the owner's Inbox; it is not this one and never takes these jobs.

#### What the goal starts with

- Its method is the goal skill `spider_ops`, installed with this Agent: a name is enough.
- `SOURCES.md` in the workspace: for each source what the owner asked, how it is read in one line (the detail is its `NOTES.md`), what the owner was told, what failed. The goal gets it as a skill.
- Its check script: the template beside that skill. Copy it, fill in the two constants at its top (`AGENT`: this Agent's DID, `echo "$OPENDAN_AGENT_DID"`; `TEXT`: its three notifications, in the owner's language — `login_title` / `login_message` (a source needs their sign-in), `model_title` / `model_message` (no model for translation), `hs_title` / `hs_message` (HomeStation cannot fetch one of its own sources)), and try it:

```sh
cp "$OPENDAN_AGENT_ROOT/goal_skills/spider_ops/references/check.ts" check.ts
agent-session goal check run --script check.ts --every 300 --workspace "$OPENDAN_WORKSPACE_ID"
```

  Without jobs it answers `run: false`. What it wakes the goal for is in its header and in `spider_ops`.

#### A new goal

```sh
agent-session goal create --title "Reading sources" --lifecycle maintain \
  --objective "<objective>" --healthy-state "<healthy state>" --distance "<distance>" \
  --constraint "<1>" --constraint "<2>" --constraint "<3>" --constraint "<4>" \
  --workspace "$OPENDAN_WORKSPACE_ID" --skill spider_ops --skill source_notes="$OPENDAN_WORKSPACE_DIR/SOURCES.md" \
  --check check.ts --every 300 --key "$OPENDAN_SESSION_ID:goal"
```

No `--start` and no budget; the title in the owner's language. The texts, with the library's own values in them:

- Objective: "Keep <owner>'s reading sources (the Spider library in their HomeStation bucket user/homestation/<owner>/spider, defined by spider.json, `site status`; the sources of its programs in workspace <workspace_id>) fetching what their definition says and handing every article to the owner's HomeStation, and improve them by what the owner reads. Sources: <id> (<title>, <home_url>, every <n> minutes, <full text | list only | with the owner's sign-in>); … Operation: every source keeps syncing through its job src-<id>; a source that breaks after a small change of the original site is repaired, in the workspace first and then installed; a package another goal of this Agent puts into the library is tried and installed as a job; the job site-reading keeps the reading summary; the job hs-sources watches the sources HomeStation fetches by itself; the job site-things takes in the products and events the owner looked at in the Agent's browser. The owner hears from this goal only when a source needs their sign-in, when the Zone has no model for translation, when HomeStation cannot fetch one of its sources, when an upgrade is asked for, when a package was installed for another goal, and at most once a week with a suggestion about their gardens; routine updates are silent. An upgrade — a new source or domain, a source moved to the browser or to a sign-in, more than twice the frequency, a HomeStation source taken over — is asked for once and done by a work session of the owner's."
- Healthy state: "Every active source synced within 3 of its periods and its articles taken by HomeStation; the articles are translated and have their pictures; every active source of spider.json runs as a job of this goal; no failure is left alone: it is repaired, or an upgrade is asked for and that source's job is stopped; a HomeStation source failing for more than 6 hours was told to the owner."
- Distance: "`site status` (each source's state, last check, last error, articles waiting), the last runs of the jobs (`hs_pending` of the syncs, `failing` of hs-sources), open upgrade requests (`site upgrade list`), `site reading --days 7`."
- Constraints: "Pausing a source and removing a source are the owner's: never change them unasked." "No way around a paywall, a sign-in wall or a block against programs; no source synced more often than spider.json says." "Translation and the model reading pages (ctx.read) stay within limits.model_tokens_per_day of spider.json; what does not fit waits for the next day." "Gardens (their code, versions, the sources they read, who may open them) and HomeStation's rules and sources are the owner's: a change to them is a suggestion to the owner, never made by this goal."

Then the library learns who keeps it, and the jobs go in:

```sh
site config set maintainer '{"agent":"<this Agent DID>","goal_id":"<goal_id>"}'
site config set limits.model_tokens_per_day <tokens>
mkdir -p reading hs-sources things
printf 'Reading summary of the gardens: the job runs "site reading --compact".\n' > reading/README.md
printf 'Sources HomeStation fetches by itself: the job runs "site hs-sources".\n' > hs-sources/README.md
printf 'Products and events the owner looked at in the browser: the job runs "site things".\n' > things/README.md
agent-session goal job put site-reading --goal <goal_id> --dir reading --command "site reading --compact" --every 3600 --title "Reading summary"
agent-session goal job put hs-sources --goal <goal_id> --dir hs-sources --command "site hs-sources" --every 1800 --title "HomeStation's sources"
agent-session goal job put site-things --goal <goal_id> --dir things --command "site things" --every 3600 --title "Things looked at"
```

- `site-things` makes records of `_found` from what the browser kept while the owner's browsing records are on (they switch them in Agent Browser); with them off it takes nothing and says `enabled: false`.
- `<tokens>` is the smaller of 1000000 and half of the goal's budget for a period: `goal.budget.period.max_total_tokens` in `agent-session goal show <goal_id>`, or, when the goal states none, `max_total_tokens` under `[session.goal.budget.period]` in `$OPENDAN_AGENT_ROOT/agent.toml`. Translation and the goal's own activations are paid from that one budget; half of it stays for repairs.
- A job's directory needs at least one file; these three jobs have no program of their own, hence the one line of text.
- Each source's job as the manual shows (`src-<source>`, `site sync <source> --dir {dir}`, `--every` the source's `every_secs`, `--timeout 600`), after `site source put sources/<source> --state active`.

#### A goal there is

`agent-session goal show <goal_id>` for the revision, then `agent-session goal revise <goal_id> --expected-revision <n> --objective "<the whole text, the new source in its list>" --reason "<source> added"`, the source's job, and a line in `SOURCES.md`. `agent-session goal job list --goal <goal_id>`: put `site-reading`, `hs-sources` or `site-things` as above when one is missing. Its check needs no change: it reads the jobs. `agent-session goal post <goal_id> --msg "<what to do now>"` only when something cannot wait for its next activation.

#### See it work

- `agent-session goal job run src-<source> --goal <goal_id> --wait`: `status: ok` with a summary such as `20 listed, 20 new, 6 published, 14 waiting (time: …)` and `hs_sent` in its metrics; a source of things says `3 record act(s)` and `records` in its metrics, `read_tokens` when it reads with the model. Waiting articles are published by the next syncs; `waiting (translate_budget …)` by tomorrow's. `hs_pending` above 0: HomeStation did not take them yet; they go first next time.
- `site status`: the source is `ok`, checked now, with articles.
- `agent-session goal show <goal_id> --state --schedule`: active, `last_check` ran and said false, both skills are there; `agent-session goal job list --goal <goal_id>`: every job, none failing.

#### Taking over

The library outlives its maintainer: packages and content are in the owner's bucket. When `maintainer` names a goal that is not this Agent's (another Agent kept the sources, or was removed):

1. For every source of `site source list`: `site source get <id> sources/<id>` into this workspace, then `site try sources/<id> --fixtures --no-translate`. Read its `NOTES.md`; write `SOURCES.md` from them.
2. Create the goal and the jobs as above; the first syncs find the articles already there and add only new ones. Enter the new maintainer.
3. The old goal is not yours to archive. While it lives, both sync every source and both spend on translation: say in your report, first, that the owner has to archive it with the Agent that owns it.

Gardens are the owner's Apps and stay as they are; their source is in the workspace of whoever built them.
