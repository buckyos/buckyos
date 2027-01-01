/* eslint-disable react-refresh/only-export-components -- a registry of definitions, not a component module */
/* Built-in Block definitions (phase two §10.1): table, rich text, record, asset, note (content
 * Blocks pairing with a data entity) and frame / shape (pure UI Blocks; the shape in shapeBlock.tsx). Each declares what it
 * accepts, its static rendering, its editor (mounted only after activation), view-mode behaviour,
 * actions and inspector, and — 标准对象的交互改进 §4–§5 — its own look (the host frame draws none),
 * what hovering it offers and the type section of the near toolbar. They are registered like any
 * extension would be. */

import { useCallback, useContext, useState, type CSSProperties, type ReactNode } from 'react'
import { ALargeSmall, ClipboardCopy, Columns3, Eye, File as FileIcon, FileText, Film, Image as ImageIcon, LayoutGrid, LetterText, ListFilter, ListTree, MousePointerClick, Music, PanelTop, Play, Plus, Replace, Reply, Scan, StickyNote, Table } from 'lucide-react'
import { ordinaryTableOps } from '../fieldOps'
import { randomId } from '../../api/ids'
import type { ReadOk } from '../../api/session'
import type { AnnotationContent, Json, KeyedContent, Operation, Reference } from '../../api/types'
import { StaticRichText } from '../../richtext/RichTextEditor'
import { standardTableOp } from 'buckyos'
import { aiwsT, sdkLocale } from '../../i18n'
import { useAiwsText } from '../../useAiwsText'
import { NoteCard } from '../notes/Card'
import { NoteLookInspector } from '../notes/Looks'
import { markOf } from '../notes/model'
import { guestAuthorName } from '../../state/guest'
import { useEdit, useLoad, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { pdfImportsOf } from '../canvas/pdfImportRequest'
import { officeImportsOf } from '../import/officeImportRequest'
import { officeKind } from '@office/package'
import { DocumentCard, DocumentCardEditor, DocumentName } from '../documents/DocumentCard'
import { documentTitle, isCard } from '../documents/preview'
import { TableBlockContext } from '../table/TableBlockContext'
import { StandardTableEditor } from '../table/StandardTableEditor'
import { sourceLabel } from './affordances'
import { requestIntent, useOnFreeCanvas } from './editorToolbar'
import { AssetCell, LockScope, NoteEditor, RecordCell, RichTextCell } from './editors'
import { cellOp, createOp, MAX_EMBED_DEPTH, replaceAccept, replaceAsset } from './ops'
import { assetMediaType, mediaKindOf, playsInPlace } from '../media/kinds'
import type { StagedPayload } from '../media/stage'
import { freeTableName, standardTableOf } from '../controls/data/source'
import { blockRegistry, type BlockDefinition, type CreateArgs, type RenderContext } from './registry'
import { PrintFragmentContext } from '../../print/renderer/context'
import { PrintTable } from '../../print/renderer/PrintTable'
import { ButtonBlock, ButtonInspector } from './buttonBlock'
import { frameDefinition } from './frameBlock'
import { shapeDefinition } from './shapeBlock'

const textSizes = () => [
  { value: 's', label: aiwsT('aiworkspace.blocks.size.s') }, { value: 'm', label: aiwsT('aiworkspace.blocks.size.m') },
  { value: 'l', label: aiwsT('aiworkspace.blocks.size.l') }, { value: 'xl', label: aiwsT('aiworkspace.blocks.size.xl') },
]

/** Open the Block's editor with `intent` waiting for it (a panel to open, text typed into it). */
function openWith(context: RenderContext, store: WorkspaceStore, intent: string) {
  requestIntent(store, context.cell.entity_id, intent)
  context.activateEditor()
}

/** Rich text `object_embed` inside a Block: rendered read-only through the shell's renderer. */
function useEmbedRenderer(depth: number) {
  const ui = useWorkspaceUi()
  const { t } = useAiwsText()
  return useCallback((reference: Reference): ReactNode => {
    if (depth >= MAX_EMBED_DEPTH) return <div className="aiws-muted">{t('aiworkspace.blocks.embedTooDeep', { id: reference.entity_id })}</div>
    return ui.renderCell(reference.entity_id, depth + 1)
  }, [ui, depth, t])
}

// ---- table

function TableBlock(context: RenderContext) {
  const flow = useContext(PrintFragmentContext)
  const source = context.source
  if (!source) return null
  // a printed page has every row, laid out whole (打印 TODO T9)
  if (context.mode === 'print') return <div className="aiws-block-static"><PrintTable cellId={context.cell.entity_id} width={flow?.width ?? context.size.w} height={flow ? null : context.size.h} /></div>
  const compact = !context.editorActive
  return (
    <div className={compact ? 'aiws-block-static' : undefined} style={compact ? undefined : { display: 'contents' }}>
      <TableBlockContext.Provider value={context}>
        <StandardTableEditor cellId={context.cell.entity_id} sourceId={source.entity_id} source={source}
          compact={compact} readOnly={context.readOnlyReason !== null} />
      </TableBlockContext.Provider>
    </div>
  )
}

function TableSimplified(context: RenderContext) {
  const { t } = useAiwsText()
  if (context.payload.config?.zoom_preview === 'table') return <TableBlock {...context} />
  const name = context.cell.title ?? context.payload.title ?? context.source?.title ?? context.source?.name ?? ''
  return <div className="aiws-block-simplified">{t('aiworkspace.blocks.table.simplified', { name })}</div>
}

const canAppend = (context: RenderContext) => context.readOnlyReason === null && Boolean(context.source?.capabilities.some((c) => c === 'append' || c === 'update'))

const table: BlockDefinition = {
  noteSpot: { right: -12, top: -143 },
  type: 'table', version: 1, get title() { return aiwsT('aiworkspace.blocks.table.title') }, accepts: ['buckyos.table-source'], allowNoSource: false,
  defaultSize: { w: 640, h: 320 }, cost: { editor: true, html: false }, icon: Table,
  Static: TableBlock, Simplified: TableSimplified, Editor: TableBlock,
  catalog: {
    group: 'data', get description() { return aiwsT('aiworkspace.blocks.table.description') }, needs: 'none', standard: true, toolPicker: 4,
    variants: [
      { id: 'todo', get title() { return aiwsT('aiworkspace.blocks.table.standardTodo') }, group: 'data', get description() { return aiwsT('aiworkspace.blocks.table.standardTodoDescription') }, config: { standard: 'todo' } },
      { id: 'calendar', get title() { return aiwsT('aiworkspace.blocks.table.standardCalendar') }, group: 'data', get description() { return aiwsT('aiworkspace.blocks.table.standardCalendarDescription') }, config: { standard: 'calendar' } },
    ],
  },
  // while editing, the table's own tools come from its editor (they also show which panel is open): its primary actions
  // are offered while it is only selected
  actions: [
    { id: 'edit', get label() { return aiwsT('aiworkspace.blocks.action.editContent') }, modes: ['edit'], needs: ['update'], onSource: true, run: (context) => context.activateEditor(), key: 'Enter' },
    { id: 'table-filter', icon: ListFilter, primary: true, get label() { return aiwsT('aiworkspace.blocks.table.filter') }, modes: ['edit'], when: (context) => !context.editorActive, run: (context, store) => openWith(context, store, 'filter') },
    { id: 'table-fields', icon: Columns3, primary: true, get label() { return aiwsT('aiworkspace.blocks.table.fields') }, modes: ['edit'], needs: ['structure'], onSource: true, when: (context) => !context.editorActive, run: (context, store) => openWith(context, store, 'fields') },
    { id: 'table-add', icon: Plus, primary: true, get label() { return aiwsT('aiworkspace.blocks.table.addRecord') }, modes: ['edit'], when: (context) => !context.editorActive && canAppend(context), run: (context, store) => openWith(context, store, 'add') },
    // "copy as table" (表格数据导入 TODO §4.1): run by the table's editor, which knows the view's rows
    { id: 'table-copy', icon: ClipboardCopy, primary: true, get label() { return aiwsT('aiworkspace.data.table.copyAsTable') }, modes: ['edit'], when: (context) => !context.editorActive, run: (context, store) => openWith(context, store, 'copy') },
  ],
  hover: () => [],
  create: (rawArgs) => {
    const config = Object.entries(rawArgs.config ?? {}).filter(([key]) => key !== 'standard')
    const args: CreateArgs = { ...rawArgs, config: config.length > 0 ? Object.fromEntries(config) : undefined }
    if (args.existingSourceId) return [cellOp(args, 'table', args.existingSourceId)]
    const standard = standardTableOf(rawArgs.config)
    if (standard) {
      const name = freeTableName(args.store, args.contentFolderId, args.title || aiwsT(standard.table === 'todo' ? 'aiworkspace.blocks.table.standardTodo' : 'aiworkspace.blocks.table.standardCalendar'))
      const locale = sdkLocale()
      return [standardTableOp(standard.table, { entity_id: args.dataId, parent_id: args.contentFolderId, order_key: args.dataOrderKey, name, locale }) as unknown as Operation, cellOp(args, 'table', args.dataId)]
    }
    return newTableOps(args)
  },
}

function newTableOps(args: CreateArgs): Operation[] {
  return [...ordinaryTableOps(args.dataId, args.contentFolderId, args.dataOrderKey, args.title || undefined), cellOp(args, 'table', args.dataId)]
}

// ---- rich text

/** The Block-wide text size and colour of a rich text (Cell `config.text_size` / `config.text_color`). */
function textStyle(context: RenderContext): { size: string; style: CSSProperties } {
  const config = context.payload.config ?? {}
  return { size: typeof config.text_size === 'string' ? config.text_size : 'm', style: typeof config.text_color === 'string' ? { color: config.text_color } : {} }
}

const sharedTextKeys = new Set(['look', 'tokens', 'tooltip', 'link', 'anchors', 'snapshot', 'doc', 'placeholder'])

function textNotice({ payload, definition, mode }: RenderContext) {
  if (mode === 'print' || !payload.config) return null
  const unsupported = Object.keys(payload.config).some(key =>
    !sharedTextKeys.has(key) && !definition.configFields?.some(field => field.key === key))
  return unsupported ? <small className="aiws-warning" role="note">{aiwsT('aiworkspace.blocks.richtext.unknownSettings')}</small> : null
}

function RichTextStatic(context: RenderContext) {
  const renderEmbed = useEmbedRenderer(context.depth)
  if (!context.source) return null
  const { size, style } = textStyle(context)
  if (isCard(context)) return <DocumentCard {...context} />
  return <div className="aiws-block-static" data-text-size={size} style={style}>
    {textNotice(context)}
    <StaticRichText entityId={context.source.entity_id} renderEmbed={renderEmbed} />
  </div>
}

function RichTextEditorView(context: RenderContext) {
  const renderEmbed = useEmbedRenderer(context.depth)
  const card = isCard(context)
  const [started] = useState(card)
  if (!context.source) return null
  const { size, style } = textStyle(context)
  if (card) return <DocumentCardEditor context={context} started={started} />
  return (
    <div className="aiws-block-static" data-text-size={size} style={style}>
      {textNotice(context)}
      <RichTextCell key={context.source.entity_id} entity={context.source} entityId={context.source.entity_id} renderEmbed={renderEmbed} intentKey={context.cell.entity_id} onExit={context.deactivateEditor}
        placeholder={typeof context.payload.config?.placeholder === 'string' ? context.payload.config.placeholder : undefined} />
    </div>
  )
}

function RichTextSimplified(context: RenderContext) {
  return <div className="aiws-block-simplified">{textNotice(context)}<DocumentName cell={context.cell} source={context.source ?? undefined} /></div>
}

const richtext: BlockDefinition = {
  type: 'richtext', version: 1, get title() { return aiwsT('aiworkspace.blocks.richtext.title') }, accepts: ['buckyos.richtext'], allowNoSource: false,
  defaultSize: { w: 420, h: 220 }, cost: { editor: true, html: false }, icon: LetterText,
  traits: { typeToEdit: true, flowUntitled: true },
  Static: RichTextStatic, Simplified: RichTextSimplified, Editor: RichTextEditorView,
  catalog: { group: 'text', get description() { return aiwsT('aiworkspace.blocks.richtext.description') }, get keywords() { return aiwsT('aiworkspace.blocks.richtext.keywords') }, needs: 'none', editAfterInsert: true, standard: true, toolPicker: 2 },
  actions: [{ id: 'edit', get label() { return aiwsT('aiworkspace.blocks.action.editContent') }, modes: ['edit'], needs: ['update'], onSource: true, run: (context) => context.activateEditor(), key: 'Enter' }],
  hover: (context, store) => sourceLabel(context, LetterText, documentTitle(store, null, context.source ?? undefined)),
  // text size and colour of the whole Block: the Cell's configuration (§5.2), not its data
  configFields: [
    // where the Block has a size of its own: the text itself, or a card that opens it
    { key: 'display', id: 'document-display', get label() { return aiwsT('aiworkspace.documents.display') }, kind: 'select', quick: true, icon: PanelTop, default: 'body',
      when: (context) => isCard(context) || (typeof context.cell.placement?.w === 'number' && typeof context.cell.placement.h === 'number'),
      get options() { return [{ value: 'body', label: aiwsT('aiworkspace.documents.displayBody') }, { value: 'card', label: aiwsT('aiworkspace.documents.displayCard') }] } },
    { key: 'text_size', id: 'text-size', get label() { return aiwsT('aiworkspace.blocks.fontSize') }, kind: 'select', quick: true, selectedOnly: true, icon: ALargeSmall, default: 'm', when: (context) => !isCard(context), get options() { return textSizes() } },
    { key: 'text_color', id: 'text-color', get label() { return aiwsT('aiworkspace.blocks.textColor') }, kind: 'color', quick: true, selectedOnly: true, palette: 'ink', default: '', when: (context) => !isCard(context) },
  ],
  // `config.doc`: the document a new text starts with (pasted text, 剪贴板规范 §7 case 6); it is the data's, not the Cell's
  create: (args) => {
    if (args.existingSourceId) return [cellOp(args, 'richtext', args.existingSourceId)]
    const { doc, ...rest } = args.config ?? {}
    return [
      createOp(args.dataId, 'buckyos.richtext', args.contentFolderId, args.dataOrderKey, {
        content: doc ?? { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: randomId('b') }, content: args.title ? [{ type: 'text', text: args.title }] : [] }] },
      }, args.title || undefined),
      cellOp({ ...args, config: Object.keys(rest).length > 0 ? rest : undefined }, 'richtext', args.dataId),
    ]
  },
}

// ---- record

function RecordStatic(context: RenderContext) {
  if (!context.source) return null
  return <div className="aiws-block-static"><RecordCell entityId={context.source.entity_id} entity={context.source} readOnly /></div>
}
function RecordEditorView(context: RenderContext) {
  if (!context.source) return null
  const readOnly = context.readOnlyReason !== null
  return (
    <LockScope entity={readOnly ? undefined : context.source}>
      <RecordCell entityId={context.source.entity_id} entity={context.source} readOnly={readOnly} />
    </LockScope>
  )
}

const record: BlockDefinition = {
  type: 'record', version: 1, get title() { return aiwsT('aiworkspace.blocks.record.title') }, accepts: ['buckyos.record'], allowNoSource: false,
  defaultSize: { w: 360, h: 180 }, cost: { editor: false, html: false }, icon: ListTree,
  Static: RecordStatic, Editor: RecordEditorView,
  catalog: { group: 'data', get description() { return aiwsT('aiworkspace.blocks.record.description') }, needs: 'none', editAfterInsert: true },
  actions: [{ id: 'edit', get label() { return aiwsT('aiworkspace.blocks.action.editContent') }, modes: ['edit'], needs: ['update'], onSource: true, run: (context) => context.activateEditor(), key: 'Enter' }],
  hover: (context) => sourceLabel(context, ListTree),
  create: (args) => (args.existingSourceId ? [cellOp(args, 'record', args.existingSourceId)] : [
    createOp(args.dataId, 'buckyos.record', args.contentFolderId, args.dataOrderKey, {
      schema: { properties: [{ key: 'name', name: aiwsT('aiworkspace.blocks.record.propName'), type: 'text' }, { key: 'value', name: aiwsT('aiworkspace.blocks.record.propValue'), type: 'text' }] }, props: { name: args.title ?? '' },
    }, args.title || undefined),
    cellOp(args, 'record', args.dataId),
  ]),
}

// ---- asset: a picture, or any file shown by its poster or icon; a video or a sound plays in place, the rest opens the
// preview (多媒体对象 §4). No editor of its own: replace, fit and preview are toolbar actions (§4.4)

function fitOf(context: RenderContext): 'contain' | 'cover' {
  return (context.payload.config?.fit ?? context.payload.options?.fit) === 'cover' ? 'cover' : 'contain'
}

/** The asset as the outline knows it (the Block's toolbar and hover have no content read). */
function kindOfSource(context: RenderContext) {
  const mediaType = assetMediaType(context.source?.media_type ?? undefined, context.source?.name ?? undefined)
  const kind = mediaKindOf(mediaType)
  return { kind, playable: playsInPlace(kind, mediaType), mediaType }
}

/** On a free canvas in edit mode "play" activates the Block: its Editor plays, and the canvas leaves it the pointer. */
function AssetStatic(context: RenderContext) {
  // a flow page has no near toolbar: the file facts and "replace" stay under the picture there (not on a printed page)
  const print = context.mode === 'print'
  const bare = useOnFreeCanvas() || print
  if (!context.source) return null
  return (
    <div className="aiws-block-static aiws-block-asset">
      <AssetCell entityId={context.source.entity_id} fit={fitOf(context)} readOnly={bare || context.readOnlyReason !== null || context.mode !== 'edit'} bare={bare}
        media={{ cellId: context.cell.entity_id, onActivate: bare && context.mode === 'edit' ? context.activateEditor : undefined, print, stage: context.mode === 'show' }} />
    </div>
  )
}
/** View mode: a reading interaction (play in place, the explicit media preview, §8.3) without any write. */
function AssetView(context: RenderContext) {
  const bare = useOnFreeCanvas()
  if (!context.source) return null
  return (
    <div className="aiws-block-static aiws-block-asset" data-testid="aiws-asset-view">
      <AssetCell entityId={context.source.entity_id} fit={fitOf(context)} readOnly bare={bare} media={{ cellId: context.cell.entity_id, stage: context.mode === 'show' }} />
    </div>
  )
}
/** On a free canvas: mounted by an explicit activation, it plays or opens the preview and ends the activation when
 * done. A flow page keeps editors mounted: there it is the Static view with "replace". */
function AssetEditor(context: RenderContext) {
  const bare = useOnFreeCanvas()
  if (!context.source) return null
  return (
    <div className="aiws-block-static aiws-block-asset">
      <AssetCell entityId={context.source.entity_id} fit={fitOf(context)} readOnly={bare || context.readOnlyReason !== null} bare={bare}
        media={{ cellId: context.cell.entity_id, activated: bare, onDone: bare ? context.deactivateEditor : undefined, stage: context.mode === 'show' }} />
    </div>
  )
}

/** Pick a file and make it the asset's content. */
function pickReplacement(context: RenderContext, store: WorkspaceStore) {
  const sourceId = context.source?.entity_id
  if (!sourceId) return
  const accept = replaceAccept({ object_id: '', media_type: context.source?.media_type ?? undefined, file_name: context.source?.name ?? undefined })
  void context.pickFile(accept).then((file) => {
    if (file) void replaceAsset(store, sourceId, file).then((problem) => { if (problem) store.notify('error', problem) })
  })
}

/** Which Office document a file Block holds, by its name (Office 导入 TODO §6). */
function officeKindOf(context: RenderContext) {
  const name = context.source?.name ?? ''
  const ext = /\.([a-z]+)$/i.exec(name)?.[1]?.toLowerCase() ?? ''
  return ['docx', 'docm', 'pptx', 'pptm', 'ppsx', 'doc', 'ppt', 'odt', 'odp', 'rtf'].includes(ext) ? ext : null
}

/** An Office file Block as an editable document or pages (Office 导入 TODO §6): the stored file is the original. */
async function expandOffice(context: RenderContext, store: WorkspaceStore) {
  const sourceId = context.source?.entity_id
  if (!sourceId) return
  if (officeImportsOf(store).busy || pdfImportsOf(store).busy) { store.notify('info', aiwsT('aiworkspace.canvas.import.busy')); return }
  try {
    const read = await store.session.read<KeyedContent<{ object_id?: string; file_name?: string }>>(sourceId)
    const objectId = read.content.payload.object_id
    if (!objectId) return
    const name = read.content.payload.file_name ?? context.source?.name ?? 'document'
    const bytes = new Uint8Array(await (await store.session.fetchAsset(objectId)).arrayBuffer())
    const kind = officeKind(name, bytes)
    if (!kind) { store.notify('info', aiwsT('aiworkspace.office.error.unreadable', { reason: name })); return }
    officeImportsOf(store).open({ source: { name, bytes, kind, asset: { object_id: objectId } }, step: 'options' })
  } catch (error) {
    store.notify('error', aiwsT('aiworkspace.office.error.unreadable', { reason: error instanceof Error ? error.message : String(error) }))
  }
}

/** A PDF file Block's pages as editable objects on a new canvas (PDF 导入方案 §5 入口): the stored file is the original. */
async function expandPdf(context: RenderContext, store: WorkspaceStore) {
  const sourceId = context.source?.entity_id
  if (!sourceId) return
  if (pdfImportsOf(store).busy) { store.notify('info', aiwsT('aiworkspace.canvas.import.busy')); return }
  try {
    const read = await store.session.read<KeyedContent<{ object_id?: string; file_name?: string }>>(sourceId)
    const objectId = read.content.payload.object_id
    if (!objectId) return
    const bytes = new Uint8Array(await (await store.session.fetchAsset(objectId)).arrayBuffer())
    pdfImportsOf(store).open({ source: { name: read.content.payload.file_name ?? context.source?.name ?? 'PDF', bytes, asset: { object_id: objectId } }, step: 'options' })
  } catch (error) {
    store.notify('error', aiwsT('aiworkspace.pdf.error.unreadable', { reason: error instanceof Error ? error.message : String(error) }))
  }
}

const FIT_OPTIONS = [
  { value: 'contain', get label() { return aiwsT('aiworkspace.blocks.asset.fitContain') } },
  { value: 'cover', get label() { return aiwsT('aiworkspace.blocks.asset.fitCover') } },
]
const KIND_ICON = { image: ImageIcon, video: Film, audio: Music, pdf: FileText, file: FileIcon }

/** Why a PDF or Office file cannot become pages now (a new canvas needs `structure`, the import needs the service). */
const expandReason = (store: WorkspaceStore): string | false => (!store.session.info().capabilities.includes('structure') ? aiwsT('aiworkspace.pdf.reason.noStructure') : store.session.status().kind !== 'live' ? aiwsT('aiworkspace.pdf.reason.offline') : false)
const isOfficeDoc = (ext: string | null) => Boolean(ext && /^(docx?|docm|odt|rtf)$/.test(ext))
const fittable = (context: RenderContext) => { const { kind } = kindOfSource(context); return kind === 'image' || kind === 'video' || kind === 'pdf' }

const asset: BlockDefinition = {
  type: 'asset', version: 1, get title() { return aiwsT('aiworkspace.blocks.asset.title') }, accepts: ['buckyos.asset-ref'], allowNoSource: false,
  defaultSize: { w: 320, h: 240 }, cost: { editor: false, html: false }, icon: ImageIcon,
  traits: { flowUntitled: true },
  Static: AssetStatic, View: AssetView, Editor: AssetEditor,
  resize: { aspect: 'locked' },
  catalog: { group: 'data', get description() { return aiwsT('aiworkspace.blocks.asset.description') }, needs: 'file', standard: true, toolPicker: 3 },
  // replace, fit and preview (§4.4): play and preview also while reading
  actions: [
    { id: 'asset-play', icon: Play, primary: true, get label() { return aiwsT('aiworkspace.blocks.media.playShort') }, modes: ['edit', 'view'], when: (context) => kindOfSource(context).playable,
      run: (context, store) => { if (context.mode === 'edit') context.activateEditor(); else requestIntent(store, context.cell.entity_id, 'open') } },
    { id: 'asset-preview', icon: Eye, primary: true, get label() { return aiwsT('aiworkspace.blocks.asset.preview') }, modes: ['edit', 'view'], run: (context, store) => requestIntent(store, context.cell.entity_id, 'preview') },
    { id: 'asset-replace', icon: Replace, primary: true, get label() { return aiwsT('aiworkspace.blocks.asset.replace') }, modes: ['edit'], needs: ['update'], onSource: true, run: pickReplacement },
    { id: 'asset-expand-pdf', icon: LayoutGrid, primary: true, get label() { return aiwsT('aiworkspace.blocks.asset.expandPdf') }, modes: ['edit'], when: (context) => kindOfSource(context).kind === 'pdf',
      disabled: (_context, store) => expandReason(store), run: (context, store) => { void expandPdf(context, store) } },
    // a document becomes a flow page, slides become pages on a canvas (one id: the action is the same)
    { id: 'asset-expand-office', icon: LayoutGrid, primary: true, get label() { return aiwsT('aiworkspace.office.expandDoc') }, modes: ['edit'], when: (context) => isOfficeDoc(officeKindOf(context)),
      disabled: (_context, store) => expandReason(store), run: (context, store) => { void expandOffice(context, store) } },
    { id: 'asset-expand-office', icon: LayoutGrid, primary: true, get label() { return aiwsT('aiworkspace.office.expandSlides') }, modes: ['edit'], when: (context) => Boolean(officeKindOf(context)) && !isOfficeDoc(officeKindOf(context)),
      disabled: (_context, store) => expandReason(store), run: (context, store) => { void expandOffice(context, store) } },
  ],
  hover: (context) => sourceLabel(context, KIND_ICON[kindOfSource(context).kind]),
  configFields: [
    { key: 'fit', id: 'asset-fit', get label() { return aiwsT('aiworkspace.blocks.asset.fit') }, kind: 'select', quick: true, icon: Scan, default: 'contain', options: FIT_OPTIONS, when: fittable,
      get: (context) => fitOf(context) },
  ],
  create: (args) => {
    if (args.existingSourceId) return [cellOp(args, 'asset', args.existingSourceId)]
    const file = args.config?.file as StagedPayload | undefined
    if (!file) throw new Error(aiwsT('aiworkspace.blocks.asset.fileRequired'))
    const { file: _file, ...rest } = args.config ?? {}
    void _file
    return [
      createOp(args.dataId, 'buckyos.asset-ref', args.contentFolderId, args.dataOrderKey, { ...file } as Record<string, Json>, file.file_name),
      cellOp({ ...args, config: Object.keys(rest).length > 0 ? rest : undefined }, 'asset', args.dataId),
    ]
  },
}

// ---- note (a free or attached annotation shown on the canvas): a coloured sheet; replies are annotations on it (§7.3)


function NoteStatic(context: RenderContext) {
  const store = useStore()
  const id = context.source?.entity_id ?? ''
  const version = useVersion(`e:${id}`)
  const load = useCallback(() => store.readBatched<AnnotationContent>(id), [store, id])
  const read = useLoad<ReadOk<AnnotationContent>>(load, version)
  const entry = useEdit(`key:${id}:body`)
  const free = useOnFreeCanvas()
  if (!read.data) return null
  return <NoteCard note={markOf(read.data)} free={free || !!context.cell.placement} rotated={!!context.cell.placement?.rotation} print={context.mode === 'print'}>
    {entry && entry.state !== 'committed' && <span className="aiws-note-dot" data-testid="aiws-edit-state" data-state={entry.state} title={entry.detail ?? entry.state} />}
  </NoteCard>
}
function NoteEditorView(context: RenderContext) {
  const onCanvas = useOnFreeCanvas()
  if (!context.source) return null
  return <NoteEditor entityId={context.source.entity_id} entity={context.source} readOnly={context.readOnlyReason !== null} startEditing={onCanvas || context.mode === 'show'} free={onCanvas} rotated={!!context.cell.placement?.rotation} intentKey={context.view === 'canvas' ? context.cell.entity_id : undefined} />
}

/** The note's style with `patch` (its data, not the Block's configuration). */
async function noteStyleOps(store: WorkspaceStore, context: RenderContext, patch: Record<string, Json>): Promise<Operation[]> {
  const noteId = context.source?.entity_id
  if (!noteId) return []
  const read = await store.session.read<AnnotationContent>(noteId)
  const style = { ...(read.content.payload.style ?? {}), ...patch }
  return [{ op: 'entity.set_keys', entity_id: noteId, keys: [{ key: 'style', value: style, expect: { rev: read.content.key_revs.style ?? 0 } }] }]
}

/** Reply to a note: a new annotation whose target is the note (§7.3). */
function replyTo(context: RenderContext) {
  const id = context.source?.entity_id
  if (!id || !context.annotate) return
  context.showAnnotations(id, undefined, 'reply')
}

/** A note's look is its annotation's `style` (the author's, or anyone's with `manage`), not the Cell's configuration. */
const noteStyleReason = (context: RenderContext): string | false => (context.mode === 'edit' && context.source?.capabilities.some((c) => c === 'comment' || c === 'manage') ? false : aiwsT('aiworkspace.blocks.note.noPermission'))

const note: BlockDefinition = {
  type: 'note', version: 2, get title() { return aiwsT('aiworkspace.blocks.note.title') }, accepts: ['buckyos.annotation'], allowNoSource: false,
  defaultSize: { w: 220, h: 160 }, cost: { editor: false, html: false }, icon: StickyNote,
  traits: { typeToEdit: true, flowUntitled: true },
  Static: NoteStatic, Editor: NoteEditorView, Inspector: NoteLookInspector,
  get inspectorTitle() { return aiwsT('aiworkspace.blocks.note.look') },
  chrome: 'none', resize: { aspect: 'locked' },
  catalog: { group: 'text', get description() { return aiwsT('aiworkspace.blocks.note.description') }, needs: 'none', editAfterInsert: true, standard: true, toolPicker: 10 },
  actions: [
    { id: 'edit', get label() { return aiwsT('aiworkspace.blocks.note.edit') }, modes: ['edit'], needs: ['comment'], onSource: true, run: (context) => context.activateEditor(), key: 'Enter' },
    { id: 'note-poll', primary: true, get label() { return aiwsT('aiworkspace.blocks.note.poll') }, modes: ['edit', 'view'], when: (c) => !!c.source?.capabilities.includes('update'), run: (c) => c.showAnnotations(c.source!.entity_id, undefined, 'poll') },
    { id: 'note-reply', icon: Reply, primary: true, get label() { return aiwsT('aiworkspace.blocks.note.reply') }, modes: ['edit', 'view'], when: (context) => Boolean(context.annotate), run: replyTo },
  ],
  // the hover button is the "reply" action
  hover: (context) => (context.annotate ? [{ id: 'reply', kind: 'button', at: 'bottom-right-in', icon: Reply, label: aiwsT('aiworkspace.blocks.note.reply'), modes: ['edit', 'view'], action: 'note-reply' }] : []),
  configFields: [
    { key: 'color', id: 'note-color', get label() { return aiwsT('aiworkspace.blocks.note.color') }, kind: 'color', quick: true, palette: 'fill', readOnly: noteStyleReason, get: () => undefined,
      ops: (context, store, value) => (typeof value === 'string' && value ? noteStyleOps(store, context, { color: value }) : Promise.resolve([])), editLabel: () => aiwsT('aiworkspace.blocks.note.color') },
    { key: 'size', id: 'note-size', get label() { return aiwsT('aiworkspace.blocks.fontSize') }, kind: 'select', quick: true, icon: ALargeSmall, get options() { return textSizes() }, readOnly: noteStyleReason, get: () => undefined,
      ops: (context, store, value) => (typeof value === 'string' ? noteStyleOps(store, context, { size: value }) : Promise.resolve([])), editLabel: () => aiwsT('aiworkspace.blocks.note.fontSize') },
  ],
  create: (args) => (args.existingSourceId ? [cellOp(args, 'note', args.existingSourceId)] : [
    // a title given at insertion is the note's text (a note written first, then placed): the Block itself has none
    createOp(args.dataId, 'buckyos.annotation', args.contentFolderId, args.dataOrderKey, { kind: 'note', body: args.title ?? '', style: { look: args.store.userState.get<string>('ui:note-look') ?? (args.store.session.info().settings?.theme as { note_look?: string })?.note_look ?? 'sticky' }, ...guestAuthorName(args.store.session.principal) }),
    cellOp({ ...args, title: undefined }, 'note', args.dataId),
  ]),
}

const button: BlockDefinition = {
  type: 'button', version: 1, get title() { return aiwsT('aiworkspace.blocks.button.title') }, accepts: [], allowNoSource: true, pureUi: true,
  defaultSize: { w: 160, h: 44 }, cost: { editor: false, html: false }, icon: MousePointerClick,
  Static: ButtonBlock, Inspector: ButtonInspector, traits: { flowUntitled: true },
  catalog: { group: 'ai', get description() { return aiwsT('aiworkspace.blocks.button.description') }, needs: 'none', standard: true },
  create: (args) => [cellOp(args, 'button', undefined, args.existingSourceId ? { on: { click: { kind: 'wish', wish_id: args.existingSourceId } } } : {})],
}

export const BUILTIN_BLOCKS: BlockDefinition[] = [table, richtext, record, asset, note, frameDefinition, shapeDefinition, button]

let registered = false
/** Register the built-ins once (idempotent). Extensions register themselves the same way. */
export function registerBuiltinBlocks() {
  if (registered) return
  registered = true
  for (const def of BUILTIN_BLOCKS) blockRegistry.register(def)
}
