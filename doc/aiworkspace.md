<!-- source: doc/zh_CN/aiworkspace.md blob: 71f39e0cb65862da4a9a6db093ba2c7879c7a86b -->
# AiWorkspace

AiWorkspace (AI workspace, aiws for short in the code) is the structured workspace in BuckyOS that people and Agents edit together. It looks like an online document, with tables, rich text, free canvases, mind maps, to-dos and calendars; inside, it is a versioned, permissioned, programmable object space, where Agents and programs can read and write every object as precisely as people can. This article covers the AiWorkspace data model, controls and the standard library, wish blocks (an Agent carries out a request and writes the results back), extension packages and templates, permissions and resources, and the external interfaces. It is written for contributors who want to understand how it works, and for developers who want to write controls, templates or automation for it. After reading it, you should know what objects a workspace contains, how a change is committed, and how a wish block goes from one sentence to a program that can run again and again.

For why AiWorkspace is a good development target for code agents, see [AiWorkspace: a higher abstraction for code agents](aiws-for-code-agents.md).

## What AiWorkspace is

A common way to bring AI into office work is to have a model generate an Office file or a piece of HTML directly. The result is one-off: data and presentation are mixed together, changing one number means generating it again, and nobody can tell who changed what or which version of the data a result is based on. AiWorkspace chooses to define the document itself first:

- A document is a tree of objects. Tables, records, rich text, images and every Block on a canvas are entities with stable IDs and names.
- Every change is a commit. Edits people make in the UI, commands from Agents and write-backs from programs go through the same operations and validation, and can be undone and traced.
- Data and presentation are separate. The same table can be shown as a table, a board, a calendar and a chart at the same time; presentation settings do not pollute the data.
- AI output has a provenance. The results a wish block writes back record the versions of the inputs they are based on; when the inputs change, the results show as out of date.

AiWorkspace runs in the user's own Zone. Its data is kept in the Zone's storage, and AI calls go through the Zone's AICC (AI Compute Center, see [AI OS overview](aios-overview.md)).

It consists of these parts:

| Part | Location | Role |
| --- | --- | --- |
| Data kernel | `src/frame/aiworkspace/core/` | Pure logic: object model, operation planning and validation, permission checks, the wish block contract. It does not access the network or files, and can be compiled to WASM to run in the browser |
| Storage | `src/frame/aiworkspace/store/` | SQLite document store, object retention, control library, wish block run records |
| Service | `src/frame/aiworkspace/server/` | System service `aiworkspace`: kRPC interface, upload and download, authentication, wish block orchestration |
| Macro host | `src/frame/aiworkspace/aiws/` | The host that runs wish block programs, and the API documentation shown to models |
| UI | `src/frame/desktop/src/app/aiworkspace/` | The AiWorkspace app in Desktop (web UI) |
| Command line | `buckyos aiws` | Entry point for Agents and scripts |

## Data model

### The workspace and its two trees

A workspace has its own `workspace_id`, name and owner. Its content is split into two trees, attached under fixed system nodes:

- Data tree `data`: tables, rich text, records, asset references, annotations, wish blocks, control definitions and other data entities, which can be organized in folders.
- Canvas tree `surfaces`: canvases (called Surface in the code) and canvas folders. What sits on a canvas is Blocks, groups and controls.

Each canvas has a matching content folder (in the system folder `canvas-content` under `data`), where data newly created on the canvas goes by default. Every entity has a path: for example, `/data/Sales` is a table and `/surfaces/Journal/2026-11/11-13` is a canvas. Links point to entities by ID, so moving or renaming an entity does not break them.

Data and canvases are split into two trees so that the same data can appear on several canvases and in several Blocks, and deleting a Block does not accidentally delete data that is still in use elsewhere.

### Entities and values

The main types of data entity:

| Type | Description |
| --- | --- |
| Table | Has field definitions and records. Field types include text, number, exact decimal, currency (with an ISO 4217 currency code), date, single select, multiple select, person, object reference (to an image, a canvas, or one record of a table), JSON object and others; fields can have constraints such as a default value, required and unique; an option can carry a colour and an icon |
| Record | A set of named properties, suited to one profile or one set of parameters |
| Rich text | Structured body text; Loro CRDT incremental updates let several people edit it at the same time |
| Asset reference | Points to a file or image in the Zone's storage; the bytes are not copied into the document |
| Annotation | Comments and sticky notes anchored to an entity, a range or a quotation |
| Wish block | A request together with its analysis, program and run records (see below) |
| Control definition | The definition of an extension control and a snapshot of its source |

A table can also declare a business schema. `buckyos.todo@1` (to-dos) and `buckyos.calendar@1` (schedule) are standard tables registered by the kernel: their field IDs, types and business rules are fixed and checked by the kernel on commit, and the standard to-do and calendar controls and Agents all read and write this same kind of table.

A table has two more declarations of its own. Both are data: every view, control and Agent sees the same thing.

- Tree tables. A table declares a reference field into its own records as the "parent" (`payload.tree`), and its records then have levels: subtasks under a task, entries under a section. A table view shows them in tree order and can fold them; what is folded is each person's own. On commit the kernel refuses a cycle and a tree deeper than 32 levels.
- Base dates and relative dates. A table can declare a base date (`payload.base_date`, say "departure"), and its date and time fields may then hold `D-3` (three days before the base date) or `D0T09:15` (09:15 on the day). What is stored is always the relative value: changing the base date rewrites no record, and while the base date is not set, or the reader cannot read it, the value shows as `D-3` and no date is guessed. The base date can be written on the table or point at a value elsewhere in the workspace, so that several tables share one departure day.

Every entity has a plain-text rendering: a table is CSV, rich text is Markdown. An Agent reading a workspace can read an entity like a file (`doc.read`, `buckyos aiws cat`), and can also run SQL queries against tables directly (`doc.query`, `buckyos aiws sql`).

### References

Relations between objects are all explicit references, registered by the kernel: a Block points to the data it shows (`source_ref` or the named bindings `bindings`), a control instance points to its definition (`def_ref`), a composite control's definition points to the definitions it depends on (strong reference `def_dep`), and an asset reference points to an object in storage. An entity that is strongly referenced cannot be deleted; data created by a control belongs to the control (`owns`) and is deleted together with it.

The inputs of a wish block, the preconditions of a commit and the dependency records of a result all have to state exactly which part of an entity they depend on. For this the kernel defines a fixed set of selectors: the whole entity, the definition of one field, all values of one field, one record, one cell and so on, each with its own version number. When only an unrelated column has changed, a result that depends on another column is not judged out of date.

### Commits and collaboration

A commit is a set of operations that takes effect atomically. The operation catalog `schemas/operations.json` has 40 of them, for example `entity.create`, `tree.move`, `table.insert_records`, `table.set_values` and `richtext.apply_update`. Each operation has a merge category: operations such as appends and creations merge automatically when they are concurrent; operations such as overwrites and structural changes must carry the version they read (`expect`), and if that version has changed they conflict, so nobody else's change is silently overwritten.

On the server, each workspace has a single writer. A commit is first planned and validated on an overlay, then written in one SQLite transaction together with a history record; this history record is also the idempotency record and the change feed. Submitting again with the same idempotency key returns the result of the first submission.

The log is "apply-only": besides the normalized operations, each commit records the rows it actually wrote. A replica in the browser (the same kernel compiled to WASM) applies these rows directly without planning again, so the server's planning logic can be upgraded without affecting replicas. `doc.get_changes` and `doc.wait_changes` provide the change feed, from which the UI updates in real time.

Undo (`doc.undo`) compensates with the inverse operations each commit stores; versions (`doc.list_versions`, `doc.restore_version`) and checkpoints (`doc.checkpoint`) can take the workspace back to an earlier state. An import or a wish block run, however large, is one commit; a commit larger than the limit of a single request is uploaded by the client in segments (`doc.stage`) and then committed as a whole.

### Storage and recovery

```text
<service data directory>/workspaces/<workspace_id>/doc.sqlite     the portable document
<service data directory>/workspaces/<workspace_id>/local.sqlite   local state such as grants, share entries, locks and wish block runs; never exported
<service data directory>/trash/                                   deleted workspaces, kept for 30 days
```

Objects such as assets, snapshots and versions are stored in the Zone's NamedStore and kept by bindings in the workspace owner's buckets (`user/aiworkspace/<owner>/assets`, `objects`, `exports`); objects without a binding are reclaimed by the storage (see [Kernel: RDB, DFS and NamedStore](kernel-storage.md)).

A workspace can be exported as a whole (`doc.export`), imported (`ws.import`) and cloned (`ws.clone`). The document format version is `1.0`: within the same major version, only additions that older implementations can ignore are allowed; stores and packages in older formats are rejected (`UNSUPPORTED_VERSION`) and are not migrated automatically.

## Blocks, controls and the standard library

### Block

Each visible unit on a canvas is a Block (a Cell in the code). What a Block stores is: which renderer to use (`view.type`), which data to show (bindings), its own configuration overrides, its position and its layer. It does not copy any business data. The same table can be shown by several Blocks in different ways.

A canvas has one of two layouts: the free canvas (items are placed by coordinates, and can be rotated and connected) and the flow page (laid out from top to bottom like a document).

### Controls and composition

A Block is responsible for how one node looks; a control (Block-control) is responsible for the organization, layout and container-level operations of a group of Blocks. Whether child Blocks have to be arranged is the dividing line between the two. A control has two kinds of child: user content placed in slots, which are real, persisted Blocks; and projected children that the control generates for each data item (each record, each directory member), which are not persisted. For example, in the board mode of the to-do control the cards are projections of records, and dragging a card changes the record's `status`; in a composite control the cards are real Blocks, and dragging a card changes the Block tree.

Before a control is placed on a canvas, the data it binds has to be settled. The host handles this with two events: `on_bind` goes from parent to child, and each control decides its own bindings; `on_init_control` goes from child to parent, and the parent control checks that its children are all ready. The default rules are: a binding that is already given is used as it is; otherwise the parent control's data is used; otherwise the host looks for acceptable data in the workspace. If none is found, only standard tables (to-dos, schedule) are created automatically, and anything else fails to be placed; if there is exactly one, it is bound directly; if there are several, a person chooses. The new data, the control and the bindings go into the same commit. An Agent goes through the same process with `buckyos aiws place`; when a person has to choose, it reports `NEEDS_UI` and says which binding is missing.

### Standard library

The built-in Blocks and controls are standard implementations of the host contract. Shipping with the system gives them no extra permissions, and they are also the reference for extension developers:

| Category | Contents |
| --- | --- |
| Basic display | label `label` (shows a constant or a bound value, with formats such as date, number and countdown), media, sticky note |
| Graphics | shape, Frame (region), connector, ink |
| Complex editing | table, rich text, record |
| Controls | mind map `mindmap`, composite control `composite`, to-do `todo`, calendar `calendar`, PDF Frame (header and footer for printing) |
| Extension hosts | `declarative` (declarative rendering), `html` (HTML rendering) |
| AI | wish block |

The to-do and calendar controls have versioned public contracts (`aiws/contracts/todo.json`, `calendar.json`), which declare properties, bindings, gestures and notes for Agents in the same shape as an extension control's `component.json`. `control.describe` returns this contract, and from it an Agent learns how to use the control.

A to-do can have subtasks (the to-do table is a tree table), people it is assigned to (a person field, several people) and its own look per status (icon, colour, whether the title is struck through); "not applicable" (`skipped`) counts as closed but not as done. A to-do's due date and an event's start and end can be relative to the base date; the calendar lists what has no base date yet under "<base date name> not set", where the base date can be set in place.

### Extension controls

Developers can write their own controls. One source directory is one control, of one of three kinds: declarative (`declarative`: a JSON file interpreted by the host, no code runs), HTML (`html`: HTML, CSS and JavaScript that run in the viewer's browser and read and write data through the host object `window.aiws`) and composite (`composite`: describes only the layout and slots; the children are real Blocks). `component.json` declares the control's identity (author DID plus name), properties, named bindings, events, actions and dependencies; `AGENT.md` is written for Agents.

`buckyos aiws build` builds a source directory into a control definition in the workspace, saved in the document together with a snapshot of the source. A successful build is one commit, and every instance on the canvases that refers to the definition renders with the new implementation at once; a failed build commits nothing and returns diagnostics. Control event handlers (writing data, running a wish block and so on) run only in the canvas's run mode, and the executor is the person who clicked.

For the directory format, the host API and the full steps from building to publishing, see [AiWorkspace extensions](../sdk/app-aiws-extension.md); examples are in `src/frame/aiworkspace/examples/`.

## Wish blocks: write a request, an Agent carries it out

A wish block is a cell in the workspace: the user writes a request, for example "total the sales by month and write a short comment", and an Agent turns it into a task that can run again and again, with the results written back to the workspace. What sets it apart from "asking the AI once in a chat box" is that the task's inputs, outputs and program are all kept in the document: when the data changes, you click run again, without describing the requirement again and without having the model redo the work every time.

### Three stages

| Stage | What it does | Output |
| --- | --- | --- |
| Analyze `analyze` | The model reads the workspace (read-only tools: outline, find, read, SQL query) and determines the request, inputs, outputs and acceptance checks | The task contract: named inputs, the output agreement, checks and their levels |
| Code `code` | Writes the program (the macro) according to the contract and test-runs it until the checks pass | The macro: source code and a declared manifest |
| Run `run` | Executes the saved macro on the current data, with no model loop | Results: tables, text, records, images, HTML, control instances |

At the end of each stage, the service writes the output directly; there is no "preview, then confirm" step. If you are not satisfied, go back a stage and redo it, or roll back by run record (`proc.rollback`). If the analysis cannot find the inputs it needs, the run fails and its record lists what is missing; the user binds the inputs in the wish block's properties and runs the analysis again.

The macro's input fields are fixed by ID at coding time, so renaming a table or a field does not affect runs; if a field the macro reads is deleted or changes type, the wish block goes back to "Needs coding". The main status is the first of these that holds, in this order: "Needs analysis", "Needs coding", "Waiting for data", "You cannot read its inputs", "Cannot run", "In progress", "Results out of date", "Up to date". For a wish block that has never run, "Results out of date" shows as "No results yet".

### The macro's boundaries

A macro is a JavaScript module (`program/main.js`) that can use only the `aiws` object provided by the host (API in `src/frame/aiworkspace/aiws/README.md`):

- It first declares with `aiws.declare` the inputs and fields it reads, the AI capabilities it uses and their limits, and the Zone paths it accesses. What is not declared cannot be read.
- Set computations use `aiws.sql`: one read-only SQLite query on the declared input tables, over the snapshot of this run.
- AI calls use `aiws.ai.complete`, `aiws.llm.map`, `aiws.ai.image` and `aiws.ai.video`. Answers are cached by content, so the same request costs nothing in the next run.
- It can read only resources of its own Zone (`aiws.zone.fetch`, which allows only GET, HEAD and the declared path prefixes); it cannot access the network outside the Zone, and it cannot read the clock (the date comes from `aiws.request`).
- It does not write the workspace directly. It hands results to the host (`aiws.result.table`, `text`, `record`, `file`, `html`, `control` and so on); at the end of the stage the service plans the results into one commit, writes it and records the dependencies.

### Who executes

The service neither calls models nor runs programs. Each stage is completed by an executor:

- Local execution (the default): the initiator's browser. The macro runs in a Worker inside a hidden sandboxed iframe, with no same-origin rights and with CSP forbidding network access; it can call `sql`, AI and Zone reads only through a restricted message bridge.
- Hosted execution: the initiator's own Agent. The Agent claims the run with `buckyos aiws run-claim`, gets the stage directory with `run-files`, executes the macro in a restricted Deno subprocess with `run-program` (it can only read the stage directory, only write to `output/`, and only reach the Zone host on the network), and finally hands it back with `run-report`.

With either executor, AI calls are charged to the initiator's own AICC account. The identity a run uses to read and write the workspace is the "macro identity": by default it is the person who triggered the run, and a wish block can also be bound to a logical group, whose intersection sets an upper limit for the macro (`acl.bind_macro`). The write scope never exceeds the intersection of the macro identity and the output declaration.

When several people refresh the same wish block at the same time, the commit that applies the results carries preconditions (the inputs people can edit, and the wish block's own `last_run`); only one result is accepted, and the others get a conflict. A data source refreshed during the run does not count as a conflict: the results are written as usual, record the version they read, and immediately show as out of date.

### Freshness

Every result a wish block writes carries a dependency record: which wish block, which run, and which version of which inputs it read. `doc.freshness` compares these versions with the current data and returns `current`, `stale`, `upstream_stale`, `unavailable` or `unknown`. A result the user has edited by hand is overwritten by the next run; the run record says so, and the edit can be recovered by rolling back. The user can also choose to keep the manual edit and register it again against the dependencies of this run.

### Data sources

Wish blocks consume only data in the workspace. External data first becomes a data source in the workspace: a data entity with a `source` that says where the data comes from. The source can be a URL (the service makes one GET without credentials), another workspace in the same service, a file in the owner's home, or the owner's contacts (`source.bind_contacts`). Only the workspace owner can set, change or remove `source`. A data source is read-only for people and Blocks, and only a refresh writes it: `proc.start` runs the program `source.refresh@1`, and the service fetches the data, compares it and submits one commit. A refresh interval can be set (no shorter than 15 minutes); scheduled refreshes run as the owner. External data that needs a login, pagination or web-page parsing is written periodically by an Agent's sync task to a file in the owner's home (`/home/<owner>/agents/<agent_id>/sync/<task_id>/out.json`), and the data source points to that file.

> **Planned (partly implemented):** Data sources that the owner's Agent refreshes with credentials (`auth_mode: hosted`) can currently only be registered: scheduled refreshes skip them, and a manual refresh still fetches without credentials. AIWS extension packages cannot contribute data source adapters yet.

## Extension packages and templates

### Control library and extension packages

Each user has their own control library (an Agent uses its owner's library), and workspaces bring in controls from it. Controls are distributed as PIKG packages (app type `aiws`, see [App layer: app categories](app-layer.md)). A package goes into the control library; it does not run as an app and does not create a service. There are two ways into the library:

- Installing a package file: done by a Zone administrator, either through the control panel's installation flow or with the administrator's own `buckyos` command-line session; the administrator's read-write Agent can install packages whose risk level is not high.
- Saving your own controls: any user can save controls and templates built in their own workspaces directly into their own library (`from` of `ext.install`), without a package file.

When controls are brought in (`ext.import`), dependencies come first, and everything is written in one commit. When the library gets a new version, the definition in a workspace does not change by itself; it has to be upgraded explicitly (`ext.upgrade`), with migration rules if the interface narrows, and the configuration and content of instances are kept. A document carries the control definitions it uses and their source snapshots, so an exported or cloned workspace does not depend on the original author's environment, and upgrades of the system or of extensions do not quietly change controls that are already saved.

### Templates

A template is a snapshot: the chosen canvases, the data they reference and the control definitions they use, plus parameters and the tables to empty, distributed with a control package. A template can create a new workspace (`ext.create_from_template`) or add its canvases to a folder of an existing workspace (`ext.add_from_template`). The template package that comes with the system, `paper.buckyos.bns.did`, provides paper templates, which create a new canvas for each issue of a topic; the Goal skill `topic_desk` of Jarvis, the built-in Agent template, uses them to publish issues.

### Import

Desktop can import draw.io, PDF, Office (docx, pptx), tables (CSV, xlsx, SQLite, pasted tables) and OPML and Markdown outlines. The table and Office import modules are shared with the Agent commands `import_table` and `import_office` (`src/tools/buckyos-agent/`).

> **Planned:** Installing import extensions through PIKG, a unified import pipeline of "detection, candidates, wizard, loss report", pasting objects across workspaces (today a copied Block can be pasted only in the same workspace, and the system clipboard carries only text and file references), and registering and aggregating template instances are not implemented yet.

## Permissions and resources

### Permissions

Permissions are set by path. Each entry allows (allow) or denies (deny) a set of capabilities on the whole workspace (path `/`) or on a subtree:

| Capability | Meaning |
| --- | --- |
| `read` | Read |
| `append` | Append, for example add records to a table |
| `update` | Change |
| `delete` | Delete |
| `structure` | Change the structure, for example add fields or change a canvas's toolbar |
| `comment` | Comment |
| `export` | Export |
| `manage` | Manage, for example change permissions or trust HTML code |
| `run` | Only run the task a wish block has defined, without changing it |

A capability is decided by the level closest to the entity that mentions it (the entity, each of its ancestors, the workspace). Within one level, the more specific subject takes precedence (single subjects, then logical groups and `@creator`, then `@guest` and `@all`); within the same rank, deny takes precedence; if no level mentions the capability, it is denied.

The subject of an entry can be a single subject (a DID of a user, an Agent and so on, a guest, a share link), a logical group defined in the workspace, or one of the fixed groups `@all` (anyone who can enter the workspace), `@guest` (anonymous guests) and `@creator` (the entity's creator). Members of a logical group can be single subjects, BuckyOS user groups, contacts with a given tag, or any unrestricted account. The owner `@owner` needs no entry and always has every capability; `@all` and `@guest` cannot be granted `manage` or `run`, and `@creator` cannot be granted `manage`. An Agent with no configuration of its own in a workspace is judged as its owner. There is no field-level or record-level authorization; the exception is that a table can declare a field as "submitter", and then people who have only the append right can change and delete only the records they submitted themselves, which suits sign-ups, votes and the like.

Permissions are managed through the `acl.*` interface and `buckyos aiws acl` and `acl-edit`. You can ask why someone has or lacks a capability (`acl explain`), and every change has an operation record. Share links are share entries (`ws.create_entry`, `ws.join_entry`) and can grant only read, comment or edit. The service authenticates each request itself, with the session token issued by verify-hub (see [Permissions and privacy](permission-and-privacy.md)).

HTML controls and HTML pages generated by wish blocks run in the workspace page with the same origin. The iframe isolates only styles and crashes; it is not a security boundary: by convention the code reads and writes through the host, but what it can actually do goes beyond its bindings. So writing HTML code requires `manage`, and the definition is marked trusted when it is written; a viewer's browser automatically runs only trusted code, and untrusted code runs only when the viewer opens it. When a control is brought in from a template, it is trusted directly if the package's risk level is low or the person bringing it in manages the definition; otherwise it waits until someone with `manage` confirms "Trust this control".

### Resources

- Storage: every object a workspace holds is a binding in the owner's bucket. An upload is staged for 24 hours, kept for as long as it is referenced, and after deletion kept as history for `history_retention_days` (30 days by default). The usage ledger (`usage` in `ws.get_info`) is updated with every commit; when a quota is set (`quota_bytes`), commits, uploads and exports over the quota are rejected (`QUOTA_EXCEEDED`), with a note on how much can be reclaimed.
- Traffic: the bytes fetched by data source refreshes count against the traffic quota (`traffic_quota_bytes`).
- AI: the AI costs of a wish block are borne by the initiator's AICC account; the numbers of calls, tokens and items a macro declares are limits for each run.

## Presentation and printing

Free canvases can be presented: a presentation path (`buckyos.show-path`) goes through Frames and viewports (`buckyos.viewport`) in order, and a presentation session (`show.*`) lets the audience follow the presenter. Presenting does not rewrite document data. A public-class session (`session.*`) additionally copies out a dedicated running workspace, with an invitation link and voice (UDP port 4122, see [Paths and ports](../sdk/enterprise/paths-and-ports.md)).

Printing means exporting a printable PDF: the service generates a print package (`print.package`) and hands it to the `media.page` task of the Workflow service, which outputs the PDF with the headless Chromium in the extension tool package ext-core. Free canvases are paginated by presentation path, flow pages are paginated automatically, and the PDF Frame control provides headers, footers and page numbers. Fonts come from the extension tool package `ext-fonts`; the administrator chooses which font families to download.

## Interfaces

### Service

AiWorkspace is the system service `aiworkspace`. It listens on `127.0.0.1:4120` and is reached through the gateway path `/kapi/aiworkspace`; the protocol is kRPC (see [Kernel flow: kRPC end to end](flow-krpc.md)). Each workspace also has its own address, `aiws-<workspace_id>.<Zone host name>`: it opens that workspace's page, and published content (`ws.publish`) is also reached there. Methods are grouped by prefix:

| Prefix | Purpose |
| --- | --- |
| `ws.*` | Workspaces: create, find or create by name (`ws.ensure`), list, import, clone, delete, share entries, publish, personal work state |
| `doc.*` | Reading and writing documents: `doc.commit`, `doc.read`, `doc.list`, `doc.find`, `doc.query`, `doc.outline`, the change feed, undo, versions, freshness, export |
| `acl.*` | Permission entries, logical groups, queries and explanations, operation records |
| `control.*` | Control catalog and contracts; import and export for controls such as mind maps |
| `ext.*` | Extension controls: build, export, pack, install, bring in, upgrade, templates |
| `proc.*` | Runs: start, claim, heartbeat, stage tools, report, cancel and roll back wish block runs and data source refreshes |
| `asset.*` | Asset import, preview authorization, media stream addresses |
| `show.*`, `session.*`, `print.*` | Presentation, public-class sessions, print packages |
| `presence.*` | Who is viewing this workspace (in memory only) |
| `user.*` | Personal preferences across workspaces |
| `source.bind_contacts` | Binds the owner's contacts as a data source |

The JSON Schemas for the commit operation catalog, references, component manifests, templates and so on are in `src/frame/aiworkspace/schemas/`.

### Command line

`buckyos aiws` is the main entry point for Agents and scripts: browsing and reading by path (`ls`, `find`, `grep`, `cat`, `read`, `stat`), SQL queries (`sql`), writing tables and rich text (`table`, `text`), creating canvases and Blocks (`new`, `add`, `place`), permissions (`acl`, `acl-edit`), controls and templates (`build`, `pull`, `ext-export`, `library`, `ext-import`, `ext-upgrade`, `template`), and completing wish block runs as an executor (`run-claim`, `run-files`, `run-program`, `run-report` and others). `buckyos command describe aiws <command>` gives a machine-readable description of the arguments.

### Browser

The AiWorkspace app in Desktop calls the service through the WebSDK and keeps a replica in the browser: the same data kernel compiled to WASM applies the change rows sent by the server, and local changes that are not confirmed yet are shown on the replica first.

## Not yet implemented (planned)

Besides the planned items marked in the sections above, the following designs have a settled direction but are not implemented yet:

- Apart from wish blocks, there are no standalone macros (scripts with an entry point and parameters that act on a workspace or a canvas); control event handlers, actions declared by extensions and macros have not yet been unified into one catalog of actions with parameters and results.
- Wish blocks run only when triggered explicitly; there is no automatic recomputation driven by data changes.
- Formulas are evaluated for display by the front end, not by the server: the editor cannot take formula input directly yet, and materialized results are not checked for staleness.
- An optional "flow state" working mode and a suggestion area.
- Immutable publishing, and registering workspace content in the user's content library.

## Implementation

- `src/frame/aiworkspace/core/`: the data kernel: object model, operation planning and validation (`plan.rs`), permissions (`access.rs`), standard tables (`standard.rs`), trust marks of definitions (`types.rs`), freshness, the wish block contract
- `src/frame/aiworkspace/store/`: SQLite storage, object retention, permission entries (`acl.rs`), control library and packaging (`ext.rs`), templates (`template.rs`), print packages (`print.rs`), wish block runs (`wish/`)
- `src/frame/aiworkspace/server/`: service process, kRPC dispatch, authentication, data sources (`source.rs`, `contacts.rs`), wish block orchestration (`wish/`), control installation (`ext.rs`), presentation (`show.rs`), public-class sessions (`session.rs`), presence (`presence.rs`), printing (`print.rs`), workspace pages (`pages.rs`)
- `src/frame/aiworkspace/aiws/`: macro host, macro writing guide, analysis and coding prompts, standard control contracts
- `src/frame/aiworkspace/wasm/`: the kernel used by the browser replica
- `src/frame/aiworkspace/controls/`: layout and projection logic of controls
- `src/frame/aiworkspace/import-*/`, `src/frame/aiworkspace/print/`: import modules and printing
- `src/frame/aiworkspace/schemas/`: protocol schemas and the operation catalog
- `src/frame/aiworkspace/examples/`: control package examples
- `src/frame/desktop/src/app/aiworkspace/`: the AiWorkspace app in Desktop; `executor/` is the wish block executor in the browser, and `ui/extensions/` is the host for extension controls
- `src/kernel/buckyos-api/src/aiworkspace_client.rs`: service name, port, default settings and client
- `src/kernel/workflow/src/functions/media/`: `media.page`, used for printing
- `src/tools/buckyos-agent/commands/import_table.ts`, `import_office.ts`: the Agent's import commands
- `../buckyos-websdk/cli/modules/aiws.ts`, `aiws_place.ts`: the `buckyos aiws` command and the placement flow
- `../buckyos-websdk/src/aiws_bind.ts`: default binding rules

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [BuckyOS AI Workspace kernel design](../design/workspace/kernel/README.md): index of the kernel design, state domains, gaps with the implementation
- [Data model and references](../design/workspace/kernel/02-数据模型与引用.md)
- [Commits, collaboration and recovery](../design/workspace/kernel/03-提交协作与恢复.md)
- [Data sources, publishing and sync](../design/workspace/kernel/04-数据源发布与同步.md)
- [Blocks, composite controls and the standard library](../design/workspace/kernel/05-Block控件与标准库.md)
- [Task execution and AI](../design/workspace/kernel/08-任务执行与AI.md)
- [Extension packages, import and templates](../design/workspace/kernel/09-扩展包导入与模板.md)
- [Permissions, resources and retention](../design/workspace/kernel/11-权限资源与保留.md)
- [Interface governance and acceptance](../design/workspace/kernel/12-接口治理与验收.md)
- [Core design of the BuckyOS AI Workspace implementation](<../design/workspace/BuckyOS AI Workspace 实现的核心设计.md>)
- [BuckyOS AI Workspace layered architecture](<../design/workspace/BuckyOS AI Workspace 分层架构.md>)
