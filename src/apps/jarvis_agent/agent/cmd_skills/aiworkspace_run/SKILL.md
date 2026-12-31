---
name: aiworkspace_run
description: Execute a wish run of an AI Workspace that the user who owns you handed to you (a Goal naming a run and its claim token) — claim it, analyze the task, or write and trial-run the wish's macro, or run the stored macro; hand it in with what your model used, keep the lease alive — take a stage's outcome back (`run-rollback`), start an analysis run yourself when you worked out a wish's task in a conversation (such as one from the workspace's Agent panel, whose messages carry an `[aiworkspace context]` block), start a wish's stages or refresh a sourced table through the workspace's objects (`agent_tool xcall`, after asking the user), and read a workspace's tables and documents.
requires: buckyos signed in as this Agent (container /opt/buckyos/bin/agent-tools/buckyos, host $BUCKYOS_ROOT/bin/buckyos); the owner's hosted run and claim token, or permission to start a stage. Analysis requires update on the wish. For code and run, the effective macro identity needs update on the wish and write access where results go.
commands: jq
---
#### Claim and keep the lease
A hosted Goal supplies `WS`, `RUN` and `TOKEN`. For an analysis agreed in conversation, `buckyos aiws run-start --workspace "$WS" --wish <wish_id> --stage analyze` returns the run and claim token. Inspect `run-get` for the stage, executor and trigger. Run from the session directory, keeping the claim outside the macro's `work/`:

```bash
buckyos aiws run-claim --workspace "$WS" --run "$RUN" --claim-token "$TOKEN" > claim.json
attempt=$(jq -er .attempt claim.json)
jq -r .stage.user claim.json > task.md
jq -r .stage.system claim.json > rules.md
```

Use `--workspace "$WS" --run "$RUN" --attempt "$attempt"` on each subsequent executor command. Call `buckyos aiws run-heartbeat` with these options at least every minute, within `lease_ms`. Stop on `RUN_REVOKED`. Claim again only when `run-get` says `interrupted`.

#### Execute the assigned stage
For a delegated background macro, the host handles execution. See [Background macros](references/stages.md#background-macros) before coding one or diagnosing a delegated run. Never replay its commands yourself.

Read `task.md` for snapshot inputs, output contract, checks and fixed parameters. Follow `rules.md` for schemas, stage tools and the macro guide.

- **Analyze.** Inspect the snapshot with `run-tool --name ws_profile|ws_read|ws_find|ws_query`. Submit `wish.analysis.v3` with `run-tool --name submit_analysis --args-file analysis.json`. Bind existing inputs and give every check a level (`error` blocks delivery, `warning` allows it). For missing inputs submit `status: needs_input` with blockers. For external data follow the owner rule in the stage reference.
- **Code.** Fetch `run-files --dir work`, write `work/program/main.js`, then `run-program --dir work`. Read its results and `run-tool --name check_results`. Correct errors and repeat until the trial passes, then `run-tool --name finish --args '{"summary":"…","assumptions":[],"warnings":[]}'`. This stage stores only the macro.
- **Run without a macro.** When `rules.md` says the wish has **no macro**, do the request yourself. Read with `run-tool --name ws_read|ws_query|ws_find|ws_profile`, page by page to the end. Hand in only the rows to add or change with `run-tool --name submit_results --args-file results.json`, as `{"results":[{"name":"<table>","rows":[{"_id":"…","<column>":"…"}]}],"summary":"…"}`. Correct what it refuses and submit again: the last accepted submission is written whole. There is no `run-program`. Then `run-report --finished` with the model usage.
- **Run.** Fetch `run-files --dir work` and execute the unchanged macro with `run-program --dir work`. Use the tool's sandbox for all macro execution. The service writes results, overwriting previous edits and removing obsolete rows or fields.

End with `run-report --finished`, or `--error "<reason>"` if the work cannot be done. A refusal of the AI service (`AI_*` codes, see the stage reference) ends the stage: report it, never retry it in a loop or switch to another model on your own. Report the last turn's model (`--model`), totals over the stage (`--input-tokens`, `--output-tokens`) and number of model turns (`--calls`). Omit unknown values. Omit them for a stored-macro run. Verify `buckyos aiws run-get --workspace "$WS" --run "$RUN"` reaches `succeeded` with `applied.commit` and `record`. The service commits automatically.

#### Template controls and wish inputs
A template can embed its own HTML controls, business rules and schema documents. Their API 8 viewer actions, individual Surface choices and page creation run in Desktop. A wish reads the declared snapshot, including `table_view` or `table_query` selections with their explicit or shared parameter values. Check `input_params` in the stage evidence. Keep the caller’s authenticated identity when using `$viewer`. Report invalid or unreadable selectors instead of broadening the query. Package installation, definition upgrades and legacy conversions are separate workspace operations in `aiworkspace_template_dev`.

#### Computed columns and query tables
An input table may carry computed columns (its view part) or be a query table (`data_mode: "view"`). The snapshot gives their values as ordinary columns. Neither can be a write target: a write that names a computed field is refused (`INVALID_OPERATION` / `FIELD_READ_ONLY`), and a query table takes no rows (`SOURCE_READ_ONLY`). To change what they show, write the tables they read. Cells hold no formulas.

#### Team trip wishes
For a workspace created from the optional Team Trip package, the itinerary, restaurant and booking wishes in Prepare produce drafts in their own output areas. The package’s interactive booking checks and page actions run independently. A copied Agent prompt still needs the user to send it. Work only from the authorized snapshot. Keep unknown dates relative, use text for unverified places and keep tickets, identity documents, private links and payment details out of prompts, logs and results. Report uncovered bookings by task or assignee and count. Never infer a paid order or a visit from a plan.

Order sources (`buckyos.order@1`) and private directories are excluded from the wish snapshot. Use only the shared booking fields that the wish provides. Leave missing merchant details unresolved. Keep confirmation numbers, receipts, payment data and private links out of prompts, macros and draft results. A person can link a verified order from its record form.

If the owner requests a separate edit to Plan or a Day page, use `aiworkspace_template_dev/references/content.md` and `sharing.md` outside the wish run. Read the current rows and permissions again, present the proposed changes, then apply only the confirmed scope. Report conflicts and preserve manual edits.

#### Read for the task
- Analysis blockers, macro APIs, controls, checks and failures: `$OPENDAN_AGENT_ROOT/cmd_skills/aiworkspace_run/references/stages.md`.
- Panel context, object actions and rollback: `$OPENDAN_AGENT_ROOT/cmd_skills/aiworkspace_run/references/actions.md`. Ask before calling a write action. Roll back only on request and obtain agreement before `--confirm`.
