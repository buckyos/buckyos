# BuckyOS Preview — Component & App

Implementation of `product/bucky_file/BuckyOS Preview App-Component PRD.md` (Draft v1.0, P0 scope).

| Piece | Location | PRD |
|---|---|---|
| Preview Component | `src/components/ContentPreview.tsx` | §10, §12 |
| Protocol types / Source Resolver / Session / Runtime Adapter | `src/components/preview/*.ts` | §11, §23.3, §23.7 |
| Providers (P0 Pipeline Provider = nfs_server) | `src/components/preview/nfspProvider.ts`, `mockProvider.ts` | §9, §23.1, §23.6 |
| PDF by pdf.js, sheet renderer | `src/components/preview/PdfJsRenderer.tsx`, `pdfjs.ts`, `SheetRenderer.tsx`, `sheet.worker.ts`, `pinchZoom.ts` | §10.7, §23.3.1 |
| Preview App (window, landing, settings) | `src/app/preview/` | §13 |
| Window policy (Smart / Single, cap, relevance) | `src/app/preview/windowPolicy.ts` (+ `tests/datamodel/preview-window-policy.test.ts`) | §13.4–§13.7 |
| Host entry point | `src/app/preview/launch.ts` → `openPreview()` | §13.2 |

## Embedding the component

```tsx
<ContentPreview
  source={{ kind: 'cyfs-path', path: 'cyfs:///home/photos/a.jpg' }}
  session={{ kind: 'container', container: { kind: 'cyfs-path', path: 'cyfs:///home/photos' }, current: source }}
  uiMode="auto"            // 'auto' | 'visible' | 'silent'
  onRequestExit={closeOverlay}
  onRequestOpenWith={(req) => …}
  onRequestShare={(req) => …} // optional: a Share action on the original
/>
```

- Sources: `cyfs-path`, `object-id`, plus the `blob` extension (host-provided bytes) — unknown kinds resolve to Unsupported unless a host registered a Source Resolver for them (see below).
- Session contexts: `single`, `container` (enumerated through the provider), `list` (explicit, stable), `provider` (P1 — one-shot `listItems()` today).
- Hosting: `variant="inline"` for a small surface inside another UI (an AI Workspace media Block) — no toolbar, edge navigation or info panel; media controls and the PDF viewer stay, a sound gets a compact stage (title + controls). `autoPlay` starts audio / video once ready (the host acts on an explicit "play").
- Toolbar: a compact bar centred at the top of the content, on a translucent system-colour background (`--cp-surface-opaque` at 80 % with a blur, a hairline border) — no full-width band and no gradient. Without a host title bar (`titleInHost` unset: popovers, `/embed/preview`) it starts with the exit button and the file name (truncated, full name in the tooltip and the info panel); with one (`titleInHost`: the Preview App window, the mobile shell bar, MessageHub's viewer in a phone window) it leaves both to the host and shows only the item counter. On a phone the hosts start the viewer below `--buckyos-inset-top` and give it the window's colour (`--cp-bg`, not `--cp-bg-strong`) behind the title row and under it, so the screen is one ground from its top edge; MessageHub's and HomeStation's viewers are `PhonePreview` pages (`components/PhonePreview.tsx`): they take the title row over with `useMobileHeader(..., { cover: true })` (the item's name, "3 of 5" under it) and close on Back. HomeStation opens it as a full-screen window dialog, which in a phone window is a page of the window (`WindowDialogPage`). Below 640 px it keeps zoom, Share and More and moves rotate / find / info / Open with / host actions / the pin into More; below 420 px zoom goes too (phones pinch). The browser's own PDF viewer, which has its toolbar at the top, starts below a fixed 52 px band, so showing or hiding the bar never moves content; nothing sits at the bottom over media controls (the fidelity note is under the bar).
- Showing and hiding (§10.3): `auto` hides after 2.6 s idle and shows on pointer movement (also when the pointer enters an iframe-drawn result: HTML, the browser's PDF viewer), touch, focus or a key; `visible` stays; `silent` has none. The user pins the bar (`visible`) or lets it hide (`auto`) with the pin button; `onUiModeChange` lets the host keep the choice (the Preview App writes it to its default UI mode; `/embed/preview` starts pinned, as the App asked for a viewer, and keeps the choice for that page). While hidden the bar is `inert` (no clicks, no Tab stops); the first `Tab` from the content shows it and moves into it. Keyboard focus in the bar, an open menu and a pointer resting on it (read as `:hover` when the time is up) keep it shown, each on its own, so one pointer leave does not undo the others. Reduced motion turns the fade off.
- Open with… and Share act on the original: `PreviewOpenWithRequest` / `PreviewShareRequest` carry the item, its resolved source and the media type the original was classified as — a DOCX shown as a Pipeline PDF stays a DOCX.
- Events: `onReady`, `onProgress`, `onItemChanged`, `onCapabilitiesChanged`, `onUiVisibilityChanged`, `onUiModeChange`, `onRequestExit`, `onRequestOpenWith`, `onRequestShare`, `onActionInvoked`, `onError`.
- Imperative handle (`ref`): `next/previous/goTo`, `zoomIn/zoomOut/fitToView/actualSize/rotate`, `toggleInfo`, `retry`, `getCapabilities/getStatus/getItem`. `zoomIn/zoomOut/fitToView` work for images, text, sheets and PDFs (pdf.js: pages are drawn again at the new size; the built-in viewer is reloaded with `#zoom=`).
- Root data attributes for hosts/tests: `data-status`, `data-renderer`, `data-item-index`, `data-item-count`, `data-ui-visible`, `data-degraded`.

Touch: two fingers zoom from where they came down (the scale by their spread, the point between them staying under them; no transition while they move, the zoom level is reported when they lift); pinched below fit, the picture goes back to fit. The viewer's root has `touch-action: pan-x pan-y` (not the `inline` variant), so two fingers on it never zoom the page; the PDF, sheet and text scrollers have `overscroll-behavior: contain`. One finger sideways on a picture no wider than the stage (fit, or zoomed only so far) swipes to the neighbour in a session, wherever the edge arrows show (more than one item, not `silent`, not `inline`): the picture follows the finger (held back toward an end of the list), and when it is let go past 20 % of the stage's width, or flicked, the neighbour takes its place at once, starting where it was beside it and easing in (220 ms; none with reduced motion), so quick swipes one after another each move one item; otherwise the picture eases back. A touch decides between pan and swipe after 8 px; a picture wider than the stage pans. The mouse and the wheel never swipe. Only pictures swipe: a video, a PDF, text or an error page use the arrows or the keys.

Shortcuts: `Esc` exit · `←/→` previous/next (media: seek ±5 s; use `PageUp/PageDown` or `[`/`]`) · `Home/End` · `Space` play/pause · `+ − 0 1` zoom/fit/100 % · `R` rotate · `I` info · `F` fullscreen · `Ctrl/⌘+F` find (text) · `Ctrl/⌘ + wheel` zoom · drag (left or right button) pan · double-click fit ⇄ 100 %.

## Archives (ZIP)

`ContentPreview` checks a source before reading it when it may be a ZIP (`.zip` by name, an object id, a path inside `<file>/@/archive`, or a host source whose name is `.zip`) and the server opens it (`hello.archive`). Then it shows the archive's folder page (`preview/ArchiveBrowser.tsx`) instead of the viewer: Files' own list (`MainContent`, list or icon view as in Files, no thumbnails, an empty archive says so, unaddressable entries are counted in a notice). Folders open in place, files open in the viewer with the folder as their container session (previous / next stay in that folder). Back (the arrow, Esc / the viewer's exit, the phone's back) goes member → its folder → parent folder → archive root → leaves Preview; an archive reached by previous / next inside another session returns to the item before it. A member named directly (a deep link) opens over its folder.

- Path sources stay `dfs://<file>/@/archive/...` (live; a changed archive shows "The archive has changed" with Open again). Object sources (chat attachments) use `{ kind: 'object-id', objectId, innerPath: '/archive/...' }`, read through NFSP, not `ndmSource`; a MessageHub attachment is first handed to the user's session by its resolver's `pipelineObjectId()` (`msg.prepare_save_attachment`).
- `PASSWORD_REQUIRED` from a member read opens the password dialog (`archive.unlock`, states: input, checking, wrong, failed); success reopens the member. The folder menu forgets the archive's password.
- Member actions: Download (built in), Save to Files… (folder picker, then an nfs copy task), Copy reference / path, Preview in a new window. Members are read-only; relative resources of an HTML member are not resolved.
- A damaged or unsupported archive shows the error with Retry and Open as a file (the ordinary viewer: Open with, Download).
- The mock runtime opens no archives (no `hello.archive`).

## Host-resolved sources (§10.2, §11.5)

A host that owns content the system provider cannot address registers a resolver for its own source kind (`components/preview/hostSources.ts` → `registerPreviewSourceResolver(kind, resolver)`). `ensurePreviewProvider()` routes resolution of that kind to the host; Pipeline work stays with the system provider, keyed by `inputObjectId`. An extension ref's `value.name` / `value.reference` (strings) are used as display name and copyable reference. MessageHub registers `messagehub-object` for attachment files and trusted external images, and `messagehub-folder` for sent directories. The folder view shares the archive folder list and opens each member through its message context and path under the attachment root. AI Workspace registers `aiworkspace-asset` (workspace assets read with the workspace session into a blob; the source value carries its reader function, which is not part of the source identity).

## Thumbnails and inline clips (§9.3 `purpose: thumbnail`, §17.2)

Everything but a viewer that opens one resource on its own shows a derived rendition where one fits (`notepads/preview-renditions-todo.md` §2).

`components/preview/thumbnail.ts` → `ensurePreviewThumbnail(source, { width, height })` / `usePreviewThumbnail()`, with the box in CSS px:

- **Ladder.** The still comes in long edges 320 / 640 / 1280 / 2048 (`mediaTypes.ts` → `THUMBNAIL_EDGES`, `thumbnailEdge()`): the smallest edge at least 80% of max(width, height) × devicePixelRatio, 2048 at most. Results are shared per source, edge and policy; shared work stops only when its last consumer leaves. The NFSP provider sends the edge as `max_edge` only to a node that lists `hello.repr.thumbnail_edges` (an older one rejects the field and answers 640).
- **Default: the Pipeline.** A raster image asks the Pipeline with `purpose: 'thumbnail'` and an image-only target even when this browser decodes it. The original is its own thumbnail only for SVG, for bytes already in memory (a blob source) and for a raster original of at most 256 KiB that is not a GIF (`SMALL_ORIGINAL_BYTES`). `prefer: 'pipeline'` (Files) asks the Pipeline for small originals too; `prefer: 'original'` takes the original whenever the browser decodes it.
- **Falling back.** Only a node without a Pipeline for the content (`unsupported` with `no-pipeline` or `not-content`) lets the original stand in — a decodable image as itself, a video the Runtime plays as a frame captured in the browser (at most 2 captures at a time). A conversion that failed, timed out or answered anything else is an error, never the original. `allowOriginal: false` turns "the original stands in" into an `UNSUPPORTED` error with detail `original` (`originalStandsIn()`), for a host that reads the original its own way (MessageHub).
- **Describing without reading.** A host resolver that would download the whole original to resolve it (MessageHub's bearer-authenticated object route) also registers `describePreviewSource`: thumbnails and inline clips classify from its hints, ask the Pipeline with that (`PreviewPipelineSource`, a resolved source without `readRef`) and resolve only when the original has to stand in.
- A draw.io file (up to 8 MiB) is not sent to the Pipeline: its first page is drawn in the browser as for Preview, letterboxed on the page colour to the requested box, in the same capture queue (Files asks for `.drawio` / `.dio` like the documents in `THUMB_DOCUMENTS`).

`components/preview/inlineVideo.ts` → `usePreviewInlineVideo(source, wanted)` gives `idle | processing | ready (url, width, height) | unavailable (reason)` for the `inline` rendition of a video or an animated GIF (`purpose: 'inline'` with a video-only target; nfs_server profile `inline-video`). It ensures the work while `wanted` and polls `get_repr` with growing intervals (0.5–8 s) for as long as someone wants it — a transcode can take a minute; it is shared per source, stops when the last consumer stops wanting it, and keeps a ready clip for later. Callers never play the original instead: while a clip is prepared, or where there is none, they show the still. HomeStation's feed videos and animated pictures play it on their playback turn; MessageHub plays it for a GIF in this Zone when "Autoplay GIFs" is on and shows the still at the bubble's size otherwise, reading the original only when it is opened (a node without a Pipeline, a small or another Zone's picture keep the original as before).

The mock catalog plans posters for `mp4/mov/mkv/avi` and raster thumbnails for `heic/tiff/psd`; WebM is left to the frame capture. Its `inline` plan turns `mp4/mov/mkv/avi/webm/gif` into the MediaRecorder WebM and answers `no-renderer` for anything else. e2e hooks: `window.__mockPreviewPlans = { 'name.png': ['thumbnail', 'inline'] }` adds plans by file name; `window.__mockPreviewWork` counts `ensure` calls per name.

## Resolution flow (§23.2)

`setSource` → session (cached per session key) → `provider.resolvePreviewSource` → bounded probe (Content-Type + 512 magic bytes) → `classifyMedia` → `decideDirect` against the Runtime profile (`mediaTypes.ts`).
Direct → built-in renderer; otherwise `provider.ensurePreviewWork` (idempotent) and `getPreviewWork` polling until `completed | failed`. Unsupported (no Direct, no Pipeline) and `failed` are distinct states. A decode failure of a Direct render falls back to the Pipeline once; if nothing can handle it the item is reported as corrupted (bytes confirmed the type) or unsupported.

Every async result is matched against the current load key — switching items invalidates late results and aborts the request; shared Pipeline work is never cancelled by one consumer.

PDF: the original PDF and the PDF a Pipeline converts a document to are shown the same way. On a desktop with a built-in viewer (`navigator.pdfViewerEnabled`) that is `PDFIframeRenderer` (no `sandbox`, because Chromium disables its PDF plugin in sandboxed frames). Where there is no viewer (Android Chrome) or the pointer is coarse (`matchMedia('(pointer: coarse)')`: phones and tablets), `PdfJsRenderer` draws it: `mediaTypes.ts` → `pdfUsesPdfjs()`. The iframe hands over to pdf.js as well when its pre-check or its load timeout fails.

- pdf.js is loaded on demand through `components/preview/pdfjs.ts` (shared with the AI Workspace importer); the worker is a build asset, CMaps / standard fonts / decoders are served under `aiworkspace/pdfjs/` of the Zone root, so `/embed/preview` gets them too.
- A URL read reference is opened by HTTP Range (`rangeChunkSize` 256 KiB, `disableAutoFetch`): `/nfs/v1/read/` and the bucket data plane answer single ranges with 206. Blob sources (object ids, host memory) are handed over whole.
- Pages scroll in one column; only the pages in view and one before / after hold a canvas, capped at 16 M pixels (iOS). Two fingers zoom (a CSS transform while they move, a redraw on release); the chip at the bottom shows the page and jumps to a typed one. A password-protected PDF shows a notice with Download / Open with.

Sheets: xlsx / xlsm / csv / tsv are read from the original bytes by `SheetRenderer` — never through the Pipeline. The workbook is parsed in a Worker with the table importer's own readers (`@table/xlsx.ts`, `@table/csv.ts`: shared strings, number formats, dates, merged ranges), with a cap on what the zip may inflate to (512 MiB). xls / et / ods / numbers / xltx go to the Pipeline (`preview-sheet`), whose result is an xlsx shown by the same renderer. Limits: 30 MiB per file (`DIRECT_SIZE_BUDGET.sheet`), 5 000 rows per sheet (`SHEET_ROW_LIMIT`) and 256 columns, with a notice when something is left out. Rows and columns are virtualized, column letters and row numbers stay in view, hidden sheets get no tab, csv / tsv can be switched to plain text, an encrypted workbook shows a notice.

Diagrams: draw.io files are drawn from the original bytes by `DiagramRenderer` — `.drawio` / `.dio` by name, and any text whose root is `<mxfile>` / `<mxGraphModel>` (an exported `.xml`) by its bytes (`application/vnd.jgraph.mxfile`, `looksLikeDiagram`); `.drawio.svg` / `.drawio.png` stay images. Each page is read and laid out by the shared draw.io module that AI Workspace imports with (`@drawio/*`: plain or compressed pages, library stencils from `aiworkspace/stencils/`, built-in script shapes) and drawn as one self-contained SVG (`drawioSvg.ts`), which the image stage shows (zoom, pan, rotate, pinch). Several pages get tabs at the bottom; "XML source" shows the file as text. The page is draw.io's light page in either theme (`default` colours are white fill, black lines and text); labels are HTML in `<foreignObject>`; embedded pictures are drawn, linked ones are not fetched (a dashed box with the link). Limit 32 MiB (`DIRECT_SIZE_BUDGET.diagram`). Shapes the importer approximates set `data-degraded`.

HTML runs in `sandbox=""` with an injected CSP (`default-src 'none'`), so scripts, network and navigation are blocked.

## Providers

- **NFSP (`nfspProvider.ts`)** — Source Resolver = `resolve` (`base/ident/access`), containers = `list`, read refs = `/nfs/v1/read/{node_id}` (plus `?download=1` for exports). The Pipeline maps onto `repr` / `get_repr` (wire frozen with nfs_server `src/preview/rpc.rs` and websdk `NfspClient.repr`), gated on the hello feature list and on `hello.repr.profiles`: a format whose profile the node does not advertise plans as **Unsupported** with the node's reason. Result families (`result_type` → renderer): `image`, `video`, `audio`, `document` (a PDF → `pdf`), `sheet` (an xlsx → `sheet`), `html` (a self-contained page → `html`). nfs_server's `thumbnail` comes in long edges 320 / 640 / 1280 / 2048 (`ReprArgs.max_edge`, thumbnail only, picks the smallest not below it, 640 without; the node lists them in `hello.repr.thumbnail_edges`), and `purpose: 'inline'` asks for its `inline-video` profile (advertised with libx264): an MP4 of a video or an animated GIF, H.264 Main ≤ 1280×720 (720×1280 portrait), ≤ 30 fps, ~1.5 Mbps, AAC 96k stereo (a GIF silent), remuxed when the source is H.264 already within those limits; anything else is **Unsupported** (`no-renderer`), see `notepads/preview-renditions-todo.md` §2. Which profile a document asks for is in `mediaTypes.ts` (`PIPELINE_DOCUMENTS`): Office / ODF / WPS / iWork / Visio (`.vsd` / `.vsdx`, and the Content-Types `application/vnd.visio`, `application/x-visio`, `application/visio`, `application/vnd.ms-visio.viewer`, `application/vnd.ms-visio.drawing[.main+xml]` with any name) / Publisher text and slides → `preview-document`; xls / et / ods / numbers → `preview-sheet`; epub / ipynb / Markdown → `preview-html` (pandoc; rst, org, DocBook, FictionBook, LaTeX and Typst stay out because pandoc does not render them whole, see `notepads/preview-more-formats-todo.md` §7). The text ones of the last group (ipynb, md) are shown by the text renderer when the node has no Pipeline for them. Sources go as `at` (NFSP ref), a bucket binding (`bucket-object`, or a host resolver's `providerHandle`) or an object id; results are read from the `preview-cache` bucket URL the node signs.
- **Object IDs (`ndmSource.ts`)** — `cyfile`, chunk and chunk-list IDs use the authenticated NDM store/read endpoints; they do not use NFSP's unsupported object-ref resolution. File metadata supplies the name and MIME hint, and the server resolves single-chunk or chunk-list content. Object previews load the complete content into a Blob before rendering, with cancellation and a 256 MiB limit checked against metadata, response headers and received bytes. These previews currently have no HTTP Range streaming; CYFS path previews retain their existing streaming URLs. The SDK's structured store/proxy helpers reject Browser runtime, so this adapter calls the existing gateway endpoints with the active session token.
- **Mock (`mockProvider.ts`)** — the File Browser mock library plus `cyfs:///samples` with generated content for every result family, `/home/Private` → permission denied, and a simulated built-in Pipeline catalog (`office-html`, `sheet-xlsx` with a failing first attempt for xls, `media-transmux` via MediaRecorder, `raster-decode`) with idempotent `ensure`, attempts, retry CAS and negative caching.

The provider is chosen like the File Browser backend (`VITE_CP_USE_MOCK`, `?fbData=mock|nfsp`).

Completed AICC tasks expose their named-object artifacts in Task Center's Results section. Each Preview action opens this component inside the task detail page, including the standalone `/taskcenter?taskid=…` route; content loads only after the action, and closing the preview releases it.

## Preview App

`openPreview({ source, session, origin, newWindow })` schedules a desktop window:

- `newWindow: true` → always a fresh manual window, never auto-reused, not counted against the cap.
- Smart mode → relevance (same session > same container > parent/child > same host > same media type > recency); strong matches reuse (jump / append / replace), otherwise create until the automatic cap (default 8), then reuse the most relevant unpinned automatic window.
- Single mode → the oldest automatic window is the main window.
- Kept windows ("Keep this window (for comparison)", in the toolbar's More menu; shown as "· Kept" after the title) are protected from unrelated requests. Keeping a window is not pinning the toolbar: each has its own state, label and icon.

Windows carry a `WindowLaunch` (`requestId` + payload) through the desktop store (`openAppWindow` / `updateWindow`); the panel reacts to new request ids and updates the window title on item change. The window title bar is the only title: the component runs with `titleInHost`. "Open in new window" (toolbar, window icon) opens the current item in a new independent window; Open with… keeps its arrow icon.

Share (toolbar) opens the system share dialog (`sysdlg/share`) for the original: a Zone file reached by path (`cyfs-path` without a pinned version, `app/content/share.ts`), its DFS path. Object ids, bucket keys, chat attachments and files of this device have no such source yet: the snackbar says so and nothing opens. Opening and closing the dialog has no side effect; the dialog, not Preview, checks access (`share.plan`).

Settings (`settings.ts`, localStorage): window mode, cap, default UI mode, default image layout, wrap in folders / selections, reopen last session, prefetch, prefer Full App.

File Browser routes file open actions through the shared Content Open Router; when Preview is selected it receives a Container Context for folder listings and an explicit list for views / collections / search / multi-selection (`FileBrowserView.tsx` → `handleOpenFile`, menu commands `open`, `preview-new-window`, `preview-selection`). On mobile, tapping a file follows the same default Handler resolution. Explicit multi-selection preview continues to open Preview. `origin.windowId` identifies the Files window; Preview exit and the mobile shell Back action return focus to it. Files retains tab/location/search/scroll snapshots in memory across that transition. Metadata remains a separate Files details action. On a phone Preview is an immersive App (全面屏): the shell's title row floats over it and carries the current file's name, with the session counter as its subtitle. Preview pads its content by `--buckyos-inset-top`, so the auto-hiding toolbar and every renderer start below the row.

## Embedding in an App (`/embed/preview`)

Apps on their own origin show this component inside their UI through `<zone root>/embed/preview` (`embed/PreviewEmbedApp.tsx`; `main.tsx` renders only the component there — no shell, router or wallpaper). The wire protocol is `buckyos.preview-embed` v1 in websdk `buckyos/app-frame`: the App uses `PreviewEmbed` (it owns the iframe and sends `embed.init { source | blob, session?, theme, locale }`), the page uses `PreviewEmbedHost` and accepts only an embedder inside the Zone (`originInZone`; any `*.localhost` / `127.0.0.1` in the mock runtime). The page reads content with its own Zone-root session: no token crosses origins. Theme and language are fixed by the App and not written back to the desktop's stored preferences (`PrototypeThemeProvider mode`, `I18nProvider locale`). The page reports `embed.state` (`loading` / `ready` / `error` with the Preview error kind) and forwards Open with… as `embed.openWith`, which the App hands to the shell (`content.open` target `chooser`). Share opens the system share dialog on the page itself (it runs on the Zone root with its own session): links only (`ShareDialog shell={false}`), since hand-offs to MessageHub / HomeStation and My Content open Desktop windows; a source that is not a Zone file by path gets a short notice. Closing the preview (its own exit button) asks the App (`embed.exit`) and never closes the App. A draft (blob) source offers neither Open with nor Share.

## Open with… (system chooser)

`app/content/OpenWithSheet.tsx` is the one chooser: the Preview App renders it for its own content; `OpenWithHost` (mounted by `DesktopRoute`) renders it for App requests (`content.open` target `chooser`, from `WebAppFramePanel`) and for the system entry `/?open=…&intent=chooser[&name&mime&size&from=<AppId>]` (`parseSystemOpen`). Handlers of the requesting App are left out (`handlerOfApp`, by AppId — no App-specific code); Preview is offered for requests from outside Preview. `openContent(…, { exclude })` keeps that exclusion when a chosen handler turns out unavailable. Cancelling leaves the requesting App untouched.

"Import to AI Workspace" is offered when the AI Workspace app is there and the original's name or media type is one its importers accept — read from their own accept lists (`aiworkspace/ui/import/externalImport.ts` `importFormatOf`: draw.io, PDF, Office documents, tables), so the offer follows the importers; PNG / SVG / XML / TXT, which only sometimes carry an importable model, are left to a drop on a canvas. Choosing it hands the original's Zone reference to `externalImports` (a Zone file by reference; a file of this device as bytes, never a Preview conversion) and opens (or raises) the AI Workspace window. The canvas shown there takes it through the same path as a pasted or dropped Zone reference (剪贴板规范 §2.3): it reads the bytes with the user's own session, then goes the way of a dropped file (`CanvasView` `handleFiles`): a PDF, Office document or table asks first (a file Block, or an import), a draw.io file is imported; success selects what was made, failures are reported as for a drop. Until a canvas can take it the app shows what it waits for (a workspace, a page, the right to insert, an import in progress) with "Don't import"; cancelling there or in the ask step imports nothing. Preview viewing a format does not mean AI Workspace imports it (VSD / VSDX are viewed, not imported).

## Verification

```bash
pnpm run check && pnpm run lint
node --experimental-strip-types tests/datamodel/preview-window-policy.test.ts
node --experimental-strip-types tests/datamodel/preview-media-types.test.ts
deno test --no-check --allow-env --allow-read --allow-sys --node-modules-dir=manual --unstable-sloppy-imports tests/datamodel/preview-ndm-source.test.ts
npx playwright test tests/e2e/pages/preview.spec.ts tests/e2e/pages/preview-formats.spec.ts tests/e2e/pages/preview-embed.spec.ts tests/e2e/pages/content-open.spec.ts
# Import to AI Workspace against the real aiworkspace + nfs_server backends
pnpm exec playwright test --config=playwright.aiworkspace.config.ts tests/aiworkspace/preview-import.spec.ts
```

## Known gaps (tracked against the PRD)

- "Open with…" resolves installed App Handlers through `buckyos/content`, filtered by `apps.list` visibility and user defaults. Download / Copy reference remain available. Manifest projection, App Frame hosting, the system chooser for Apps and default app selection are implemented; third-party preview handlers, sandbox policy and the system default-app settings page remain later work (§23.8 item 10).
- Provider-based sessions are one-shot; no Session Navigation Stack (P1).
- Without ffmpeg on the node there is no `repr`: real-mode thumbnails come only from Runtime frame capture (videos the browser plays) and natively decodable images.
- Fullscreen uses the component's own element (`allowFullscreen`).
- pdf.js renderer: no text layer (no selection or find), no links, no rotation. The phone tests emulate Pixel / iPhone in Chromium; Android Chrome and iOS Safari on real devices are not verified yet (preview-more-formats TODO A4).
- Sheet renderer: values and merged ranges only — no cell styles, column widths of the file, charts or images; csv encodings follow the importer (UTF-8, GB 18030, UTF-16).
- Markdown is still shown as plain text (TODO B0 decides the renderer).
