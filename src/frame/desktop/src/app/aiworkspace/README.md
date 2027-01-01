# AI Workspace — Desktop app (phase one + phase two UI framework + UI improvement + standard object interaction + connectors + presentation + handwriting)

Front end of the `aiworkspace` service (`src/frame/aiworkspace`). Design:
`design/workspace/BuckyOS AI Workspace 第一期内置对象详细设计.md` ("the design" below),
`design/workspace/BuckyOS AI Workspace 第二期规划.md` (the UI framework: data-source and canvas modes, Blocks,
wishes) and `design/workspace/BuckyOS AI Workspace UI改进.md` (the floating canvas chrome, see "UI improvement"). App id `aiworkspace`, panel `AIWorkspaceAppPanel.tsx`. The demos originated from the retired Canvas prototype;
its source directory and Desktop entry have been removed. Current test routing is in
[BuckyOS E2E](../../../../../../design/testing/e2e.md).

There is **no mock backend**. In the Desktop's mock runtime the app says so and stays empty unless the
dev override below points it at a real backend process.

File/folder import is available in the data tree and canvas insert catalog. `OnlineWorkspaceSession.importAssets` uses SDK NDM import → ready → `asset.import_object { obj_id }` (the service binds each FileObject into the Workspace owner's `assets` bucket), preserving the selected directory root and mapping leaves to workspace AssetRefs. `importedAssetOps` builds one structure commit; canvas imports add matching groups/cells. Files larger than 32 MiB use the SDK’s chunk lists and keep their FileObject IDs. The service applies its upload limits and storage quotas. Offline caching and self-contained exports have separate limits. Image replacement and derived snapshots use `uploadAsset` (`api/session.ts` `uploadWorkspaceAsset`): one file uploaded with `bind` into the caller's own `user/aiworkspace/<user>/assets`, then `asset.import_object { bucket_id, key }`. Export packages and replica databases are fetched from `/bucket/v1/<bucket_id>/<key>?token=` (the `download` of `doc.export` / `replica.bootstrap`; `Transport.fetchDownload`); a package to import is uploaded with `bind` into the caller's own `exports` bucket (`uploadWorkspacePackage`). Offline sessions reject imports while disconnected; cancellation or refresh does not preserve browser File handles, and retry requires reselecting the source. FileList pickers cannot represent empty folders, as stated beside the picker.

`tests/aiworkspace/features.spec.ts` exercises a real browser, isolated NDM and AIWorkspace processes: nested Chinese/space paths, equal-content files in different folders, zero-byte assets, byte readback, ID deduplication and refresh. The existing image replacement/embed/link regression runs against the same fixture.

## Handwritten macros and buttons

In data mode, choose **+** beside **Macros** or **New → New macro** in a folder. The new macro dialog
accepts a name and a JavaScript module. It saves a wish with a ready task contract and dynamic result names,
then opens its Code page. Saving runs neither the program nor a model. The new personal macro starts with
empty inputs and no AI, Zone or command grants. Editing the source preserves the stored manifest.

**New macro** in the button picker saves the macro in the data root and selects it automatically. Its
creation is independent of inserting or rebinding the button. Results go into the macro's data folder.

Choose **Insert… → AI → Button** on a free canvas or flow page. Select a macro there or in **Properties** (F2).
The title defaults to the macro name. Design mode allows selection and placement. In run mode, the button calls
the same macro runner as the toolbar, with the click event and the original wish's output location. It never
requests analysis or coding. Rebinding or clearing the single `on.click` handler needs update and structure rights
on the Cell. The renderer lives in `ui/blocks/buttonBlock.tsx`.

## Sticky notes and discussions

A `note` Block (version 2, reads version 1) shows an annotation on a free canvas or a flow page.
Click the sticky note icon in the upper right to add a note directly. On a phone in free canvas view, swipe to pan
or hold a movable note for half a second before dragging it. Choose the display style in the note's properties.
A canvas or workspace can opt into the floating **+** shortcut with `toolbar.zones.quick` as shown below.
The notification switch can send `@all` through the body or the annotation's `notify_all` field. **Details** opens a chat dialog with the full note,
ballot and replies. The author or a member with update rights can close voting, pick a
winner and save or reopen a resolution. A place reference opens directions. The same note can appear in several
places. A commenter may place their own note, while placing another person's note requires `structure`.
Removing the last placement asks before deleting replies. Undo restores the thread.

**贴便签** 把讨论锚到当前 Block。表格行、卡片和记录详情按记录显示讨论。
自己发起的独立便签可用“贴到…”移到其他 Block，再用“取下来”恢复为独立便签。
自由画布显示纸面、固定物和稳定的倾角。流式页保留底色、字色与角落装饰。
`sticky`、`magnet`、`pin`、`tape`、`postcard`、`bubble` 是内置风格。
管理员可在工作区根的 `config` 中提供命名风格。`asset` 填工作区内的素材实体 ID，
支持 SVG、PNG 和 WebP，每张不超过 512 KiB。带纸面图时用 `inset` 指定文字区的上、右、下、左内边距。
下例把新讨论放在 Tips 页顶部。省略 `surface` 就放在当前页。

```json
{
  "theme": {
    "note_look": "sand",
    "styles": {
      "sand": { "for": "note", "title": "沙色", "background": "#fff6d8", "color": "#3a3000" },
      "letter": {
        "for": "note", "title": "信纸", "background": "#fffaf0", "color": "#302816",
        "background_image": { "asset": "paper", "slice": [20, 20, 20, 20] },
        "inset": [28, 20, 26, 20],
        "fix": { "asset": "pin", "at": "top", "size": [32, 32] },
        "decoration": [{ "asset": "stamp", "anchor": "bottom-left", "size": [24, 24] }]
      }
    }
  },
  "toolbar": { "zones": { "quick": { "items": [{ "action": "note", "args": { "surface": "tips", "at": "top" } }] } } }
}
```

### Sticky note walls

Insert a **Sticky note wall** from Layout. Each direct child is a real `note` Cell. A post creates a shared
`buckyos.annotation` in the destination surface's content folder and a Cell with `source_ref` in one commit.
The wall reads only these sources and their replies. Use **Existing note** to show the same discussion elsewhere.
Liking, replying, voting, changing a checklist item and editing the paper affect every copy. Moving a note changes
only that Cell. Moving it off the wall keeps it on the canvas. Deleting its last owned copy can remove the thread.

A wall is a `buckyos.container` with `kind: "sticky-note-wall"` and `layout.mode: "free"`.
Set the surface's `config.default_note_wall` to `{"entity_id":"wall-id"}` for cross-page note actions.
With no default, a shortcut uses the only visible wall or the original canvas path if none exists.
With multiple walls, a missing or invalid default keeps the draft open. Keep quick actions targeted at the surface.
When a wall post links a record, a matching seeded page with a configured quick selection mirror can display the
same discussion in that commit. Set the wall's phone viewport to `fill: "primary"` and the
surface's `config.extend_to_edges` to the same reference for a full-screen wall.

On a phone, scroll normally or hold a note for half a second and drag it. On desktop, drag or focus a note and
use the arrow keys (Shift for larger steps). Open the outline to search by author, text or visible replies and
bring a hidden note to the front. The wall menu changes the personal background or returns movable pins to the grid.
The shared solver in `controls/stickyNoteWall.ts` projects stable slots and pins for each width. Pins use a fraction
of horizontal travel and a vertical row offset. `slot_hint` remembers a released slot without reserving it.
The interactive Body owns its children, including when hosted in a floating frame.

The browser suite `tests/aiworkspace/sticky-note-wall.spec.ts` uses the standalone AIWS service and two
sessions. It writes the phone and desktop captures under `test-results/sticky-note-wall/`.

## Structure

```text
AIWorkspaceAppPanel.tsx   entry: a Desktop workspace window owns one fixed workspace; the AI Workspace launcher
                          opens the most recent one or shows the list. A tab follows its address. The panel handles
                          the leave check, the Desktop close / logout guard, the tab's beforeunload and client window
AIWorkspaceRoute.tsx      Desktop route `/workspace`: the signed-in user's list in a tab (the phone's entry); opening goes to the workspace's origin
standalone/StandalonePage.tsx
                          the workspace's own page on `aiws-<id>.<zone>` (entry src/aiws.tsx → aiws.html, served by the service, T4-8)
links.ts                  the only definition of the addresses: `https://aiws-<id>.<zone>/<workspace slug>/<surface slug>?id=&block=`, the Zone origin
launch.ts                 going to a workspace's origin signed in (Control Panel `auth.prepare_app_launch { service_id: 'aiworkspace' }`)
ui/controls/              Block-controls (the mind map): registry, folds, node measuring — see "Block-controls" below
ui/extensions/            HTML / declarative hosts, and extension controls (dialog, instance form, home sources, define as control) — see "Extension controls"
ui/homestation/           a workspace or canvas as a HomeStation work card (HomeStation UI 改进 P3, P8): work.ts reads its address,
                          title, summary, cover (`config.cover`, else a PNG of the canvas through print.package → media.page) and makes
                          the long-read template; publish.ts is “发布到 HomeStation…” (collaboration menu, share panel)
ui/print/                 导出可打印 PDF: the entry conditions, the dialog, generating (print.package → Workflow media.page) and saving, the
                          workspace's print fonts — see "Printing" below
print/renderer/           the print renderer the print package carries (aiws-print/ of the build) — see "Printing" below
i18n.ts, useAiwsText.ts   the app's text in the Desktop's language — see "Language" below
api/
  transport.ts            the only module that knows how to reach the service (zone path / dev override)
  client.ts               one typed method per kRPC method of the backend README
  session.ts              WorkspaceSession interface (+ SessionMode, OfflineControls) and
                          OnlineWorkspaceSession (online direct mode): commit envelope, idempotency
                          keys, per-tab session_id, unknown-result resolution, change-stream
                          follower (BASE_TOO_OLD: everything read again), EPOCH_MISMATCH stop
  tableQuery.ts           a table view's rows without a replica: the view compiled by the core (WASM view_sql) and run
                          with doc.query { sql } (URL tables: doc.source_query)
  paths.ts                the one path syntax (/data/销售, ~<id>/…) over the tab's outline (the HTML host's resolve)
  sample.ts               "create sample": replays fixtures/project-workspace.commits.json
  wasm.ts                 loader of the shared Rust core (order_key_between, rich text schema, canonical AST, view_sql)
  ids.ts, types.ts, testHooks.ts
offline/                  the browser offline layer (design §6) — see "Offline" below
  protocol.ts             messages page ↔ Replica Worker, pending row / export shapes
  replica.worker.ts       Replica Worker: SQLite WASM on `opfs-sahpool` + the WASM `Replica` engine;
                          client tables, one-transaction rules, asset area, fault injection for tests
  client.ts               ReplicaClient: RPC to the Worker, timeouts, dead-Worker detection, StorageFailure
  holder.ts               Web Lock holder, "准备离线" (bootstrap → download → import → assets),
                          opening a prepared replica, the local index of prepared workspaces
  replicaSession.ts       ReplicaWorkspaceSession: reads from the working view, writes through the
                          pending queue, send loop and reconnect order of design §6.4
state/
  store.ts                per-workspace store: invalidation counters fed by the change stream, submit(),
                          pending submissions ↔ save states, export of everything not yet accepted
  edits.ts                save states of design §6.5 (未保存 / 已保存到本设备 / 已提交 / 需要处理)
  undo.ts                 UndoCoordinator (design §2.7), incl. `pending` entries (unsent submissions)
  locks.ts                write-lock leases (design §2.11)
  hooks.ts
anchors/                  annotation anchors (design §3.7), the same model as core/src/anchor.rs
  registry.ts             AnchorRegistry: one adapter per range kind — capture(selection) / locate(range);
                          built-in kinds and applications' `<app>/<name>` kinds register the same way
  quote.ts                `context.quote` matching (best inside the target, unmistakable elsewhere)
  richtext.ts             built-in `richtext_text` (Loro cursors + quote), block fallback, capture, and the
                          ProseMirror plugin placing every annotation at the deepest level that resolves
richtext/
  schema.ts               ProseMirror Schema generated from the schema JSON (`richtext_schema()` of the core)
  collab.ts               the document session (`RichTextCollab.acquire` / `release`), one per window and rich text
                          however many places show it: confirmed doc + working doc, debounced `richtext.apply_update`,
                          remote imports, one undo history, refused update → draft + rebuild (design §3.3.7)
  sync.ts, patch.ts       one editor view on the working doc: the selection kept over other people's changes, documents
                          brought in as small steps
  merge.ts                three-way merge by block id and characters: Markdown source against a document that moved on,
                          and edits of a block somebody replaced meanwhile
  commands.ts             what the toolbar, the `/` menu and the keys do, with one rule for where a command applies
  pictures.ts, incoming.ts  pictures between the paragraphs: placeholder → upload → one Commit with the asset and the
                          reference; what a paste or a drop brings in
  PictureView.tsx, PicturePicker.tsx  a picture at its place, or why it is not shown; choosing one and its words
  html.ts                 rich text ⇄ HTML; references that mean nothing here
  selection.ts            the selection shown while a tool holds the focus
  drafts.ts, DraftsBar.tsx  what was refused, left by a closed page or overwritten: read, copied, put back next to its place
  blockId.ts              block_id plugin
  RichTextEditor.tsx      editor view, format tools (near toolbar on a canvas, a bubble over the selection elsewhere),
                          `/` menu items, Markdown source mode switch, object_embed node view, static renderer
  inputRules.ts           Markdown shortcuts while typing (# - 1. > ``` --- ** * ~~ `), Backspace undoes one
  slash.ts, placeholder.ts  the `/` command plugin; empty-text / empty-line hints
  markdownSource.ts       Markdown source ("notepad") mode: segments per top-level block, block-level apply, rebase
  EditorMenus.tsx         `/` menu, format bubble, MarkdownSourceEditor (design/workspace/流式页交互改进.md §3–§4)
  drafts.ts, loro.ts
state/outline.ts          OutlineModel: the two trees kept up to date from the change stream's operations (no full
                          re-read on a move); per-entity subscriptions for Blocks
state/userState.ts        user work state (mode, sub-mode, active Surface, viewports, `ui:*` layout preferences…):
                          IndexedDB + server
state/recent.ts           the most recent workspace per service target and principal (app-level, localStorage)
state/freshness.ts        subscribes to `doc.freshness`; the front end never derives freshness itself
state/presence.ts         who is online (UI 框架 PRD K2): `usePresence()` registers this window (`presence.heartbeat`
                          every 10 s, at once on a canvas switch, `presence.leave` when unused), self first; offline
                          or refused, only this window's person; `presenceName`, `presenceGroupLabel` (所有者 / groups / 访客)
state/worklog.ts          the work log (K3): `useWorkLog({ filter })` over `ws.work_log` (50 a page, `loadMore`), refreshed
                          on Commits, this window's runs and every 15 s; `describeWorkLogEntry`, `workLogActor`, `workLogLocation`
ui/
  WorkspaceList.tsx       list / New (blank or template) / import / export / clone / delete
  WorkspaceView.tsx       store context + shell; registers the shipped Block definitions
  shell/                  WorkspaceShell (top-level views, active Surface, right panel, dialogs, layout preferences),
                          MainToolbar (icon, name, Surface switcher, data source, main menu, collaboration),
                          MainMenu (the function index), ViewToolbar (sticky notes, zoom and view navigation,
                          identity, share link), StatusSummary (the bottom-right status area: save / sync /
                          connection, persistent alerts and notices; the 修改状态 panel), SidePanel, dialogs (New, export, import, help, leave check),
                          popover.tsx (popovers and keyboard menus), shellContext.ts, panels, annotations panel
  datamode/               the data mode (UI 框架 PRD §5; no tool-zone row above it): ObjectTree (its head holds 返回画布
                          and the main menu; data sources by default, filters, search, the 宏 folder and the 工作区权限
                          row last, the row menu of `data.*` actions, drag to move), tabs.ts (preview and
                          fixed tabs in `ui:data-tabs`; `openDataEditor` opens an object's editor from anywhere),
                          TabStrip / EditorHost (one mounted editor, scroll kept per tab), editors (each type's standard
                          editor, a macro's task / code / runs pages), SideBar (属性 / 权限 / 修改记录), StatusInfo (the
                          bar's object half), PhoneDataMode (one column: tree, editor, bottom panel), dialogs, ops
  sources/                data-source helpers shared with the canvas: dataOps (type labels, new data), RelationsPanel
                          (doc.relations), SourcePanel (publication, sources), FreshnessBadge, sourceLinks, presets
  canvas/                 CanvasView (sub-modes edit / view / path editing, selection, pointer tool,
                          one-shot placement, insert, clipboard, group, cross-Surface move, keyboard), ObjectToolbar,
                          InsertCatalog + catalog.ts (the one insert catalog), clipboard.ts, surfaceManage.tsx
                          (rename / icon / delete pre-check), icons.tsx (preset canvas icons), FlowSurface +
                          flowOps.ts (the page as a document: handles, drag, insert after, continue writing), layout.ts,
                          tools.tsx (near toolbar, context menu, inspector); pdfImport.ts + ImportPdfDialog.tsx +
                          pdfImportRequest.ts (PDF pages → a new canvas with a presentation path, design/workspace/BuckyOS
                          AI Workspace PDF 导入与放映方案讨论.md; the converter is ../aiworkspace/import-pdf, `@pdf/*`)
  import/                 table data import (notepads/done/aiworkspace-table-import-todo.md; the importer is
                          ../aiworkspace/import-table, `@table/*`): tableImportRequest.ts (request sink: source, ask /
                          wizard, canvas or data folder), TableImportDialog.tsx (ask step, one-screen wizard, progress,
                          report; mounted at the shell so the data tree can open it), tableImport.ts (plans checked by
                          WASM normalize_value, commits of ≤ 20 000 rows / 6 MiB, the original file kept),
                          tabularFiles.ts + tableReader.worker.ts (CSV here; xlsx and SQLite — sqlite-wasm
                          `sqlite3_deserialize` — in a Worker), clipboardTable.ts (is a paste a table), copyTable.ts
                          ("copy as table": the BuckyOS typed table, TSV + HTML with data-buckyos-table / data-buckyos-value)
  canvas/render/          RenderHost (world layer + camera transform, three-level culling with hysteresis, LOD
                          placeholders, mount budget, overlay, gestures that commit once; painting and hit testing
                          share one order, BlockTree pre-order as a z-index, frames in a stable DOM order by id),
                          camera.ts, spatialIndex.ts
  blocks/                 registry.ts (BlockDefinition, mode policy), BlockHost (lifecycle, mode dispatch, budget,
                          error boundary, generic fallback), useBlockContext (shared renderer / inspector / action
                          context), builtin.tsx (table / richtext / record / asset / note /
                          frame / shape), editors.tsx (the data editors shared with the data-source view), samples.tsx
                          (extension sample 1: metric, bar chart, frame-sequence video)
ink/                      pen handwriting (notepads/aiworkspace-handwriting-todo.md) — see "Handwriting" below:
                          model.ts (format, width curve, sampling, simplification, segments, geometry, hit tests),
                          input.ts (one stroke per pointer), paint.ts (the live layer), book.ts (decoded strokes, strokes
                          waiting for their Blocks, writing and erasing), inkBlock.tsx (the `ink` Block), InkBar.tsx,
                          prefs.ts (`ui:ink`)
  media/                  media assets (design/workspace/BuckyOS AI Workspace 多媒体对象.md): kinds.ts, poster.ts
                          (poster and facts of a file: video frame, PDF first page via pdfDoc.ts — pdf.js with the CMaps and
                          standard fonts the build serves under aiworkspace/pdfjs/ —, audio cover via
                          audioCover.ts), stage.ts (file + poster upload, Block size), source.ts (Preview Source
                          Resolver `aiworkspace-asset`, the Surface's media session), AssetMedia.tsx (picture /
                          poster / card, in-place playback and the preview dialog with the system Preview component; on a
                          phone the dialog is a page that takes the title row over, `components/PhonePreview.tsx`)
  extensions/             declarative.tsx (interpreter of `buckyos.block-def` declarative definitions),
                          HtmlBlockHost.tsx + htmlRuntime.ts + bridge.ts (HTML extension Blocks: same-origin iframe,
                          `window.aiws` v2 API — named bindings, watch, typed writes in one batch —, snapshots,
                          local fallback)
  wish/                   WishService (service runs of `wish.xllm@1`: analyze, code (repair), run the macro,
                          cancel, resume, roll back a run record), WishCard (the card: four tabs, the next-step
                          button, the run button), WishRecords + records.ts (run records from `payload.history`),
                          dialogs (request, task contract, macro, log, a version), WishInspector (the properties),
                          ProgramView, wishBlock
  TableViewCell.tsx       virtualised table view (database grid: type icons, pills, tick boxes, "+ 新建" line, "+"
                          field column, arrow keys between cells), inline editing, filter / sort, conflicts; also the
                          source mode; fieldOps.ts (adding a field, shared with FieldManager)
  tablePager.ts           paged rows of a table view (session.query: the replica's evaluator, or SQL compiled by the core), refresh from the change stream
  FieldManager.tsx        fields, options, migration pre-check
  annotations.tsx         cards next to a rich text, aligned with their anchors
  annotationInfo.ts       anchor states in words, labels, jump to an annotation
  notes/                  sticky notes, discussions, poll results, resolutions and Block or record attachments
  documents/              a rich text as a document (see “Documents” below): preview.ts + useDocument.ts (title, first
                          lines and first picture from one read, per version), DocumentCard.tsx, DocumentView.tsx +
                          DocumentText.tsx (opened over the canvas, back to where this person was), documentLink.ts
                          (address, the places that show it), documentOps.ts (one more place, a separate copy, an empty
                          one goes again), fromNote.ts + NoteDocument.tsx, fromPage.ts + PageDocument.tsx
  ValueEditor.tsx, values.ts, creators.ts
api/demos.ts              the two phase-two demos as commit sequences (季度经营分析, AI 短片工作流), built in the
                          language of the moment
fixtures/project-workspace.commits.json   copy of the backend fixture (the e2e suite asserts they are identical)
wasm/                     wasm-bindgen output of aiworkspace-wasm (src/frame/aiworkspace/wasm/build.sh)
```

Outside this directory: `src/serviceWorker.ts` (registration), `src/service-worker/sw.template.js`
(the worker) and the `desktop-service-worker` plugin in `vite.config.ts` (generates `dist/sw.js`).

**One seam.** Views never call the client. Everything goes through `WorkspaceSession`
(`api/session.ts`). `AIWorkspaceAppPanel.open()` picks the implementation: `ReplicaWorkspaceSession`
when this device has a prepared replica of the workspace and this window gets its holder lock,
`OnlineWorkspaceSession` otherwise (the top bar says which, and why).

## Language (i18n)

The app follows the Desktop's language (its I18nProvider) and has full tables for the product's languages
(`src/kernel/node_active/i18n.ts`): English, Simplified and Traditional Chinese, Japanese, Korean, French, German,
Spanish and Russian. A Desktop language without a table (Arabic) reads English.

- **Tables.** Every string a user can see is a key `aiworkspace.<area>.<name>` with an English and a Chinese
  entry in `src/i18n/aiworkspace/<area>.ts` (common, shell, canvas + drawio, blocks + connector, wish + extension,
  data, presentation, richtext, core, demo), and an entry in each other language's table
  `src/i18n/aiworkspace/locales/<language>.ts` (one file per language, grouped by area). A new key needs all of
  them; the guard below fails otherwise. Placeholders are `{{name}}`. A text with `{{count}}` may have plural
  forms after its plain key, picked by the language's CLDR rules: `<key>_one` (English, French, German, Spanish;
  Russian also `<key>_few`, the plain key being the 5–20 form); Chinese, Japanese and Korean have none. The tables
  are not part of the Desktop dictionaries (nothing else shows them).
- **Loading.** English and Simplified Chinese are in the bundle; each other table is a chunk of its own, loaded
  when its language is first asked for. The app's entries (the Desktop window, its routes, the Workspace page,
  the print renderer, the Replica Worker) wait for `loadAiwsLocale()` before they render; a live switch keeps the
  text in the language shown before until the new table has arrived, then `useAiwsText` re-renders.
- **Use.** React code: `const { t, tNode, num, dateTime, list, clauses, compare } = useAiwsText()` — re-renders
  when the language changes. Code outside React: `aiwsT(key, vars)` / `aiwsText()` from `i18n.ts`, called when
  the text is produced, never at module load; an exported label map is `localizedLabels({...keys})` or has
  getters, so it reads the current language when used. One template per sentence (no translated fragments
  glued together); lists and clauses through `list` / `clauses`; numbers and times through `num` / `dateTime` /
  `time` (never a hard-coded `'zh-CN'`). Keys are always written out as one literal — never assembled — so the
  guard can see them.
- **Where the language comes from.** The provider stores the choice before it re-renders (`src/i18n/provider.tsx`),
  so text produced outside React during that render is already in the new language. The Replica Worker has no
  page storage: every request carries the page's language (`WorkerRequest.locale`). HTML extensions get it as
  `window.aiws.locale` and `<html lang>` (an extension shows English for a language it has no text for). The
  shared draw.io module (`@drawio/*`) stays language-free: it returns ids and codes, `ui/canvas/drawioText.ts`
  turns them into text. The offline start page of the service worker cannot read the Desktop's choice and says
  it in both languages, the browser's first.
- **Text that becomes document data** — demo content, default names of new objects and canvases, edit and commit
  labels — is written in the language of the moment, like anything a user types. A wish's run records keep only
  their material; `ui/wish/records.ts` writes them in the reader's language.
- **The backend speaks English** — its problem texts, the documents it writes (result group titles, commit messages), the data profile and the prompts it sends to models; it does not follow the
  Desktop's language. `fixtures/project-workspace.commits.json` (byte-identical with the backend's fixture) is
  sample content and stays Chinese.
- **Checks.** `deno test --allow-read --allow-env tests/datamodel/aiworkspace-i18n.test.ts [-- <path prefix>…]`
  (from `src/frame/desktop`): the English and Chinese tables have the same keys and placeholders, every other
  language's table has every key with the same placeholders and only its language's plural forms
  (`aiworkspace-i18n-runtime.test.ts`, with `--no-check --unstable-sloppy-imports`, checks loading and plurals), no Chinese is left in string
  literals or JSX text of this app or the draw.io module (a literal that must stay is marked `i18n-exempt: <reason>`), every key named in the source exists and every key is
  used. The e2e suite runs in zh-CN (`tests/aiworkspace/fixtures.ts` sets the stored language for every browser
  context) because its assertions match the Chinese UI; `i18n.spec.ts` runs the English UI — no Chinese on screen
  through the list, a demo created in English, menus, panels, catalog, a wish card, presentation and data
  sources — and switches the language live and back; it also makes a workspace in Japanese and switches live to
  Russian (a table loaded on demand).

## Documents (notepads/aiws-document-block-todo.md)

A document is a `buckyos.richtext`; nothing else is stored for it. A Block shows it as text or, with
`payload.config.display: "card"`, as a card (title, first lines, first picture). Opening it is a state of this window: over
the canvas on a computer, full screen on a phone; Back leads to the same canvas, zoom, scroll and selection.

- **One session, many views.** Every editor of a rich text in a window is a view on the same `RichTextCollab`. It stays
  while something is unsent, a picture is on its way or a step can be undone, and goes with the last view otherwise. Cards
  read `ui/documents/preview.ts` and start no session: 30 cards on a canvas are 0 editors and 0 collaboration requests.
- **Addresses.** `page=document` opens the document of a Block (`block=`), `at=<block id>` goes to a paragraph; a paragraph
  that is gone is said above the text.
- **Copies.** On its own canvas a copied Block gets a text of its own; pasted on another canvas it shows the same document and
  says so, with "a separate copy" a press away. The last Block that shows a document takes it along when deleted.
- **Pictures.** An `image` block refers to an asset in the folder of the document. The bytes are read by whoever may read the
  asset; a reader who may not, an asset that is gone and one not in the replica each say so at the picture's place.
- **From a note, from a page.** Both make a new document in one Commit after a preview and leave the original as it is; the
  last line links back. A page with anything but texts and pictures, with parts the user cannot see or with permissions
  of its own is refused with the reason. "Grow into a canvas" puts the same document on a new flow page.
- **Canvases left out of the navigation.** `config.unlisted: true` on a Surface: `entity.outline` gives `unlisted`, the canvas list and
  the recent canvases skip it. Links, search and "show all" lead to it; permissions do not change.

## Offline (design §6, first-phase document §7)

**Supported environment.** Chromium-based browsers with OPFS synchronous access handles in
dedicated Workers, Web Locks and Service Workers, in a secure context (HTTPS or localhost).
Tested: Chromium 151 (Playwright's headless shell, Linux). Firefox and Safari are **not tested**;
there is no IndexedDB fallback — where a prerequisite is missing the app says "离线不可用" with the
reason and stays in online direct mode. Storage: the official `@sqlite.org/sqlite-wasm` (3.53.4) on
the **`opfs-sahpool` VFS**, one pool (`/.aiworkspace/replica-<workspace_id>`) and one database per
workspace; it needs neither COOP/COEP headers nor `SharedArrayBuffer`.

**Preparing.** "准备离线" in the top bar of an open workspace: persistent storage is requested
(`navigator.storage.persist()`; refused → offline unavailable), the holder lock is taken,
`replica.bootstrap` → download → import into OPFS, then every referenced asset up to 8 MiB is copied
into an OPFS asset area (larger or failed ones are listed as skipped). A backend refusal (no
workspace-level `read`) is shown as is.

**Single holder.** The Web Lock `aiworkspace-replica:<workspace_id>` (exclusive, `ifAvailable`),
held by the page for as long as its session lives. A window that does not get it never starts a
Replica Worker: it runs online direct, says "此窗口未启用离线", and is read-only while the backend
is unreachable. When the holder is closed the lock is free and "接管离线副本" in the other window
opens the replica there.

**What "saved" means.** The replica database is the imported confirmed layer plus
`pending_submissions`, `drafts` and `replica_meta`. The working view is not stored: it is the
confirmed layer with the pending submissions replayed by the WASM engine (first-phase document
§11-12; hence no `preimage_json`). A local edit resolves `saved_locally` only after the transaction
inserting its pending row committed; rows changed by `apply_remote`, `confirmed_seq` and
removals / state changes of pending rows are one transaction; if a transaction fails the engine is
rebuilt from the database. Rich text: editor updates are `richtext.apply_update` submissions, so
text typed offline survives as pending rows (there is no separate `richtext_working` table).

**Sending** follows design §6.4 literally (`replicaSession.ts` header). The network stays in the page
(the zone transport's session lives there); the Worker is engine + storage only.

**Application resources.** A production build has `sw.js` next to `index.html` (scope = the Desktop's
directory, so the control-panel directory handler needs no extra headers). It precaches every built
file into a cache named by a hash of the build, serves the entry — the Desktop root and `/workspace`, and on a
workspace's own origin (`aiws-<id>.<zone>`) every navigation, with aiws.html — network-first with the cached entry as fallback, built files
cache-first, and touches nothing else. The entry is revalidated on every navigation, also when the browser goes
back to it or restores it. The build's `base` is `/` (absolute asset URLs), so the entry
works under a two-level path. A new build installs in the background
and takes over when the old pages are closed; a page reloaded past the cache has no worker and is taken over at once,
so what only the previous build has under `assets/` stays until the next activation, and the rest is deleted.
If the entry or any built file is missing at an offline start, the worker answers with a
page that says so instead of starting a broken application. The Vite dev server registers no service
worker; the app then says that only already open windows keep working.

## Run against the standalone backend

```bash
# backend (from buckyos/src)
cargo build -p aiworkspace
AIWS_RUN_DIR="$(cd ../.. && pwd)/.work/aiws-standalone"
mkdir -p "$AIWS_RUN_DIR"
printf '%s\n' '{"tokens":{"tok-alice":{"principal":"alice"},"tok-bob":{"principal":"bob"}}}' > "$AIWS_RUN_DIR/tokens.json"
$(cargo metadata --format-version 1 --no-deps | python3 -c 'import json,sys;print(json.load(sys.stdin)["target_directory"])')/debug/aiworkspace \
  --data-dir "$AIWS_RUN_DIR/data" --listen 127.0.0.1:4120 --auth-file "$AIWS_RUN_DIR/tokens.json" --fixture-sources

# desktop (from src/frame/desktop) — the service sends no CORS headers, so Vite forwards /kapi/aiworkspace
AIWS_BACKEND=http://127.0.0.1:4120 pnpm run dev
```

Open `http://localhost:5174/?scenario=normal&aiwsDevToken=tok-alice` and start "AI Workspace" from the
desktop, `http://localhost:5174/workspace?aiwsDevToken=tok-alice` for the list in a tab of its own, or
`http://aiws-<id without ws_>.localhost:5174/w?aiwsDevToken=tok-alice` for a workspace's own page (the dev server serves aiws.html for
`aiws-*` hosts; `--public-base http://aiws-{workspace_id}.localhost:5174` on the backend makes its links point there). `aiwsDevToken` stores `localStorage['aiworkspace.dev'] = {"token":"tok-alice"}` (optional
`baseUrl`, `principal`); remove that key to go back to the zone path. `{"guest":true}` instead of a
token plays a visitor of a public link (no identity of its own; see below). Without `AIWS_BACKEND` the
Vite config is unchanged.

In a real zone nothing is configured: the app uses `buckyos.getServiceRpcClient('aiworkspace')` and
sends `Authorization: Bearer <session token>` to the asset route (uploads go through NDM, downloads through
`/bucket/v1`; the dev server forwards both to `VITE_NFS_PROXY`). Without a signed-in
account (a workspace's page never requires one) it sends a guest token instead — `gt_` + base64url of 32
random bytes (the zone's bearer token form, `name_lib::bearer_token`) kept in `localStorage['aiworkspace.guest']` — which reaches a workspace's `public` grant only (the
"一键公开分享" of the share panel); a guest whose link is not public is sent to `/login` and comes back.
A page opened while the Zone is out of reach has no session yet, which does not make it a guest: the identity the SDK
keeps for this origin (`localStorage['buckyos.identity']`, cleared by a sign-out or a refusal) says who it is until
the session can be renewed.

The directory upload queue retains its file until the authenticated session has re-read the named member
and the original through the asset or mounted-file route. The response must identify the same file and total
length. The client compares the first 64 KiB with the local file, or the whole file when smaller. A deduplication
hit takes the same path after a lost receipt. Permission or network failures leave a retryable job.

## Tests

```bash
# from src/frame/desktop; cargo must be on PATH (or set AIWS_BIN=<path to the aiworkspace binary>)
pnpm exec playwright test --config=playwright.aiworkspace.config.ts
```

One command runs everything. The config builds and starts the real backend on a free port with a
temporary data folder (`tests/aiworkspace/start-backend.mjs`), starts Vite with `AIWS_BACKEND`, and
runs `tests/aiworkspace/*.spec.ts`. The Desktop shell stays on its mock runtime; the app talks to the
real process. Assertions about persisted state go through kRPC directly, not only through the DOM.
The standalone auth file supplies static `tok-alice` / `tok-bob` identities and `--fixture-sources`
supplies controlled sources. `start-backend.mjs` starts a scripted OpenAI-compatible model for wish
analyze/execute/map calls. This suite exercises the real Workspace server and xllm integration with
controlled returns; it does not run Zone SSO/Gateway/RBAC, AICC or paid Provider inference.

The default Desktop `pnpm run test:e2e` does not select this suite; its `testDir` is different.
The backend temp folder uses Node `tmpdir()` (set `TMPDIR` to the project `.work` when needed),
while Playwright and the preview build currently write under Desktop `test-results/`. Follow the
project scratch-path rules before executing a long remote run, and launch it detached.

The offline specs (`offline*.spec.ts`, V15–V17) additionally use a production build served by
`vite preview` (built by the config into `test-results/aiworkspace-dist`), because only that has the
service worker. Each of those tests has its own on-disk browser profile (Chromium grants persistent
storage only there, and only with the durable-storage permission the fixture sets) and reaches the
preview server through its own TCP relay (`offline-fixtures.ts`): closing the relay is a real network
cut — connection refused for the page, the Worker and the service worker — and gives every test its
own origin, i.e. its own OPFS, service worker and localStorage.

## Phase two in short

- **Two top-level modes** on one session, one undo stack and one pending queue: 数据源 (three columns) and 画布
  (Surfaces, edit / 查看 / 路径编辑 — see “Presentation”). Modes, sub-modes, the active Surface and every Surface's viewport are
  user work state (server + IndexedDB), never document commits.
- **Canvas**: the camera is a CSS transform, not React state; Blocks are culled in three levels with hysteresis;
  small Blocks get placeholders; editors and HTML runtimes have a mount budget; a drag or resize is one commit
  (Esc = none), auto-merged (later arrival wins) with a "位置已被修改 / 重新应用" notice. Insert creates data in the
  Surface's content folder plus its Block in one commit; frame / shape are pure UI Blocks.
- **Blocks**: a front-end registry decides which Renderer shows which data; unknown renderers, unsupported versions,
  unreadable data and thrown renderers fall back inside the Block. Declarative and HTML definitions are document
  entities. HTML Blocks run same-origin (no sandbox, D16) through `window.aiws`.
- **Wishes** (许愿格交互升级, `notepads/aiws-wish-card-interaction-todo.md`): everything happens on the card —
  analyze (task contract; a missing input fails the run) → write the macro (saved alone; its trial run is only in
  the record) → run the macro (results, Blocks, `last_run`). The service writes at the end of each stage, one commit
  with a run record in `payload.history`; there is no candidate and no apply. A run record's “回滚” takes that stage
  back (`proc.rollback`). The run button runs the macro only; the next-step button follows the tab. Inputs, input
  links (light blue) and result links (light orange) are drawn by `ui/canvas/wishLinks/`, never saved.
- **Freshness** comes from `doc.freshness` (core) and is shown identically on wish Blocks, result Blocks, the data
  tree and the detail panels.

## UI improvement (design/workspace/BuckyOS AI Workspace UI改进.md)

- **What opens.** The usual way is a browser tab of its own: `https://<zone host>/workspace` (the list) or
  `https://aiws-<id>.<zone host>/<workspace slug>/<surface slug>?id=<surface>&block=<block>` (one workspace on its own origin, also the share link; the
  two are removed from the address once the workspace is open). In a tab the address is the state: opening,
  switching and closing change it (after the leave check), back / forward / reload follow it, and nothing is
  restored automatically. In a Desktop window a normal start reopens the workspace this identity last opened
  successfully (`state/recent.ts`, keyed `mode|target|principal`) on its remembered Surface (`surface:active`);
  closing a workspace pauses the restore for the rest of the app session; the main menu's "在新标签页中打开"
  opens the workspace and its Surface in a tab. A gone Surface falls back to the first readable one and says so.
- **Chrome.** The canvas fills the window; the main toolbar (top left), the view toolbar (top right: add
  sticky note, zoom ▾ with presets / fit, identity, share) and the vertical object toolbar float in screen space
  (`camera.setInsets` keeps fitting and centring out from under them). The object toolbar has fifteen fixed buttons
  (select, pen | text, rich text, media, table, mind map, shape, connector, frame, wish, note, insert… | undo, redo);
  select, table and shape carry a corner mark and open a second column beside the toolbar (select / pan; table,
  calendar, to-do and the standard tables; the basic shapes merged with the shape library). Pinned extensions follow
  "insert…". On desktop and phone, a compact bubble floats at the bottom right beside the Agent chat icon.
  The dot is green when idle. Otherwise it changes color and shows one short label for the most urgent issue or
  activity. The label and bubble keep their usual colors. The online count (K2) opens the member list. The dot and
  label open details about pending changes, the connection, running tasks and recent work (K3, `ui/framework/WorkLog.tsx`).
  Alerts and notices stack above the bubble. The collaboration zone also has the avatar stack and members panel
  (`ui/framework/members.tsx`); `FrameworkHost` registers every open window (on a phone too).
  The right panel shows one tab at a time (属性 / 引用与依赖 / 批注 / 协作 / 修改状态): layout width when the
  application container is ≥ 1100 px, a drawer below. Size classes: wide ≥ 1100, medium ≥ 760, narrow.
- **One action per function.** Menus, toolbar buttons, the context menu and shortcuts call the same functions in
  `CanvasView` (`CanvasCommands`). Insertion entries come from `BlockDefinition.catalog`; workspace extensions
  from `buckyos.block-def` entities. Nothing prompts for a title: text, notes and wishes open their editor at once;
  entries that need data or a file ask for it first.
- **Clipboard and drops** (`ui/canvas/transfer.ts`, 剪贴板规范 §2–§4). A copy or cut keeps the clip in a desktop
  transfer record scoped to the workspace and writes its handle with readable text (`text/plain`, `text/html`) and,
  for resource Blocks, a Zone reference list. A valid handle in the same workspace restores the objects. A copy
  creates new Block or group IDs and clones canvas-owned data on the same canvas. Other views share their source.
  A cut marks the objects and moves them once, in one commit, keeping their identities.
  Copying a single table Block also writes the current view as typed HTML and TSV. The table includes the visible
  columns in order and up to 20,000 matching rows, including rows outside the viewport. In another workspace or
  after a reload, pasting opens the table import dialog with the title and column types filled in. If the browser
  blocks an asynchronous clipboard write, the native copy still works within the current workspace window.
  A paste or drop tries objects of this workspace → Zone references (read like a picked file, then the drop path) →
  typed table → files → HTML table → text (BuckyOS addresses ask "file or text", TSV, draw.io, SVG, a text Block).
  Editors keep the text clipboard; an inner drop target (a directory) claims its drop.
- **Desktop windows.** Opening a workspace from the list, an import or a deep link uses
  `desktopUIStore.openWorkspace`. Opening it again activates the existing window. Only a new target moves the
  view. The workspace menu opens the list separately. Each window owns its session, overlays, keyboard handlers
  and file deliveries. Commands with entity IDs are scoped to the store because copies of a template share IDs.
- **Leaving.** Close, a changed tab address, window close and log out run `store.prepareLeave()`; what would
  be lost is asked about (返回处理 / 导出后离开 / 仍然离开). Closing or reloading a tab with such edits makes the
  browser ask (`beforeunload`). In the BuckyOS client the workspace's page is a window of its own, which asks the
  page before closing (`TabHost.guardClose`, the app-frame `beforeClose` of `app/standalone/frame.ts`): while the
  question is open the client keeps the window, and "仍然离开" closes it. In a Desktop window the identity menu logs out through the Desktop
  (`buckyos:request-logout`); in a tab it signs out itself (`src/auth/signOut.ts`, the same `/sso_logout` flow).
- **A phone's title row** (proposals/mobile-app-frame TODO T4.0, T4.2). The shell determines the form factor
  (`useFormFactor`, `max-width: 768px`). On a workspace's own origin, the page sets `PageFormFactor` once at startup.
  When the device has rotated from portrait to landscape, its portrait width also counts toward the same cutoff.
  Pointer type and container width do not affect this decision. A phone screen has one title row, the
  system's: the home puts its title, search and categories (the second row, `tabs`) into it with `useMobileHeader`,
  and "filters" / "refresh" into its "more" menu with `useWindowMenu`; its card list is the registered scroller.
  Inside a workspace no screen draws a bar of its own (`ui/phone/titleRow.tsx`, `usePhoneRow`): the canvas
  (`PhoneTitle`) puts the canvas's name over the workspace's. Tapping the title opens the workspace's searchable
  canvas and folder picker. The list button opens the current canvas's object tree. On a free canvas, choosing a
  Block frames it in the viewport. Flow and reading views use document order and scroll to the Block or heading.
  "More" opens the main menu, with undo and redo first while editing a flow page. Groups open as sheets.
  The data mode's tree and editor, an expanded Block (covering the row) and a control's page do the same with their own
  title, Back and menu. A file's viewer (`PreviewPane`, the media preview) covers the row with the file's name, its place
  in the list and Back (`usePhoneTitleRow`); a session's room has no row, so the viewer keeps its own close there. The
  workspace's own registration (`PhoneShellRow`, the shell's first child, so the screens'
  come after it) names it until a screen does, and its Back leaves the workspace for the list (the leave check
  applies). The row of `/workspace` is the shared standalone page's (drawn in a phone-sized browser tab, by the client in the BuckyOS
  client); a Workspace's own origin hosts it itself (`standalone/StandalonePage.tsx`: `MobileAppHeader` in a
  phone-sized tab, the whole header handed to a client that draws `header.v2`, with the title panel on `header.v3`). AI Workspace is immersive: the page
  runs under the row, and `--aiws-inset-top` / `--aiws-inset-bottom` (`aiworkspace.css`) are the host's insets, or the
  safe area where no host draws, for what must stay clear of it (the canvas picker, the home's cards, New / Import, the
  status dock, the data mode, an expanded Block, a control's page).
- **Layout preferences.** The tool zones' switches and whether the status bar is expanded are the person's across
  Workspaces (`user.get_prefs` keys `zones`, `status.expanded`; `ui/framework/personal.ts`); the grid, the side drawer
  and the pinned extensions stay in this Workspace's user state (`ui:grid`, `ui:side`, `ui:pinned-defs`). "恢复默认布局"
  clears both, never the document.
- **Toolbar configuration** (UI 框架 PRD §4.6, `ui/framework/config.ts`): built-in, the Workspace's settings
  (`config.toolbar` on the root, `manage`), the canvas's `config.toolbar` (`structure`), the person's `zones`, merged by
  the items' keys; "视图 ▸ 自定义工具栏…" (`ui/customize/`) edits a shared layer. App mode: every zone hidden and locked —
  `structure` / `manage` keep a collapsed ⋯ top left (`ui/framework/AppModeEntry.tsx`), alerts stay.

## Standard object interaction (design/workspace/标准对象的交互改进.md, S1–S3)

- **Object = content, host = state.** A canvas frame (`.aiws-frame-block`) draws nothing: each type draws its own
  look (notes a coloured sheet, wishes a card, text straight on the canvas). `BlockDefinition.chrome` only says
  whether content larger than the Block is clipped (`clip`, the default) or drawn outside (`none`: frame, shape,
  note). Hover, selection, editing, the cut marker, lock badge and gesture hints are drawn by the RenderHost
  overlay (SVG for outlines and handles, an HTML layer for affordances, the rotation handle and hints).
- **Hover** shows a solid outline at once and the Block's affordances after 150 ms (`BlockDefinition.hover`; by
  default the data's name): at most one label and two buttons, buttons only when the Block is ≥ 64 px on
  screen. A hovered or selected Block publishes its outline shape, resize rule and affordances to the overlay
  through `BlockMetaContext` (no extra reads). On touch the affordances come with the selection.
- **Selection** (edit mode, layout allowed, not locked, not editing): round corner handles (Shift keeps / frees
  the proportions per `resize.aspect`), edge zones, a rotation handle outside the bottom-left corner (Shift
  snaps 15°, a double press resets), sizes by pointer type (`usePointerType`). Several Blocks: member outlines
  and one group box.
- **Near toolbar** (`tools.tsx`): `ToolbarItem`s — the Editor's tools while editing (from `EditorToolbarContext`:
  editors call `useEditorToolbar(owner, items)`, extension Editors `RenderContext.setEditorToolbar`), the type's
  tools (`BlockDefinition.toolbar`; an extension without one shows its actions as words), the common ones
  (annotate, lock / unlock, AI) and "more" (= the context menu). Items that do not fit move into "more". Where
  there is no near toolbar (flow page, data-source view) the same items are drawn inline (`InlineTools`) and the
  lock stays a bar.
- **Intents** (`editorToolbar.ts`): `requestIntent(cellId, value)` carries "open this panel", "type this", "put the
  caret here", "start" or "preview" from the canvas into an Editor that mounts later; the receiver consumes it.
- **Wish** on a free canvas opens in the right panel (`wish` tab); its Block stays a card (`OpenWishContext`).
  "Run" opens it and starts the next pass (analysis, or execution once the analysis is current).
- **Rotation** is `placement.rotation` (degrees, `[0, 360)`): `Laid.rotation` / `Laid.bounds` (`layout.ts`), the
  frame's CSS `rotate` (drags use `translate`, which composes with it), hit tests in the turned shape
  (`spatialIndex.ts`, `geometry.ts`), resizing in the Block's own coordinates. Groups do not rotate yet.
- **Lock** is the shared `locked` key of a Block or group (inherited by a group's members): no handles, no moves,
  Delete / cut / grouping skip it with a notice; the core never enforces it.
- **Version check**: a service on another `protocol_version` (at open, after an outage, on a refused commit, or
  when a replica cannot replay a commit) stops the session with "please refresh" (`VERSION_MISMATCH`), keeping
  what is pending.

## Connectors (design/workspace/连接线实现方案讨论.md; 标准对象的交互改进 §6, S4)

- **Data**: a Cell with `view.type = connector`. The placement is the box around the two stored ends (`w` / `h` may
  be 0) and `flip` says which corner is which; `start` / `end` are null (a coordinate) or `{ entity_id, anchor }`
  with `anchor: { kind: 'named', id }`, one of the target's anchors; `route` (straight / elbow / curve), `controls`
  (`{u, v, dx, dy}` in the endpoint frame), `label` (`{t, offset}`; the text is the Cell `title`), `config` (look).
  The outline projects all but `config` as `EntityEnvelope.connector` (`state/outline.ts` mirrors the core).
- **Anchors** (`ui/canvas/connectors/anchors.ts`, 连接线方案 §4.3, §15): a line stores an anchor id; where it is
  belongs to the target. Default: 16 ids named like a compass rose (`n`, `nne`, … `nnw`) on a rectangle (corners,
  side midpoints, quarter points) and the same ids every 22.5° on an ellipse — 8 major, 8 minor. A definition may
  declare its own (`BlockDefinition.anchors`, an array or a function of the payload). Minor anchors are offered
  only while they are all ≥ 32 px apart on screen; an id the target lacks floats on its outline.
- **Geometry** (`ui/canvas/connectors/geometry.ts`, pure): stored ends, anchors (rect / ellipse, turned targets;
  the visible set, the anchor facing the other end, a connection handle's anchor), the endpoint-frame decomposition, the three routers (automatic elbow adapted from React Flow's
  smoothstep; curves as Hermite pieces through the points), arc length, label point, nearest point, bounds. Part
  of `connector@1`: a change that alters existing drawings needs a new `view.version`.
- **Layout** (`connectors/layout.ts`): the second pass of `layoutSurface` routes every line against the Blocks'
  world rectangles; `Laid.rect` stays the stored box (all placement writes use it) and `Laid.bounds` covers the
  path and label. A target's outline and anchors come from `BlockDefinition.shape` / `anchors` (either may be a
  function of the payload); `ShapeBook` reads the payload of targets whose form depends on it (`TargetForm`). Lines enter the spatial index along their
  path and hit within 6 px (or half their width).
- **Drawing** (`ConnectorFrame.tsx`, `paint.ts`): one frame per line in the paint order, `pointer-events: none`,
  SVG from one markup function that gestures also use to repaint in place (`LineRegistry`); caps scale with the
  width; the label breaks the line (a mask) unless it has a fill; low zoom drops the label and simplifies caps.
- **Gestures** (`RenderHost.tsx`): connection handles on one selected Block (mouse; one per side that has an
  anchor), the connector tool (L; it shows the anchors under the pointer before the press), a dragged end snapping
  to a visible anchor within 12 px or, inside a Block, to its major anchor facing the other end, end / bend / segment / label
  handles on a selected line, a double press on a line to edit its label, edge panning while dragging. Moving,
  resizing or turning Blocks re-routes their lines per frame without React. One gesture, one commit
  (`connectors/ops.ts`); payload keys are written with `expect`, placements auto-merge.
- **Lifecycle** (`CanvasView.tsx`, `clipboard.ts`): deleting Blocks freezes their lines in the same commit; copy
  keeps only bindings inside the copied set; flow pages neither show nor accept lines; a line drawn to blank
  canvas offers the "next object" (note, text, shape, wish) bound to its end.

## Block-controls and mind maps (design/workspace/脑图对象方案讨论.md; notepads/done/aiworkspace-mindmap-todo.md)

- **Registry** (`ui/controls/registry.ts`): a `ContainerDefinition` per control kind — attributes (`configSchema`),
  child rules, the named layout (`layout.solve`, from the shared `@controls/*` module), the `Chrome` drawn in the
  container's frame under its Blocks, the flow-page rendering, `create` (the insert catalog entry: container and a
  first Block to type into), the near toolbar, the keys while it or one of its Blocks is selected, and the `agent`
  self-description (the shared catalogue). A kind with no definition is drawn as a group with a note (R12).
- **Layout** (`ui/canvas/layout.ts`): a control is solved from the outline alone (nested controls first, R24), its
  `Laid.rect` is its box and `Laid.origin` what its stored x / y name; every node's `Laid.node` says its control,
  depth, growth side, pin, fold and branch colour. Folded nodes (`ui/controls/folds.ts`, user state
  `mindmap:collapsed:<container>`, R8) and their subtrees are not laid out. `nodeMeasurer` measures text with the
  canvas's fonts; the `mindnode` Block draws exactly the measured lines.
- **Mind map** (`ui/controls/mindmap/`): `definition.tsx` (toolbar: direction, edges, spacing, outline; keys: Tab
  child, Enter sibling, arrows walk the tree, Ctrl+/ fold, Ctrl+D duplicate in `CanvasView`), `nodeBlock.tsx` (the
  text node: inline Markdown title, typed in place, Tab saves and adds a child; its toolbar's Insert opens the insert
  catalog for it — the entry is created as its child, x / y "auto", a nested control "auto" all over, any other Block
  at the entry's size; no placing by click, no bulk imports, no lines), `Chrome.tsx` (implicit edges in one
  SVG, pins, the proposed layout while dragging), `ops.ts` (tree operations, navigation), `convert.ts` (rich text ⇄
  map, Markdown / OPML export, outline files dropped on a canvas), `FlowMindmap.tsx` (a map on a flow page: static
  SVG, pan and zoom).
- **Gestures** (`RenderHost.tsx`): a node drag moves its subtree; on a node it hangs as its child (beside it near an
  edge across the growth), on blank space it is pinned (R16) — also far from the map, whose box is its nodes' extent
  and follows; only a control with a box of its own (a composite, a to-do) refuses a drop outside it (R9) — the other
  nodes show the proposed layout meanwhile. Blocks of the canvas (not lines or pen strokes) dragged onto a node hang
  the same way (child, or beside it), laid out at their own size; elsewhere they move as before. A root's drag moves
  its map. The blank part of a map's box on the canvas covers nothing (`hitAt`): what lies under it is pressed first,
  except the group the map sits in; with nothing under it, it is the map. Controls have no resize handles, nodes do
  not turn and have no connection handles (their fold handle is there; relation lines are drawn with the line
  tool). Fold handles are screen-sized overlay buttons.
- **Clipboard** (`ui/canvas/clipboard.ts`): a node is copied with its subtree and its "auto" placement; pasted with
  a node selected it hangs under it, pasted on the canvas nodes become a new map; a whole control is placed by its
  origin.
- **Exports**: draw.io materialises maps (shapes and real lines, `@controls/drawio`); duplicating a canvas copies
  controls whole.

## Floating Blocks

`ui/canvas/FloatingBlocks.tsx` renders direct Surface children with `placement.viewport` once, next to the free
or flow host. World layout, its indexes and flow reading order omit the currently floating subtrees.
`viewportFor` resolves device settings. A phone can switch between a primary and alternate full-screen Block
via `showFullscreen` without changing its placement. The table and directory editors keep the Cell's configuration.
Print and presentation include the original position of device-specific and full-screen bodies, excluding toolbars. Each frame uses the existing
BlockHost, DataFlow or composite layout at zoom 1. The near toolbar uses a portal within this canvas. The host
toolbars and modal dialogs remain above both document layers. `@controls/viewport` computes the actual boxes
from the local safe rectangle and visible controls. A floating HTML toolbar expands toward the inside of that
rectangle, upward for bottom anchors. Expanding or resizing the window leaves the saved placement unchanged.

Use the Block menu or properties to pin, adjust or unpin in design mode. View → Floating objects can locate or
temporarily hide one in the current window. Protocol 1.3 is required on both the service and WASM. See
`tests/aiworkspace/floating-block.spec.ts` for the sample HTML toolbar, two real cards and touch interaction.

## Block extension contract

Register a `BlockDefinition` in `ui/blocks/registry.ts`. `useBlockContext` loads the Cell payload and key
revisions, resolves its exact renderer version and supplies the same definition, configuration, mode and
read-only state to the renderer, Inspector and near-toolbar actions; `chrome`, `shape`, `resize`, `hover` and
`toolbar` (previous section) are optional, a definition without them still works. Registry changes invalidate resolution
for mounted Blocks. Renderers and custom Inspectors have local error boundaries; failed actions report a
notice. Rich-text embeds pass their depth through this context and stop at `MAX_EMBED_DEPTH` (3).

The `html` and `declarative` registrations declare `definitionKind` and load `def_ref`. Resolution checks
the document definition's kind, `accepts`, `allow_no_source`, `config_schema` and HTML `api_version`
before mounting an implementation. `accepts: []` accepts no bound source; use `allow_no_source: true`
for a pure UI Block. Omitted `accepts`, `allow_no_source` and `default_size` use registered defaults. Validation uses the
existing Zod dependency's `fromJSONSchema` (minimum 4.4.3); its supported JSON Schema subset applies,
and conversion errors become a local `invalid_definition` fallback. Invalid values become `invalid_config`.

`config.snapshot` is reserved host metadata, excluded from the extension's configuration schema. It stores
`{ object_id, media_type, size }` and is indexed as an asset reference by the shared Rust core. Snapshot bytes
follow Cell read permissions and travel through export/import and offline preparation (subject to the
normal asset-size limit). `aiws.snapshot()` reports failed saves and refuses writes in view mode. HTML
startup timeouts, crashes and disposal reject waiting calls and release the iframe; retry creates a new runtime.

## Extension controls (notepads/done/aiworkspace-extension-p0-todo.md, p1-todo.md; backend README “Extension controls”)

A control is a `buckyos.block-def` built from a source folder in the user's home (`component.json` + entry files;
sub-folders allowed, file names are relative paths) by `ext.build`; the Desktop drives the same code as the CLI
(buckyos-websdk `buckyos/aiws_ext`) over the Files app's NFSP client (`ui/extensions/controlSources.ts`) and this
Workspace's session. Files beyond the 4 MiB a build carries inline are uploaded first as assets of the Workspace and
sent by reference (`assetUploader`, Q22).

- **Workspace controls dialog** (`ui/extensions/ExtensionsDialog.tsx`; main menu Insert → Extension controls → “Workspace controls…” (not a top-level item: the main menu must fit a small window), the insert
  catalog's extension tab, a definition's data-source detail): the definitions with identity, kind (declarative, HTML,
  composite), build revision, source (package, local build, inline), what it builds on (`deps`) and instance count
  (Cells and composite containers); per definition: edit source (pulls a working copy into
  `/home/<user>/AI Workspace/<workspace>/controls/<name>` when there is none, then opens Files there), build, pull,
  build on save (a watch per definition that outlives the dialog), last build and its diagnostics (instances and the
  definitions that build on it, `dependents`), a note when the home folder holds changes that were not built (L3),
  instances, insert an instance (the canvas opens its catalog at the definition, `ui/extensions/extEvents.ts`),
  remove (refused while instances use it); new control (skeleton in home + build: declarative, HTML or composite); add
  from my library (`ext.import`; what a control builds on comes along); import a `.pikg` file (uploaded into my own
  `exports` bucket, then `ext.install`, Q21); export the ticked controls to my library (`ext.install` from the
  Workspace), as a bundle folder in my home, or as a `.pikg` the service packs (`ext.pack`, Q20) — then download it or
  put it straight into my library. Exports name the controls whose home folder has unbuilt changes and go on. The
  folder each person builds from is their `user_state` `aiws:src:<def>`; `.aiws-build.json` in it keeps the base of
  the next build.
- **Build on save** needs NFSP watch, which the OS filesystem backend does not offer
  ([NFS §6](../../../../../../product/bucky_file/nfs_server.md#6-watch-通知面)). When `hello.features` omits `watch.sse`, or the folder
  gets no `watch_token`, the dialog disables the switch and asks to press Build after changing files, and
  `buckyos aiws build --watch` ends with `UNSUPPORTED` before building; neither opens or retries a watch. A watch that
  loses the capability while running stops the same way. Workspace data subscriptions are unaffected.
- The home folder is reached on a Workspace's own host (`aiws-<id>.<zone>`) as on the Desktop: the gateway gives
  `/nfs/v1` to the file service whatever the host (Q24). Phones list only.
- **Instance initialization** (`ui/extensions/InstanceForm.tsx`, `controls.ts`): the insert catalog shows a control's
  properties (`config_schema`, the A7 subset, validated with `z.fromJSONSchema`; only changed values are stored) and
  its named bindings (required ones block insertion); the new Cell (or composite container) gets `config` overrides
  and `bindings`.
- **Declarative named bindings** (Q18): an item's `bind: "<binding>.<expr>"` reads that binding's data (watched like
  the main source); other binds read the main source as before.
- **HTML assets** (host API 2, additive): `aiws.asset(name)` answers a blob URL of a file the definition's
  `component.json` lists in `assets`; the host reads it from the source snapshot (`bridge.ts`), the iframe makes the
  URL in its own realm and revokes it when it unloads (`htmlRuntime.ts`).

### Composite controls (P1)

- **Host** (`ui/controls/composite/`): one `ContainerDefinition` for the container kind `composite` (registered beside
  the mind map). Which control an instance is, is its `def_ref`; the layout is the shared solver
  (`@controls/composite`, `solveComposite`: `stack` column / row with spacing and padding, slots in `top` → `stack` →
  `bottom` order, or `fixed` where every child keeps its x / y), read from the outline (the core projects a composite
  definition's `composition` and `config_defaults`, `state/outline.ts` mirrors it). `Chrome.tsx` draws the background,
  radius, border, the title band (`{{config.<key>}}` from the instance over the defaults; hidden while the title's slot
  holds something) and the `empty` text. The properties are the definition's form (`Inspector.tsx`, side panel).
- **Insert**: composite definitions are extension entries of the catalogue (`ui/canvas/catalog.ts`); inserting one
  creates the container and, for each slot with `min`, Blocks of the first kind it accepts (`model.ts`
  `compositeCreate`). The bare host is never offered.
- **Slots** (`model.ts`): what a slot accepts (`cell:<ident>`, a view type, `container`; none: anything) and `max` are
  checked here (Q15: the core only checks that a child's `slot` names a slot). Dragging Blocks onto a composite's
  Block puts them beside it in its slot, onto blank space of a stacking composite appends them, and a Block no slot
  takes is refused with a note (`RenderHost.tsx`, `CanvasView.tsx` `moveNodes`; `tree.move` carries `slot`).
- **Copy / paste / duplicate** (`ui/canvas/clipboard.ts`): a composite instance whose source is still here is pasted
  with `tree.clone` (ids known beforehand through the WASM `clone_id`); a composite's Blocks pasted on the canvas stay
  ordinary Blocks (only a tree control's nodes get a mind map around them); a Block pasted into a composite takes the
  slot of the Block it follows, else the first that accepts it.
- **Define as control…** (selection → more actions; `ui/extensions/DefineControlDialog.tsx`): one slot per selected
  Block (accepting what it is), `fixed` or `stack`, component.json + composition.json + AGENT.md written into home and
  built; optionally the selection is replaced by an instance in one Commit (container, `tree.clone` of each Block into
  its slot, the originals deleted).
- A flow page shows a composite as a group (its Blocks in order; Blocks are added on the canvas). Phones show
  instances read-only and do not offer “Define as control…”.

### P2 / P3 (notepads/done/aiworkspace-extension-p2p3-todo.md; backend README “Extension controls P2 / P3”)

- **Per-property writes** (Q28/Q29, `ui/blocks/ops.ts` `submitProps` / `setCellConfig`): the instance Inspector
  (`ui/controls/composite/Inspector.tsx` `InstanceInspector`, for composite containers and control Cells), the
  declarative Inspector fields, Block tools and the HTML snapshot write only the changed properties of `config` /
  `bindings` / `on` as `entity.set_props`, each with `expect` from `key_revs["p:<key>.<name>"]` (0 when absent); text
  and number fields of the Inspector write when left (blur, Enter). Every write to an instance carries the Commit
  precondition on its definition's `content_rev` (outline); a refusal naming the definition (online, or an offline
  submission replayed) says “the control was updated…” and re-reads the form (`state/store.ts` `definitionChanged`).
  The outline mirrors `set_props`, `def_events` and `on_events`.
- **Design / run mode** (Q27, `state/runMode.ts`, `ui/canvas/tools.tsx` `RunModeToggle` on the view toolbar): a local
  ▶ / ✎ switch per canvas sub-mode. Edit starts in design mode unless the Surface has `config.interactive: true`.
  A manual choice in this window takes precedence. View mode runs, path editing stays locked. The mode is handed to
  Blocks through `RunModeContext` → `RenderContext.interactive`. A non-public show runs the Blocks marked operable on
  stage (`StageView`); a public session and its replay provide nothing, so nothing runs (HTML Blocks show their
  snapshot). In run mode a click on an HTML Block mounts it (view mode too, within the `html` budget), a declarative
  `button` is enabled, and writes of handlers and of `aiws.record().set` etc. pass in view mode with `update` on the
  target (`bridge.ts` `writeAllowed`). The flow page no longer mounts HTML Blocks by itself (“Run once”, or run mode).
- **Events** (Q26, `ui/extensions/events.ts`): `raiseEvent` checks the definition declares the event; in design mode
  it leaves a corner note (`EventNote`), in run mode it runs the instance's `on` in order — every `write` (the typed
  writes of `bridge.ts` `typedWriter`) as one undoable Commit keyed `evt/<instance>/<event>/<event_id>`, a `wish` with
  the same key and `request.event`, `open` / `notify` here, `{{event.*}}` / `{{config.*}}` filled — then re-raises it
  through the composites around the instance (`events.<name>.from`). Raised by `aiws.emit` (host API 3; refused before
  the first trusted pointer / key gesture in the iframe; a disposed runtime's late call is dropped) and by the
  declarative `button`. The instance Inspector's Events page (`EventsForm.tsx`) binds handlers per declared event.
- **Host API 3** (`htmlRuntime.ts`): 2 and 3 run (`aiws.version` = the declared one), 3 adds `emit` and
  `context.interactive`; `createBlock { parent: "self" | <id> | { binding }, slot }` is pre-checked here (a composite
  needs one of its slots that takes the Block, `self` only inside a mind map) and laid out `"auto"` under a control. A
  definition above this host shows its snapshot with “needs host API n”.
- **Layouts** (`@controls/composite`): `grid { columns, gap }`; an unknown algorithm is laid out as a group and the
  Chrome says “layout <name> needs a newer host”.
- **Upgrades** (Q30, `ExtensionsDialog.tsx` `UpgradeControl`): a definition from a package whose library version
  differs offers “Upgrade…”; the view compares the interfaces (the new files from `ext.library_bundle`), lists the
  instances and unbuilt home changes, takes a minimal migration (rename / drop properties and bindings, values for new
  required ones, slot moves, dropped events), dry-runs `ext.upgrade`, shows `EXT_LOCAL_CHANGES` files with “replace my
  changes”, then upgrades in one Commit. “Add from my library” offers the upgrade for an identity already here (and
  on `EXT_IDENT_EXISTS`), marks packages newer than this host (`needs_newer`, manifest > 3) and lists templates.
- **Templates** (Q32): Export → “Save as template…” (`SaveTemplateDialog.tsx`: Surfaces, id, title, params, tables
  that start empty) into the library (`ext.install { from: { templates } }`) or as a `.pikg` (`ext.pack { templates }`).
  New workspace opens a three-column gallery (`ui/shell/NewFromTemplate.tsx`) with a separate blank workspace option.
  On phones, the whole flow occupies a full page with the host's title row. Back goes one step at a time
  and returns to the previous screen from the gallery or blank workspace form. Desktop keeps the dialog.
  The All filter includes workspace and uncategorized library templates alongside the four built-in demos. The topic filters use
  `meta.topic` (`travel`, `development` or `demo`). Team Trip declares `travel` and the Vibe Coding workbench declares `development`. The gallery can also
  filter by schema and search larger libraries. Picking a card opens its details. Ordinary templates take parameters
  and the name there. Confirming creates the workspace (`ext.create_from_template` for library templates).
- **Scene templates** (notepads/aiws-scene-template-schema-todo.md S13, S14): for a template with `data`,
  `ui/shell/sceneWizard.tsx` loads `ext.template_schema` when its details open, previews the remaining steps and
  walks the template's `data.wizard.steps` (else one per top-level property) within the same creation flow. Fields include
  a person picker (this Zone's accounts from `ws.list_subjects`, contacts, or a typed DID or name), two dates, a
  place's name and address, lists that grow, plain inputs for the rest. Each step is checked with
  `buckyos/aiws_scene` (ajv, the template's own schema documents) before it goes on; the service's
  `TEMPLATE_DATA_INVALID` problems lead back to the first step that has one. The last step takes the parameters and
  the name. The phone stacks fields in one column and keeps the actions below the scrolling form.
- A package can describe its creation flow in the schema's `x-buckyos:creation` annotation. For these templates
  the first step opens immediately. The last step shows the answers, final inputs, workspace name and a preview
  of the Agent request. Direct creation saves the data without contacting an Agent. Choosing the Agent sends the
  brief and the new workspace URI in the viewer's AI Workspace conversation. If sending fails, the user can retry
  with that same workspace or open it directly. Only a flag to open the conversation travels in the launch URL.

## What is implemented

- Registration as a built-in app; workspace list with create, sample, open, import (semantics must be
  chosen), export (share / personal backup) with download, clone (copy as a new workspace), delete.
- Outline of all entities, flow page of cells and groups in `(order_key, entity_id)` order; create
  (group, rich text, table, record, image, extra table view), rename, delete with explicit subtree list,
  reorder and move without `expect` (auto-merge), order keys from the WASM `order_key_between`.
- TableView: virtualised rows, keyset paging (`best_effort`), inline editors for text / number / decimal /
  date / datetime / boolean / select / multi_select, every write with the rev seen when the edit began and
  `field_type_revs`; add / delete record; add / rename / delete field; add / rename / delete option;
  migration with `doc.prepare` report before the commit; session filter / sort vs. "save view" (separate
  keys); diagnostics and `VIEW_BROKEN`; derived and manual-override marks.
- RichText: ProseMirror + Loro (`loro-prosemirror` sync plugin), confirmed + working documents,
  debounced updates (500 ms), remote updates into both documents (deferred during IME composition),
  block_id plugin, object_embed node view (read-only cell), object_link, web links, pictures between the paragraphs,
  refused update → draft, which goes back into the text next to where it came from.
- Record, Asset (upload with a poster, authenticated fetch → blob URL, availability; videos and sounds play in
  place, other files open the Preview dialog), Annotation (table cell / block, anchor state).
- UndoCoordinator: one stack of editor steps and commits, Ctrl/Cmd+Z pops exactly one, redo.
- Save states and conflict UI: my input is kept until I choose; unknown results can be resent.
- Offline replica (previous section): explicit preparation, cold start without the network, the four
  save states, pending submissions as undo entries (undo = removal from the queue, no network),
  conflicts / refusals / revoked access kept as "需要处理" with the backend's result (dismiss, resend,
  or re-edit), the confirmed layer downloaded again when the
  history before its base is gone (`BASE_TOO_OLD`; what is unsent is replayed on it), stop on `EPOCH_MISMATCH` / lost access with
  everything kept, export of
  unsaved inputs and of the pending queue as a JSON file, storage failures (quota, transaction error,
  dead Worker) shown as "未保存" with an export, "browser offline" told apart from "BuckyOS
  unreachable", `lock_required` objects read-only without the backend, wish runs / uploads / URL query
  tables saying that they need the backend.
- Write locks: acquire, renew every 20 s, release, holder display, `LOCK_LOST`, policy toggle and break.

## What is not implemented (the UI says so or does not offer it)

- Offline, not done:
  - no deferred asset upload: adding or replacing an asset needs the backend (`blocked_asset` is never used);
  - a window that never prepared a replica keeps the earlier direct-mode behaviour when the backend
    goes away (edits stay "未保存" with a retry); only windows that could not become the holder are
    forced read-only;
  - every pause in rich text typing is one pending row; rows are not merged, and one refused row
    takes the later rows of that editor with it (their content is kept as one draft);
  - the export is a plain JSON file, not an attachment of the personal-backup package, and there is
    no import of such a file;
  - the service worker caches the application, not the Desktop shell's own backend calls: a cold
    offline start has only been exercised with the shell on its mock runtime; in a real zone the
    shell's login / session bootstrap would have to tolerate being offline first;
  - re-authentication is whatever the transport does per request;
  - lock holders of `lock_required` objects are not known offline.
- Only the `immediate` commit strategy; no explicit drafts (`richtext_diff` is not used).
- Wake-ups use the `doc.wait_changes` long poll only (no kevent). Lock holders are refreshed by re-reading
  the outline every 5 s while some entity requires a lock.
- Flow Surfaces reorder by buttons, not drag and drop.
- Phase two, not done (play mode and presentation editing came with the third phase, see “Presentation”): Notion-style layout
  containers and canvas templates; connectors; real executors (xllm, agent-work-session); table version restore;
  drag from the data tree onto the canvas (use "添加已有数据…"); multi-user cursors; coordinate comment pins;
  an extension marketplace or AI-generated extension pipeline (HTML definitions are hand-made); plan §15 R1 is
  accepted as is (an HTML definition added by any editor or carried by an imported package runs in the opening
  user's session). Verified only against the standalone backend with the Desktop shell on its mock runtime, in
  Chromium; no real-Zone run. The render probe (`tests/aiworkspace/probe.spec.ts`) measures the production build
  served by `vite preview` and writes `test-results/aiworkspace-probe-*.json`; the acceptance report quotes it.
- TableView: no grouping, no manual order, no column resizing; the filter editor builds one condition
  (saving ANDs it with the saved filter); `object_ref` values are displayed but not editable; URL query
  tables are not treated specially (writes are refused by the backend and shown as such).
- Record schemas cannot be edited. Text selections and individual table cells keep their range annotations.
  Embedded (read-only, static) rich text shows no annotations.
- The permission panel and share dialog still work in grants (subject × workspace or canvas → capabilities), mapped onto the
  service's entries and logical groups by `api/legacyGrants.ts` (权限需求 §6 replaces these screens); no UI for checkpoints,
  `diag.*`; no partial undo (`mode: "partial"`):
  an undo that conflicts is reported and does nothing.
- Rich text: no UI to set an ordered list's start; no remote cursors; no text around a picture. A picture stands between
  paragraphs only (inside a list, a quote, a table or code it goes below, and the page says so). Pictures waiting for
  their upload live in the open page: closing it asks first, and nothing of them is stored.
- Lock: no "request hand-over"; the lock is released 30 s after focus leaves the cell (and on close), not
  on the blur itself.
- UI improvement, not done (doc §13 P2 and the gaps it names): online members / presence, follow, remote
  pointers; starting a presentation, presentation sessions and interaction buttons (the menu entry is disabled and
  says why); annotation anchors on blank canvas points; cross-workspace paste; image upload as a
  canvas icon. Browser zoom 200% was not automated.
- Connectors, not done: named ports, lines between lines, obstacle avoidance and line jumps, lines across
  Surfaces, several or rich labels, touch editing (touch selects lines only), wish-generated lines, explicit
  business relations (连接线方案 §3.2).
- Standard object interaction, not done: whole-selection resizing, align / distribute, snapping guides, remote selections,
  HTML API v3 (`aiws.hover` / `aiws.toolbar`), touch editing beyond the handle sizes, keyboard rotation, rotating
  groups (S5). A note's colour is not a hover affordance (the toolbar has it).
- The app's own UI text is Chinese only (the app name and summary are in the Desktop dictionaries).
- The zone transport follows the SDK's normal service path but has only been type-checked here; the e2e
  suite runs through the dev override.

## Handwriting (notepads/aiworkspace-handwriting-todo.md)

- **Entry**: the object toolbar's pen (free canvas, edit mode, insert permission; `P` / `E`), which shows the
  writing bar at the bottom: pen / eraser, six colours, three widths (2 / 4 / 8 canvas units), the pressure switch,
  the canvas touch lock, done (`Esc` drops a running stroke, else puts the pen down). The settings are the user's own
  (`ui:ink` in the user work state); a stroke stores the colour, width and pressure it was written with.
- **Writing area**: with the pen or the eraser the RenderHost takes every press in the capture phase (Blocks,
  editors, handles, iframes get nothing: the world layer has no pointer events), clears selection and editing,
  suppresses text selection, drags and the context menu; `touch-action: none` is set before any gesture.
  `ink/input.ts` binds a stroke to one pointer id (capture, coalesced samples or the event itself, duplicates
  dropped, the up's position at the pressure the pen had); a second pen and other pointers' events change nothing.
  pointercancel, a capture lost before the up, `Esc`, another tool or canvas, lost permission (the tool is put down),
  a hidden page and unmounting drop the stroke under way. While a stroke runs the wheel does nothing and touches
  are ignored; every point is mapped with the camera of its moment.
- **Touch** (`touch.ts`): a finger never writes. One finger does nothing (no tap, drag, scroll, menu); two fingers
  pan and zoom when no stroke runs and touch is not locked; the finger left from a pinch does nothing until it lifts.
  A pen landing stops the running gesture, an object drag, a glide and timers, and leaves every finger then down —
  and those that land while it writes — alone until each lifts, also after the pen lifted. With the touch lock no
  finger moves the canvas. A palm the system reports as two contacts before the pen is detected still pans in the
  default mode: that edge is the touch lock's job (palms are not recognised).
- **Drawing**: `paint.ts` draws the stroke being written on two screen-space canvases above the content — finished
  pieces once each, the open end and the predicted samples (Pointer Events `getPredictedEvents`, never stored) on
  a tail canvas cleared per sample; a pan, a resize or a new pixel ratio redraws. A saved stroke stays on the live
  layer until its Block has drawn it (`book.rendered`), so it neither blinks nor doubles. The `ink` Block draws the
  same pieces (quadratic through midpoints, round caps) as SVG paths, one per 8 % step of width; zoomed out it draws
  fewer points. Ink Blocks are never placeholders and are not counted by the mount budget; they hit (select, the
  eraser) on their line, not their box. `pointerrawupdate`, desynchronized canvases and the Ink API are not used.
- **Pressure**: width = base × (0.3 + 1.4 p): half pressure is the base width, zero stays visible. A stroke whose pen
  only reported 0.5 (no pressure hardware) and a mouse stroke are stored without `p`; tilt is kept only when reported.
- **Data** (format in the backend README "Ink"): world samples are simplified (RDP over position and pressure,
  0.25 screen px at the zoom written at, windows of 2048 points), cut into segments of at most 60 KiB of canonical
  JSON (measured, not estimated) and created in one commit (`store.submit`, one undo step) under the group under the
  stroke's centre; order keys follow the strokes written before even when those are not back yet. A stroke whose raw
  samples pass 8 × 60 KiB × 0.9 is saved there and goes on as a new stroke from the same point (a notice says so).
- **Logical strokes**: the outline's `ink_stroke` groups the segments of one stroke: a click selects all of them (and
  takes all of them out), copy/paste gives the copy a new stroke id, the eraser and Delete remove all of them in one
  commit, flow pages refuse pasted or moved ink. A stroke of several segments has no resize or rotation handles (a
  selection of several Blocks); a one-segment stroke resizes (proportions kept) and turns like any Block.
- **Ordering**: ordinary tail insertion uses dense base-36 keys, initially eight digits, within the existing
  64-character limit. A saturated parent is rebalanced in its current sibling order using `tree.place` with
  structure revisions and a `tree_children` membership precondition. This maintenance commit is not on the
  handwriting undo stack. New strokes remain visible and exportable while waiting for the backend to accept
  the rebalance; offline local acceptance alone does not release them into the new ordering space.
- **Saving**: ordinary strokes submit immediately, reserving keys while earlier strokes are pending. A refused
  stroke remains visible and exportable with a retry action; dismissing its save-state entry removes it. Unknown
  or failed storage submissions retry the same operations with the same idempotency key. Failed allocations do
  not reserve a tail key. Erasing hides strokes at once and restores them if deletion is refused or cancelled.
- **Offline**: no offline path of its own. In a window holding a prepared replica (where the replica works, see
  Offline) strokes, their undo and erases queue like any edit, survive a cold start and go out once on reconnect;
  undoing a stroke still in the queue takes it out (the replica reports the creation as gone). Without a replica,
  writing needs the connection like any other edit; online writing does not depend on the replica's browser support.
- **Stage**: `presentation/overlays.tsx` (board marks) uses the same input and painter; its strokes stay in the
  show's memory (page turns, undo, clear, gone on exit); a finger writes there too.
- **Tests**: `tests/datamodel/aiworkspace-ink.test.ts` (Deno: format, simplification, segments, decoding, hit tests,
  the input state machine; writes `../aiworkspace/fixtures/ink/strokes.json` with `AIWS_REGEN=1`),
  `tests/datamodel/aiworkspace-ink-book.test.ts` (real WASM allocation, pending and failure recovery),
  `tests/aiworkspace/handwriting-order.spec.ts` (400 pen strokes, saturation recovery and independent undo),
  `tests/aiworkspace/handwriting.spec.ts` (H01–H09, H11, H-scale → `test-results/aiworkspace-ink-scale.json`),
  `offline-handwriting.spec.ts` (H10). Pens are CDP pointer events with pressure, fingers CDP touches; a second pen
  and cancels are synthetic events. Real devices are not verified (the TODO's device matrix).

## Presentation (design/workspace/BuckyOS AI Workspace 第三期规划.md)

```text
presentation/
  model.ts            pure functions: a step → one world rectangle (Frame placement through groups, Viewport centre/zoom ×
                      the path's stage), the stage fitted into a window, the camera making R fill S, default transitions,
                      the van Wijk–Nuij flight (ρ 1.4, 0.4–1.2 s), step commands and their replay
  pathOps.ts          writes: step commands with replay on conflicts (≤ 3), new paths / Viewports / Frames with their step in
                      one commit, the stage size with every Frame of the path at the new aspect, notes / captions / backgrounds,
                      `presentation.live`
  PathEditor.tsx      the canvas sub-mode "路径编辑": paths, steps (drag / Alt+↑↓ / Delete), step and target properties,
                      diagnostics; step rectangles on the canvas (Viewports moved and scaled there), the viewfinder of
                      "添加当前视角"
  StartShowDialog.tsx, showSession.ts   "开始放映": settle this window's edits, `show.start` (lock, clone), the clone's own
                      WorkspaceStore; a reloaded stage resumes its show (sessionStorage, per tab)
  StageView.tsx       the stage: controller, relay, keys (§10.4), control bar (auto-hides), notes, prompter link, full screen /
                      other screen, laser pointer, ink, operable Blocks (a live wish opens its panel in a drawer)
  StageCanvas.tsx     the picture: RenderHost in `show` mode per Surface (≤ 2 mounted), a camera per Surface, the
                      letterbox / Frame crop mask, cut / fade / fly, pre-mounting the target and the next step
  controller.ts       commands → state (step, free, black, pointer, transition); relay.ts the stage's side of `show.*`
  overlays.tsx        ink (world coordinates per Surface, pressure, eraser, undo) and the laser pointer
  GuideOverlay.tsx    the guide: dimmed around the fitted step, a caption bubble, the canvas inert, progress `guide:<path>`
  PrompterRoute.tsx   `/workspace/<id>/show/<show>#k=<token>`: no login (a public route), notes, commands, the step list,
                      the clock; on a large screen that can read the workspace, the step's picture behind the panel
```

- The stage reuses the canvas: `RenderHost` takes `prefetch` (mounted at full detail) and `hidden` (Frames, a step's
  `hide`); in `show` mode it draws no overlay and does not re-render while the camera flies. Blocks are editable on stage
  only with `presentation.live` (`useBlockContext`), activated by a double-click; Esc gives the keys back.
- A show takes over the workspace window (`TopMode` `show`, never stored); leaving it ends the show and puts the canvas
  back as it was. The show never reads or writes the editing user state.
- A presented workspace refuses writes (`SHOW_LOCKED`): sessions learn the lock from `doc.wait_changes` and refused
  commits (`session.showLock()`); a direct window turns read-only (`useReadOnlyReason`) with an alert (managers can end
  the show); a replica keeps the edits queued and sends them when the show ends.
- `ViewToolbar` (renamed from `PresenterToolbar`) has the guide and the show buttons; the main menu has "开始放映…" and
  "使用引导"; the export dialog has "包含讲解备注".
- Tests: `tests/aiworkspace/presentation.spec.ts` (P3-01…P3-17), `offline-presentation.spec.ts` (P3-18, a replica during
  a show), `mobile.spec.ts` UI-M03 (the guide on a phone), `probe.spec.ts` P3-19 (`test-results/aiworkspace-probe-show.json`).
  The stage exposes `__aiwsTestHooks.stage` (camera, transitions with timings) under the dev override;
  `AIWS_SHOW_LEASE_MS` shortens the show lease of the e2e backend.

## Printing (导出可打印 PDF, notepads/aiws-print-pdf-export-todo.md)

A canvas is printed by exporting it as a PDF file, saved into the Zone (or downloaded); there is no printer dialog and no
`window.print()`. The entry is the canvas menu's “导出可打印 PDF…” (`surface.export-pdf`, `ui/framework/builtin.ts`, also in
the phone's menu; `export` on the canvas, online). A flow canvas goes straight to the dialog; a free canvas needs a
presentation path through it (`ui/print/request.ts` `pathsThrough`; guide paths do not count), else a notice offers the
path editor.

- **Dialog** (`ui/print/PrintDialog.tsx`, mounted by `FrameworkHost` as `PrintHost`; full screen on a phone): the path
  (several), the page size (`@print/page.ts`: A4, A5, A3, Letter, 16:9, 4:3, portrait / landscape; `defaultPaper`), a PDF
  Frame (`ui/controls/pdfframe/api.tsx` `listPdfFrames`, those of another shape listed but not selectable, `frameFits`),
  missing fonts, the page count (a free canvas: its playable steps, those on other canvases noted) and the steps that are
  skipped. After printing it shows the PDF's page count and the service's issues (counted, unnamed).
- **Generating** (`ui/print/generate.ts` `makePrintPdf`): `print.package` (the service builds the print package and hands
  it to the caller), then the system definition `media.page` run as the caller (`buckyos.getWorkflowClient()`; with the
  dev override, kRPC to this origin's `/kapi/workflow`): `paper` `<w>x<h>mm`, `margin_mm` 0, `wait_ready`
  `window.__AIWS_PRINT_READY__ === true`. The place is chosen first (`useSaveToZone`), the PDF made in its `grant()` and
  committed there by object id; “下载到本机” reads the PDF from NDM. Cancelling cancels the run; nothing is written on
  failure. A node without Chromium fails the run with `tools_missing`: an administrator downloads it from the dialog.
- **Fonts** (`ui/print/PrintFontsDialog.tsx`, “工作区 ▸ 打印字体…”, `manage`): root `config.fonts` maps `sans`, `serif`,
  `mono` to a family of `@print/fonts.ts` (ext-core's defaults, or the font package `ext-fonts`). The dialog checks the
  mapped families against the `ext-fonts` online items ready on the nodes (`ext_tools.status`, administrators only; others
  read “cannot check”) and points to Settings › Extension tools; printing goes on with fallback fonts.
- **Renderer** (`print/renderer/`, built by the `aiwsPrintRenderer()` plugin of `vite.config.ts` into `dist/aiws-print/`:
  `index.html`, `print.css` and one classic script `print.js` with both WASM modules inlined, since the package is opened
  over `file://`, where module scripts and fetches of files are refused). It reads `window.__AIWS_PRINT__` (`data.js` of the
  package, `@print/package.ts`), builds a read-only Workspace from its rows in the WASM `Replica` (`PrintSession`: no SQL,
  no writes, no runs) and renders the existing Blocks in the canvas mode `print` (`modePolicy`: nothing selects, edits,
  writes or runs; `RenderHost` mounts everything at full detail). A free canvas prints one page per playable step of the
  path (`resolveSteps`, `playable`, `fitStep`), as on stage. A flow canvas is rendered once at the content width, measured
  (breaks between Blocks, paragraphs, lines and table rows; headings kept with what follows) and paginated by
  `@print/paginate.ts`; a table prints all its rows (`PrintTable`), its header repeated on every page. A PDF Frame draws
  the header and footer of every page (`PdfFrameDecoration`, `PageContextValue`), its instance is never printed. HTML
  extension Blocks run with a read-only bridge and fall back to their snapshot. Pages are `contain: strict` (without it
  Chromium shrinks the document when a Block reaches past a page). `window.__AIWS_PRINT_READY__` is set when the pages
  are laid out (45 s at most); a package or canvas that cannot be read leaves it unset, so the run fails.
- **Tests**: `tests/aiworkspace/print.spec.ts` (PR-01…07: the dialog and the flow, `print.package` and Workflow mocked),
  `pdf-frame.spec.ts` (PF01, PF02); the pagination and page model in `../aiworkspace/print` (`deno test -A`); the renderer
  was checked with `page-render` on packages of `cargo test -p aiworkspace-store --test print sample_packages -- --ignored`.

## Smart video editing (notepads/smart-video-editing-todo.md; the shared rules: `src/frame/aiworkspace/video-edit/README.md`)

Somebody picks videos and photos, reads the story an Agent proposes, changes it, and has it cut. Everything it keeps is
ordinary content of the Workspace (tables and directories named `vs-…`, one flow canvas per story); the Agent's side is
the command `video_edit`. `@video/` is the pure module both sides use: edit list, checks, timeline, rows.

- **Ways in** (`ui/video/start.ts`) include “New Workspace”, “New canvas”, a directory and the phone album
  (`MobileAlbum`, `DirectoryEditor`). Videos and JPEG, PNG or WebP photos can be selected together or separately.
- **Choose media from Zone** uses the system picker (`ui/video/MaterialPicker.tsx`) with a device option. The
  directory upload queue puts the selection in `vs-raw`. People without access to Zone browsing use a local picker.
  **Media library** opens the standard directory block on `vs-library`, created on first use for an older board.
  Choose **Make a video** on a selection to return to the draft. The draft keeps the topic and file order across
  canvases. A file chosen from another workspace directory stays in its original directory.
- **Adjust** on a shot changes a photo's hold or a video's clip range. Choose the camera move and incoming transition,
  then **Add subtitle** to enter text and start and end times in seconds relative to this shot. The story shows the
  resulting film times. The player opens the original. The finished MP4 includes all effects and subtitles.
- **Blocks** (`ui/video/videoBlocks.tsx`, loaded when one is shown): `BoardBlock` on `vs-home` (material, subject,
  limits, requests with their state, stories, films), `StoryBlock` on a story's canvas (shots in playing order, edits,
  the film), `FilmBlock` on a page made for viewers (the film; when it is paused, the events of that moment).
- **A request** is a row of `vs-jobs`, written before the Agent hears of it through `sendToPanelSession`; the message
  carries only its id. The board shows “on its way”, “taken” and the steps from that row, so a closed page, another
  device or a lost message changes nothing. A spoken request is a voice file named by the row.
- **An original that is gone** (deleted, moved, no longer readable) is said at the shots taken from it, and no film is
  asked for until it is back. It is known by its object, never by its file name: found in another directory of the
  Workspace it is taken from there on a tap, or the same file is chosen again from the Zone or this device (`data.ts`: `useAstray`,
  `relink`, `bringBack`). On a phone, which has no toolbar beside the canvas, the last change by hand has its own undo.
- **A viewer's page** asks `media.moments`, which leaves out what this viewer may not read; nothing of the story, the
  originals or the other films is on that page.
