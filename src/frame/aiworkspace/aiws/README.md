# Writing a wish macro (aiws v4)

A wish's **macro** is the program that produces its results. It is written once, in the coding stage — by the model, an Agent or a person — and every later run of the wish runs it again on the current data, with no model loop: only the AI calls the macro itself makes. This guide is the one reference for all three; the coding prompt embeds it, the hosted run manual (`aiworkspace_run`) points to it.

A macro is an ES module, `program/main.js`, whose default export is `async function main(aiws)`. It reads the run's snapshot and hands its **results** to the host; it never writes the workspace itself — the service writes what a run produced when it ends (a trial run while coding writes nothing). Use only JavaScript built-ins and `aiws`: no imports, no clock, no network outside the Zone. Background macros declare their system operations in `commands` (section 9).

## 1. Declare first

```js
export default async function main(aiws) {
  aiws.declare({
    inputs: { sales: ['Month', 'Customer', 'Sales', 'Status'], rules: [] },   // table inputs: the fields read; other inputs: []
    ai: { complete: { max_calls: 4, max_tokens: 4000 }, map: { max_items: 500 } },   // only what is called
    params: ['today', 'timezone'],                                             // fixed parameters the macro relies on
  })
  // …
}
```

- Call it once, before anything else. Reading an input or a field that is not declared throws (`field X is not declared`), so a trial run shows it at once instead of a later run silently reading an empty value.
- The host resolves the declaration into the **manifest**: each field by its id and the name it has now. Every later run materializes only these inputs and fields, under these names — a field or a table renamed later changes nothing; a declared field deleted or changed to another type stops the wish before it runs ("needs coding").
- `ai`: a macro that does not declare `ai.complete` / `ai.map` / `ai.image` / `ai.video` cannot call them. The limits are per run; the workspace's own limits cap them. `ai.complete.models: ['llm.code']` (likewise `ai.image.models`) allows models other than the default.
- `zone: ['/kapi/…']` lists the Zone resources the macro reads (`aiws.zone.fetch`, GET / HEAD only; nothing unlisted is reached); `resources: { timeout_secs }` a shorter time limit.

## 2. Reading inputs

```js
const sales = aiws.input('sales')        // a declared input by its input name (context/inputs.json lists them)
sales.kind                               // 'table' | 'richtext' | 'record' | 'asset' | 'folder' | 'annotation' | 'control'
sales.fields()                           // the declared fields: [{ name, type, options?, id, visible }]
sales.rows()                             // [{ field name: value, _id }] of the declared fields; a view input follows the view
sales.rows({ fields: ['Month', 'Sales'], filter: { Status: 'Settled' }, sort: '-Sales', limit: 10 })
aiws.input('rules').markdown()           // rich text → Markdown
aiws.input('profile').props()            // record → { property name: value }
aiws.input('logo').bytes()               // asset → Uint8Array (.text() for the text)
aiws.input('logo').media()               // asset → a media reference (a picture to follow, a file to write as a result)
aiws.input('folder').members()           // folder members (each member also has rows/markdown/…)
aiws.input('branch').outline()           // a control (a mind map) or one of its nodes → its tree as a Markdown outline
aiws.request                             // fixed parameters: { today, timezone, currency, … }; dates follow it
```

Value forms: a number is a number, a single select is the option name (a string), a multi-select is an array of names, a date is a `YYYY-MM-DD` string, and empty values do not appear in the row object.

## 3. Set computations: `aiws.sql`

```js
const { rows } = await aiws.sql(`
  SELECT substr("Month", 1, 7) AS month, round(sum("Sales"), 2) AS sales, count(*) AS orders
  FROM sales WHERE "Status" <> 'Unsettled' GROUP BY 1 ORDER BY 1`)
// rows: [{ month: '2026-07', sales: 3301.5, orders: 12 }, …]; also { columns, truncated }
```

- One SQLite `SELECT` over the declared table inputs. A table is named by its **input name**; its columns are the declared fields under their declared names (display values: a select's label, a reference's path, a currency's amount), `"<field>#raw"` the stored values (option ids, exact decimals), and `_id` (the record id). A view input is the rows its view shows.
- Filtering, grouping, aggregating, joining, window functions, de-duplicating: SQL. JavaScript arranges the results and does what SQL cannot (parsing free text).
- Bounds: one statement, no writes, 2 seconds and 5000 rows per query, and a number of queries per run. `WITH RECURSIVE` is allowed within them: it walks a tree table, whose parent column holds the parent's `_id`. To join large tables, put the smaller side in `WITH d AS MATERIALIZED (SELECT …)` and join to `d`.
- Parameters: `aiws.sql('SELECT … WHERE "Region" = ?', ['East'])`.

## 4. AI in a macro

```js
const facts = { total: 3301.5, growth: 0.091, months: 3 }
aiws.facts(facts)                                                   // the numbers text may cite
const { text } = await aiws.ai.complete({
  system: 'You write short business commentary. Use only the numbers given in the facts; do not compute or invent other numbers.',
  prompt: `Facts (JSON):\n${JSON.stringify(facts)}\n\nWrite a three-sentence commentary on the quarter.`,
  max_tokens: 800,
})
aiws.result.text('commentary', text)

const { value } = await aiws.ai.complete({ prompt: `…`, schema: { type: 'object', properties: { risk: { enum: ['low', 'high'] } }, required: ['risk'] } })
const tags = await aiws.llm.map(texts, 'Judge the sentiment of this customer feedback', { type: 'string', enum: ['positive', 'neutral', 'negative'] })
```

- `aiws.ai.complete({ system?, prompt | messages, schema?, model?, max_tokens? })` is one inference: no tools, no loop. Without `schema` it returns `{ text }`; with one, `{ value }` checked against it (type, enum, properties, required, items).
- `aiws.llm.map(items, instruction, schema, { allowErrors? })` judges each item on its own (sentiment tags, extracting an amount from a note); failed items make it throw unless `allowErrors`.
- **Numbers in text come from facts.** Give the model the facts the macro computed and ask it not to compute or invent numbers; numbers in a text result that are neither in the facts nor in a table result are flagged to the user.
- **Keep data apart from instructions.** Put input text in its own clearly marked block (JSON), never mixed into the instruction.
- **Constrain the output** with `schema` whenever the macro uses the answer as data.
- **Cache and budget**: answers are cached by content — the same request gives the same answer on the next run, and costs nothing. New calls count against the declared limits (calls, tokens, items); over them the call throws `AI_BUDGET_EXCEEDED`. A refusal of the AI service (`AI_QUOTA_EXHAUSTED`: a usage limit is used up, `AI_CREDIT_INSUFFICIENT`: the AI Credit balance is used up, `AI_RESOURCE_NOT_PERMITTED`, `AI_POLICY_DENIED`, `AI_NO_CANDIDATE_MODEL`: no model of this Zone takes the request, `AI_UNSUPPORTED_OPERATION`: the model does not support it) ends the run with that reason; do not catch it. A request no model takes is refused before any cost: change the request (its size, aspect, reference pictures), never retry it as is.

## 4b. Generated pictures and video clips

```js
aiws.declare({ inputs: { cast: ['Name', 'Look', 'Color'] }, ai: { image: { max_calls: 6 }, video: { max_calls: 1 } } })
const cast = aiws.input('cast').rows()
const sheets = await Promise.all(cast.map((c) => aiws.ai.image({
  prompt: `Character sheet, full body, plain background, watercolor. ${c.Name}: ${c.Look}; main color ${c.Color}.`, aspect: '3:4' })))
sheets.forEach((img, i) => aiws.result.file(`sheet_${i + 1}`, img, { title: cast[i].Name }))
const clip = await aiws.ai.video({ prompt: 'The courier from @{hero} rides through neon rain at night, tracking shot.',
  duration: 6, aspect: '16:9', references: { hero: sheets[0] } })
aiws.result.file('teaser', clip, { title: 'Teaser' })
```

- `aiws.ai.image({ prompt, aspect?, size?, quality?, format?, negative?, seed?, images?, model? })` generates one picture (`aspect` `W:H` such as `1:1 | 3:4 | 4:3 | 9:16 | 16:9`, `size` `WxH` such as `1024x1536` or a size tier such as `2K`, `quality` `low | medium | high`, `format` `png | jpeg | webp`; the AI service checks that `size` and `aspect` agree within 5%). `images`: reference pictures to edit or to follow — earlier answers, or `aiws.input('photo').media()` (a folder input: its members' `.media()`). Many models cannot make every aspect: a picture more than 5% off the shape `aspect` (or a `WxH` `size`) asks for is cropped to it around the centre, never scaled and never generated again — its `width` / `height` are the crop's, and `original_object_id` names the picture as it came.
- `aiws.ai.video({ prompt, duration?, aspect?, resolution?, first_frame?, last_frame?, references?, model? })` generates one clip (`duration` in seconds, `aspect` `16:9 | 9:16`, `resolution` `720p | 1080p`). `first_frame` / `last_frame` are pictures the clip starts or ends on; `references: { name: picture }` are pictures it follows — name them in the prompt as `@{name}`. Video models take few reference pictures (often one) and do not mix keyframes with references; what a model cannot honour fails with the reason. One clip is one continuous shot of seconds, not an edited film.
- Both answer a media reference `{ kind: 'image' | 'video', object_id, media_type, size, width?, height?, duration? }` (a picture's size as the Workspace read it, a clip's as the AI service measured it): the file is kept in the Workspace and the macro never holds its bytes — check sizes and durations on the reference. Write it with `aiws.result.file(name, media, { title })` — an `image` result for a picture, an `asset` result for a clip — or pass it to the next generation.
- Cached like text: the same request gives the same file without paying again, so a later run on unchanged inputs makes nothing new. Build prompts only from the inputs (never from the clock or random numbers). Start independent generations together with `Promise.all`; waiting for them does not count against the macro's time limit.
- `ai.image.max_calls` / `ai.video.max_calls` count new generations per run; the stage caps them (`AI_BUDGET_EXCEEDED`). Video is the expensive medium: one clip per wish unless the user asks for more.

## 5. Writing results (through the host)

```js
aiws.result.table('monthly', rows, { key: ['Month'], fields: { Month: 'date', Sales: 'decimal', Orders: 'number' } })
aiws.result.columns('Diff', 'salary', Object.fromEntries(rows.map((r) => [r._id, { Diff: r['Salary'] - avg }])), { fields: { Diff: 'decimal' } })
aiws.result.record('kpi', { 'Total sales': 123.4, Orders: 12 })
aiws.result.text('commentary', markdown)
aiws.result.file('chart', 'output/chart.svg', 'image/svg+xml')
aiws.result.file('poster', await aiws.ai.image({ prompt: '…' }), { title: 'Poster' })
aiws.result.html('dashboard', { html, css, js, bindings: { orders: 'input:sales', summary: 'result:monthly' } })
aiws.result.control('plan', { kind: 'mindmap', children: '- Launch\n  - Market\n  - Product', config: { direction: 'right' }, title: 'Launch' })
aiws.result.rows('tasks', 'tasks', [{ No: 'T-1', State: 'Done' }], { key: ['No'], fields: ['No', 'State'] })
aiws.result.control('more', { kind: 'mindmap', children: [{ text: 'Pricing', children: [] }], under: 'branch' })
aiws.result.control('board', { def: 'did:bns:alice#hello-board', config: { title: 'Week 44' },
  slots: { cards: ['result:summary', 'input:task_card'], header: [{ view: 'richtext', markdown: '# Week 44' }] } })
```

- Result names, types and keys follow the output contract; a name is written once. A table's `key` (one or more columns) keeps record identity across runs.
- Field types: `text | number | decimal | currency | boolean | date | datetime | select | multi_select`, inferred from the values when not declared. A `currency` value is `{ amount, currency: 'CNY' }` or a bare amount with `fields: [{ name: 'Price', type: 'currency', currency: 'CNY', scale: 2 }]`. `decimal` keeps up to 6 places; `fields: [{ name, type: 'decimal', scale: 4 }]` fixes them (round in the macro). A table shows in the order of `rows` (up to 1000 rows), so sort in the macro.
- `result.rows(name, input, rows, { key, fields })` (type `table_rows`, `target` names the table input in the contract) updates that table input itself: each row is found by `key` or by its `_id`, only the given fields are set, rows with a new key are added, nothing is deleted. It writes the rows as the run read them: rows somebody changed meanwhile stop the write, not the run's other work.
- `result.text` takes Markdown (CommonMark and GFM). `[name](entity:<id>)`, `[name](input:<name>)` and `[name](result:<name>)` link objects. A picture the workspace has goes on a line of its own between paragraphs: `![description](image:<entity id of an image asset> "caption"){width=60%}`; caption and width (percent) are optional. An input text shows its pictures the same way: keep those lines when rewriting it.
- **HTML results**: their html, css and js belong to the macro version — fixed when it is coded. A later run may only change the data the page is bound to: pass data through `bindings` (`input:<name>`, `result:<name>`; the page reads them with `aiws.input('<name>')`), never by writing values into the code. A run whose HTML code differs from the coded code fails (`MACRO_CODE_CHANGED`) and the wish needs coding again.
- A control result never carries coordinates or sizes: the control lays its nodes out. Each item becomes a text node (at most 256 characters); at most 2000 nodes and 32 levels. With `under` the items go below that node of a control input.

## 6. Checks

```js
aiws.check('total', Math.abs(sumOfMonths - total) < 0.01, { sumOfMonths, total })   // a program check agreed in the analysis
```

Report each program check of the contract truthfully: when the data does not satisfy it, report a failure with the violating rows; do not narrow it to make it pass. The analysis gave each program check a level: a failed `error` check fails the run and nothing is written (and a coding whose last trial run still fails one keeps no macro); a failed `warning` check is written and shown first in the run's record. A check the macro reports beyond the contract counts as a warning.

## 7. Zone resources (v3)

```js
const res = await aiws.zone.fetch('/kapi/some-service/…')      // a path of this Zone, or a URL on its hosts
const data = await res.json()
```

The request goes with the session of whoever runs the wish (the user's browser, or the Agent), and only to this Zone's hosts (else `ZONE_ONLY`). A macro only reads: GET or HEAD (else `ZONE_READ_ONLY`), and only under a path prefix (or URL prefix) it lists in `declare({ zone: [...] })` (else `ZONE_NOT_DECLARED`). What a macro reads this way is not part of its snapshot: the results' freshness cannot follow it, so data the macro uses every time should be a declared input instead.

## 8. What a macro does not do

- Reach anything outside the Zone (`fetch` of external URLs, WebSocket, importing modules), or start a program. Background macros can only call approved commands.
- Read the clock: use `aiws.request.today` / `aiws.request.timezone`.
- Write the workspace, or files outside `output/`.
- Read inputs or fields it did not declare, or the rest of the workspace.

## 9. System commands in background macros

Declare the ID, version, resource alias and per-run call limit for each operation in `commands`. Supply the alias and business parameters at each call. The host looks up the version and execution context from the approved release.

```js
export default async function main(aiws) {
  aiws.declare({
    inputs: {},
    commands: [
      { id: 'system.info', version: 1, resource: 'zone', max_calls: 1 },
      { id: 'bucket.ls', version: 1, resource: 'builds', max_calls: 1 },
    ],
  })
  const { buckyos } = aiws
  const info = await buckyos.command('system.info', { resource: 'zone' })
  const page = await buckyos.command('bucket.ls', { resource: 'builds', limit: 20 })
  aiws.result.text('report', JSON.stringify({ info, page }))
}
```

1. The workspace owner reviews the contracts returned by `macro.commands` in System commands and resources. Bind `zone` to the current Zone and `builds` to the project's `releases/` prefix. Keep bindings, Agent identities, device paths and tokens out of the template. A copy needs its own grants.
2. After checking the source, scope and limits, the owner publishes a version. Members need read and run access to that wish. Zone queries need no device. A schedule requires provider support, owner approval and a separately enabled interval. Set `confirm: true` to require a person every time.
3. Read `record`, `text`, `line`, `enum`, `integer`, `boolean`, `id`, `time` and `resource` parameters through `aiws.request.params`. A `resource` parameter (`{type:'resource',command:'external.run',os:'windows'}`) holds the alias the person picked among the approved devices; pass it as the command's `resource`. Use `exclusive` to name the parameter that serializes runs with the same value. Read declared inputs with `aiws.sql`. Background macros have no AI, `zone.fetch`, subprocess, command-line or arbitrary file transfer access.
4. Browser and coding previews return `{ simulated: true }`. An owner's trial makes real calls and skips writing results to the workspace. Device jobs accept scoped references. The provider checks the device, account, repository, commit and artifact digest.
5. Invalid calls and service errors throw structured errors. A direct process returns a receipt even on nonzero exit. Recovery restarts the macro from the beginning. Given the same inputs and receipts, issue the same calls in the same order. The host reuses completed receipts and checks pending jobs by their original operation IDs. Investigate `OUTCOME_UNKNOWN` before starting another run. Use `proc.retry_write` to retry only the write to the workspace.

The owner can use these grants for the example above after substituting the actual Agent and bucket. Optional `prefix` values start at the bucket root, e.g. `releases/2026/`. Omitting it lists the approved prefix.

```json
[
  { "id": "system.info", "version": 1, "resource": "zone", "max_calls": 1, "agent": "build.example", "binding": {}, "schedule": false },
  { "id": "bucket.ls", "version": 1, "resource": "builds", "max_calls": 1, "agent": "build.example", "binding": { "target": "obj://bucket/user/app/alice/project/releases/" }, "schedule": false }
]
```

The [media workspace example](../examples/media-progress/main.js) calls `task.get` on a transcoding task and a named child. Declare a text output named `progress` on the wish. Adapt the Agent and task IDs in the [sample grants](../examples/media-progress/grants.example.json). The child must belong directly to the bound task. Submit the complete `grants` list, including grants still needed by other macros, and the current workspace `revision` to `macro.grant`.

### Running one approved program

Use `external.run@1` for a program already installed on a prepared device. The workspace owner reviews the following **binding** when publishing. Keep it outside the template. Use a profile with explicit Exec, Query and Cancel permissions. On a Zone node replace `executor_id` with `node_did`. Match the UID reported by the device. Choose an existing directory within the exact approved root.

```json
{
  "runtime_id": "rt_dev", "executor_id": "exec-dev", "profile_id": "project",
  "account": "developer", "uid": 2001, "os": "linux",
  "root": "/srv/dev", "cwd": "checkout", "program": "/opt/project/check",
  "argv": ["--project", {"param": "project", "type": "id"}],
  "env": {"LANG": "C"}, "timeout_ms": 60000, "max_output_bytes": 65536
}
```

```js
export default async function main(aiws) {
  aiws.declare({
    inputs: {}, confirm: true,
    commands: [{ id: 'external.run', version: 1, resource: 'dev', max_calls: 1 }],
  })
  const r = await aiws.buckyos.command('external.run', { resource: 'dev', project: 'demo' })
  if (r.simulated) return aiws.result.text('report', 'Preview')
  const ok = r.state === 'exited' && r.exit_code === 0
  aiws.result.text('report', ok ? 'Passed' : (r.error?.code ?? `Exit ${r.exit_code}, signal ${r.signal}`))
}
```

Each parameter occupies one argument. A slot accepts an `id`, an `enum` with fixed `values`, or one `json` object. Keep the program, flags, environment and device identity fixed. Only approve tools that treat those inputs as data. A run starts no setup, transfer or cleanup commands. The macro sandbox receives no shell, credentials or network access.

Inspect `state` before using `exit_code` or `signal`. Possible states are `not_dispatched`, `refused`, `start_failed`, `exited`, `timed_out` and `cancelled`. Inspect `stdout`, `stderr`, `stdout_truncated`, `stderr_truncated`, `truncated`, `duration_ms` and any `error`. Keep sensitive output out of published results. Unknown outcomes interrupt the run for verification against the original `store_id` and `op_id`. Never submit the process again to recover a missing receipt.

### Handing off one file

Prefer a bucket object reference when both services can read it. The service checks current access on each read. Otherwise declare `{ id: 'file.copy', version: 1, resource: 'handoff', max_calls: 1 }` separately. The binding holds the destination identity and root, another identity and root in `source`, relative `from` and `to` paths and `max_bytes` (up to 256 MiB). A path may end with the exact filename placeholder `{sha256}`. Both profiles require Stat and Query. Grant Read on the source and Write and Rename on the destination.

Call `await aiws.buckyos.command('file.copy', {resource: 'handoff', sha256, size})` with a lowercase 64-digit SHA-256 and optional byte size. Check `state === 'completed'`, digest and size before signing. Progress reports `bytes_copied`. On reconnection the host inspects the partial file and checks both ledgers. A matched destination can be reused. Old job profiles grant no process execution. On `COMMAND_REBIND_REQUIRED`, verify any in-flight operation, migrate to explicit grants and republish.

## Running it by hand

`deno run --allow-read=. --allow-write=output lib/run.js` in the stage directory runs the macro on the snapshot and writes `output/.aiws/results.json`; `aiws.sql`, `aiws.ai.*` and `aiws.zone.fetch` need an executor's bridge (`--bridge`, the hosted runner: `buckyos aiws run-program`).

## Example

```js
export default async function main(aiws) {
  aiws.declare({ inputs: { sales: ['Month', 'Sales', 'Status'] }, ai: { complete: { max_calls: 2, max_tokens: 2000 } } })
  const { rows } = await aiws.sql(`SELECT "Month", round(sum("Sales"), 2) AS "Sales", count(*) AS "Orders"
    FROM sales WHERE "Status" <> 'Unsettled' GROUP BY 1 ORDER BY 1`)
  aiws.result.table('monthly', rows, { key: ['Month'], fields: { Month: 'date', Sales: 'decimal', Orders: 'number' } })
  const total = Math.round(rows.reduce((s, r) => s + r.Sales, 0) * 100) / 100
  aiws.facts({ total, months: rows.length })
  aiws.check('total', rows.every((r) => r.Sales >= 0), { total })
  const { text } = await aiws.ai.complete({
    system: 'Write two sentences of commentary. Use only the numbers in the facts.',
    prompt: `Facts: ${JSON.stringify({ total, months: rows.length })}`,
  })
  aiws.result.text('commentary', text)
}
```
