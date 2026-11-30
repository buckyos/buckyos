---
name: inbox_scan
description: Duty `scan` of the HomeStation goal — the job hs-scan that has a model read the owner's HomeStation Inbox in batches, decide the rules that need a model's look, and relate new items to each other and to events; how to reach the owner's HomeStation (`site rules ls|test|put` for the rules, the job's `hs.ts` for `scan.pending`); what to do when the scan falls behind (narrow a rule's `when`, or ask the owner), when relations or events come out wrong (tune the prompt in your copy of the job), when the job fails; and what the scan may spend. Read it whole when a reason names `scan`.
requires: the goal's own commands (`agent-session goal job|check|stats`, `agent-session notify send`), the `site` command and `deno` on the Agent's private runtime; read_write Agent permission
---
# Scanning the HomeStation Inbox

Everything that reaches the owner's HomeStation — what Spider sources fetch, posts of the people they follow, what HomeStation fetches itself — lands in its Inbox. Rules move items from the Inbox into reading lists: the default Feed (`feed`) and one list per AI Thread (`th-<id>`). A rule is mechanical (`when`: sources, publishers, tags, keywords, `within_days`); a rule with `scan: {criterion}` also needs a model's verdict, given as the tag `scan:<rule id>`. The scan gives those verdicts, and for every new item its relations (`same_event`, `follow_up`, `rebuts`, `same_story_revised`) and its event. The rules themselves are the owner's (made in HomeStation's AI Thread wizard, `by: wizard | user`) or yours (`by: agent`). A Thread's rule `when: {tags_any: ["topic:<thread id>"]}` belongs to the duty `topics` (goal skill topic_desk): it takes in what that duty found for the Topic, and is never narrowed here.

The routine is the job `hs-scan`: every 10 minutes it asks HomeStation what waits (`scan.pending`), asks the model once per batch of at most 30 items, and writes the answer back (`scan.put`, `relations.put`, `events.put`), until nothing waits, its 4 minutes are up, or today's cap is reached. It costs you no activation. Its result line: `metrics {scanned, hits, relations, events, tokens, pending, stop}`; `stop` is why it ended (`done`, `time`, `daily_items`, `daily_tokens`, `budget`, `repeat`, `model_config`, `failed`). Its source is the package's `$OPENDAN_AGENT_ROOT/goal_jobs/hs_scan/` (`cat` its files; read the installed copy under `$OPENDAN_AGENT_ROOT/state/goals/$OPENDAN_GOAL_ID/jobs/hs-scan/versions/<n>/` the same way): `scan.ts` has the prompt (`PROMPT`), the model (`MODEL`), the batch (`BATCH`) and the caps (`DAILY_ITEMS`, `DAILY_SPEND`) at its top.

Your check (`goal_checks/homestation.ts`, yours to change) wakes you for this duty only when the job failed 3 times in a row, when more than 200 items have waited for 12 hours, or when the daily cap stopped the scan 3 days in a row.

## Calling the owner's HomeStation

```sh
site rules ls --json                    # every rule: id, list, when, scan, by, rev (--list feed|th-<id> for one list)
site rules test rule.json               # the rule as a JSON object: hits now (at most 50), total, need_scan; writes nothing
site rules put rule.json                # the whole rule, its id kept: it replaces that rule and says how many it took in
HS="deno run --no-config -A $OPENDAN_AGENT_ROOT/goal_jobs/hs_scan/hs.ts"
$HS scan.pending '{"limit":30}'         # what the scan gets: items[].rules (verdicts missing), relate, pending (total)
$HS threads.list                        # the AI Threads, with their counts
```

Both run as this Agent with `home` set to the owner; HomeStation decides what an Agent may call. `site --help` has the rules' fields. `hs.ts` is the scan job's own client: it prints the result as JSON (exit 1 and the error on stderr when HomeStation refuses).

## The scan falls behind

1. Look: `agent-session goal job show hs-scan --runs 10` (`pending` and `stop` of the last runs), `$HS scan.pending '{"limit":30}'`. Count the items per rule in `items[].rules`: one rule with most of them is a rule whose `when` lets too much through. Items with `relate` only and no rule are the Inbox growing: the scan of relations cannot be narrowed, only paid for (below).
2. `site rules ls --json`: that rule's `when`, `scan.criterion`, `list`, `by`.
3. Write a narrower `when` that still lets through everything the criterion wants: fewer and more precise `keywords_any`, `exclude_keywords` for what keeps coming and is never a hit, `sources` that ever had a hit, a shorter `within_days`. Try it with `site rules test rule.json` until `total` and `need_scan` fit what the scan does in a day and `hits` keeps the items the criterion is about. `scan.pending` and the verdicts the job wrote show which items were hits.
4. Put it: `site rules put rule.json` with the whole rule (`id`, `list`, `scan` as they were, the new `when`, `"by": "agent"`). A change of `when` raises the rule's `rev`: its earlier verdicts are void and what it matches is scanned again, so narrow once and well, not a little every day.
5. The rule is the owner's (`by: wizard | user`) and the only narrowing that helps would leave out what their words ask for: do not put it. Ask in `questions`, with `options` such as "narrow it as proposed (<the change>)", "let the scan spend more", "leave it, newest first". Say what waits, for how long, and what each option costs.
6. Report the rule, its `when` before and after, and the `site rules test` numbers. The next look at `pending` tells whether it was enough.

## Relations and events come out wrong

The owner says so (an event mixing two matters, a "follow-up" that is not one), or `$HS scan.pending '{"limit":1}'` shows events in `context.events` whose titles make no sense together. What was written stays; you cannot take relations back. Change what makes them:

1. Copy the job: `cp -r "$OPENDAN_AGENT_ROOT/goal_jobs/hs_scan" "$OPENDAN_SESSION_DIR/hs_scan"` (or the installed version you run, if it is yours).
2. In `scan.ts` change one thing: `PROMPT` (say what is not a relation, with the case that went wrong as an example; ask for fewer relations rather than wrong ones), a smaller `BATCH` (the model sees fewer items at once), or `MODEL` (a logical model of the Zone that follows the schema better; it may cost more).
3. `deno test -A --no-config "$OPENDAN_SESSION_DIR/hs_scan"`: the tests must pass (change them when you changed what they expect).
4. Install it: `agent-session goal job put hs-scan --dir "$OPENDAN_SESSION_DIR/hs_scan" --command "deno run --no-config --allow-net --allow-read --allow-write --allow-env --unsafely-ignore-certificate-errors {dir}/main.ts" --every 600 --timeout 300 --title "HomeStation Inbox scan"`, then `agent-session goal job run hs-scan --wait`. A version you put is yours: a newer package no longer replaces it. `agent-session goal job rollback hs-scan` goes back; putting the package's directory again returns to it.
5. Say in your report what you changed and why; look at the next events before changing more.

The criterion of a rule is not yours to rewrite: a verdict that is wrong again and again for the owner's rule is a question for them (and the items they remove from a Thread become its negative examples by themselves).

## The job fails

`agent-session goal job log hs-scan` and the `summary` say what failed; `kind` and `metrics.stop` tell you what to do:

- `auth`: HomeStation refuses this Agent (the Agent is not read_write, or not the owner's). Nothing to repair: one notification to the owner saying the Inbox is not scanned and why, then `agent-session goal job disable hs-scan`; enable it again when the activation that follows their change tells you.
- `budget` with `stop: model_config`: no model can serve `MODEL` in this Zone. One notification to the owner (the Zone's administrator maps the model in AI Center), or a `MODEL` that the Zone has, in your copy, when the owner agrees to what it costs.
- `transient`: HomeStation or the model service did not answer; the host tries again. Nothing to do unless it lasts a day.
- `program` and "scan.put did not take them": HomeStation keeps handing back what was answered. `agent-session goal job disable hs-scan` (it would only spend tokens), tell the owner once, and enable it again in a later activation to see whether it still happens.
- `program` and "twice: the answer is no JSON" or similar: the model does not follow the schema. A smaller `BATCH` or another `MODEL`, as above.

## What the scan may spend

The scan is paid from this goal's period budget (`tokens_used_by_jobs` in `<budget>`; other duties of this goal share it). A run stops by itself when the budget is used up (`stop: budget`; not a failure), and every day at `DAILY_ITEMS` items or `DAILY_SPEND` tokens (`stop: daily_items | daily_tokens`, counted by UTC day in the job's `data/state.json`); what is left waits for the next day. `metrics.tokens / metrics.scanned` is what an item costs.

- Raise a cap only in your copy of the job, only when `agent-session goal stats` shows the period has room for it with the other duties, and say the numbers in your report.
- The period cannot carry what arrives even with narrow rules: ask the owner (spend more, or accept that the oldest items are not scanned).

## Notifications

The scan is silent. The owner hears from this duty only when the job cannot work (refused, no model, HomeStation keeps what was answered), once each, and when one of their rules needs their decision (`questions`).
