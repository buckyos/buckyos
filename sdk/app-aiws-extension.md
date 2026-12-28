<!-- source: sdk/zh_CN/app-aiws-extension.md blob: f12e4ce128f5b41831447d39de59d45cc7f181ec -->
# AiWorkspace extensions

AiWorkspace (AI workspace, aiws for short in the code) is a structured workspace that people and Agents edit together: a workspace holds canvases (pages of the workspace), tables, rich text and other data, and the canvases carry all kinds of controls (UI elements that can be installed and combined in a workspace). An AiWorkspace extension is a control you write yourself. This article is for developers who want to write controls for AiWorkspace. After reading it, you will know what the three kinds of control are, how a source directory is organized, how to build and debug in your own workspace, how to export and package controls for others to use, and how to turn a canvas into a template.

For the design of AiWorkspace itself, see [AiWorkspace](../doc/aiworkspace.md).

## What a control extension is

An extension control has two parts:

- Definition: the control's implementation, built from a source directory and saved in the workspace. The definition carries a snapshot of the source of that build.
- Instance: a Block on a canvas that refers to a definition and stores only its own overrides: properties (`config`), bound data (`bindings`) and event handlers (`on`).

When you change the source and build again, every instance that refers to the definition immediately shows the new implementation; the instances' own properties, bindings and positions stay the same.

An extension control is not a service: installing a control package does not create an app instance or start any process. The code of an HTML control runs in the browser of the person who opens the workspace; when the control writes data, it does so through the interface the host provides, and the host takes care of permission checks, conflict handling and undo.

Each control has an identity `<author_did>#<name>`, for example `did:bns:alice#hello-kpi`. `name` matches `[a-z0-9][a-z0-9._-]{0,63}`, and the whole identity is at most 128 bytes. `author_did` is only a label that the system does not verify; to actually prove who the author is, rely on the signature of the control package. When others pull, change and rebuild your control, the author in the identity is still you.

The overall flow from writing to reuse:

```mermaid
flowchart LR
  S["Source directory"] -->|aiws build| D["Definition in the workspace"]
  D -->|insert| I["Instance on a canvas"]
  D -->|ext-export| P[".pikg control package"]
  P -->|install| L["User's control library"]
  D -->|ext-export --install| L
  L -->|ext-import| D2["Definition in another workspace"]
```

## Three kinds of control

| Kind | Implementation | What runs | Suited to |
| --- | --- | --- | --- |
| Declarative (`declarative`) | One JSON file that lists the items to show | No code runs; the host interprets it | Metric cards, statistics bars, simple lists |
| HTML (`html`) | HTML, CSS, JavaScript | Runs in an iframe in the viewer's browser and reads and writes data through the host object `aiws`; runs automatically only when trusted | Custom interaction and display |
| Composite (`composite`) | A layout description: slots, frame, events | No code runs; the children are real Blocks on the canvas | Arranging several Blocks into one panel |

Use declarative whenever you can: no code runs and no trust is needed. Use HTML when you need custom interaction. Use composite when you need to arrange other controls or rich text in one frame.

## Examples

The repository has two sets of examples; read them alongside this article:

- `src/frame/aiworkspace/examples/hello-controls/`: a complete control package. The scenario is a task table `tasks` (fields `title`, `status`, `hours`, `owner`):
  - `controls/hello-kpi/`: declarative; shows the number of tasks, the total hours and the distribution by status;
  - `controls/hello-card/`: HTML; shows one task as a card, and clicking "Done" sets the status to `done` and raises the event `completed`; it carries an image asset;
  - `controls/hello-board/`: composite; a panel with a title holding a column of `hello-card`; it depends on `hello-card` and bubbles up the cards' `completed` as its own `card_done`;
  - `templates/team-board.template.json`: what a template entry looks like;
  - `aiws-manifest.json`: the package manifest.
- `src/frame/aiworkspace/examples/control-examples/`: four controls that use newer capabilities: TV screen (`tv-screen`, a media slot that plays in sync with the service clock), time-limited (`time-limited`, a slot that is visible for some time after it is first opened), photo vote (`photo-vote`, projections, choosing or creating a data table at placement, an initialization action) and listen together (`listen-together`, an HTML control that decides its own bindings, action forwarding, per-person state).

## Source directory

A control is a directory. Taking `hello-card` as an example:

```
hello-card/
├── component.json    interface: identity, kind, properties, bindings, events, entry files
├── view.html         entry (HTML control)
├── style.css
├── behavior.js
├── check.svg         asset
├── AGENT.md          readme for Agents
└── .aiws-build.json  client-private: baseline of the last build or pull
```

Rules:

- At most 64 files; subdirectories are allowed, and a file's name is its relative path (such as `icons/check.svg`).
- Files and directories whose names start with `.` are client-private and do not go into the snapshot.
- Every file in the directory goes into the source snapshot, whether or not `component.json` mentions it; a file that `component.json` mentions but that does not exist makes the build fail.

### component.json

| Key | Description |
| --- | --- |
| `manifest_version` | Required, `1` to `6`; see below |
| `ident` | Required, `{ "author_did", "name" }` |
| `kind` | Required, `declarative`, `html` or `composite` |
| `title`, `description` | Title (required, at most 256 characters), description (at most 4000 characters) |
| `host_api` | The version of the host API an HTML control is written for; default 2, at most 7 |
| `accepts`, `allow_no_source`, `default_size` | What types the main data source can be, whether no data source is allowed, the default size `{ w, h }`. Composite controls do not have the first two |
| `config_schema` | Instance properties, a subset of JSON Schema: `type`, `enum`, `default`, `required`, `title`, `description`, `minimum`, `maximum`, `minLength`, `maxLength`, plus `properties` and `items` for nesting. Any other keyword makes the build fail. Desktop generates the instance's property form from it |
| `bindings` | Named data inputs: `{ "<name>": { "accepts", "required", "title", "description" } }`; names match `[a-z][a-z0-9_]{0,31}`, at most 32 of them |
| `events` | Events the control raises (see "Events and actions") |
| `actions` | Actions on the instance toolbar, at most 16 |
| `entry` | Entry: a JSON file name for declarative; `{ "html", "css", "js" }` for HTML; `composition.json` for composite |
| `assets` | Asset files that come with the source; they go into the snapshot and the package but are not inlined into the definition |
| `catalog` | How it shows in the insert catalog: `{ "group", "icon", "description" }` |
| `agent` | File name of the Markdown readme for Agents, at most 64 KiB |
| `deps` | Identities of other controls it depends on, at most 32 |

The entry files and `AGENT.md` are inlined into the definition; the whole definition is at most 512 KiB.

`manifest_version` is the version of this file format; new versions only add optional keys. Write at least the version that introduced each capability you use; otherwise the build asks you to raise the version number:

| Version | Capabilities added |
| --- | --- |
| 1 | Declarative and HTML controls |
| 2 | Composite controls, `deps` |
| 3 | `events`, HTML `host_api: 3`, buttons in declarative controls, events and the `grid` layout in composite controls |
| 4 | `actions`, HTML `host_api: 4`, projections, media slots and time-limited visibility in composite controls |
| 5 | `on_bind`, `on_init_control` (what to bind at placement, what to do once placed), HTML `host_api: 5`, `6` |
| 6 | `category` of templates in the package manifest; nothing new in `component.json` |

## Declarative controls

The entry is a JSON file, for example the `declarative.json` of `hello-kpi`:

```json
{ "layout": "stack", "items": [
  { "kind": "metric", "label": "Tasks", "bind": "tasks.count" },
  { "kind": "value",  "label": "Hours", "bind": "tasks.sum:hours" },
  { "kind": "bar",    "label": "By status", "bind": "tasks.status" } ] }
```

- `layout`: `stack` (vertical) or `row` (horizontal).
- Item kinds: `text`, `value`, `metric`, `bar`, `list`, `badge`, `button` (from `manifest_version` 3, `{ "kind": "button", "label", "emit", "params" }` raises an event).
- `bind` expressions: the prefix is a name declared in `bindings`, followed by `count` (number of rows), `sum:<field>`, `avg:<field>`, `min:<field>`, `max:<field>`, or a field name; `props.<key>` reads a property of a record. `bar` counts by field, and `list` can limit the number of items with `limit`.
- `format`: `text`, `number`, `percent`, `currency`.
- `view.items`: another set of items used in view mode instead.
- `inspector`: editable items in the property panel; the kinds are `text`, `number`, `select`, `boolean`, `color`.

The host interprets these items and executes no code.

## HTML controls

In `component.json`, write `kind: "html"`, `host_api` and `entry: { "html", "css", "js" }`. The control runs in an iframe in the viewer's browser and deals only with the host object `aiws`. The basic patterns used in `hello-card`'s `behavior.js`:

```js
aiws.input('task').props().then(render)                            // read the bound record
aiws.watch('task', () => aiws.input('task').props().then(render))  // update along with data changes
done.onclick = () => aiws.record('task').set({ status: 'done' })   // writes go through the host
aiws.ready()                                                       // tell the host it is ready
```

The host waits at most 8 seconds for `aiws.ready()`; each call to the host API waits at most 20 seconds.

### Host API

The host supports every version from 2 to 7 at the same time, and a control uses the version it declares in `host_api`:

| Version | Members added |
| --- | --- |
| 2 | `aiws.bindings`, `aiws.input(name)` (read rows, fields, Markdown, properties, bytes), `aiws.watch`, `aiws.table(name).upsert` / `setColumn`, `aiws.record(name).set`, `aiws.text(name).setMarkdown`, `aiws.createBlock`, `aiws.batch`, `aiws.asset(name)`, `aiws.context.config`, `aiws.notify`, `aiws.ready` |
| 3 | `aiws.emit(name, params)`, `aiws.context.interactive` (whether in run mode), `parent` / `slot` of `aiws.createBlock` |
| 4 | `aiws.onConfig`, `aiws.serverNow()` (service clock), `aiws.userState.get` / `set` (each person's own state), `aiws.mediaUrl` (seekable audio and video URL), `aiws.on('action:<id>')` |
| 5 | `aiws.on('bind')`, `aiws.on('init_control')`: the script decides the bindings when the control is placed |
| 6 | `aiws.query(sql, params)`: one SQL query on the workspace's tables |
| 7 | `aiws.mediaUrl` and `input(name).bytes` can ask for a derived version for thumbnails or embedding instead of the original file |

When the host is older than the definition (the definition's `host_api` is higher than the versions the host supports), the control is shown as a static snapshot with the note "Needs host API n", without an error. Before using an optional member, check that it exists, for example `typeof aiws.asset === 'function'`.

### Assets

Images, fonts and data files are listed in `assets` and placed in the same directory. At run time, `aiws.asset(name)` returns a blob URL; `name` must be in `assets`. Assets travel with the source snapshot and the package and are not inlined into the definition.

### Running and trust

The iframe isolates only styles and crashes; it is not a security boundary: the control code runs with the same origin as the workspace page. The trust rules are in [AiWorkspace: Permissions](../doc/aiworkspace.md#permissions); for developers, three points matter:

- Building an HTML control and bringing it from the control library into a workspace both require the workspace's manage (`manage`) permission, so that the definition written there is trusted.
- A viewer's browser automatically runs only trusted HTML controls; an untrusted one runs only when the viewer starts it by hand.
- An HTML control added through a template is trusted directly if the package's risk level is low or the person doing it manages the definition; otherwise it waits until someone with the manage permission clicks "Trust this control" in "Workspace controls".

## Composite controls

The entry of a composite control is `composition.json`, which describes only the layout and runs no code. The `hello-board` example:

```json
{
  "layout": { "algorithm": "stack", "direction": "column", "spacing": "{{config.gap}}", "padding": 12 },
  "slots": {
    "header": { "max": 1, "accepts": ["richtext", "shape"], "placement": "top", "title": "Header" },
    "cards": { "accepts": ["cell:did:bns:alice#hello-card", "richtext"], "min": 0, "placement": "stack", "title": "Cards" }
  },
  "events": { "card_done": { "from": { "slot": "cards", "event": "completed" }, "title": "A card was completed" } },
  "chrome": { "background": "{{config.background}}", "radius": 12, "title": { "text": "{{config.title}}", "slot": "header" }, "empty": "Drop task cards here" }
}
```

- `layout`: an algorithm built into the host: `stack` (direction, spacing, padding), `fixed` (children keep their own coordinates) or `grid` (`columns` 1 to 12, `gap`). Algorithms are not loaded from packages.
- `slots`: at most 16. `accepts` says what a slot takes: `cell:<identity>` (instances of a given control), a view type such as `richtext`, or `container`; `min` is how many are created on insertion, and `max` is the upper limit; `placement` is `top`, `stack`, `bottom` or `free`.
- `chrome`: background, corner radius, border, title, empty-state text.
- `{{config.<key>}}` in a string takes an instance property, or the default value from `config_schema` if it is not set.
- `events`: bubbles up an event of a child control in a slot as the composite control's own event.

An instance is a container; the content in its slots is real Blocks on the canvas, which can be selected, annotated and addressed by Agents individually, and each carries a `slot` field. After you change the layout or the frame and build again, existing panels are rearranged, and user content is not recreated.

Other controls that a composite control uses go in the `deps` of `component.json`. At build time, each dependency must already be in the same workspace (otherwise `DEP_MISSING` is reported); a definition that others depend on cannot be deleted, and it is brought along automatically on export.

From `manifest_version` 4, a composite control can also have projections (`projections`: bound tables, directories and so on expanded by a template into read-only display elements), media slots (`media`) and time-limited slots (`visible`); `control-examples` shows their full usage.

## Events and actions

A control declares events in the `events` of `component.json` (at most 16; parameter types are `string`, `number`, `boolean`, `object` and `entity`). An HTML control raises them with `aiws.emit`, a declarative control with `button`, and a composite control bubbles up the events of its child controls.

An instance binds handlers to events in its own `on` (one per event, or up to 4):

| Handler | Effect |
| --- | --- |
| `{ "kind": "write", "target", "what", "args" }` | Writes data bound to the instance: `recordSet`, `upsert` or `setMarkdown` |
| `{ "kind": "wish", "wish_id", "inputs" }` | Runs the next step of a wish block (a cell where a request is written, an Agent carries it out and writes the results back) |
| `{ "kind": "open", "target" }` | Opens a binding or an entity |
| `{ "kind": "notify", "text" }` | Shows a local notice |

Strings can use `{{event.<parameter>}}` and `{{config.<key>}}`. In Desktop, after you select a control, you can edit these handlers in the "Interaction" section of the property panel.

A canvas has a design mode and a run mode, switched with ▶ / ✎ on the toolbar. In design mode, clicks select and move, events are not executed, and the corner of the Block shows "not run"; only in run mode do clicks execute, the executor is the person who clicked, with their permissions, and all the `write`s of one event are combined into one undoable commit. Rebuilding, refreshing and receiving a sync on another device do not replay events. An HTML control cannot raise events before the user first clicks or presses a key inside it.

`actions` (from `manifest_version` 4) are buttons on the instance toolbar, each one `{ id, title, icon, modes, needs, run }`. Besides the four handlers above, `run` can also be `config` (change the instance's own properties) or `forward` (hand it to the running HTML control, which receives it with `aiws.on('action:<id>')`).

## Developing and debugging in your own workspace

The steps below use the `buckyos` CLI; Desktop (web UI) has the matching UI. For installing the CLI and logging in, see [Setting up the development environment](dev-environment.md).

### Prepare a workspace for development

```bash
buckyos aiws ws-ensure ext-dev --title "Control development"
```

Pass the returned `workspace_id` (like `ws_…`) with `--workspace` in the commands that follow; below it is written `$WS`. If a workspace with the same name already exists, it is returned as is.

### Create a source directory

Two ways:

- Desktop: open the workspace, choose "Workspace controls…" in the "Insert" main menu, click "New control…", fill in the name, choose the kind and the author DID, and click "Create and build". Desktop creates the skeleton in your home (`/home/<you>/AI Workspace/<workspace>/controls/<name>/`), builds it at once and places a test instance on the canvas. After selecting several Blocks on a canvas, "Define as control…" generates a composite control directly.
- CLI: generate a package skeleton in a new directory. The sample is a declarative control (`aiws/controls/hello/` contains `component.json`, `declarative.json` and `AGENT.md`); with `--composite`, the sample is a composite control:

  ```bash
  mkdir hello && cd hello
  buckyos pikg init . --owner did:bns:alice --kind aiws-controls --source ./aiws
  ```

### Build

```bash
buckyos aiws build ./aiws/controls/hello --workspace $WS
```

- The files of a local directory are uploaded with the request; when one request would exceed 4 MiB, the largest files are first uploaded to your `exports` bucket and passed by reference. The directory can also be a path in the Zone, for example `"/home/alice/AI Workspace/Demo/controls/kpi-card"`.
- A success is one commit: the definition, the source snapshot and the build record are written together, and every instance on the canvases updates at once. The result contains the definition's `def_entity_id` and the identity `ident`, which are also written to `.aiws-build.json` in the directory.
- A failure commits nothing and returns `BUILD_FAILED` with a list of diagnostics; each has `file`, `line`, `col`, `severity` and `message`, and where needed also `code`, the affected instances `instances` and the definitions that depend on it `dependents`.
- `--dry-run` only checks and does not commit. `--watch` follows a directory in the Zone and rebuilds automatically when files change, like Desktop's "Build on save"; local directories do not support `--watch`, so run `build` again yourself after each change.
- The definition goes into the workspace's `data/extensions` folder by default; `--folder` changes it.

### Place it on a canvas

Desktop: in the "Workspace extensions" tab of the insert catalog, choose the control, fill in the form generated from `config_schema` and `bindings` (properties and data), and confirm.

CLI:

```bash
buckyos aiws place did:bns:alice#hello-kpi --workspace $WS --surface <canvas id> --bind "tasks=<table entity id>"
```

Without `--bind`, the data is chosen by the default rules (see [AiWorkspace: Controls and composition](../doc/aiworkspace.md#controls-and-composition)): if the workspace has exactly one piece of acceptable data, it is bound directly; if there are several and a person has to choose, the command fails with `NEEDS_UI` and says which binding to give.

### Changes and collaboration

- After you change the source and build again, all instances show the new implementation.
- If a change narrows an interface that instances depend on (for example, renaming a binding, or deleting a slot or event that instances use), the build fails and lists the affected instances. In that case, give a migration with `--migration <file>`, in the same format as for upgrades (see "Installation and reuse").
- When someone else also needs to change this control, they pull first: `buckyos aiws pull <def_entity_id> --workspace $WS --out ./hello-kpi --local` gets the source snapshot and baseline from the workspace. Build after making the changes.
- If someone has built again after you pulled, your build is refused (`REVISION_CONFLICT`, reason `BUILD_BASE_STALE`), with a prompt to pull first and then merge. Add `--force` when you really mean to overwrite. The control details in Desktop have the matching "Build" and "Pull" buttons.

### Build the examples in the repository

Copy `src/frame/aiworkspace/examples/hello-controls/controls/` to a directory of your own and build in dependency order: first `hello-kpi` and `hello-card`, then `hello-board` (which depends on `hello-card`). `control-examples` works the same way, for example `buckyos aiws build <dir>/tv-screen --workspace $WS`.

## Export and packaging

Controls built into a workspace can be exported as a bundle and then packed into a `.pikg` package (the BuckyOS package format):

```bash
buckyos aiws ext-export <definition id>,<definition id> --workspace $WS --out ./pack \
  --name hello-controls --version 0.1.0 --owner did:bns:alice --pikg
```

- What is exported is the version already built in the workspace, not local changes you have not built yet. Controls it depends on are brought along automatically, each control only once.
- It writes `aiws-manifest.json` and `controls/<dir>/` under `./pack/aiws/`; with `--pikg` it also packs them into a package in `./pack`. `--migrations` writes into the manifest the migrations for upgrading each control from older versions.
- With `--install`, the controls are also saved into your own control library, without an administrator and without the installation flow; the `pkg_id` in the library is `--name` (here `hello-controls`). For developing on your own and reusing across a few of your own workspaces, this is the simplest way.
- Desktop: in "Workspace controls", tick the controls and click "Export selected (n)…"; you can choose "Make available to all my workspaces", "Write the bundle to my home" and "Make .pikg".

The main contents of the package manifest `aiws-manifest.json`: `manifest_version`, `purpose: "aiws"`, the host API version `host_api`, `controls` (each with `ident`, `name`, `kind`, `version`, `digest`, `dir`, `title`, `deps`, `migrations`) and `workspace_templates`. `digest` is a digest of the contents of the control directory: for every file in the directory, take `[relative path, hex sha256 of the contents]`, sort these by path into a JSON array, then take the sha256 of that JSON.

Do not edit the files in a bundle by hand: when `digest` does not match, packing fails (`INVALID_PACKAGE: ... the files do not match the manifest digest`). To change something, change the source, build again and export again.

`pikg build` only checks control digests without recomputing them, and does not accept `.aiws-build.json` in a source directory. So once you have built in the source directory or changed the source, pack with `ext-export --pikg`. Only a skeleton generated by `pikg init` and left untouched, or a bundle exported by `ext-export`, can be packed directly with the PIKG tools. For example, after exporting to `./pack` with `ext-export` without `--pikg`, run in `./pack`:

```bash
buckyos pikg init . --name hello-controls --owner did:bns:alice --kind aiws-controls --source ./aiws
buckyos pikg build dapp_meta
buckyos pikg pack dapp_dist
buckyos pikg info dapp_dist/hello-controls-0.1.0.pikg
```

In `pikg info`, `app_type` is `aiws`, and the package has a single `aiws` sub-package. A package is at most 256 MiB and at most 4096 files. Sign it with `buckyos pikg sign` before publishing; an unsigned package gets a higher risk level at installation.

## Installation and reuse

### Control library

Each user has their own control library, which holds the installed control packages. Agents have no library of their own and use their owner's. Control packages preinstalled by the system are in every user's library.

- Installing a package file is done by a Zone administrator:
  - In Desktop's "Workspace controls", click "Import .pikg file…".
  - `buckyos app install ./hello-controls-0.1.0.pikg`: installs through the control panel; the administrator can be logged in with either a private key or a password. With a password login, the CLI asks for the password once more before submitting; a script cannot do this interactively and needs the sudo session obtained in [Setting up the development environment](dev-environment.md), otherwise it reports `SUDO_REQUIRED`.
  - `buckyos aiws library install <file>`: installs directly into your own library, and accepts only a `buckyos` command-line session that the administrator logged in to with a private key (see [Setting up the development environment](dev-environment.md)); password login sessions and control panel sessions are refused with `PERMISSION_DENIED` (`install:session_not_allowed`) even with sudo, so use the previous command instead.
  - The administrator's read-write Agent can also install, but when the package's risk level is high (for example, an unsigned package with HTML controls received through a message or a link), it fails with `PASSWORD_REQUIRED` and has to be handed to the owner to confirm with a password.
- What `ext-export --install` or `template export --install` saves is controls from your own workspaces; any user can do this (see "Export and packaging").
- Installing a control package does not create an app instance or start a service; it does not appear in `app list`.
- Versions follow semantic versioning: the same version with different content, or a lower version, is refused; a higher version is an upgrade.
- To view: `buckyos aiws library list` lists each package's version, source, risk level and who approved it, plus the controls, dependencies and templates in the package. To delete: `buckyos aiws library remove <pkg_id>`.

### Bring into a workspace

```bash
buckyos aiws ext-import <pkg_id>#did:bns:alice#hello-board --workspace $WS
```

Take `<pkg_id>` from `library list`: a package installed from a file looks like `hello-controls.alice.bns.did`, and one saved with `--install` has the name given at export, such as `hello-controls`. Naming only `hello-board` also brings in `hello-card`, which it depends on, first, all in one commit; if the workspace already has a control with the same identity, that one is used. In Desktop, this is "Add from my library…" in "Workspace controls".

A control brought in has no source directory. To change it, `pull` it into a directory of your own and build the changes into your own workspace; the identity is still the original author's, and the provenance is kept.

Across Zones, first export the controls and their bytes in the Zone where the controls are, with `buckyos aiws library bundle <pkg_id> --out bundle.json`, then bring them in from the Zone of the target workspace with `buckyos aiws ext-import --bundle bundle.json --workspace <workspace id>`. If the workspace already has the same control, the existing version is kept by default (the result is `satisfied`); only with `--upgrade` is it upgraded to the newer version in the bundle.

### Upgrade

When a new version is installed into the library, workspaces that have already brought the control in do not change with it. Upgrade in the workspace:

```bash
buckyos aiws ext-upgrade <definition id> --workspace $WS [--migration m.json] [--dry-run] [--force]
```

In Desktop, "Upgrade…" appears in the control details.

- If the version and source are the same, nothing happens.
- If the control was built locally after it was brought in, it returns `EXT_LOCAL_CHANGES` and lists the differences; only `--force` overwrites them.
- When the new version narrows the interface, compatibility is judged per instance, and incompatible ones are listed in the diagnostics; once a migration is given, every instance is rewritten in the same commit. A migration can rename, delete and fill in defaults (for properties and bindings), rename and move slots, and rename and delete events, for example `{ "did:bns:alice#hello-kpi": { "bindings": { "rename": { "tasks": "items" } } } }`. Authors can also put migrations in the package manifest, which upgrades use by default.
- Controls in the same package that it depends on are upgraded along with it, dependencies first. The instances' overrides and content are all kept.

## Templates

A template is a snapshot of a workspace or canvases, published with a control package. It includes the chosen canvases, the data the canvases reference, the control definitions they use (with dependencies and source snapshots) and the specified data.

To export a template: "Save as template…" in the "Canvas" main menu in Desktop, or:

```bash
buckyos aiws template export --workspace $WS --surfaces <canvas id> --id team-board --title "Team task board" \
  --param team_name:string:Team --reset tasks --out ./tpl --name team-kit --pikg --install
```

- `--category`: `workspace` (the default; used to create a new workspace), `canvas` or `paper` (added to an existing workspace).
- `--param name:type[:default]`: parameters to fill in at creation; the type is `string`, `number` or `boolean`, and the template refers to them with `{{params.<name>}}`.
- `--reset`: empties the rows of these tables at creation.
- `--data`: extra data entities to bring along; `--meta`: additional information.
- `--install`: also saves it into your own control library; the `pkg_id` is `--name`.

The export result is `templates/<id>/` (`snapshot.json`, `objects/`, `chunks/`) plus an item in `workspace_templates` of the manifest, with the controls in the package. Installing the package does not create a workspace by itself. To use it:

```bash
buckyos aiws template list
buckyos aiws template create team-kit#team-board --title "Our team" --param team_name=Infra
buckyos aiws template create <pkg_id>#<template id> --workspace $WS --parent /surfaces --seed s1   # canvas and paper categories: added to an existing workspace
```

Each creation gets an independent workspace, which later upgrades of the control package do not affect. When adding to an existing workspace, ids are reassigned according to `--seed`, and running again with the same seed does not add it twice.

## The readme for Agents

`AGENT.md` tells Agents what the control is for, when to use it, what data to bind, and what its properties and events mean. Agents have no Desktop; they use controls through the CLI and this readme: find the control in the library, read the readme, bring it into a workspace and place it on a canvas. If an HTML control decides its own bindings (`on_bind: "script"`), the readme must say which `--bind` to give at `place`. For how to write it, follow the `AGENT.md` in each control directory of the examples.

## Implementation

- `src/frame/aiworkspace/README.md`: the "Extension controls" section, the full contract of extension controls
- `src/frame/aiworkspace/schemas/`: `component.schema.json`, `composition.schema.json`, `block-def.schema.json`, `aiws-manifest.schema.json`, `template.schema.json`, `migration.schema.json`
- `src/frame/aiworkspace/server/src/ext.rs`, `src/frame/aiworkspace/store/src/ext.rs`: the `ext.*` methods: build, export, pack, install, bring in, upgrade, templates
- `src/frame/aiworkspace/core/src/types.rs`: validation of definition entities, `manifest_version`, the trust mark of HTML code
- `src/frame/aiworkspace/server/tests/ext.rs`: tests that build the example controls
- `src/frame/aiworkspace/examples/`: example controls
- `src/frame/desktop/src/app/aiworkspace/ui/extensions/`: the Desktop side: the declarative interpreter (`declarative.tsx`), the HTML runtime and host API (`htmlRuntime.ts`, `bridge.ts`), events and actions (`events.ts`, `actions.ts`), the "Workspace controls" dialog (`ExtensionsDialog.tsx`), Define as control (`DefineControlDialog.tsx`), Save as template (`SaveTemplateDialog.tsx`)
- `src/frame/desktop/src/i18n/aiworkspace/ext.ts`: the text of the UI above
- `../buckyos-websdk/src/aiws_ext.ts`: source checks, content digests, packing of build files, skeleton generation
- `../buckyos-websdk/cli/modules/aiws.ts`, `../buckyos-websdk/cli/modules/aiws_place.ts`: the `buckyos aiws` command
- `../buckyos-websdk/cli/modules/pikg.ts`: the `buckyos pikg` command (`--kind aiws-controls`)
- `src/frame/control_panel/src/app_install_frontdoor.rs`: installation rules of `app install` (who can install, when sudo is needed)

## Further reading

The following are internal design documents in Chinese. They may lag behind the implementation; the code is authoritative.

- [How BuckyOS AI Workspace extensions are implemented](<../design/workspace/BuckyOS AI Workspace 扩展实现思路.md>)
