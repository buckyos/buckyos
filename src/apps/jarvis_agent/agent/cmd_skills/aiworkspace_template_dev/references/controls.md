#### Build, import and upgrade controls
Start with `component.json`, its entries and `AGENT.md` in a local or Zone folder. Full contracts in `src/frame/aiworkspace/README.md` and `schemas/{component,composition,migration,template}.schema.json`. Check `buckyos aiws <verb> --help` for flags.
Set `ME` to the owner's name, `WS` to the source workspace and `OTHER_WS` to the destination. At each step, substitute the IDs returned by the preceding command. `DIR` may also name a Zone folder. For a composite skeleton, add `--composite` to `pikg init`.

```bash
buckyos pikg init /tmp/kpi --owner "did:bns:$ME" --kind aiws-controls --source ./aiws
DIR=/tmp/kpi/aiws/controls/kpi
buckyos aiws build "$DIR" --workspace "$WS" --dry-run
buckyos aiws build "$DIR" --workspace "$WS"
# DEF is the returned def_entity_id. Pull the workspace version to a local folder.
buckyos aiws pull "$DEF" --workspace "$WS" --out "$DIR" --local
buckyos aiws ext-export "$DEF" --workspace "$WS" --out ./pack --name kpi-pack --version 0.1.0 --install
buckyos aiws library list
# PKG_ID and IDENT (<author_did>#<name>) are the library entry.
buckyos aiws ext-import "$PKG_ID#$IDENT" --workspace "$OTHER_WS"
# DEST_DEF is the imported definition ID. Preview an upgrade after the library changes.
buckyos aiws ext-upgrade "$DEST_DEF" --workspace "$OTHER_WS" --dry-run
```

For a template, set `SURFACE` to the chosen surface ID and `TABLE` to the table whose rows should reset. Use the installed package ID from `template list`.

```bash
buckyos aiws template export --workspace "$WS" --surfaces "$SURFACE" --id team-board --title "Team board" --param team_name:string:Team --reset "$TABLE" --out ./tpl --name team-kit --version 0.1.0 --install
# a template made to be added as canvases: --category canvas (or paper); --meta '{"kind":"…"}' keeps notes with it
buckyos aiws template export --workspace "$WS" --surfaces "$SURFACE" --id weekly --title "Weekly issue" --category canvas --out ./weekly --name weekly-kit --version 0.1.0 --install
buckyos aiws template list
buckyos aiws template create "$TEMPLATE_PKG_ID#team-board" --title "Red team" --param team_name=Red
buckyos aiws template create "$TEMPLATE_PKG_ID#team-board" --workspace "$WS" --parent /surfaces --seed red-2611 --title "Red team" --param team_name=Red
```

#### Run a macro from a canvas button

To author a simple macro in Desktop, use **+** beside **Macros** in data mode or **New macro** in the button picker. Enter a name and a JavaScript module with `export default async function main(aiws)`. The saved wish has a dynamic output contract, empty inputs and no AI, Zone or command grants. Saving does not execute the module. Editing the code alone preserves the existing manifest.

Create a `buckyos.cell` with payload `{"view":{"type":"button"},"title":"Refresh totals","on":{"click":{"kind":"wish","wish_id":"totals"}}}`. Replace `totals` with the ID of a wish that holds a macro. Omit the title to use the macro name. Use numeric dimensions on a free canvas (for example 160 × 44). Include the wish in the template export, using `--data` if needed. The button takes one click handler and runs only the saved macro in run mode. Existing execution permissions and confirmation steps apply. To clear the binding, use `entity.set_props` with `key:"on"`, `props:{"click":null}` and the current per-property revision.

#### Place a sticky note wall

On a regular canvas, create a blank sticky note and its `note` Cell together so the user can type after
placing it. Supply text or a picture when posting to a wall or setting `notify_all: true`.

Use `buckyos aiws controls describe sticky-note-wall` for the layout rules. Create a `buckyos.container` under
the surface with `{"kind":"sticky-note-wall","layout":{"mode":"free"}}`. To make this the target of the general
note shortcut, set the surface’s `config.default_note_wall` to the wall reference. Keep `action:"note"` targeted
at the surface. For a phone wall set the same reference in `config.extend_to_edges` and include
`"viewport":{"anchor":"top-left","device":"phone","fill":"primary","w":1000,"h":740}` in its placement.

To post, create an annotation in the surface content folder and place its Cell in a single `doc.commit`.
A child with payload `{"view":{"type":"note","version":2},"source_ref":{"entity_id":"note-id"},"slot":"s0"}`
uses placement `{"x":"auto","y":"auto","w":176,"h":192}`. Choose a free slot, starting at s0.
On `SLOT_CONFLICT`, reread the wall before retrying the whole commit. Preserve IDs when retrying.
For an existing discussion add only the Cell. Keep one copy per wall. A linked record stays on the annotation.
For a move use the Cell's `struct_rev` and leave the annotation alone. Reuse `slot_hint` on restore only if free.
Check access to the wall, content folder and source. A user with comment rights may place and move their own notes.

In Team Trip 0.1.25, post on `notes-wall` under `page-tips`. Keep preference records in `tips` and
their view in `tips-1`. Existing instances need a separate upgrade preview on a copy (see `sharing.md`).

#### Start a team trip with dates pending
For a Desktop creation request, take `WS` from `obj://aiworkspace/<workspace_id>` in the message and proceed to `content.md`. To create a trip from scratch, inspect the installed scene in the owner’s library. If missing, identify the matching package and installation source. A new trip has five canvases and no Day pages.

```bash
buckyos aiws template list --schema "https://ndn.buckyos.org/schemas/team-trip/v*"
buckyos aiws template schema team-trip.buckyos.bns.did#team-trip
printf '%s' '{"destination":{"name":"Kyoto"},"month":"2027-04","days":"5","team_size":"Four adults and a baby","team_type":"Family with grandparents","accounting":"on","currency":"JPY","note":"Leave time for naps"}' |
  buckyos aiws template create team-trip.buckyos.bns.did#team-trip --title "Kyoto" --data -
```

Save the returned `workspace_id` as `WS`. Check the installed schema. Current `month` accepts a season such as "next spring", a month, or YYYY-MM. Older versions can require YYYY-MM. Keep approximate dates approximate. Supply `days` as a string from "1" to "999" and preserve the owner's words for `team_size`, optional `team_type` and `note`. For `accounting:"on"`, pass a three-letter uppercase currency code. Respect an explicit choice. If the local currency is unclear, ask which to use. For `accounting:"off"`, omit `currency`.

A destination and a nonempty `members` array also suffice. A name alone goes on the roster. Only supply a verified `user_id` or `did` when the person should join `companions`. Inspect the returned group bindings, including skipped entries. When known at creation add `"dates":{"start_date":"2027-04-03","end_date":"2027-04-07"}`. Both fields are required together and the end must be on or after departure.

Use the live `trip/summary` row for subsequent changes. Review orders, published days and relative deadlines with the organizer in Prepare before changing D0 or the reference time zone. Plan, events and to-dos share that base. The original scene data remains a snapshot. See `content.md` for an on-demand Day. The workspace template creates another independent trip each time.

#### Build and pull changes
`build --id-seed <seed>` chooses stable definition and directory IDs on a clean build. Place and bind the instances before exporting a template. Include all required definitions and dependencies from `ext.export` with `purpose:"package"`, and keep their host versions and digests consistent with the manifest. `build --watch` rebuilds a Zone folder on save only where the Zone reports file changes; the current file service does not, so it ends with `UNSUPPORTED` and builds nothing. Run `build` again after each change. One build can send up to 4 MiB total inline. If its source exceeds that, the client uploads the largest files first and sends references. Zone files already stored as objects go by reference. `pull` retrieves source from a workspace definition, including wish-made HTML. `.aiws-build.json` tracks the base. On `REVISION_CONFLICT`, `BUILD_BASE_STALE` or `BUILD_BASE_REQUIRED` pull, merge and build. `build --force` applies the supplied source over the workspace version. `BUILD_FAILED` lists `data.diagnostics` with file, line, code, instances and dependents; it commits nothing. `DEP_MISSING` requires building/importing the dependency first.

#### Define and place
`component.json` (manifest version 7, accepts 1–6) names `ident:{author_did,name}` (name matches `[a-z0-9][a-z0-9._-]{0,63}`), `kind`, `title`, `entry`. Declarative entry is JSON, HTML uses `{html,css?,js?}`, composite uses `composition.json`. Include `config_schema`, `bindings` (accepts/required/many/schema_id), `default_size`, `catalog`, `agent`, `assets` and `deps` as applicable. Filenames are relative with no dot-prefixed components. `accepts` and `allow_no_source` apply to render controls. Use `src/frame/aiworkspace/examples/control-examples/` for examples.

- **Render.** An instance is `buckyos.cell` with `view.type`, `def_ref.entity_id`, named references or lists in `bindings`, `config` overrides and `on` handlers. Declarative items bind `sum:amount`, `count`, a field, `props.<key>` or `<binding>.count`. HTML uses `aiws.input(name)` and `aiws.context.config`. Check `aiws.asset` exists before getting an asset blob URL. Writing HTML control code needs manage. A wish-generated HTML result is trusted automatically only when its run identity manages it; otherwise a manager sets `trusted:true`.
- **Composite.** A container lays out real child Blocks in named slots with `layout` (stack/grid/fixed), `slots` (accepts/min/max/placement), and `chrome`. `{{config.<key>}}` interpolates properties. See the content reference for instance and clone operations.
- **Events and actions.** Declare typed `events` in the manifest. With `host_api:3` use `aiws.emit(name,params)`, declarative `button.emit` or composite `events.from:{slot,event}`. A handler is a write on a binding (`recordSet`, `upsert`, `setMarkdown`, `toggle`, `addOptions`), a wish, open or notify. `{{event.<param>}}` and `{{config.<key>}}` interpolate arguments. One click runs one Commit with that person's rights; reloading never replays. Toolbar `actions` give `id,title,modes,needs,run`. `run` also supports `config` with `{{now}}` and `forward` to `aiws.on("action:<id>",fn)`. `host_api:4` adds `onConfig`, `serverNow`, `userState` and `mediaUrl`. With `host_api:7`, `mediaUrl(binding, member?, {purpose:"thumbnail",width,height})` is a still sized for that CSS box, `{purpose:"inline"}` the ≤720p MP4 of a video or GIF, and `input(name).bytes({purpose:"thumbnail",width,height})` the still's bytes; each is `null` when there is none yet. Use them for anything shown small or played by itself, and the original only for a viewer. Composite projections lay out labels/shapes/assets derived from records, folder members, counts or viewer. Media slots use `{pos_ms,at_ms,playing}`. `visible.from:"first_open"` is per-viewer presentation, not access control.
- **Binding and initialization.** Version 5 composite `on_bind` runs parent to child and can pick one/many/all, inherit `from_parent`, or create a standard/custom table or directory. `on_init_control` runs child to parent and can require children or return a declared action. HTML `host_api:5` can use `on_bind:"script"` / `on_init_control:"script"`; handle `aiws.context.role === "bind"` in `behavior.js` before touching the DOM. Handle `bind`/`init_control`, use `ctx.given`, `parent`, `decls`, `defaults`, `find`, `read`, `canCreate` or `dialogs`. Return bindings/creates, `null` to cancel. `buckyos aiws place <def or ident> --workspace <ws> --surface <canvas> [--bind …]` runs without dialogs or HTML script: supply required bindings (`NEEDS_UI`) and run the returned `then` actions.
- **Concurrent edits.** Change one `config`, `bindings` or `on` property with `entity.set_props {entity_id,key,props:{<name>:value|null},expect:{<name>:rev}}`. `key_revs["p:<key>.<name>"]` gives the revision (0 if absent). Add a definition `rev` precondition against stale builds.

#### Summary card renderers

For field selection, colours, moving the amount or putting actions in a menu, use the [card settings](content.md#data-types-and-imports). Use a renderer for row-dependent layouts. Keep the Table Block and its query, sorting, selection and tree behaviour intact.

1. In Desktop, choose summary cards and start from the current fields or edit a copy. Preview several records before saving. Preview is read-only. Building a copy requires workspace management rights and creates a new trusted definition, even when its use is personal.
2. For a reusable package copy `src/frame/aiworkspace/examples/card-renderer/` and change the identity in `component.json`. Keep the HTML control envelope with `host_api:8` and entries `card.json`, `render.jsx` and `card.css`. A minimal `card.json` is `{"card_renderer":1}`. Declare extra roles there, e.g. `"roles":{"billing":{"types":["select"],"required":true}}`. Bind them by visible field ID in `config.card.renderer.fields`.
3. Write a pure `function render({ row, isChild, Field, Amount, Action, DefaultCard })`. Branch on option IDs such as `row.kind`. Return a single element or `<DefaultCard />`. Use `<Field name="thumbnail" />` for images, `<Amount />` for a payment or quote, and `<Action name="fold" />`, `more` or `open` for host actions. Object references expose only presence. Use classes, theme variables and `@container (max-width: 320px)` for narrow cards. The card worker has no HTML bridge, DOM, network, arbitrary scripts or event handlers.
4. With Desktop dependencies installed and Node.js 24, run `node src/frame/desktop/scripts/build-card.mjs <dir>` from the repository root to regenerate the optional compiled program. Run `buckyos aiws build <dir> --workspace <ws>`. Apply the returned definition ID to the full summary card via `renderer: {entity_id, version:1, fields}`. When importing the control separately use the new local ID. A canvas template carries the definition with the Block.
5. Check a child and a parent, zero payment, missing fields, a narrow viewport and a reader with no write access. Verify an unavailable definition and an invalid row fall back to usable built-in cards. Remove only `renderer` to restore the built-in layout.

#### HTML host API 8

Declare `host_api:8` in a manifest 7 control. This frame runs with `allow-scripts` and a restricted resource policy. Use the host bridge and handle an older host’s static fallback. Verify `aiws.context.interactive` and the current binding’s capabilities before offering actions. Wait for a viewer action before requesting changes. The service checks the caller again.

- Expose individual Surface parameters with `expose:true`. Use `aiws.params.get()` and subscribe with `aiws.params.watch(async () => render(await aiws.params.get()))`. `set({session:2})` and `reset(["session"])` change only this reader’s choices. `aiws.input("sessions").records()` reads record IDs, revisions and field-ID values through the bound selector.
- For a phone outline, check `aiws.outline?.set` and keep an in-frame range picker on older hosts. Register or replace the tree with `await aiws.outline.set({title, nodes}, activate)`. Each node has a unique stable `id`, a `title`, and optional `subtitle`, `badge`, `color` (#RRGGBB), `selected`, and `children`. Add optional `tabs: [{id, title, nodes, empty}]` after the main outline. Node IDs must be unique across tabs. Use `lines` on a node for a card with a title and up to three detail lines. Only a tap on the row calls `activate(id)`. Use `await aiws.outline.clear()` to restore the default tree. Reading the workspace outline still uses `aiws.outline()`.
- For image cards, use `image: {binding, record, field}` for an image reference field or `image: {binding, member}` for a directory image. Both require a readable whole-entity binding in the current workspace. The host shows a thumbnail with the title, first line and optional `marks: [{label, color}]`. Set `layout: "media"` on the node for a thumbnail on the left and a title, up to three detail lines, `subtitle` and wrapping `labels` (an array of strings) on the right. On media cards, `marks` sit at the top left of the image. Use `badges: [{label, icon}]` for up to two indicators at the bottom left. Supply a label for screen readers. Supported icons are `sight`, `food`, `transport`, `lodging`, `shop`, `branch` and `bookmark`. Missing or unknown icons show the label. Set `disabled: true` for unavailable targets. Tab `filters: [{title, options: [{id, title}]}]` match nodes whose `tags` contain every selected ID. Use distinct IDs across groups. Filtering only affects the drawer.
- For trees use `await aiws.input("sessions").records({dateField:"day"})`. A tree table Block can opt into date sections with `config.tree_date_field` and an ascending date sort. Set `stop_fields.view_order` on a bound map to preserve that order. Skip context-only ancestors in projections. Get insertion values with `await aiws.input("sessions").sibling(recordId,"before","day")`. Recheck adjacency, then pass record and table revision preconditions as the third argument to `aiws.submit` outside a context action.
- Use `aiws.context.did` when present. Keep the login principal distinct. `await aiws.groups()` reports visible group IDs, names, membership and available rosters. A null roster means unknown. Open the workspace settings with `aiws.openPermissions()`. After `aiws.watch("$notes", refresh)`, check that each notice still refers to a readable note before displaying a headline. Open its discussion with `aiws.openNote(entityId)`.
- On hosts offering `aiws.openCommandGrants`, an online workspace owner (`aiws.context.owner`) can open the host permission dialog from a click with `await aiws.openCommandGrants(repos)`. The optional list of up to 50 `owner/repo` names suggests repositories for new bindings. Let Desktop suggest devices and accounts from the selected Agent's runtimes. Keep device IDs, profile IDs and OS accounts out of the template. Only the owner can choose scopes and confirm publication in the dialog. Opening it does not indicate approval.
- To review an existing macro, pass the name of a control event directly bound to a single `kind: "wish"` action as the second argument to `aiws.openCommandGrants(repos, event)`. The dialog then covers that macro alone. For a published owner macro whose draft commands all have GitHub or coding device grants, it lists missing repositories by resource. For one with commands such as `external.run` or `file.copy` it lists the commands to bind, with no repositories. The publication review opens after the owner saves. Other macros sharing a changed grant need separate publication. Older hosts ignore the second argument.
- Keep GitHub and coding operations on separate resource aliases. Let the owner enable each independently. A local OOD can serve both roles through one assigned runtime and account with distinct profiles. The Zone owner reviews each grant by Agent, workspace, role and repository list. Never call `node.aiws_job_set` from a control or macro. Coding jobs require manual triggering. Reserve shared identities for trusted code.
- Declare a typed event for a record ID. Map it in `on` to `{"kind":"open","surface":{"entity_id":"agenda"},"destination":{"entity_id":"events-view"},"binding":"sessions","record":"{{event.record}}","reveal":true}`. The target must belong to the declared Surface and use the binding’s source. `params` may set exposed target parameters. Check access again if a previously available target disappears.
- In a table-backed HTML destination register `aiws.on("record", ({record, occurrence, nonce}) => reveal(record))` before `aiws.ready()`. Handle requests from an `open` action or a linked map. Keep the requested ID until data arrives, expand ancestors and scroll to the matching visible row.
- In interactive HTML, bind whole local entities. Use `await aiws.input("photos").thumbnail(name, 140, 140)` for an image data URL or null. On a click, `aiws.previewFiles(dirId, names, start)` opens a file from the list in a bound directory or one referenced by a source row's `object_ref`. With an activity table as `source_ref`, `aiws.addPhotos(recordId)` queues selected files in the bound `photos` directory with an activity link and requires `append`. A second argument can select the origin or destination record ID from a bound `places` table.
- When `aiws.context.canComment` is true, a click can call `aiws.addComment("places", recordId)` to open a draft on a readable whole local table binding. The viewer needs `comment` on the canvas content folder and saves the note in the host editor.
- Bind `footprints` to a `buckyos.footprint@1` table referencing the activity table in `source_ref`. Enable `config.item_fields.checkin` for `aiws.openVisit(recordId)` or `mine` for `aiws.openVisit()`. Check for `append` on the footprint table before offering check-in. Let the viewer confirm a visit.
- A Surface can declare `config.context_actions` with a `record`, `calendar` or `discussion` entry `{instance:{entity_id},source:{entity_id},record_id?,title?}`. An array selects the first matching source and optional record ID. Set `title` on a source-wide record entry for a row menu shortcut. A trusted HTML instance handles the matching `aiws.context.action` using `kind`, `source` and applicable `record`, `date` or `note`. Read only bound data or the current annotation. Direct submissions in an action can set values, add or remove rows in bound tables. The template supplies the meaning of each action. Quick items under `config.toolbar.zones.quick.items` can target a `form`, `upload`, `note` or `footprint` activity.
- Use `aiws.confirm(text)` for review, `aiws.copy(text,true)` to copy a draft and open the Agent panel where available, and `aiws.chooseCover()` to bring up a manager’s picker. A copied prompt still needs the user to send it.
- For trusted interactive controls with `config.agent_tasks:true`, feature-detect `aiws.sendToAgent(text, requestId)`. Describe the task and scope before sending. Invoke it once per user click on a button. Let the viewer cancel before invoking it. The host adds the workspace, block and request ID and sends directly to the viewer's Agent. On delivery it opens the Jarvis conversation and resolves to true. Failures reject the call. Check results separately. Reuse the same ID on a transport retry. Use `aiws.focusBlock(id)` where available to jump to a readable Block on this canvas.

#### Migrations, packages and templates
Changing a required property, binding type, slot, event or parameter can affect existing instances/dependents. Migrate with `--migration m.json` (`{"<ident>":{config|bindings|events:{rename,drop,fill},slots:{rename,move}}}`); the build updates instances atomically. A package can carry its own migrations: `ext-export --migrations m.json` (`{"<ident>":[{"from":<old version>,"config":{…},…}]}`) writes them into the manifest, and `ext-upgrade` applies the one from the version the workspace holds when you give no `--migration`. `ext-upgrade` includes dependencies, may report `unchanged`, and refuses local modifications (`EXT_LOCAL_CHANGES`). `ext-upgrade --force` replaces those local edits with the library version. `EXT_IDENT_EXISTS` on import means upgrade the existing identity. A newer version is the semantic-version greater one: the library refuses the same version with other content and a lower one (`LIBRARY_PACKAGE_INVALID`, `data.version_rejection`), so raise `--version` with every change.

`--install` saves what you export straight into the library (`ext.install {from}`; not a package file). `--pikg` writes a `.pikg` file (`ext.pack {workspace_id,entity_ids,package:{name,version,title?}}` does the same in your exports bucket): installing one is `library install <file.pikg>` (your owner's library). As the read-write Agent of a Zone administrator you install it yourself when it is not high risk; say where the file came from with `--source message|link|zone_file|upload` (and `--referrer <did>`). A package nobody in the Zone signed counts as coming from outside when an Agent installs it, whatever the source: with HTML controls it is then high risk (without them it stays low). Sign a package you packed with your own Agent key first (`buckyos pikg sign <file.pikg> --as-agent`: self-signed, low risk); never sign one you received. `PASSWORD_REQUIRED` (`[install:password_required]`) installed nothing: do not retry, put the file where your owner can open it and ask them to install it (the system installer asks for their password). A read-only Agent, or the Agent of an owner who is not an administrator, installs none (`PERMISSION_DENIED`). `library remove` of a package file follows the risk recorded at install the same way; what you saved with `--install` you may always remove. For a package with many or large files, set `"format": "dir"` on `sub_pkgs.aiws` in `<out>/dapp_meta/pikg.json` and run `buckyos pikg build ./dapp_meta` and `pikg pack ./dapp_dist` there again: files a library already has from an earlier version are not written again. Either form holds at most 256 MiB and 4096 files; in `dir` form a file over 32 MiB is refused.

`template export` captures selected surfaces, shown data/controls and `--data` entities, excluding presentation paths, sessions and personal content. `{{params.<k>}}` in titles, configs, wish prompts, records, table text and rich text is replaced at creation (in rich text keep the whole placeholder in one format), and in the names of tables, fields and other objects (a taken name gets a number). `--reset` clears selected tables. `--category` says how it is used: `workspace` (default; a new workspace, with the permission design — groups, entries, macro bindings — when you manage the source workspace) or `canvas` / `paper` (canvases added into a workspace; `paper` follows `src/frame/aiworkspace/schemas/paper-template.md`). `--meta` keeps a JSON object (≤ 4 KiB). Reserve `meta.migration` for explicit legacy conversions. As an Agent you have no library of your own: `library list|remove` and `template list|create` use your owner's (`library list` answers `owner`), so what you save with `--install` is what your owner sees in AI Workspace; the packages the product preinstalls (`origin: system`, e.g. `paper.buckyos.bns.did`) are there too. Each `template create` (`ext.create_from_template`, only a `workspace` template) creates an independent workspace owned by the caller (an Agent's owner) and records the package, template and version it came from (`info` → `from_template`). A newer version of the package never changes what was made from an older one by itself: `ext-upgrade <def>` upgrades a control that came with a template like an imported one, and leaves the canvases and data as they are. Check `template list` (each template's `category`), then create and inspect a workspace from the result.

For Desktop’s New workspace gallery, supply a clear title and description. Use `--meta '{"topic":"travel"}'`, `--meta '{"topic":"development"}'`, or `--meta '{"topic":"demo"}'` for the Travel, Development, or Demo filter. The preinstalled Development template `vibe-coding.buckyos.bns.did#vibe-coding` uses background macros with `commands` after the workspace owner grants each operation and publishes the macro. It starts with empty work tables and a setup wizard on the main canvas. The owner can skip setup and create requirements manually. Include the empty requirements folder in the template export using `--data`. A template carries macro definitions only: resource bindings, command grants, runners and schedules stay behind, and the new owner publishes again. Keep `--category workspace`. All includes every workspace template. Team Trip declares its Travel topic in the package metadata. Desktop follows `data.wizard.steps`. A bundled schema can supply the `x-buckyos:creation` annotation for localized steps, field controls and a reviewable prompt. Only the user's explicit **Create with Agent** choice sends the prompt, JSON inputs and the new workspace reference to the panel conversation. An optional `agent_request` with `table`, `kind` and localized `title` persists the request in the new workspace. Reuse the ID in the message when following [Trip planning requests](content.md#trip-planning-requests).

A scene template (a `workspace` template with `data`, manifest 7) needs data of a JSON Schema: `template list` shows it as `data.schema` (a URL; `--schema <url>` filters, `…/v*` is a version family) and `template schema <pkg>#<id>` answers the whole contract — `schema.dereferenced` (one document, `title`/`description` say what each field is), `wizard.steps`, `bindings` and `params`. Build the JSON from the conversation (people as `{name, user_id?|did?}`, dates `YYYY-MM-DD`), ask the owner only for what is missing, then `template create <ref> --data <file|->`. The CLI checks it first and answers `TEMPLATE_DATA_INVALID` with `details.problems` (`{pointer, keyword, message}`) without creating anything; params of the wrong type or unknown names are `TEMPLATE_PARAMS_INVALID`. The create API and CLI start no wish and send no Agent message. The service substitutes `{{data:/pointer}}` in titles, configs, records and rich text, adds accounts to the declared group (`to: group`) and writes array items to table rows (`to: table`). At creation `meta.setup` rules can omit Cells or optional table fields and set field defaults from input pointers (`when`, `equals`, `omit_cells`, `omit_fields`, `defaults`). The data is kept as a named object (`info` → `template_data {schema, obj_id}`). To make one, export with `--scene '{"schema":…,"wizard":{"steps":[…]},"bindings":[…]}'` (or a file) and `--schema-docs a.json,b.json` for documents the system lacks (a final version, v1 on, also needs `schema_obj_id`). The service knows `https://ndn.buckyos.org/schemas/{party,date-range,place}/v0.json`. Business schemas come from the package. The Team Trip generator sends `team-trip`, `party`, `place` and `date-range` via `template.schemas`. Include the full reference closure for offline use.

With `--workspace <ws> --parent <path or id>` (`ext.add_from_template`, structure on the parent) `template create` adds the template's canvases instead, under `/surfaces` or a canvas folder of a workspace you have, in one Commit: their Blocks, content folders, the data they show (copied under `data`) and the controls the workspace lacks; `--title` names the first canvas, `--param` fills `{{params.<k>}}`. Only a `canvas` or `paper` template (or one without a category) is added this way. Ids are remapped from `--seed`: a seed made from what the canvas is for (say topic, date and slot) makes a rerun write nothing and answer what the first run made, by the version it was made from (`created: false`). The answer names `root_id` (first canvas), `roots`, `ids` (template id → new id: fill the Blocks the template names, `ids.lead`, with `text replace <ids.lead> --all --file x.md` — the Block's id reaches its text — or `add --after`), `version`, `trusted_html` (`false`: its HTML controls run only after a manager trusts them, because the package is not low-risk and you do not manage them), `path` and, with a public origin, `url`.

#### Background macros

A template can request a media task through `aiws.declare({inputs:{},commands:[{id:"task.get",version:1,resource:"transcode",max_calls:1}]})`. Use `const {task} = await aiws.buckyos.command("task.get",{resource:"transcode"})` and return the allowed fields with `aiws.result.*`. The signed-in owner binds the task and permitted children to the resource, selects the Agent and limits under **Workspace → System commands and resources**, then publishes to named runners. A new workspace needs fresh grants and publication. Editing data cannot grant access. Scheduling requires explicit command and owner permission.

To let one entry run on several devices, declare one alias per device and a parameter that picks one: `params:{runtime:{type:"resource",command:"external.run",os:"windows"}}` (`os` is optional: `linux`, `macos`, `windows`). Call the command with `resource: aiws.request.params.runtime`. One approved alias is enough to publish. Only approved ones are offered, a single one is preselected, and a run never moves to another device.

The macro takes business inputs only. Never embed a CLI session, account, credential, executable, host path, script, environment or raw argument list in its data or source. `executor.exec`, arbitrary RPCs and macro management are unavailable. For preview, interruptions and writeback, consult `$OPENDAN_AGENT_ROOT/cmd_skills/aiworkspace_run/references/stages.md`.

#### Vibe Coding as an example

The preinstalled **VibeCoding 控制台** (`src/tools/buckyos-agent/aiws-packages/vibe-coding/console/`) has no HTML control: tables, notes, sample pages and buttons with front-end macros, and background macros that name commands and resource aliases only. Edit its canvases, samples and macros like any other content. Raise `console/app.json` whenever its content changes, then run `make.ts --refresh`: a library refuses other content under the same version. The project tool for devices is source beside it; its administrator installs it. An update of the package reaches the library only, existing workspaces stay as they are, and none is converted from 0.1.x. See its `README.md`.

The rest of this section is about workspaces of the 0.1.x workbench. Vibe Coding 0.1.23 uses `policy-data` for the product alias, version ID, preview and synchronized versions. `plan-data` holds the approved project snapshot and one record per repository in its JSON list. See `src/macros/project-lib.js`, `src/macros/start.js` and `src/workflow.mjs` in the template. Have the owner preview `upgrade.mjs` before applying the digest. Review customized drafts separately, register the old device root, verify grants and republish changed macros. A control upgrade alone leaves fields and drafts unchanged.

For opt-in Vibe Coding 0.1.26 declare `external.run@1` on `dev` with a single business request. The owner binds a prepared project tool and configuration. Pin the reviewed product commit and preserve the isolated `.aiws/prepare` contract. Preview the layout and check scope before syncing. Reuse the local checkout for analysis, development and verification. Grant delivery, GitHub and testing capabilities separately. Prefer an existing bucket reference or declare `file.copy@1` explicitly for the approved source and destination. Check the completed state, size and digest before testing or signing.

For older in-flight tasks, preserve the device, root, original hooks, task names and repository bindings. Resolve pending operations under their original IDs. Releases that depended on implicit imports require migration and fresh owner approval. Never translate an old job grant to Exec or copy execution rights into a template.

#### Front-end macros
A button that reads the page or asks before a background macro runs needs a front-end macro (`api_version` 5). Its source exports `contract` and `export default async function main(ui)`. It runs in the page of the person who clicks, with that person's rights and no network, AI or commands. The full API is in `sdk/zh_CN/app-aiws-ui-macros.md`. Copy from `src/frame/aiworkspace/examples/ui-macros/`.

- `contract`: `blocks` (`kind` is `text`, `record`, `records`, `form` or `output`; `shown:true` reads what the Block shows when nothing is selected), `dialogs` (`fields`), `backends`, `samples`, `tables`, `config`. A script can use only names listed there.
- The button binds the names in `on.click`: `{"kind":"wish","wish_id":"front","ui":{"blocks":{"list":{"cell_id":"todo-table"}},"dialogs":{"ask":{"cell_id":"ask-card"}},"backends":{"run":{"wish_id":"macro-run"}},"samples":{"task":{"entity_id":"task-sample"}},"tables":{"ops":{"entity_id":"operations"}},"config":{"agent":"codex"}}}`. A name left unbound disables the button.
- `await ui.callBackend("run", {todo: record.record_id})` starts one published background macro per click and answers `{run_id}` or `{cancelled:true}`. `ui.waitRun(run_id)` waits for it. Values are checked against the parameters of the published version.
- `ui.save({ops:[{key: run.run_id, fields:{…}}]})` writes declared tables; the same `key` is always the same row. When the background macro reports into that row too, let each write its own columns: a run never replaces a cell changed since it started (`REVISION_CONFLICT`). `ui.createPage("task", {key, title, params, rows})` copies a sample canvas or canvas folder in one commit; the same `key` answers the page made before.
- An HTML control can be the window: `aiws.on("dialog", ({fields, values, errors}) => values or null)`. It can also offer values: declare `outputs` in `component.json` (manifest 5, `{"level":{"type":"number","from":"config.level"}}`) and answer `aiws.on("output", ({name}) => value)`.
- Sample pages: set `payload.data_ownership` on tables in the canvas content folder to `own`, `fresh` (starts empty) or `shared`. Filter table views with `{"$param":"task"}` and give new rows their page with `config.create_defaults:{"task":{"$param":"task"}}`.
- Copying a canvas rebinds its buttons to the copied Blocks and tables. The macros stay shared. Another workspace needs its own grants and publication.

#### Wishes the Agent carries out without a macro
For work whose request changes each time, such as merging Issues into topics, set the wish's `program` to `language:"agent"` in Desktop (**由 Agent 直接做，不写宏**): the owner picks the tables it may update, the columns and the key. It adds and changes rows and never deletes any. It needs no command grants and is copied with its canvas. For the run itself follow `aiworkspace_run`.

#### Flow page with related tasks

Place a shared rich text Cell, a tree Table Block (`layout:"cards"`, `expand_depth:1`) and a Todo Block in order. Use `config.secondary` on the Surface for references to optional full-screen blocks with `viewport.fill:"alternate"`. In the table config put `related_todos:{source:{entity_id:"todos"},field:"booking",defaults:{category:"booking"}}`. Make the field a nullable record reference to the table. On the Todo Block bind `items` to that same todo source with a flat table query matching a nonempty reference or the chosen category. Set `fit_content:true` and `create_defaults:{category:"booking"}` on that Block.

For files, the table config accepts `attachments:{shared:{entity_id:"booking-files"},private:{entity_id:"private-files"}}`. Create the latter directory with `payload.meta.private:true`. A checked order source uses `buckyos.order@1` and an `order_source` mapping on the shared table. Include `paid` and `currency` mappings only when the team tracks expenses. Ask the user to link the original through the record form. Keep the HTML panel limited to shared progress and coverage.

#### Phone photo albums
Use a native `directory` Block over a readable `buckyos.dir` with `placement.viewport` set to `{"anchor":"top-left","w":390,"h":844,"device":"phone","fill":"primary"}`. Point the surface’s `config.extend_to_edges` at this Block. A minimal Block config is `{"layout":"photos","accept":"media","wall":true,"mode":"wall","group":"day","target":3,"mobile_album":{}}`. The phone uses a single wall and grid with one outline. With no `mobile_album`, on desktop, in print, or for `curated` and `fixed_day` views, the regular renderer applies. Older hosts ignore the optional properties and retain their regular directory and wall. No HTML host API version change is required.

- Bind `places`, `items` and `footprints` to local tables when available. Use `place_fields`, `item_fields` and `footprint_fields` for custom schemas. Set `tz` and a `base_date` date or `{entity_id,record_id,field_id}` reference. A hero uses `mobile_album: {hero:"hero", title_field:"title", end_field:"end_date"}`. The art slot comes from the active theme and both fields come from the base date record. With no readable image the first group moves up.
- For an existing second entrance give it a phone `alternate` fill, the same source and bindings, and `mobile_album.wall: {entity_id:"<primary-cell>"}`. Include both cell references in `extend_to_edges`. This entrance opens all photos and uses the primary Block’s wall, permissions and preferences. Keep these options on the relevant Blocks when other pages inherit album settings.
- Directory presets and `group` support `none`, `day`, `place` and `added_by`. The phone grid offers date or place and can filter by uploader and personal favorites. Capture dates use the album timezone and corrections, starting with day zero. Missing dates and places have separate final groups. The phone wall groups by place record ID and preserves manual `picks`, captions and frames. Automatic recommendations use `wall_sort`, optional `wall_filter` and `target` (three by default). Explicit removal adds an object ID to `wall_excluded` so automatic selection cannot immediately restore it. Pinning it again removes that exclusion.
- Mode, filters, appearance, positions and favorites are per-user workspace state. Upload needs directory append or update. Changing member links needs update or append on the uploader’s own files. Changing the wall needs update on its cell. Downloading needs export. Keep captions in `picks[].note`. Create an annotation only on send, with `target:{entity_id:"<directory>"}` and `range:{kind:"aiws/photo",object_id:"<media-object-id>"}`. This uses a live member of a native directory in the current workspace. A rename retains the thread and a replacement with different bytes has a different thread. The annotation parent must allow comments. Reading requires access to both the annotation and the media. Only enable photo comments when `dir.list` returns `photo_comments: true`. Older servers and mounted folders still support browsing.

#### Travel passport and timeline
Point two Table Blocks at the same footprint source. Set `config.layout` to `cards` and `config.item_style` to `footprint.passport` or `footprint.timeline`. Sort the timeline by `occurred_at` ascending. Bind the album and stamp directories as `photos` and `stamps`. Bind `footprints` on the photo directory, map and calendar. A place table also accepts `place.compact`. Hidden required columns fall back to ordinary cards. Device preferences take priority over the Block layout.

To add check-in actions to an activity Table Block, set `bindings.footprints` to the footprint table and include `bindings.photos` and `bindings.stamps` when available. Use entity references such as `{"entity_id":"visits"}`. The footprint table’s local `item` reference must target this activity table. Use the following Block configuration, adapting the field IDs to your tables.

```json
{"item_fields":{"checkin":true,"mine":true,"place":"place","origin":"origin","destination":"destination","kind":"kind","segment_kind":"transport","stamp":"stamp_id"}}
```

`checkin` adds the row, card and detail action. `mine` shows the viewer’s verified visits by DID. Moving activities use their two endpoints. Other activities prefer the origin and fall back to the place. On the activity form use `prefill_title_from:"place"` to suggest a title when the user picks a record and the new title is empty.

Use the same field IDs in the passport and timeline Blocks’ `config.visit_fields`, the quick footprint action’s `selection` and the activity Block’s `config.item_fields`. Include `timezone`, `end_timezone` and `place_title` where available. In `selection`, use `place` for the place table reference and `place_field` for the local field. Keep the `photos` and `stamps` bindings consistent across entry points. A person can choose quick check-in or the full form. Only the person can confirm their own visit. The generated postcard is stored separately from the finished stamp and optional photo attachment.

In the default place form, set `stamp:{field:"stamp_id",directory:{entity_id:"stamps"},prompt:"{{title}} ({{category}}) {{features}}"}`. Declare the text field and create the owner’s directory with `meta.footprint_stamps:true`. The optional prompt lets the owner request an image through the Agent and review it before selecting it. The owner may also upload or reuse an image. For place notes, map `theme.note_looks["buckyos.place@1"]` to a named `theme.styles` entry with `for:"note"` and a title. Writers can change the suggested look.

#### 画布参数和表格视图

例如，活动表 `events` 的 `session` 是数值列，`owner` 是人员列。为画布的 `config.params` 写入下面的声明，修改前先读取原值并保留其他项。修改声明和共享默认值需要画布的 `structure` 权限。

```json
{
  "embedded": true,
  "definitions": [
    { "id": "session", "expose": true, "title": "场次", "type": "number", "from": { "entity_id": "events", "field": "session" }, "default": 1 },
    { "id": "participant", "title": "参加人", "type": "person", "from": { "entity_id": "events", "field": "owner" }, "default": { "$viewer": true } }
  ],
  "defaults": { "session": 2 }
}
```

最多声明 8 个参数。类型可选 `number`、`text`、`date`、`select`、`record`、`person`。固定选项用 `options` 列表，成员可以是原值或 `{"value":1,"label":"上午"}`。动态选项用 `from`，模板优先使用能随实体重映射的 `entity_id`，也接受 `table`。选择项用选项 ID，记录用记录 ID，人员用账号 ID。

将下面的条件写到同一画布表格块的 `payload.filter`。改为 `{"$viewer":true}` 可固定为查看者本人，仅限人员列和 `_created_by`。切换成员不会改变权限。删除参数声明会使引用它的表格报 `VIEW_BROKEN`。

```json
{
  "op": "and",
  "args": [
    { "op": "cmp", "field_id": "session", "operator": "eq", "value": { "$param": "session" } },
    { "op": "cmp", "field_id": "owner", "operator": "eq", "value": { "$param": "participant" } }
  ]
}
```

`embedded:true` 适用于扩展自己提供参数界面的情况。去掉它后，也可以放置 `kind: "params"`、`layout.mode: "data"` 的容器作为参数条，支持浮动定位。按声明默认值、画布共享默认值、个人状态 `surface:<id>/params`、当前窗口链接 `?id=<surface>&p.session=2` 的顺序覆盖。清空选择会移除相应条件。新参数视图的导出内容要求 1.3 读取器。许愿格用 `{"kind":"table_view","cell_id":"events-view"}` 作为表格输入选择器，默认按共享值取数，运行证据的 `input_params` 记录生效值。服务的 `doc.read` 同样接受这一选择器和可选的 `params` 对象。CLI 的 `--param` 只作用于这次读取，`--params` 继续传 SQL 的占位符值。

```bash
buckyos aiws read events --view events-view --param session=2 --workspace "$WS"
buckyos aiws sql 'SELECT count(*) FROM v' --view events-view --param session=null --workspace "$WS"
```

地图、待办、日历中，绑定表的同时可用 `selector: {"kind":"table_view","cell_id":"events-view"}`，也可用 `selector: {"kind":"table_query","filter":...}`。地图、日历等数据控件、HTML、声明式控件及组合控件可在配置值中用 `{"$param":"session"}`。不要将个人选择写回共享配置。

#### 地图和分组行程

普通地图的 `config.day` 支持从 1 开始的正整数、`YYYY-MM-DD`、`"none"` 和 `"all"`。有基准日的表可以用 `D0` 和 `D-1`。自定义活动表用 `bindings.stops.selector` 关联 `table_view`，`config.stop_fields` 显式指定 `title`、`date`、`place`、`order` 等列。`period_hours` 把自定义的时段值映射到小时。完整地图可用 `show_unreferenced: true` 显示未引用地点。

联动自定义 HTML 行程时，地图用 `bindings.stops.selector` 声明 `table_query` 及 `filter`，树表可加 `tree:true`、`sorts:[{"field_id":"date","direction":"asc"}]` 和 `config.stop_fields.view_order:true`。地图的 `config.list` 指向同画布的 HTML 实例，例如 Team Trip 的 `{"entity_id":"overview-table"}`。实例的 `source_ref` 和 `bindings.stops` 都指向 `plan`。地图复用实例的 `config.filter_presets` 和照片绑定，并向实例发送 `record` 定位请求。HTML 自行按同样的个人参数筛选。已有 `table_view` 仍以 `cell_id` 指定的表格块为准。

地图契约第 9 版支持普通地图和行程地图共用地点详情。仅绑定 `bindings.places` 就可使用 Overview、讨论和分享。可选的 `bindings.photos:{entity_id}` 指向目录，地点直接关联的图片无需活动表。`config.place_detail` 中用 `cover` 指定封面字段，`overview:{description,attachments,links}` 分别指定文本字段、附件字段数组和链接字段数组。默认读 `note` 和 `url`。

扩展详情时，给 `config.place_detail` 加 `presenter:{entity_id}`，指向同一画布上可信、交互运行的 HTML 8 实例。实例直接绑定相同的地点表，以及所需的活动表、照片目录和足迹表。声明 `actions` 允许的动作 ID 和 `images` 允许的标题图片字段。检测到接口后调用 `await aiws.placeDetail(mapId, render, onAction)`。展示函数接收 `{mapId,place,records,routes,focus?,number?}`，只返回 `titleLines`、`badge`、`cornerImage`、`actions`、`tabs`、`photos` 和 `onMore` 中需要的数据。地点和目标使用 `{entity_id,selector:{kind:"table_record",record_id}}`，仅在 `onAction({mapId,place,action,target})` 中重新校验权限和版本后提交。用 `await aiws.placeDetail(mapId,null)` 注销。详见 SDK 开发指南 `app-aiws-extension.md` 的“扩展地图地点详情”。

手机全屏行程地图沿用第 8 版引入的配置。宿主提供缩放、适配和「当前位置」。用户点按后才请求定位，坐标不写入行程，也不用于推断当前活动。启用 `config.phone_overview`，把 `config.phone_presenter` 指向同画布的 HTML 实例，令 `config.day` 引用个人日期参数。用 `aiws.params.set({day})` 切换范围，保留组、成员、路线和标签。可见站号采用 `dayNumber`，每天从 1 开始，子活动不占号。`number` 是定位及进度使用的全程序号。没有主行程到访的地点显示为淡色图钉，不加入自动适配或路线。仅当起点出口、途经点和终点入口都匹配时才展示保存的步行折线。

检测到 `aiws.mapPresentation` 后，指定的实例可调用 `aiws.mapPresentation(mapId, {records, colors, current, travel, currentLabel, setLabel, clearLabel}, onAction)`。把 `toolbar.zones.quick.selection.map` 指向该图，让快捷操作使用当前范围的记录 ID 列表 `records`。要从地点卡居中到某处，在展示状态中传 `focus: {place: recordId}`，再触发无行程记录的地图打开事件。地图保留缩放和筛选，不打开详情。`colors` 按日键给出十六进制颜色。模板负责解析当前活动和旅行阶段，进度不明确时省略 `current`。仅在允许写入时提供按钮文字，在 `onAction(record, action)` 里处理 `set` 和 `clear`，提交时检查原记录版本。见 Team Trip 的 `src/bar.js` 和 `src/plan-model.js`。

要同时显示某组和全场活动，给表格筛选写 `{"op":"or","when":{"$param":"team"},"args":[{"op":"cmp","field_id":"audience","operator":"eq","value":"everyone"},{"op":"cmp","field_id":"audience","operator":"eq","value":{"$param":"team"}}]}`。参数未选或为 `all_value` 时跳过该组。等值比较对 `empty_value` 匹配空字段。引用字段可用 `operator:"in"` 和 `value:{"$param":"tag","lookup_tokens":"labels"}` 匹配可读引用表的标签。选项列传选项 ID。

#### 按已存条件筛选

在表格 Block 的 `config.filter_presets` 中，用 `source:{entity_id}` 指向存放条件的表，用 `field` 指定 JSON 列，用 `param` 指定读者选择的记录 ID 参数。`table:{entity_id}` 指向被筛选的表。`rules` 的每个键只接收一个标量，规则用 `field` 指向本表列，`operator` 只允许 `eq` 或 `has_any`。选项用 `option:true` 校验，组用 `group:true` 校验。`include:{field,value,otherwise}` 同时保留公共行，并限制其余匹配行的范围值。可选的 `groups_of` 指定组列，`identities:{source:{entity_id},principal,did}` 只使用双向唯一的身份对应。表单可用 `person_source:{field,source:{entity_id},did,name}` 从可读的名册提供个人 DID 选择。

Desktop 表格和跟随它的地图把这些条件作为附加 filter 与已存表视图取交集。条件列只保存标量值，操作符来自控件配置。引用失效时清除个人选择或修复来源。直接调用表查询 API 时由调用者传附加 filter。个人筛选不影响权限。

### Displaying choices on a canvas

Use Surface `config.visible_when_populated` with a list of `{sources: [{entity_id}], blocks: [{entity_id}]}` to reveal a set of blocks when an input table has rows. This controls display only. A free canvas can request 4 to 12 concurrent HTML slots through `config.html_slots`. Use table `config.zoom_preview: "table"` for a small number of side-by-side comparisons.

For a place table set `config.focus_target` to a map on the same surface bound to that source. For independent sets of places use map `config.selection_list` with a local table `source`, JSON array `field`, a surface text `param` for the current set ID and an optional `preview` parameter for a temporary latitude,longitude string. Set `description` to the text field of the place, and provide `title` and `empty` labels. Keep record IDs stable when titles coincide. Check the map, new row and membership together after a right-click addition.
