<!-- source: doc/zh_CN/aiws-for-code-agents.md blob: 99b6525ac94e38ee4ebf7a39527cdfc167558e9f -->
# AiWorkspace: a higher abstraction for code agents

This is an opinion article. Its argument: having a code agent (an Agent that writes code) write an "app that runs" from scratch is already easy; the hard parts are deployment, data, permissions, collaboration and long-term maintenance. AiWorkspace turns these parts into platform capabilities, so a code agent works against a higher-level abstraction and only has to produce fewer, more reliable things. It is written for developers building apps on BuckyOS and for people who design how Agents work. After reading it, you should know which deliverables a typical small app breaks down into in AiWorkspace, which platform mechanism backs each of them, and which scenarios this approach does not suit.

For the mechanisms of AiWorkspace itself, see [AiWorkspace](aiworkspace.md); this article cites only what the argument needs.

## An app that runs is not an app you can use

Give a code agent the sentence "build a team task board that totals each person's hours and writes a summary every week", and a few minutes later it hands over a front end, a back end and a database schema, and they run fine locally.

Only then does the real work start:

- Deployment: a server, a domain name, certificates, a process supervisor, logs.
- Data: designing tables, writing migration scripts, making backups; and what happens to existing data when a field is renamed or a constraint is added.
- Permissions: login, and telling apart who can see, who can change, and who can only submit their own entry.
- Collaboration: when two people change the same record at the same time, whether the later write overwrites the earlier one.
- AI: the weekly summary calls a model; where the model's key is kept, whose account the cost goes to, how to retry on failure.
- Maintenance: months later, a metric definition needs to change, and the Agent that wrote the code has long forgotten the context; after dependencies are upgraded, will the old code still run.

Each item usually means the code agent writes one more layer of code, and every line it writes has to be maintained by someone. The more code, the more places for errors, and the more the next Agent taking over has to read.

## A different deliverable

AiWorkspace's approach is to change what a code agent delivers: not an app, but a few things in a workspace.

| Layer in a traditional app | Who handles it in AiWorkspace | What the code agent produces |
| --- | --- | --- |
| Server, domain name, certificates, processes | The user's own Zone and the system service `aiworkspace` | Nothing |
| Database, transactions, migrations, backups | The workspace's tables and commits | The table's field definitions |
| Login, permissions | Permission entries by path | A few permission rules (optional) |
| Simultaneous editing, conflicts | Commit merge rules, rich-text CRDT | Nothing |
| Front-end UI | Standard controls; an extension control when they are not enough | A declaration file, or an HTML control that talks only to the host |
| Business logic, scheduled summaries | Wish blocks | A requirement, or a macro of a few dozen lines |
| Calling models | The initiator's own AICC account | One `aiws.ai.complete` in the macro |
| Distribution | PIKG packages, templates | One export |

The following sections explain item by item why these deliverables are fewer and more reliable.

## Data: field definitions instead of database code

In a workspace, the table is the database. An Agent creates a table by committing an `entity.create` operation (`doc.commit`); it can also import a ready-made spreadsheet (the Agent command `import_table`), or place a standard control and let it create the table. After that, adding fields, writing data and querying can all be done from the command line, for example:

```bash
buckyos aiws table field-add "/data/tasks" --name hours --type number --workspace $WS
buckyos aiws sql 'SELECT "owner", sum("hours") FROM "/data/tasks" GROUP BY 1' --workspace $WS
buckyos aiws table field-add "/data/tasks" --name parent --type object_ref --record-of . --workspace $WS   # a reference to a record of the same table
buckyos aiws table tree "/data/tasks" --parent parent --workspace $WS                   # tasks now have subtasks
buckyos aiws table base-date "/data/tasks" --date 2027-03-24 --name departure --workspace $WS  # dates can be written D-3
```

Field type, required, unique and default value are checked by the kernel on every write, whether the write comes from the UI, an Agent, an import or a control. Currency fields carry a currency code, and amounts are exact decimals; to-dos and calendars have the standard tables `buckyos.todo@1` and `buckyos.calendar@1` registered by the kernel, whose business rules (such as a start time no later than the end time) the kernel checks. An Agent does not have to write validation code, and cannot write data that bypasses validation either.

Changing the structure needs no migration script: `table.migrate_field` converts existing values by rule and reports which values could not be converted. Every write is a commit with an idempotency key; overwriting changes must carry the version they read, and if someone else has changed it already, they conflict instead of overwriting silently. If an Agent writes something wrong, `doc.undo` can undo it.

This means the Agent's output in the data layer comes down to field definitions, and the platform guarantees that "the data is consistent".

## UI: most of the time you don't write it

In many scenarios the standard controls are enough. To-do and calendar are official controls with public contracts, and an Agent can place one on a canvas with a single command:

```bash
buckyos aiws place todo --workspace $WS --surface <canvas>
```

At placement, the data is decided by the bindings the control declares (the to-do control has no `on_bind` of its own and follows the default rules): if the workspace has no to-do table, one is created; if there is exactly one, it is bound directly; if there are several, the caller has to specify one. The new table, the control and the bindings go into the same commit.

When a custom UI is needed, the simplest is a declarative control, which runs no code at all. The count card in `src/frame/aiworkspace/examples/hello-controls/` has only two files: `component.json` declares that it takes a table as the `tasks` binding and has two properties, `label` and `accent`; `declarative.json` has three lines:

```json
{ "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
{ "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
{ "kind": "bar",    "label": "By status", "bind": "tasks.status" }
```

When a script really is needed, write an HTML control, but the script talks only to the host object `aiws`:

```js
aiws.input('task').props().then(render)                              // read the bound record
aiws.watch('task', () => aiws.input('task').props().then(render))    // redraw when someone else changes it
done.onclick = () => aiws.record('task').set({ status: 'done' })     // writes go through the host
```

Writes go through the host, so permissions, locks, undo and conflict detection are all handled by the host and run as the current user; the control code contains no token and no API address.

Building is transactional: a successful `buckyos aiws build <dir>` is one commit, and every instance on the canvases uses the new implementation at once; a failure commits nothing and returns diagnostics with file and line numbers. If the new interface would break existing instances (for example, a required binding is renamed), the build fails and lists the affected instances. What the Agent gets is a clear error, not a fault discovered after going live.

## Logic: requirements become a macro you can rerun

"Total each person's hours every week and write a summary" is, in a traditional app, a back-end job, a timer and some code that calls a model. In AiWorkspace, it is a wish block:

1. Analyze: the model reads the workspace and determines the inputs (which fields of the task table), the outputs (a summary table, a paragraph of text) and the acceptance checks, forming the task contract.
2. Code: writes the macro according to the contract and test-runs it; it is saved only when the checks pass.
3. Run: every later run only executes the saved macro, with no model loop.

A macro is a very small JavaScript module, with boundaries enforced by the host:

```js
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['owner', 'hours'] }, ai: { complete: { max_calls: 1, max_tokens: 1000 } } })
  const { rows } = await aiws.sql('SELECT "owner", sum("hours") AS "hours" FROM tasks GROUP BY 1 ORDER BY 2 DESC')
  aiws.result.table('by_owner', rows, { key: ['owner'], fields: { owner: 'text', hours: 'number' } })
  aiws.facts({ total: rows.reduce((s, r) => s + r.hours, 0) })
  const { text } = await aiws.ai.complete({ prompt: `Summarize in two sentences: ${JSON.stringify(rows)}. Cite only the numbers given.` })
  aiws.result.text('summary', text)
}
```

These few dozen lines are reliable because they can do very little:

- They can read only the declared inputs and fields. Fields are fixed by ID at coding time, so renaming a table or a field does not affect runs; if a declared field is deleted or changes type, the wish block shows "Needs coding" instead of reading empty values and computing wrong results.
- Set computations go to `aiws.sql`, which runs over the snapshot of this run, with limits on time and rows.
- They cannot access the network outside the Zone, cannot read the clock and cannot write the workspace directly. Results are handed to the host; at the end of the stage the service plans them into one commit, writes it and records the versions of the inputs they were based on.
- AI calls have declared limits, and answers are cached by content; if a number in the text appears neither in `aiws.facts` nor in a result table, the user is alerted.
- The level of each acceptance check (`aiws.check`) is set by the analysis stage: an error-level check that fails means this run writes nothing.

When the input data changes, the results show as out of date (`doc.freshness`), and the user just clicks run again. Run records are kept in the wish block and can be rolled back if the user is not satisfied. The Agent's output shrinks from "a service" to "a verified program with clear boundaries".

## External data: fetching apart from using

When external data is needed, fetching it and using it become two separate things. A data source in a workspace is a table with a `source`: it is read-only for people and Blocks, only a refresh writes it, and each refresh is one commit. When an external website needs a login, pagination or parsing, an Agent writes a sync task that writes the results in the `aiws.sync.v1` format to `/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`, and the data source points to that file. Records get stable IDs from their primary keys; fields that a refresh deletes or changes the type of are reported, and the wish blocks that read them go back to "Needs coding".

In this way, the fragility of scraping is shut inside the sync task, and when it fails the workspace keeps the last valid data; the macro that consumes the data stays deterministic and can be verified offline.

## Permissions and collaboration: no need to write them

Permissions are a property of the workspace, not part of the app code. Entries give or deny capabilities such as `read`, `append`, `update`, `delete`, `structure` and `run` by path; the subject can be a single user or Agent, a logical group defined in the workspace (whose members can be BuckyOS user groups, contacts with a given tag and so on), or a fixed group such as `@guest` or `@all`. Several common needs have ready-made mechanisms:

- Sign-up sheets, votes: declare a text field as `submitter`, and the service fills in the submitter automatically; people with only the append right can change and delete only their own entry.
- Letting others run but not change: give the `run` capability. The identity a macro runs as never exceeds the person who triggered it, and `acl.bind_macro` can bind a group as an upper limit.
- Sharing: a manager creates a share entry for a logical group (`ws.create_entry`, or `ws.issue_share` when inviting through the system), and the other party joins through the entry (`ws.join_entry`). An entry can give read, comment or edit; `manage` and `run` cannot be shared this way.

Simultaneous editing is handled by the commit merge rules: appending operations merge automatically, overwriting operations detect conflicts by version, and rich text merges with a CRDT. When several people refresh the same wish block at the same time, only one result is accepted. None of this needs a single line of code from the Agent.

## Deployment: in the user's own Zone

A workspace runs in the user's own Zone; there is no server side for the Agent to deploy and look after. The data stays in the user's storage, and AI calls are charged to the AICC account of the user who started the run (a hosted run is executed by that user's own Agent and is also charged to them), so the developer does not have to keep model keys for users or pay for their usage.

Distribution is at document level too: `buckyos aiws ext-export … --pikg` packs controls into a PIKG package, and `buckyos aiws template export` packs canvases, data structures and controls into a template. Others install it into their own control library and use `template create` to get a workspace of their own. A copied wish block runs with the models of the other party's Zone: the macro names a usecase (such as `llm.code`), which the other party's AICC routes to an actual model. So the goal of reproduction is that the flow runs and the output structure matches the agreement, not that it is identical word for word.

## Maintenance: small deliverables, explicit upgrades

Months later, when the metric definition needs to change, what the Agent taking over has to read is: the table's field definitions, the wish block's task contract and its few dozen lines of macro, and the control's `component.json` and `AGENT.md`. All of these are in the workspace and can be read with `buckyos aiws cat`, `read` and `stat`, without depending on the original author's session history.

Upgrades are explicit:

- A workspace keeps the control definitions it uses and their source snapshots, so upgrades of the system or of the control library do not quietly change existing documents.
- `buckyos aiws ext-upgrade` brings a new version from the library into the workspace, with migration rules when the interface narrows; `--dry-run` first lists what will change in each instance.
- When several people change the same control, `pull` gets the baseline, and `build` refuses with `BUILD_BASE_STALE` when it finds that the baseline is out of date, asking for a merge first; like git, it does not overwrite silently.
- When a macro no longer fits its inputs, the wish block reports the reason itself (`NEEDS_CODING` with the specific fields), and coding again starts from the existing macro.

## Costs and limits

This abstraction has its limits, and you should know them before choosing it:

- It suits data-centric work: forms, reports, boards, schedules, organizing material, content production pipelines. High-concurrency public services, real-time games and programs that need custom network protocols do not belong in a workspace.
- A macro cannot access the network outside the Zone, and a single SQL query is limited to 2 seconds and 5000 rows. External data can come in only through data sources and sync tasks.
- Wish blocks currently run only when triggered explicitly, with no automatic recomputation driven by data changes; credentialed hosted sync, and data source adapters and importers contributed by extension packages, are all still planned (see "Not yet implemented" in [AiWorkspace](aiworkspace.md)).
- The more the platform takes on, the less freedom the Agent has: data can be written only through the workspace's operations and validation, and UIs have to follow the host's contract. This trade-off is deliberate: the constraints buy auditability and undo.
- By convention, an HTML control reads and writes only through the host, but it runs with the same origin as the workspace page, and the iframe is not a security boundary. So HTML code has to be written, or confirmed as trusted, by someone with the `manage` permission before it runs automatically when others open it (see [AiWorkspace](aiworkspace.md#permissions)). If a declarative control will do, don't write HTML.

A workspace is not the only option. When you need your own back-end process or want to port an existing program, BuckyOS supports other types of app too; see [App types: which one to build](../sdk/app-types.md). But for needs like "a team task board", having the code agent produce a workspace instead of an app means it has much less to write, and what it does write is easier for the next Agent to understand and take over.

## Implementation

- `src/frame/aiworkspace/examples/hello-controls/`: the declarative, HTML and composite control examples cited in this article
- `src/frame/aiworkspace/aiws/`: the macro host and writing guide (`README.md`), standard control contracts (`contracts/`)
- `src/frame/aiworkspace/core/`: the kernel: table validation and standard tables (`standard.rs`), field migration, permissions (`access.rs`), freshness
- `src/frame/aiworkspace/store/src/ext.rs`: control building, baseline checks, packing, installation, upgrade
- `src/frame/aiworkspace/server/src/source.rs`: data source refreshes and sync tasks
- `src/frame/aiworkspace/server/src/wish/`, `src/frame/aiworkspace/store/src/wish/`: wish block orchestration and run records
- `src/frame/desktop/src/app/aiworkspace/`: the browser executor (`executor/`) and the control host (`ui/extensions/`)
- `src/tools/buckyos-agent/commands/import_table.ts`: the Agent's table import command
- `../buckyos-websdk/cli/modules/aiws.ts`, `aiws_place.ts`: the `buckyos aiws` command line and the placement flow
- `../buckyos-websdk/src/aiws_bind.ts`: default binding rules at placement

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [BuckyOS AI Workspace layered architecture](<../design/workspace/BuckyOS AI Workspace 分层架构.md>): how the two kinds of AI (the Agent that builds a workspace and the wish block) divide the work, and what should be kept after cloning
- [Blocks, composite controls and the standard library](../design/workspace/kernel/05-Block控件与标准库.md)
- [Task execution and AI](../design/workspace/kernel/08-任务执行与AI.md)
- [Extension packages, import and templates](../design/workspace/kernel/09-扩展包导入与模板.md)
