/* CanvasView (phase two §5, §8, §10.2; UI improvement §3, §7–§9): the canvas fills the application
 * area and the tools float above it in screen space — the main toolbar top left, the presenter toolbar
 * (annotation, zoom and view navigation, identity, share) top right, the vertical object toolbar on the
 * left — with the right panel taking layout width (a drawer in narrow windows). This view owns the
 * selection, the pointer tool, one-shot placement, insertion, the object clipboard, grouping,
 * cross-Surface moves and the per-Surface viewport; the RenderHost owns rendering and gestures. Menus,
 * buttons, context menus and shortcuts call the same actions. A phone (UI 框架 PRD §6) gets a free canvas in view mode
 * under its title zone (the picker, its main menu) with touch gestures and a viewport of its own: a tap on a Block opens
 * the context window (expand into the data's full-screen editor, properties, comment, the type's primary actions, ⋯),
 * handwriting comes from the menu; a flow page it edits, with undo / redo in the title zone and the text format bar
 * over the keyboard. */

import { TYPE_CATCHER } from './render/TypeCatcher'
import { inFront, useWorkspaceWindow, windowBackground } from '../window'
import { createPortal } from 'react-dom'
import { FloatingBlocks, ViewportFields } from './FloatingBlocks'
import { useFloating } from './useFloating'
import { exitFullscreen } from './fullscreen'
import { CanvasOutline, CanvasOutlineContext } from './canvasOutline'
import { onInsertDefinition } from '../extensions/extEvents'
import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore } from 'react'
import { looksLikeDrawio } from '@drawio/file'
import { svgShapeFromDocument } from '@drawio/svg'
import { isControlKind, isDataControl } from '@controls/contract'
import { ALL_AUTO, fixed, viewportAllowed, floatingOn } from '@controls/placement'
import { ClipboardPaste, Database, Expand, Grid2X2, Group, Layers, LayoutDashboard, Link2, Lock, LockOpen, MessageSquarePlus, Plus, Shield, SlidersHorizontal, Sparkles, Square, StickyNote, Ungroup } from 'lucide-react'
import type { ZoneContent } from 'buckyos/content'
import { CONTENT_REFS_FORMAT, mayCarryContentRefs, TRANSFER_HANDLE_FORMAT, transferTypes, type TransferReader } from 'buckyos/transfer'
import { afterShortcut, copyWithCommand, desktopTransfers, isEditableTarget, offerWindowSelection, picturesTable, readClipboardCommand, readTransferEvent, registerWindowTransferTarget, sameClipboard, withTransferHandle, writeTransferEvent, type TransferDelivery, type TransferDeliveryResult, type TransferOffer, type TransferOfferItem, type TransferPoint, type TransferProbe, type TransferProbeAnswer, type ShortcutTurn } from '../../../../transfer'
import { commitOverLimit } from 'buckyos'
import { describeError, errorCodeText } from '../../api/session'
import { STICKY_NOTE_WALL, WALL_SIZE } from '@controls/stickyNoteWall'
import { WallContext } from '../controls/stickyNoteWall/context'
import { WallActions } from '../controls/stickyNoteWall/Actions'
import { Composer } from '../notes/Composer'
import { mirrorNote, noteContent, noteDestination, placeDiscussion, siblingKey, type NoteDraft } from '../notes/placement'
import { readGuestName } from '../../state/guest'
import { useWorkspaceSettings } from '../../state/settings'
import { atTarget, getNotes, moveNote, type NotePost } from '../notes/model'
import { Discussion, type PlaceNote } from '../notes/Discussion'
import { randomId } from '../../api/ids'
import type { AssetContent, CellPayload, EntityEnvelope, Json, KeyedContent, Operation, Placement } from '../../api/types'
import { aiwsT } from '../../i18n'
import { useAiwsText } from '../../useAiwsText'
import { useReadOnlyReason, useStore, useUserState, useWorkspaceUi } from '../../state/hooks'
import { RunModeContext, useRunMode } from '../../state/runMode'
import { useBlockContext } from '../blocks/useBlockContext'
import { BudgetContext, createBudget } from '../blocks/budget'
import { dropTyped, EditorMenuContext, EditorToolbarContext, getIntent, requestIntent, ToolbarSink, typedFor, type CanvasCaret, type EditorMenuHost } from '../blocks/editorToolbar'
import { blockRegistry, modePolicy, type CanvasMode, type ToolbarItem } from '../blocks/registry'
import { RelationsPanel } from '../sources/RelationsPanel'
import { AnnotationsPanel } from '../shell/AnnotationsPanel'
import { commentsIn } from '../annotationInfo'
import type { CanvasCommands, Command } from '../shell/MainMenu'
import { MainToolbar, PhoneTitle } from '../shell/MainToolbar'
import { useFilePicker } from '../shell/filePicker'
import { useOverlayOpen } from '../shell/popover'
import { ViewToolbar } from '../shell/ViewToolbar'
import { CANVAS_SIDE_TABS, useCanvasMode, useShell, type SideTab } from '../shell/shellContext'
import { SidePanel } from '../shell/SidePanel'
import { StatusDock } from '../shell/StatusSummary'
import { insertEntries, isAppMode } from '../framework/config'
import { AppModeEntry } from '../framework/AppModeEntry'
import { ContextZone } from '../framework/ContextZone'
import { useToolbarLayout } from '../framework/hooks'
import { GuideOverlay } from '../../presentation/GuideOverlay'
import { PathEditor } from '../../presentation/PathEditor'
import { ENTRY_ICONS, entryId, entrySize, registryEntries, type CatalogEntry, type InsertRequest } from './catalog'
import { ContextWindow } from '../phone/ContextWindow'
import { ExpandView, type ExpandTarget } from '../phone/ExpandView'
import { FormatBar } from '../phone/FormatBar'
import { usePenSeen } from '../../ink/device'
import { describeMediaFile } from '../media/poster'
import { mediaBlockSize, stageMediaFile } from '../media/stage'
import { insertPhotos, type PhotoClip } from '../directory/transfer'
import { copySettled, holdForCopy, makeClip, pasteOperations, type Clip } from './clipboard'
import { knownDatum, readAhead, readDatum } from './clipData'
import { placeClip, type LeftOut } from './clipPlace'
import { htmlDocument, objectTitle } from '../../richtext/html'
import { AIWS_APP, assetRef, cancelDeferredCopy, CLIP_FORMAT, copyDeferredWithCommand, isSpentCut, onlyFiles, selectionItems, selectionRepresentations, spendCut, textDocument, type SelectionFacts } from './transfer'
import { controlCommandsOf, type ControlCommand } from '../controls/commands'
import { addNode } from '../controls/mindmap/definition'
import { importOutline, outlineFileKind, richtextToMindmap } from '../controls/mindmap/convert'
import { resetLayoutOps } from '../controls/mindmap/ops'
import { DefineControlDialog } from '../extensions/DefineControlDialog'
import { isComposite, isFixedComposite, slotForDrop } from '../controls/composite/model'
import { controlBlockDefinition, controlRegistry, type ControlCommandContext } from '../controls/registry'
import { standardTableOf } from '../controls/data/source'
import { bindPlacement, findData } from '../controls/data/binding'
import { bindDialogs } from '../controls/data/dialogBus'
import { useTimedHidden } from '../controls/composite/visibility'
import { anchorWorld, axisOf, boxOf, facingAnchor } from './connectors/geometry'
import { formOf, hasBoundEnd, isConnector } from './connectors/layout'
import { connectorChangeOps, createConnectorOp, freezeOps, type ConnectorChange, type NewConnector } from './connectors/ops'
import { flowChildren, flowOrder, moveInFlow } from './flowOps'
import { readingKey, readingTarget, resolveReading, useReadingTarget } from './reading'
import { ReadingNav, ReadingSurface } from './ReadingSurface'
import { mergeTheme, ThemeContext, useThemeStyle, type Theme } from './theme'
import { ReadingSettings } from './ReadingSettings'
import { FlowSurface } from './FlowSurface'
import { exportSurfaceDrawio, saveTextFile } from './drawioExport'
import { classifyFile, importDrawio, importReportsOf, type ImportOutcome } from './drawioImport'
import { ImportReportDialog } from './ImportReportDialog'
import { PdfImportHost } from './ImportPdfDialog'
import { pdfImportsOf, type PdfImportRequest } from './pdfImportRequest'
import { officeImportsOf, type OfficeImportRequest } from '../import/officeImportRequest'
import { OFFICE_ACCEPT, officeKind } from '@office/package'
import { TABULAR_ACCEPT, tabularKind } from '@table/files'
import { clipboardTable } from '../import/clipboardTable'
import { tableClipboard, tableCopiesOf, tableCopyNotice, type ShownTable, type TableCopy } from '../import/copyTable'
import { tableImportsOf, type CanvasDestination, type TableImportRequest, type TableImportSource } from '../import/tableImportRequest'
import { DRAWIO_ACCEPT, externalImports, PDF_ACCEPT } from '../import/externalImport'
import { HandoverWork } from '../import/handoverWork'
import { filesOf, zoneItemsOf } from '../handover/windowTarget'
import { readZoneItems, zoneItemName } from '../import/zoneItems'
import { libraryShapeConfig, SHAPE_DRAG_TYPE, stencilPack } from './stencilLibrary'
import { InsertCatalog, type CatalogTab } from './InsertCatalog'
import { importedAssetOps } from '../sources/dataOps'
import { boundsOf, groupAt, movedPlacement, placementOf, relativeTo, surfaceBounds, topLevel, type Laid } from './layout'
import { ObjectToolbar, type PointerTool } from './ObjectToolbar'
import { Camera, type Rect } from './render/camera'
import { RenderHost, type LayoutChange, type NodeMove } from './render/RenderHost'
import { useSurfaceConfig } from './surfaceManage'
import { createSurfaceOps, surfacesOf } from './surfaceOps'
import { useRecordSets } from '../controls/data/records'
import { useSurfaceLayout } from './useSurfaceLayout'
import { WishLinks } from './wishLinks/WishLinks'
import { ContextMenu, NearToolbar } from './tools'
import { InkBar } from '../../ink/InkBar'
import { InkControl } from '../../ink/input'
import { inkStyleOf, useInkPrefs } from '../../ink/prefs'
import { actionOffered, configDefaults, declaredActions, declaredPrimary, runAction, type ActionHost } from '../extensions/actions'
import { openLink } from '../blocks/affordances'
import { placesOf } from '../documents/documentLink'
import { documentTitle, readableSource } from '../documents/preview'
import { canvasOfDocumentOps } from '../documents/fromPage'
import { RichTextCollab } from '../../richtext/collab'
import { duplicateAs, leaveMadeDocument, noteMadeDocument, separateDocuments } from '../documents/documentOps'
import { copyBlockLink, expandOf, usePublishedActions } from '../blockui/commands'
import { menuItemsOf, toolOf, typeEntries, type BlockEntry } from '../blockui/entries'
import { iconByName } from '../blockui/icons'
import { onOpenBlockMenu, openPermissions } from '../blockui/bus'
import { PROPS_PANEL_KEY, PropertyPanel, type PanelLayout } from '../blockui/PropertyPanel'
import { useUserPrefs } from '../../state/prefs'
import { SurfaceParams } from '../controls/schedule/SurfaceParams'
import { useSurfaceParams } from '../controls/schedule/params'
import { QuickActions, type QuickItem, type SelectionSpec } from './QuickActions'
import { quickItems } from '../blockui/properties'
import type { MenuItem } from '../shell/popover'

export interface CanvasFocus { surfaceId: string; blockId: string | null; nonce: number }

interface Viewport { x: number; y: number; zoom: number }

/** Screen space the floating toolbars and the status area cover (fit, centring and the near toolbar avoid it);
 * narrow windows stack the two top toolbars (a phone has only one). */
/** What a line drawn to blank space offers to create at its end (Miro's "next object"). */
const NEXT_OBJECTS = ['note', 'richtext', 'shape', 'wish']
const TOP_INSET = 68
const TOP_INSET_NARROW = 124
const LEFT_INSET = 68
/** The path editor's panel (第三期规划 §7.1) takes the left side of the canvas. */
const PATH_EDITOR_INSET = 324
const BOTTOM_INSET = 52
/** What a phone's "展开" opens full screen (UI 框架 PRD §6.4); other data opens where a computer opens it. */
const PHONE_EDITORS = new Set(['buckyos.table-source', 'buckyos.dir', 'buckyos.richtext', 'buckyos.record'])

export function CanvasView({ focus }: { focus: CanvasFocus | null }) {
  const shell = useShell()
  const mode = useCanvasMode()
  const active = shell.activeSurface
  const store = useStore()
  const report = useSyncExternalStore(importReportsOf(store).subscribe, importReportsOf(store).snapshot)
  return (
    <>
      {active ? <SurfaceView key={active.entity_id} surface={active} mode={mode} focus={focus} /> : <EmptyCanvas mode={mode} />}
      <PdfImportHost />
      {report && <ImportReportDialog outcome={report} onClose={() => importReportsOf(store).show(null)} onStartShow={report.pathId ? () => { const pathId = report.pathId; importReportsOf(store).show(null); shell.startShow({ pathId }) } : undefined} />}
    </>
  )
}

function EmptyCanvas({ mode }: { mode: CanvasMode }) {
  const store = useStore()
  const shell = useShell()
  const { t } = useAiwsText()
  const canStructure = store.session.info().capabilities.includes('structure') && !shell.phone
  const create = async (layout: 'free' | 'flow') => {
    const { ops, surfaceId } = createSurfaceOps(store, layout === 'free' ? t('aiworkspace.canvas.empty.firstCanvas') : t('aiworkspace.canvas.empty.firstPage'), layout)
    const outcome = await store.submit({ editId: 'surface:new', label: t('aiworkspace.canvas.empty.createLabel'), operations: ops })
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') shell.selectSurface(surfaceId)
  }
  return (
    <div className="aiws-canvas-view" data-testid="aiws-canvas-view" data-mode={mode}>
      <div className="aiws-canvas-body">
        <div className="aiws-canvas-main is-empty">
          <div className="aiws-empty" data-testid="aiws-no-surface">
            <p>{t('aiworkspace.canvas.empty.noCanvas')}</p>
            {canStructure ? (
              <div className="aiws-dialog-actions">
                <button type="button" className="is-primary" data-testid="aiws-create-first-surface" onClick={() => { void create('free') }}>{t('aiworkspace.canvas.empty.newFree')}</button>
                <button type="button" data-testid="aiws-create-first-flow" onClick={() => { void create('flow') }}>{t('aiworkspace.canvas.empty.newFlow')}</button>
              </div>
            ) : <p className="aiws-muted">{t(shell.phone ? 'aiworkspace.canvas.empty.phoneNoCreate' : 'aiworkspace.canvas.empty.noPermission')}</p>}
          </div>
          <div className="aiws-chrome-top">
            {shell.phone ? <PhoneTitle canvas={null} /> : <MainToolbar canvas={null} />}
          </div>
          <StatusDock />
        </div>
      </div>
    </div>
  )
}

/** `editor`: what the Block's Editor puts first in the menu it asks for from its text (富文本 §2.3). */
type MenuState = { at: { x: number; y: number }; world: { x: number; y: number } | null; blockId: string | null; parentId?: string; trigger?: HTMLElement; editor?: MenuItem[] }
/** One draw.io import at a time on a canvas (kept with the view, not a ref: the paste command that reaches it is
 * built during render). */
class OneAtATime {
  private busy = false
  take(): boolean { if (this.busy) return false; this.busy = true; return true }
  release() { this.busy = false }
}
/** A choice a paste asks for: the first is the default; cancelling (Esc, outside) is always there. */
/** What goes in once pasted files did: `files` inserted here one after the other (0: none, their import went on a canvas
 * of its own), or the bounds of what an import put here. */
type AfterFiles = (files: number | Rect) => void
interface PasteQuestion { title: string; note?: string; choices: { id: string; label: string; testId: string }[]; resolve: (choice: string | null) => void }

function SurfaceView({ surface, mode, focus }: { surface: EntityEnvelope; mode: CanvasMode; focus: CanvasFocus | null }) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const shell = useShell()
  const { t, list } = useAiwsText()
  const pickFile = useFilePicker((message) => store.notify('error', message))
  const readOnlyReason = useReadOnlyReason()
  const readOnlyNow = readOnlyReason !== null
  const overlayOpen = useOverlayOpen()
  // the transfer records of this window (剪贴板规范 §3.4): its live cut is marked on the canvas
  const windowId = useWorkspaceWindow()
  useSyncExternalStore(desktopTransfers.subscribe, desktopTransfers.getVersion)
  const cutRecord = desktopTransfers.cutOf(AIWS_APP, windowId)
  const surfaceId = surface.entity_id
  const [canvasOutline] = useState(() => new CanvasOutline(surfaceId))
  const policy = modePolicy(mode)
  const [selection, setSelectionState] = useState<Set<string>>(new Set())
  const [editing, setEditingState] = useState<string | null>(null)
  /** What was typed to open an editor, while it mounts. */
  const [menu, setMenu] = useState<MenuState | null>(null)
  useLayoutEffect(() => {
    const trigger = menu?.trigger
    if (!trigger) return
    return () => {
      if (trigger.isConnected && (document.activeElement === document.body || document.activeElement?.closest('.aiws-context-menu'))) {
        trigger.focus({ preventScroll: true })
      }
    }
  }, [menu])
  const [picker, setPicker] = useState<{ kind: 'add-view' | 'move-surface' } | null>(null)
  /** A phone's "展开" (UI 框架 PRD §6.4): the data of a Block in its full-screen editor. */
  const [expanded, setExpanded] = useState<ExpandTarget | null>(null)
  /** “定义为控件…” (扩展控件 P1): the Blocks the new composite is made of. */
  const [defining, setDefining] = useState<string[] | null>(null)
  const [catalog, setCatalog] = useState<{ tab: CatalogTab; key?: string; world: { x: number; y: number } | null; parentId?: string; afterId?: string | null } | null>(null)
  const [tool, setTool] = useState<PointerTool>('select')
  const inkTool = tool === 'pen' || tool === 'eraser'
  const [inkPrefs, setInkPrefs] = useInkPrefs()
  const [inkControl] = useState(() => new InkControl())
  const [placing, setPlacing] = useState<InsertRequest | null>(null)
  const [attach, setAttach] = useState<EntityEnvelope | null>(null)
  const [annotatePick, setAnnotatePick] = useState(false)
  /** A line just drawn to blank space offers to create the next object at its end (标准对象的交互改进 §6.1, R11). */
  const [nextObject, setNextObject] = useState<{ connectorId: string; at: { x: number; y: number }; from: { x: number; y: number }; end: { x: number; y: number } } | null>(null)
  const [collapsedChoice, setCollapsed] = useState<boolean | null>(null)
  const collapsed = collapsedChoice ?? shell.size === 'narrow'
  const [camera] = useState(() => new Camera())
  /** The page settings of the Surface (draw.io 导入 TODO §2.5): its background colour. */
  const surfaceLook = useSurfaceConfig(surfaceId)
  const slots = surfaceLook.config.html_slots
  const html = typeof slots === 'number' && Number.isInteger(slots) ? Math.max(4, Math.min(12, slots)) : 4
  const budget = useMemo(() => createBudget(surface.layout?.mode === 'free' ? { editors: 6, html } : { editors: 200, html: 8 }), [html, surface.layout?.mode])
  const settings = useWorkspaceSettings()
  const pageParams = useSurfaceParams(surfaceId)
  const defaultWallId = (surfaceLook.config.default_note_wall as { entity_id?: string } | undefined)?.entity_id
  const defaultWall = defaultWallId && store.outline.get(defaultWallId)
  const hasWall = !!defaultWall && defaultWall.kind === STICKY_NOTE_WALL && !defaultWall.deleted && store.outline.ancestors(defaultWall.entity_id).includes(surfaceId)
  const theme = useMemo(() => {
    const merged = mergeTheme(settings.value.theme as Theme, surfaceLook.config.theme as Theme)
    return hasWall ? { ...merged, creators: false } : merged
  }, [settings.value.theme, surfaceLook.config.theme, hasWall])
  const themeStyle = useThemeStyle(theme)
  const layout = resolveReading(surfaceLook.config.reading, surfaceId, id => store.outline.get(id))
  const target = useReadingTarget(store, surfaceId)
  const body = target && layout.seen.has(target) ? target : null
  const [positions] = useState(() => new Map<string, number>())
  const [styling, setStyling] = useState(false)
  const preference = useUserState<boolean>(readingKey(surfaceId))
  const [followed, follow] = useState(0)
  const deepLink = focus?.surfaceId === surfaceId && !!focus.blockId && focus.nonce !== followed
  const available = !shell.guide && (mode === 'edit' || mode === 'view') && !expanded
  const reading = available && layout.regions.length > 0 && preference !== false && !deepLink
  const toggleReading = () => {
    follow(focus?.nonce ?? 0)
    readingTarget(store, surfaceId, null)
    store.userState.set(readingKey(surfaceId), !reading)
    setSelectionState(new Set())
    setEditingState(null)
    setMenu(null)
    setPlacing(null)
    setTool('select')
  }
  // design / run mode (Q27): this window's switch; view mode runs, for guests too (owner 11-12)
  // composites and data controls take touches on phones too (控件机制 TODO G22: the target user has only a phone)
  const runMode = useRunMode(store.runMode, mode, surfaceLook.config.interactive === true)
  const runContext = useMemo(() => ({ interactive: runMode.interactive }), [runMode.interactive])
  const isFree = surface.layout?.mode === 'free'
  const mainRef = useRef<HTMLDivElement>(null)
  const canLayout = policy.layout && surface.capabilities.includes('structure') && !readOnlyNow
  const visibility = surfaceLook.config.visible_when_populated ?? surface.config?.visible_when_populated
  const rules = useMemo(() => {
    const ids = (list: unknown) => Array.isArray(list) ? list.flatMap(ref => typeof ref?.entity_id === 'string' ? [ref.entity_id] : []) : []
    return Array.isArray(visibility) ? visibility.flatMap(rule => rule && typeof rule === 'object' && !Array.isArray(rule)
      ? [{ sources: ids(rule.sources), blocks: ids(rule.blocks) }] : []) : []
  }, [visibility])
  const { snapshots } = useRecordSets([...new Set<string>(rules.flatMap(rule => rule.sources))])
  const inactive = useMemo(() => new Set<string>(rules.flatMap(({ sources, blocks }) =>
    sources.length && !sources.some(id => snapshots.get(id)?.rows.length) ? blocks : [])), [rules, snapshots])
  const floating = useFloating(mainRef, surfaceId, available && !reading && shell.topMode === 'canvas', canLayout && !surface.locked, surfaceLook.config, inactive)
  const secondaryRefs = surfaceLook.config.secondary
  const secondary = !isFree && Array.isArray(secondaryRefs)
    ? floating.roots.filter(r => r.placement.viewport.fill === 'alternate' &&
        secondaryRefs.some(ref => ref && typeof ref === 'object' && 'entity_id' in ref && ref.entity_id === r.entity_id))
    : []
  const showingSecondary = secondary.some(item => item.entity_id === floating.fullscreen)
  const isFloating = (e: EntityEnvelope | null | undefined) => floatingOn(e?.placement?.viewport, floating.device, !!floating.fullscreen)
  const { laid, index, shapeBook } = useSurfaceLayout(surfaceId, floating.device, !!floating.fullscreen, inactive)
  // Blocks of time-limited slots this viewer's time is up for (G19): hidden on their screen only
  const timedHidden = useTimedHidden(laid, mode)
  // the Editor of the Block being edited hands its tools to the near toolbar (标准对象的交互改进 §5.4)
  const [toolbarSink] = useState(() => new ToolbarSink())
  useSyncExternalStore(toolbarSink.subscribe, toolbarSink.snapshot)
  const phone = shell.phone
  // the tool zones as the toolbar configuration resolves them (UI 框架 PRD §4.6): built-in, this canvas, personal
  const toolbar = useToolbarLayout(surfaceLook.config.toolbar)
  const showObjectToolbar = !reading && !toolbar.tools.hidden && mode !== 'presentation_edit' && !phone
  let topInset = shell.size === 'narrow' && !phone ? TOP_INSET_NARROW : TOP_INSET
  let bottomInset = BOTTOM_INSET
  for (const r of floating.roots) {
    const box = floating.boxes.get(r.entity_id)
    const v = r.placement.viewport
    if (box && v.role === 'toolbar' && (v.phone || v.device) && box.h < floating.safe.h / 3) {
      if (box.y < floating.safe.y + floating.safe.h / 2) topInset = Math.max(topInset, box.y + box.h + 8)
      else bottomInset = Math.max(bottomInset, floating.safe.y + floating.safe.h - box.y + 8)
    }
  }
  const leftInset = mode === 'presentation_edit' && isFree && !phone ? PATH_EDITOR_INSET : showObjectToolbar && !collapsed ? LEFT_INSET : 12
  const insets = { top: topInset, right: 12, bottom: bottomInset, left: leftInset }
  useEffect(() => { camera.setInsets({ top: topInset, right: 12, bottom: bottomInset, left: leftInset }) }, [camera, topInset, bottomInset, leftInset])

  const canComment = commentsIn(store, surface.content_folder_id ?? null)
  /** One block picked while "add annotation" waits for a target. */
  const pickForAnnotation = (next: Set<string>) => {
    if (!annotatePick || next.size !== 1) return
    const picked = store.outline.get([...next][0])
    if (!picked || picked.view_type === 'note' || picked.type_id !== 'buckyos.cell') return
    setAnnotatePick(false)
    if (attach?.source_id) {
      const cell = attach
      setAttach(null)
      void getNotes(store, [attach.source_id]).then(([note]) => {
        if (!note) return
        const ops = [moveNote(note, picked.entity_id)]
        ops.push({ op: 'entity.delete', entity_id: cell.entity_id, expect: { rev: cell.life_rev } })
        return store.submit({ editId: 'attach:' + note.entityId, label: t('aiworkspace.blocks.note.attach'), operations: ops })
      })
      return
    }
    ui.annotate?.({ target: { entity_id: picked.entity_id }, label: picked.title ?? picked.name ?? picked.entity_id })
  }
  /** The segments of each long pen stroke (手写笔 TODO D0): selected as one — a part of a stroke is never selected (the
   * canvas takes a whole stroke out of a selection itself). */
  const strokeCells = useMemo(() => {
    const map = new Map<string, string[]>()
    for (const [id, l] of laid) { const stroke = l.entity.ink_stroke; if (stroke) { const list = map.get(stroke); if (list) list.push(id); else map.set(stroke, [id]) } }
    return map
  }, [laid])
  const wholeStrokes = (next: Set<string>): Set<string> => {
    let out = next
    for (const id of next) {
      const stroke = laid.get(id)?.entity.ink_stroke
      const cells = stroke ? strokeCells.get(stroke) : undefined
      if (!cells || cells.length < 2 || cells.every((c) => out.has(c))) continue
      if (out === next) out = new Set(next)
      for (const c of cells) out.add(c)
    }
    return out
  }
  // selection survives mode switches when the policy still allows it (§10.2); editors are released
  const setSelection = (next: Set<string>) => { const whole = wholeStrokes(next); setSelectionState(whole); pickForAnnotation(whole) }
  const { setSide } = shell
  useEffect(() => leaveMadeDocument(store, (made) => editing === made.cellId || selection.has(made.cellId) || ui.openedDocument === made.sourceId), [editing, selection, ui.openedDocument, store])
  useEffect(() => () => leaveMadeDocument(store), [store])
  /** Blocks pasted a moment ago that show a document other places show as well: told in place, with the way out. */
  const [samePasted, setSamePasted] = useState<string[]>([])
  const pastedTogether = samePasted.length > 0 && samePasted.some((id) => selection.has(id)) && !editing
  const setEditing = useCallback((id: string | null, caretAt?: CanvasCaret) => {
    if (editing && editing !== id) dropTyped(store, editing)
    // a flow page has no editing state (流式页交互改进 §2.1): every editor is live, the caret goes where an intent puts it,
    // and the Block being typed in is not shown as selected
    if (!isFree) { setEditingState(null); if (id) setSelectionState(new Set()); return }
    const l = id ? laid.get(id) : undefined
    // a Block inserted a moment ago may not be laid out yet: the outline knows what it is
    const entity = l?.entity ?? (id ? store.outline.get(id) : undefined)
    // a wish card has no editing state: its tabs and buttons work in place (许愿格交互升级 §3.1)
    if (id && isFree && entity?.view_type === 'wish') {
      setSelectionState(new Set([id]))
      return
    }
    if (id && caretAt) requestIntent(store, id, caretAt)
    else if (l) {
      const tableAction = getIntent(store, l.entity.entity_id)?.table?.action
      if (tableAction !== 'edit' && tableAction !== 'rename') camera.ensureVisible(l.bounds)
    }
    setEditingState(id)
    // editing is "selected + typing" (§4.4): an editor opened from an affordance selects its Block too
    // a group's backing (a swimlane's frame) is edited with its group selected
    const owner = l?.backing ? l.parentId : id
    if (id && owner) setSelectionState((current) => (current.size === 1 && (current.has(id) || current.has(owner)) ? current : new Set([owner])))
  }, [laid, camera, isFree, store, editing])
  const policyKey = `${policy.select}:${policy.editContent}:${policy.insert}`
  const [policySeen, setPolicySeen] = useState(policyKey)
  if (policySeen !== policyKey) {
    setPolicySeen(policyKey)
    if (!policy.select) setSelectionState(new Set())
    if (!policy.editContent) setEditingState(null)
    if (!policy.insert) { setPlacing(null); setCatalog(null); setTool((t) => (t === 'connector' || t === 'pen' || t === 'eraser' ? 'select' : t)) }
    if (!policy.annotate) setAnnotatePick(false)
  }
  const [laidSeen, setLaidSeen] = useState(laid)
  if (laidSeen !== laid) {
    setLaidSeen(laid)
    const visible = (id: string) => laid.has(id) || floating.roots.some((r) => r.entity_id === id)
    const kept = [...selection].filter(visible)
    if (kept.length !== selection.size) setSelectionState(new Set(kept))
    if (editing && !visible(editing)) setEditingState(null)
  }
  const focusId = focus?.surfaceId === surfaceId && focus.blockId ? store.outline.ancestors(focus.blockId).find((id) => floating.roots.some((r) => r.entity_id === id)) : undefined
  const [blockFocusSeen, setBlockFocusSeen] = useState(0)
  if (focus && focus.surfaceId === surfaceId && focus.nonce !== blockFocusSeen) {
    const target = focusId ?? focus.blockId
    if (target && (focusId || laid.has(target))) {
      setBlockFocusSeen(focus.nonce)
      setSelectionState(new Set([target]))
    }
  }
  // per-Surface viewport in the user work state (§4.4); a first visit puts the world origin at the top left of the clear area.
  // A phone keeps its own viewport (a phone's zoom would be odd on the desktop and back) and first sees the whole canvas.
  const viewportKey = `${phone ? 'phone-viewport' : 'viewport'}:${surfaceId}`
  const savedViewport = useUserState<Json>(viewportKey) as Viewport | undefined
  const restored = useRef<string | null>(null)
  const responsive = isFree && [...laid.values()].some((l) => l.entity.placement?.viewport?.fill)
  const waitingForBars = reading || (responsive && (surfaceLook.loading || [...snapshots.values()].some(table => table.loading))) || (responsive && !!floating.roots.length && !floating.safe.w)
  useEffect(() => {
    if (restored.current === viewportKey || floating.fullscreen || waitingForBars) return
    const bounds = (phone || responsive) && !savedViewport ? surfaceBounds(laid) : null
    if (bounds) { camera.fit(bounds, responsive ? 12 : 40); if (camera.zoom > 1) camera.zoomTo(1) } else camera.set(savedViewport ?? { x: -camera.clearArea.x, y: -camera.clearArea.y, zoom: 1 })
    restored.current = viewportKey
  }, [camera, viewportKey, floating.fullscreen, waitingForBars, phone, responsive, savedViewport, laid])
  useEffect(() => camera.onSettle(() => { if (!reading && !floating.fullscreen && restored.current === viewportKey) store.userState.set(viewportKey, { x: Math.round(camera.x), y: Math.round(camera.y), zoom: Number(camera.zoom.toFixed(3)) }) }), [camera, store, viewportKey, floating.fullscreen, reading])
  // the task location of a wish run (许愿格 §5.2): this Surface, the last selection that was not only a wish, the viewport
  useEffect(() => {
    const ids = [...selection]
    store.setCanvasFocus(ids.length > 0 && !ids.every((id) => laid.get(id)?.entity.view_type === 'wish') ? { surfaceId, selection: ids, current: ids } : { surfaceId, current: ids })
  }, [store, surfaceId, selection, laid])
  useEffect(() => camera.onSettle(() => {
    const r = camera.visibleRect
    store.setCanvasFocus({ viewport: { x: Math.round(r.x), y: Math.round(r.y), w: Math.round(r.w), h: Math.round(r.h) } })
  }), [camera, store])
  useEffect(() => {
    if (!focus || focus.surfaceId !== surfaceId || !focus.blockId || floating.fullscreen || waitingForBars) return
    const rect = laid.get(focus.blockId)?.bounds
    if (rect) camera.fit({ x: rect.x - 80, y: rect.y - 80, w: rect.w + 160, h: rect.h + 160 })
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the camera moves once per focus request, not per layout change
  }, [focus?.nonce, surfaceId, camera, !!floating.fullscreen, waitingForBars])

  const [viewportSize, setViewportSize] = useState({ w: 800, h: 600 })
  const hostRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const el = mainRef.current
    if (!el) return
    // the observer reports once on observe, which is the initial measurement
    const observer = new ResizeObserver(() => setViewportSize({ w: el.clientWidth, h: el.clientHeight }))
    observer.observe(el)
    return () => observer.disconnect()
  }, [])

  const canMoveNote = useCallback((id: string) => {
    const block = laid.get(id)
    return phone && isFree && mode === 'view' && !readOnlyNow && !shell.guide && !surface.locked && !annotatePick &&
      block?.entity.view_type === 'note' && !block.locked && !block.node &&
      (surface.capabilities.includes('structure') || block.entity.capabilities.includes('structure'))
  }, [phone, isFree, mode, readOnlyNow, shell.guide, surface, annotatePick, laid])

  // ---- layout commits: one gesture, one commit (§8.2)
  const commitLayout = useCallback((changes: LayoutChange[]) => {
    if (!policy.layout) {
      const [move] = changes
      if (changes.length !== 1 || move.parentId || !canMoveNote(move.id)) return
      const placement = store.outline.get(move.id)?.placement
      if (placement?.x === undefined || move.placement.x === undefined) return
      changes = [{ id: move.id, placement: { ...placement, x: move.placement.x, y: move.placement.y } }]
    }
    if (changes.some((c) => c.parentId && c.parentId !== surfaceId && store.outline.get(c.id)?.placement?.viewport)) {
      store.notify('info', aiwsT('aiworkspace.float.detach'))
      return
    }
    changes = changes.map((c) => {
      const viewport = store.outline.get(c.id)?.placement?.viewport
      return viewport ? { ...c, placement: { ...c.placement, viewport } } : c
    })
    // a Block moved into another parent goes on top of its new siblings
    const lastKey = new Map<string, string | undefined>()
    const ops: Operation[] = changes.map((change) => {
      const expect = change.placement.viewport ? { expect: { rev: store.outline.get(change.id)?.struct_rev } } : {}
      if (!change.parentId) {
        store.noteLayoutIntent(change.id, change.placement)
        return { op: 'tree.place', ...expect, entity_id: change.id, placement: change.placement }
      }
      const parent = change.parentId
      const key = store.core.order_key_between(lastKey.has(parent) ? lastKey.get(parent) : store.outline.childrenOf(parent).at(-1)?.order_key ?? undefined, undefined)
      lastKey.set(parent, key)
      store.noteLayoutIntent(change.id, change.placement, key, parent)
      return { op: 'tree.move', ...expect, entity_id: change.id, new_parent_id: parent, order_key: key, placement: change.placement }
    })
    // a group's backing (its frame or shape) keeps covering it (draw.io 导入 TODO §2.2)
    for (const change of changes) {
      const l = laid.get(change.id)
      const size = fixed(change.placement)
      if (!l?.backingId || !size || (Math.abs(l.rect.w - size.w) < 0.5 && Math.abs(l.rect.h - size.h) < 0.5)) continue
      const placement = { x: 0, y: 0, w: size.w, h: size.h }
      ops.push({ op: 'tree.place', entity_id: l.backingId, placement })
      store.outline.patchLocal(l.backingId, { placement })
    }
    // optimistic: the frames already moved; the stream confirms (or another client's later move overrides, D1)
    for (const change of changes) store.outline.patchLocal(change.id, { placement: change.placement, ...(change.parentId ? { parent_id: change.parentId } : {}) })
    const moved = changes.filter((c) => c.parentId).length
    const label = moved > 0 ? (moved === 1 ? aiwsT(changes[0].parentId === surfaceId ? 'aiworkspace.canvas.layout.moveIntoCanvas' : 'aiworkspace.canvas.layout.moveIntoGroup') : aiwsT('aiworkspace.canvas.layout.moveRegrouped', { count: changes.length, moved }))
      : changes.length === 1 ? aiwsT('aiworkspace.canvas.moveNamedLabel', { name: laid.get(changes[0].id)?.entity.title ?? changes[0].id }) : aiwsT('aiworkspace.canvas.layout.moveBlocks', { count: changes.length })
    void store.submit({ editId: `layout:${surfaceId}:${randomId().slice(0, 8)}`, label, operations: ops })
  }, [store, laid, policy.layout, surfaceId, canMoveNote])

  /** Nodes re-hung inside their control (脑图方案 §7.2): laid out again where they now hang, one commit. */
  const moveNodes = useCallback((moves: NodeMove[]) => {
    if (!policy.layout || moves.length === 0) return
    const ops: Operation[] = []
    // several nodes dropped together keep their order, one after the other
    const last = new Map<string, string | undefined>()
    const moving = new Set(moves.map((m) => m.id))
    for (const move of moves) {
      const siblings = store.outline.childrenOf(move.parentId).filter((c) => !moves.some((m) => m.id === c.entity_id))
      const i = move.beforeId ? siblings.findIndex((c) => c.entity_id === move.beforeId) : siblings.length
      const low = last.has(move.parentId) ? last.get(move.parentId) : siblings[i - 1]?.order_key ?? undefined
      const key = store.core.order_key_between(low, siblings[i]?.order_key ?? undefined)
      last.set(move.parentId, key)
      const entity = store.outline.get(move.id)
      const stored = entity?.placement
      // into a composite (扩展控件 P1): the slot of the Block it lands beside, else the first that takes it; a fixed
      // composite keeps it where it is, laid out nowhere
      let slot: string | null | undefined
      if (isComposite(store.outline.get(move.parentId))) {
        slot = entity ? slotForDrop(store, move.parentId, entity, siblings[i - 1]?.entity_id ?? siblings[i]?.entity_id ?? null, moving) : null
        if (!slot) { store.notify('info', t('aiworkspace.ext.composite.slotRefuses')); return }
      } else if (entity?.slot && isComposite(store.outline.get(entity.parent_id ?? ''))) slot = null
      const fixed = isComposite(store.outline.get(move.parentId)) && isFixedComposite(store, move.parentId)
      const placement = fixed && entity?.parent_id === move.parentId && stored ? stored : fixed ? { x: 12, y: 12, w: stored?.w ?? 160, h: stored?.h ?? 90 } : { x: 'auto' as const, y: 'auto' as const, w: stored?.w ?? 'auto', h: stored?.h ?? 'auto' }
      store.noteLayoutIntent(move.id, placement, key, move.parentId)
      store.outline.patchLocal(move.id, { parent_id: move.parentId, order_key: key, placement, ...(slot !== undefined ? { slot } : {}) })
      ops.push({ op: 'tree.move', entity_id: move.id, new_parent_id: move.parentId, order_key: key, placement, ...(slot !== undefined ? { slot } : {}) })
    }
    void store.submit({ editId: `layout:${surfaceId}:${randomId().slice(0, 8)}`, label: t('aiworkspace.mindmap.moveNodes', { count: moves.length }), operations: ops })
  }, [store, policy.layout, surfaceId, t])

  const [nearHost, setNearHost] = useState<HTMLDivElement | null>(null)
  const [pinForm, setPinForm] = useState<string | null>(null)
  const located = useRef<number>(undefined)
  const locateFloating = floating.locate
  useLayoutEffect(() => {
    if (!focus?.blockId || focus.surfaceId !== surfaceId || focus.nonce === located.current) return
    if (focusId) {
      located.current = focus.nonce
      locateFloating(focusId)
    } else if (laid.has(focus.blockId)) {
      located.current = focus.nonce
      if (floating.fullscreen) exitFullscreen(store, surfaceId)
    }
  }, [focusId, focus, locateFloating, surfaceId, laid, store, floating.fullscreen])
  /** A Block this user may move, resize and remove: anything on a canvas it may restructure, and — with `comment`
   * alone (a public link) — the notes it wrote, whose envelopes carry `structure` (公开链接便签). */
  const canLayoutBlock = useCallback((id: string) => canLayout || (policy.layout && !readOnlyNow && Boolean(store.outline.get(id)?.capabilities.includes('structure'))),
    [canLayout, policy.layout, readOnlyNow, store])
  const insertReason = !policy.insert ? t(mode === 'view' ? 'aiworkspace.canvas.reason.viewModeInsert' : 'aiworkspace.canvas.reason.presentationInsert')
    : !surface.capabilities.includes('structure') ? t('aiworkspace.canvas.reason.noInsertPermission')
      : readOnlyReason
  /** A note is an annotation: `comment` is enough (a public link's guest), and it can be added wherever annotating is —
   * view mode and phones too, from the annotate menu and the canvas menu (a long press on a phone). */
  const noteReason = !policy.annotate ? insertReason
    : !surface.capabilities.includes('structure') && !surface.capabilities.includes('comment') ? t('aiworkspace.canvas.reason.noNotePermission')
      : readOnlyReason
  // writing needs a free canvas this user may insert on, now (手写笔 TODO D3): otherwise the pen is put down. A phone's
  // canvas stays in view mode while it writes (UI 框架 PRD §6.3, Q16): there writing asks for the right, not the mode
  const phoneInkReason = !surface.capabilities.includes('structure') ? t('aiworkspace.canvas.reason.noInsertPermission') : readOnlyReason
  const inkAllowed = isFree && (phone ? phoneInkReason === null : insertReason === null)
  // a phone that has seen no pen writes with a finger (Q17)
  const penSeen = usePenSeen()
  if (inkTool && !inkAllowed) setTool('select')
  /** Pick a pointer tool; the pen and the eraser start with nothing selected or edited (the canvas is for writing). */
  const chooseTool = (next: PointerTool) => {
    setTool(next)
    setPlacing(null)
    if (next === 'pen' || next === 'eraser') {
      setSelectionState(new Set()); setEditing(null); setAnnotatePick(false)
      // the tool button keeps no focus: the canvas's keys (P, E, Esc) work at once
      if (document.activeElement instanceof HTMLElement && document.activeElement.closest('.aiws-panel')) document.activeElement.blur()
    }
  }
  /** What the creation tools (edit mode only) offer for notes. */
  const toolNoteReason = policy.insert ? noteReason : insertReason
  const insertReasonOf = (type: string) => (type === 'note' ? noteReason : insertReason)

  /** World point at the centre of the unobstructed visible area (top-left of a Block of `size` centred there). */
  const centreSpot = (size: { w: number; h: number }) => {
    const c = camera.center
    const w = camera.toWorld(c.x, c.y)
    const spot = { x: Math.round(w.x - size.w / 2), y: Math.round(w.y - size.h / 2) }
    while ([...laid.values()].some((l) => !l.isGroup && Math.abs(l.rect.x - spot.x) < 4 && Math.abs(l.rect.y - spot.y) < 4)) { spot.x += 24; spot.y += 24 }
    return spot
  }

  // ---- insertion (§4.2, §8.1; UI improvement §7.2): no title prompt; text and notes open their editor at once
  const insert = useCallback(async (request: InsertRequest, world: { x: number; y: number } | null, parentId?: string,
    /** Operations committed together with the insertion, given the new Block and its world rect (e.g. a line's end). */
    also?: (cellId: string, rect: { x: number; y: number; w: number; h: number }) => Promise<Operation[]>,
    /** A flow page: right after this sibling (null: first); appended when absent. */
    afterId?: string | null) => {
    const definition = request.entry.definition
    if (!definition.create || (request.handover && phone ? phoneInkReason : insertReasonOf(definition.type))) return false
    // a standard table (the catalog's table variants) asks whenever the workspace has one of its schema: show it in a new
    // table view, or create a new one (a control's data is settled by its on_bind below)
    const standard = definition.type === 'table' && request.sourceId === undefined ? standardTableOf(request.entry.config) : null
    if (standard && findData(store, { schema_id: standard.schemaId }).length > 0) {
      const picked = await bindDialogs(store).pickOne({ title: request.title || request.entry.title, note: aiwsT('aiworkspace.datactl.source.standardNote'), query: { schema_id: standard.schemaId }, allow_new: true })
      if (picked === null) return false
      if (typeof picked === 'string') request = { ...request, sourceId: picked }
    }
    // a flow page shows no connectors (连接线实现方案 §8.3)
    if (definition.type === 'connector' && !isFree) { store.notify('info', aiwsT('aiworkspace.canvas.flowNoConnectors')); return false }
    // under a node of a control: laid out by it, no lines inside (脑图方案 §7.2)
    const intoNode = parentId !== undefined && Boolean(laid.get(parentId)?.node)
    if (intoNode && definition.type === 'connector') { store.notify('info', aiwsT('aiworkspace.mindmap.noLinesInside')); return false }
    let config = request.entry.config || request.config ? { ...(request.entry.config ?? {}), ...(request.config ?? {}) } : undefined
    let size = entrySize(request.entry)
    if (request.file) {
      // a large file takes a while to read and upload: say so until it is placed
      const notice = request.file.size > 4 * 1024 * 1024 ? store.notify('info', aiwsT('aiworkspace.canvas.mediaPreparing', { name: request.file.name })) : null
      try {
        if (definition.type === 'asset') {
          // with its poster and facts, at its own proportions unless the entry fixed a size (多媒体对象 §3)
          const { facts, payload } = await stageMediaFile(store, request.file, request.facts)
          config = { ...(config ?? {}), file: payload as Record<string, Json> }
          if (!request.entry.size) size = mediaBlockSize(facts)
        } else {
          const uploaded = await store.session.uploadAsset(request.file, request.file.name)
          config = { ...(config ?? {}), file: { object_id: uploaded.object_id, file_name: request.file.name } }
        }
      } catch (error) {
        store.notify('error', aiwsT('aiworkspace.canvas.uploadFailed', { name: request.file.name, reason: describeError(error) }))
        return false
      } finally {
        if (notice !== null) store.dismissNotice(notice)
      }
    }
    const contentFolderId = surface.content_folder_id ?? ''
    const spot = world ?? centreSpot(size)
    // placed inside a lane or another group, it joins it (draw.io 导入 TODO §2.2)
    const parent = parentId ?? (isFree && world ? groupAt(laid, { x: spot.x + size.w / 2, y: spot.y + size.h / 2 }, surfaceId) : surfaceId)
    const placement: Placement = isFree ? relativeTo(laid, parent, { ...spot, ...size }) : { x: 0, y: 0, ...size }
    const cellId = randomId('c')
    const dataId = randomId('d')
    const orderKey = siblingKey(store, parent, afterId)
    const dataOrderKey = store.core.order_key_between(store.outline.childrenOf(contentFolderId).at(-1)?.order_key ?? undefined, undefined)
    let operations: Operation[]
    try {
      operations = definition.create({ store, surfaceId, contentFolderId, cellId, dataId, parentId: parent, orderKey, dataOrderKey, placement, title: request.title, existingSourceId: request.sourceId, config })
    } catch (error) {
      store.notify('error', aiwsT('aiworkspace.canvas.insertFailed', { name: request.entry.title, reason: describeError(error) }))
      return false
    }
    if (!isFree) for (const op of operations) if (op.op === 'entity.create' && op.entity_id === cellId) delete (op as Record<string, unknown>).placement
    // a control instance's named data bindings (扩展控件 P0): the Cell's `bindings`, each a reference
    if (request.bindings) {
      for (const op of operations) {
        if (op.op !== 'entity.create' || op.entity_id !== cellId) continue
        const payload = (op.payload ?? {}) as Record<string, Json>
        payload.bindings = Object.fromEntries(Object.entries(request.bindings).map(([name, id]) => [name, { entity_id: id }])) as Json
        op.payload = payload
      }
    }
    // the control places the new Block; a nested control sizes itself, any other Block keeps the entry's size
    if (intoNode) {
      for (const op of operations) {
        if (op.op !== 'entity.create' || op.parent_id !== parent) continue
        const kind = (op.payload as { kind?: string } | undefined)?.kind
        op.placement = op.type_id === 'buckyos.container' && isControlKind(kind) && !isDataControl(kind) ? { ...ALL_AUTO } : { x: 'auto', y: 'auto', w: size.w, h: size.h }
      }
    }
    if (also) {
      try { operations = [...operations, ...await also(cellId, { ...spot, ...size })] } catch (error) { store.notify('error', aiwsT('aiworkspace.canvas.insertFailed', { name: request.entry.title, reason: describeError(error) })); return false }
    }
    // the controls it places settle their data (on_bind from parent to child, on_init_control back up): one Commit
    const bound = await bindPlacement(store, operations, { folderId: contentFolderId, dialogs: bindDialogs(store) })
    if (!bound.ok) {
      if (bound.message) store.notify('error', aiwsT('aiworkspace.canvas.insertFailed', { name: request.entry.title, reason: bound.message }))
      return false
    }
    operations = bound.operations
    const outcome = await store.submit({ editId: `insert:${cellId}`, label: aiwsT('aiworkspace.canvas.insertNamed', { name: request.entry.title }), operations })
    if (outcome.status !== 'accepted' && outcome.status !== 'saved_locally') return false
    // what a placed control runs once it is there (its on_init_control's `then`)
    for (const step of bound.then) {
      const placed = store.outline.get(step.node)
      const def = placed?.def_id ? store.outline.get(placed.def_id) : undefined
      const action = declaredActions(def?.def_actions).find((a) => a.id === step.action)
      if (!placed || !action) continue
      const host: ActionHost = { instanceId: step.node, mode, title: placed.title ?? def?.title ?? step.node, defaults: (def?.config_defaults ?? {}) as Record<string, Json>, openEntity: ui.openEntity }
      void runAction(store, host, action).catch((error: unknown) => store.notify('error', aiwsT('aiworkspace.canvas.extensionActionFailed', { reason: describeError(error) })))
    }
    if (isFree) setSelectionState(new Set([cellId]))
    if (request.entry.catalog.editAfterInsert && !request.sourceId && policy.editContent) {
      requestIntent(store, cellId, 'end')
      setEditing(cellId)
      if (definition.type === 'richtext' && isFree && !config?.doc && !request.sourceId) noteMadeDocument(store, { cellId, sourceId: dataId, commitId: outcome.status === 'accepted' ? outcome.commit_id : null })
    }
    return true
    // eslint-disable-next-line react-hooks/exhaustive-deps -- centreSpot reads the camera at call time
  }, [store, surface.content_folder_id, surfaceId, laid, isFree, insertReason, noteReason, phone, phoneInkReason, policy.editContent, setEditing, mode, ui.openEntity])

  const [noteDraft, setNoteDraft] = useState<NoteDraft | null>(null)
  const [widths] = useState(() => new Map<string, number>())
  const [locate, locateCell] = useState<{ cell: string }>()
  const [thread, setThread] = useState<{ cell: string; wall: string; source: string }>()
  const currentCell = thread && ui.byId.get(thread.cell)
  const currentSource = thread && ui.byId.get(thread.source)
  const { showAnnotations, annotationFilter } = ui
  if (thread && annotationFilter !== thread.source) setThread(undefined)
  useEffect(() => {
    if (!thread || annotationFilter !== thread.source) return
    if (!currentCell || currentCell.deleted || currentCell.parent_id !== thread.wall || currentCell.source_id !== thread.source ||
      !currentSource || currentSource.deleted || !currentSource.capabilities.includes('read') || !currentCell.capabilities.includes('read')) {
      showAnnotations(null)
    }
  }, [currentCell, currentSource, thread, annotationFilter, showAnnotations])
  const wallWidth = (wall?: string) => wall && widths.get(wall) || (phone ? 390 : WALL_SIZE.w)
  const onWall = !!noteDraft?.wallComposer
  const [existing, setExisting] = useState<{ parent: string; after?: string | null; world?: { x: number; y: number } | null }>()
  if (((noteDraft && !onWall) || existing) && (shell.side !== 'annotations' || ui.annotationFilter)) {
    setNoteDraft(null)
    setExisting(undefined)
  }
  const noteEntry = registryEntries().find((entry) => entry.definition.type === 'note' && entry.catalog.standard)
  type Quick = { zones?: { quick?: { relation?: string; items?: QuickItem[]; selection?: SelectionSpec } } }
  const quickOf = (v: Json | undefined) => (v as Quick)?.zones?.quick
  const configuredQuick = quickOf(surfaceLook.config.toolbar) ?? quickOf(settings.value.toolbar)
  const quick = hasWall && configuredQuick ? { ...configuredQuick, items: configuredQuick.items?.filter(item =>
    item.action !== 'note' || (item.target && item.target.entity_id !== surfaceId)) } : configuredQuick
  const floatingWall = floating.fullscreen && store.outline.get(floating.fullscreen)?.kind === STICKY_NOTE_WALL
  const quickNote = quick?.items?.find((item) => item.action === 'note')
  const openDraft = (draft: NonNullable<typeof noteDraft>) => {
    const wallComposer = !!draft.start && (!!draft.start.wall ||
      store.outline.descendants(draft.start.surface ?? surfaceId).some(e => e.kind === STICKY_NOTE_WALL))
    setExisting(undefined)
    setNoteDraft({ ...draft, wallComposer })
    ui.showAnnotations(null)
    setAnnotatePick(false)
    setSide(wallComposer ? null : 'annotations')
  }
  const pickExisting = (parent: string, after?: string | null, world?: { x: number; y: number } | null) => {
    setNoteDraft(null)
    setExisting({ parent, after, world })
    ui.showAnnotations(null)
    setSide('annotations')
  }
  const addNote = (world: { x: number; y: number } | null, parentId?: string) => {
    if (!noteEntry || noteReason) { store.notify('info', noteReason ?? t('aiworkspace.canvas.noNoteEntry')); return }
    setAttach(null)
    setAnnotatePick(false)
    if (policy.editContent && isFree) { void insert({ entry: noteEntry }, world, parentId); return }
    const selected = selection.size === 1 ? store.outline.get([...selection][0]) : undefined
    openDraft({ world, parent: parentId ?? (!isFree ? selected?.parent_id ?? undefined : undefined), after: selected?.entity_id })
  }
  const saveNoteDraft = async (post: NotePost) => {
    if (!noteEntry || !noteDraft) return false
    const { start } = noteDraft
    const destination = await noteDestination(store, surface, noteDraft)
    const { surface: dest, folder, parent, wallId } = destination
    const free = !wallId && dest.layout?.mode === 'free'
    const size = post.poll ? { w: 290, h: 246 } : noteEntry.definition.defaultSize
    const spot = { ...(noteDraft.world ?? (dest.entity_id === surfaceId ? centreSpot(size) : { x: 80, y: 80 })) }
    if (free && start) {
      const placed = store.outline.childrenOf(parent).filter((x) => x.view_type === 'note')
      for (let i = 0; i < placed.length && placed.some((b) => Math.abs(Number(b.placement?.x) - spot.x) < 20 && Math.abs(Number(b.placement?.y) - spot.y) < 20); i++) { spot.x += 24; spot.y += 24 }
    }
    const id = randomId('n')
    const operations = noteContent(store, folder, id, post, shell.identity.guest ? readGuestName() : '')
    operations.push(...await mirrorNote(store, dest.entity_id, id, start, post))
    const blockId = await placeDiscussion(store, destination, noteDraft, id, operations, wallWidth(wallId), free ? { ...spot, ...size } : undefined)
    if (!blockId) return false
    setNoteDraft(null)
    if (free && dest.entity_id === surfaceId) setSelectionState(new Set([blockId]))
    if (start || phone) setSide(null)
    if (wallId && dest.entity_id === surfaceId) locateCell({ cell: blockId })
    else if (start) ui.showAnnotations(id)
    return true
  }
  const putOnWall = async (source: string, wall: string, operations: Operation[] = []) => {
    const draft = { start: { wall } }
    try {
      const dest = await noteDestination(store, surface, draft)
      const cell = await placeDiscussion(store, dest, draft, source, operations, wallWidth(wall))
      if (!cell) return false
      ui.showAnnotations(null)
      setExisting(undefined)
      setSide(null)
      locateCell({ cell })
      return true
    } catch (error) { store.notify('error', describeError(error)); return false }
  }
  const placeNote: PlaceNote = async (note, detach) => {
    if (!noteEntry) return false
    const already = store.outline.descendants(surfaceId).some((b) => b.source_id === note.entityId)
    const unstick = moveNote(note)
    if (already && detach) {
      const result = await store.submit({ editId: 'detach:' + note.entityId, label: t('aiworkspace.blocks.note.detach'), operations: [unstick] })
      return result.status === 'accepted' || result.status === 'saved_locally'
    }
    if (defaultWallId) return putOnWall(note.entityId, defaultWallId, detach ? [unstick] : [])
    return insert({ entry: noteEntry, sourceId: note.entityId }, null, surfaceId, detach ? async () => [unstick] : undefined)
  }

  /** The toolbar's pick: a one-shot placement on a free Surface, an append on a flow page. */
  const pick = (request: InsertRequest) => {
    const reason = insertReasonOf(request.entry.definition.type)
    if (reason) { store.notify('info', reason); return }
    // a line is drawn, not placed (标准对象的交互改进 §6.1)
    if (request.entry.definition.type === 'connector' && isFree) { setPlacing(null); setTool('connector'); return }
    if (isFree) { setPlacing(request); setTool('select') } else void insert(request, null)
  }
  const pickEntry = (entry: CatalogEntry) => {
    // the connector entry is a tool: press and drag on the canvas draws a line (标准对象的交互改进 §6.1)
    if (entry.definition.type === 'connector') {
      if (insertReason) { store.notify('info', insertReason); return }
      if (!isFree) { store.notify('info', t('aiworkspace.canvas.flowNoConnectors')); return }
      setPlacing(null)
      setTool((current) => (current === 'connector' ? 'select' : 'connector'))
      return
    }
    pick({ entry })
  }
  const openCatalog = (tab: CatalogTab, key?: string, world: { x: number; y: number } | null = null, parentId?: string, afterId?: string | null) => setCatalog({ tab, key, world, parentId, afterId })
  // "insert an instance" from the Workspace controls dialog (扩展控件 P0)
  useEffect(() => onInsertDefinition(store, (defEntityId) => setCatalog({ tab: 'extension', key: `def:${defEntityId}`, world: null })), [store])

  // ---- a flow page inserts where the user is (流式页交互改进 §2.3): after a Block, a file asked for first when needed
  const insertGroup = (parent: string, afterId?: string | null) => {
    const groupId = randomId('g')
    void store.submit({ editId: `insert:${groupId}`, label: t('aiworkspace.canvas.insertGroup'), operations: [{ op: 'entity.create', entity_id: groupId, type_id: 'buckyos.container', parent_id: parent, order_key: siblingKey(store, parent, afterId), payload: { kind: 'group', layout: { mode: 'flow' }, title: t('aiworkspace.canvas.group') } }] })
  }
  const insertFlow = (entry: CatalogEntry, parent: string, afterId: string | null) => {
    const reason = insertReasonOf(entry.definition.type)
    if (reason) { store.notify('info', reason); return }
    if (entry.definition.type === 'note') { openDraft({ parent, after: afterId }); return }
    if (entry.catalog.needs === 'file') void pickFile.file().then((file) => { if (file) void insert({ entry, file }, null, parent, undefined, afterId) })
    else if (entry.catalog.needs !== 'none') openCatalog(entry.group === 'extension' ? 'extension' : 'all', entry.key, null, parent, afterId)
    else void insert({ entry }, null, parent, undefined, afterId)
  }

  // ---- actions on the selection
  const selectedEntities = [...selection].map((id) => store.outline.get(id)).filter((e): e is EntityEnvelope => Boolean(e))
  const single = selectedEntities.length === 1 ? selectedEntities[0] : null
  /** What the selection's tools, inspector and editing act on: a group with a backing (a swimlane, a container) is
   * edited through its frame or shape (draw.io 导入 TODO §2.2). */
  const backingId = single?.kind === 'group' ? laid.get(single.entity_id)?.backingId : undefined
  const subject = (backingId ? store.outline.get(backingId) : undefined) ?? single
  /** The selected Blocks this user may move and remove (all of them with `structure` on the canvas). */
  const layoutable = topLevel(laid, selection).filter(canLayoutBlock)
  /** The types that take typing say so themselves (`traits.typeToEdit`, UI 框架 PRD §10.1). */
  const typable = subject && !editing && policy.editContent && blockRegistry.get(subject.view_type ?? '')?.traits?.typeToEdit && !laid.get(subject.entity_id)?.locked ? subject.entity_id : null
  const typeInto = (id: string, text: string) => {
    requestIntent(store, id, `type:${typedFor(store, id) ?? ''}${text}`)
    if (editing !== id) setEditing(id)
  }
  const selectedBlock = useBlockContext({
    cellId: subject?.type_id === 'buckyos.cell' ? subject.entity_id : single?.entity_id ?? null, mode, view: 'canvas', selected: true,
    editorActive: Boolean(subject && editing === subject.entity_id), zoom: isFloating(subject) ? 1 : camera.zoom,
    onActivate: () => { if (subject) setEditing(subject.entity_id) }, onDeactivate: () => setEditing(null),
  })
  // a selected wish's actions follow its freshness and its runs (its macro arrives, a run starts or ends): its toolbar,
  // menu and context window are drawn again when either moves
  const wishSelected = subject?.view_type === 'wish'
  const watchWish = useCallback((listener: () => void) => {
    if (!wishSelected) return () => {}
    const fresh = store.freshness.subscribe(listener)
    const runs = store.wish.subscribe(listener)
    return () => { fresh(); runs() }
  }, [store, wishSelected])
  useSyncExternalStore(watchWish, () => (wishSelected ? `${store.freshness.snapshot()}:${store.wish.snapshot()}` : ''))
  /** A Block-control's command context (脑图方案 §7.1) for the selected node `nodeId` or the control itself. */
  const controlCtx = (containerId: string, nodeId: string | null): ControlCommandContext => ({
    store, laid, nodeId, containerId, surface, canEdit: policy.insert && insertReason === null,
    select: (ids) => setSelectionState(new Set(ids)),
    edit: (id) => { if (policy.editContent) { requestIntent(store, id, 'end'); setEditing(id) } },
  })
  /** The control the selection belongs to: a node selected in it, or the control itself. */
  const controlOfSelection = (): { containerId: string; nodeId: string | null } | null => {
    const l = single ? laid.get(single.entity_id) : undefined
    if (!l || selection.size !== 1) return null
    if (l.node) return { containerId: l.node.control, nodeId: l.entity.entity_id }
    if (l.control) return { containerId: l.entity.entity_id, nodeId: null }
    return null
  }
  const selectionControl = controlOfSelection()
  /** Nodes of a control in the selection: they stay in their control (no grouping, no other canvas, no stacking). */
  const nodesSelected = [...selection].some((id) => laid.get(id)?.node)
  // a node's editor or toolbar asks for a child or a sibling (it saves first); the canvas adds, selects and edits it
  const commandRef = useRef<(command: ControlCommand) => void>(() => undefined)
  useLayoutEffect(() => {
    commandRef.current = (command) => {
      if (command.kind === 'select') { setSelectionState(new Set(command.ids)); if (command.edit) setEditing(command.edit); return }
      if (command.kind === 'run') { command.run(controlCtx(command.containerId, null)); return }
      if (command.kind === 'insert') {
        if (insertReason) { store.notify('info', insertReason); return }
        if (laid.get(command.nodeId)?.node) openCatalog('all', undefined, null, command.nodeId)
        return
      }
      const l = laid.get(command.nodeId)
      const containerId = l?.node?.control
      if (!containerId) return
      addNode(controlCtx(containerId, command.nodeId), command.kind === 'add-child' || !l?.node?.parent ? 'child' : 'sibling', command.nodeId)
    }
  })
  useEffect(() => controlCommandsOf(store).subscribe(() => { for (const command of controlCommandsOf(store).take()) commandRef.current(command) }), [store])
  /** Ctrl+D: the selected node's subtree copied right after it (D05: own data cloned on the same canvas). */
  const duplicateNode = async (nodeId: string) => {
    const l = laid.get(nodeId)
    if (!l?.node || insertReason) return
    const clip = await makeClip(store, surfaceId, laid, new Set([nodeId]), 'copy')
    if (!clip) return
    const c = camera.center
    const { operations, newIds, refused } = pasteOperations(store, clip, { surfaceId, isFree, at: null, center: camera.toWorld(c.x, c.y), into: { parentId: l.parentId, after: nodeId } })
    if (refused) { store.notify('info', refused); return }
    const outcome = await store.submit({ editId: `duplicate:${randomId().slice(0, 8)}`, label: t('aiworkspace.mindmap.duplicate'), operations })
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') setSelectionState(new Set(newIds))
  }
  /** Locked objects stay where they are (§7.2): skipped by delete, moves and grouping, with a note. */
  const unlocked = (ids: string[], what: 'delete' | 'group' | 'move') => {
    const kept = ids.filter((id) => !(laid.get(id)?.locked ?? store.outline.get(id)?.locked))
    const note = { delete: 'aiworkspace.canvas.locked.notDeleted', group: 'aiworkspace.canvas.locked.notGrouped', move: 'aiworkspace.canvas.locked.notMoved' }[what]
    if (kept.length < ids.length) store.notify('info', t(note, { count: ids.length - kept.length }))
    return kept
  }
  const deleteSelection = async () => {
    await copySettled(store)
    const ops: Operation[] = []
    const doomed = new Set<string>()
    const targets = unlocked(topLevel(laid, selection).filter(canLayoutBlock), 'delete')
    if (targets.length === 0) return
    for (const id of targets) {
      if (store.outline.get(id)?.capabilities.includes('delete')) for (const e of [id, ...store.outline.descendants(id).map((d) => d.entity_id)]) doomed.add(e)
    }
    const lastNotes = new Set([...doomed].flatMap((id) => {
      const e = store.outline.get(id)
      return e?.view_type === 'note' && e.source_id ? [e.source_id] : []
    }))
    for (const id of lastNotes) {
      if (ui.entities.some((e) => !doomed.has(e.entity_id) && e.source_id === id)) continue
      const target = store.outline.get(id)?.target_id
      if (target && store.outline.get(target)?.type_id === 'buckyos.cell') continue
      const count = atTarget(ui.annotations, id).filter(r => r.payload.body?.trim()).length
      const wall = [...doomed].some(key => {
        const cell = store.outline.get(key)
        return cell?.source_id === id && store.outline.get(cell.parent_id ?? '')?.kind === STICKY_NOTE_WALL
      })
      if ((count || wall) && !window.confirm(t('aiworkspace.blocks.note.deleteThread', { count }))) return
    }
    // the lines of deleted Blocks stay where they are now, still bound (连接线实现方案 §6.2, R3)
    try { ops.push(...await freezeOps(store, laid, doomed)) } catch { /* the lines fall back to their stored spot */ }
    for (const id of targets) {
      const entity = store.outline.get(id)
      if (!entity || !entity.capabilities.includes('delete')) continue
      const descendants = store.outline.descendants(id)
      // a Block's own data (created with it on the canvas) goes with its last Block: the planner expands
      // that cascade itself (内核架构改进 D05); shared data of the data tree is never touched
      ops.push({ op: 'entity.delete', entity_id: id, ...(descendants.length ? { subtree: { delete: descendants.map((d) => d.entity_id) } } : {}), expect: { rev: entity.life_rev } })
    }
    if (ops.length === 0) return
    if (!ops.some((op) => op.op === 'entity.delete')) return
    const outcome = await store.submit({ editId: `delete:${randomId().slice(0, 8)}`, label: t('aiworkspace.canvas.delete.label', { count: ops.filter((o) => o.op === 'entity.delete').length }), operations: ops })
    if (outcome.status === 'rejected' && outcome.code === 'REFERENCE_BROKEN') {
      const data = outcome.errors?.[0]?.data as { referrers?: { entity_id: string }[]; hidden_referrers?: boolean } | undefined
      store.notify('error', t(data?.hidden_referrers ? 'aiworkspace.canvas.delete.referencedHidden' : 'aiworkspace.canvas.delete.referenced', { list: list((data?.referrers ?? []).map((r) => store.outline.get(r.entity_id)?.title ?? r.entity_id)) }))
    } else if (outcome.status === 'rejected') {
      store.notify('error', t('aiworkspace.canvas.delete.failed', { reason: outcome.detail ? t('aiworkspace.canvas.codeWithDetail', { code: outcome.code, detail: outcome.detail }) : outcome.code }))
    } else if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
      // only what was deleted leaves the selection (something picked meanwhile stays picked)
      setSelectionState((current) => { const next = new Set([...current].filter((id) => !doomed.has(id))); return next.size === current.size ? current : next })
    }
  }
  /** Lock or unlock the selection: the shared `locked` key of each Block or group (written with `update`). */
  const setLocked = async (ids: string[], locked: boolean) => {
    const ops: Operation[] = []
    for (const id of ids) {
      const entity = store.outline.get(id)
      if (!entity || !entity.capabilities.includes('update') || Boolean(entity.locked) === locked) continue
      const read = await store.session.read<{ key_revs: Record<string, number> }>(id)
      const expect = { rev: read.content.key_revs.locked ?? 0 }
      ops.push(locked ? { op: 'entity.set_keys', entity_id: id, keys: [{ key: 'locked', value: true, expect }] } : { op: 'entity.unset_keys', entity_id: id, keys: [{ key: 'locked', expect }] })
    }
    if (ops.length) void store.submit({ editId: `lock:${randomId().slice(0, 8)}`, label: t(locked ? 'aiworkspace.canvas.lock.label' : 'aiworkspace.canvas.lock.unlockLabel', { count: ops.length }), operations: ops })
  }
  const reorder = (direction: 'front' | 'back') => {
    const ops: Operation[] = []
    // a node's order is its place in the tree, not a stacking order
    for (const id of topLevel(laid, selection).filter(canLayoutBlock).filter((id) => !laid.get(id)?.node)) {
      const l = laid.get(id)
      const parent = l?.parentId ?? store.outline.get(id)?.parent_id
      if (!parent || (l?.locked ?? store.outline.get(id)?.locked)) continue
      const siblings = store.outline.childrenOf(parent)
      const key = direction === 'front' ? store.core.order_key_between(siblings.at(-1)?.order_key ?? undefined, undefined) : store.core.order_key_between(undefined, siblings[0]?.order_key ?? undefined)
      ops.push({ op: 'tree.place', entity_id: id, order_key: key })
    }
    if (ops.length) void store.submit({ editId: `order:${randomId().slice(0, 8)}`, label: t(direction === 'front' ? 'aiworkspace.canvas.order.front' : 'aiworkspace.canvas.order.back'), operations: ops })
  }
  const group = () => {
    if (selectedEntities.some((e) => e.placement?.viewport)) { store.notify('info', t('aiworkspace.float.detach')); return }
    if (nodesSelected) { store.notify('info', t('aiworkspace.mindmap.nodesStay')); return }
    const ids = unlocked(topLevel(laid, selection), 'group')
    if (ids.length < 2) return
    const bounds = boundsOf(laid, ids)
    if (!bounds) return
    const parentId = laid.get(ids[0])?.parentId ?? surfaceId
    const groupId = randomId('g')
    const rect = { x: bounds.x - 16, y: bounds.y - 40, w: bounds.w + 32, h: bounds.h + 56 }
    const ops: Operation[] = [{ op: 'entity.create', entity_id: groupId, type_id: 'buckyos.container', parent_id: parentId, order_key: store.core.order_key_between(store.outline.childrenOf(parentId).at(-1)?.order_key ?? undefined, undefined), placement: relativeTo(laid, parentId, rect), payload: { kind: 'group', layout: { mode: 'free' }, title: t('aiworkspace.canvas.group') } }]
    let key: string | undefined
    for (const id of ids) {
      const l = laid.get(id)!
      key = store.core.order_key_between(key, undefined)
      ops.push({ op: 'tree.move', entity_id: id, new_parent_id: groupId, order_key: key, placement: { x: Math.round(l.rect.x - rect.x), y: Math.round(l.rect.y - rect.y), w: l.rect.w, h: l.rect.h, ...(l.rotation ? { rotation: l.rotation } : {}) } })
    }
    void store.submit({ editId: `group:${groupId}`, label: t('aiworkspace.canvas.groupLabel', { count: ids.length }), operations: ops }).then((outcome) => { if (outcome.status === 'accepted' || outcome.status === 'saved_locally') setSelectionState(new Set([groupId])) })
  }
  const ungroup = () => {
    if (!single || single.kind !== 'group') return
    const l = laid.get(single.entity_id)
    if (!l) return
    const ops: Operation[] = []
    let key = store.outline.childrenOf(l.parentId).at(-1)?.order_key
    const moved: string[] = []
    for (const child of store.outline.childrenOf(single.entity_id)) {
      const cl = laid.get(child.entity_id)
      if (!cl) continue
      key = store.core.order_key_between(key, undefined)
      ops.push({ op: 'tree.move', entity_id: child.entity_id, new_parent_id: l.parentId, order_key: key, placement: placementOf(laid, cl, l.parentId) })
      moved.push(child.entity_id)
    }
    ops.push({ op: 'entity.delete', entity_id: single.entity_id, expect: { rev: single.life_rev } })
    void store.submit({ editId: `ungroup:${single.entity_id}`, label: t('aiworkspace.canvas.ungroup'), operations: ops }).then((outcome) => { if (outcome.status === 'accepted' || outcome.status === 'saved_locally') setSelectionState(new Set(moved)) })
  }
  const moveToSurface = (targetId: string) => {
    const target = store.outline.get(targetId)
    if (!target) return
    const ops: Operation[] = []
    let key = store.outline.childrenOf(targetId).at(-1)?.order_key
    const toFlow = target.layout?.mode !== 'free'
    const carried = (l: Laid) => [l.entity, ...store.outline.descendants(l.entity.entity_id)].some((e) => isConnector(e))
    const inked = (l: Laid) => [l.entity, ...store.outline.descendants(l.entity.entity_id)].some((e) => e.view_type === 'ink')
    for (const id of unlocked(topLevel(laid, selection), 'move')) {
      const root = store.outline.get(id)
      if (root?.placement?.viewport) {
        if (!floating.editable(root)) continue
        key = store.core.order_key_between(key, undefined)
        ops.push({ op: 'tree.move', entity_id: id, new_parent_id: targetId, order_key: key, placement: root.placement, expect: { rev: root.struct_rev } })
        continue
      }
      const l = laid.get(id)
      if (!l) continue
      if (l.node) { store.notify('info', t('aiworkspace.mindmap.nodesStay')); continue }
      if (toFlow && carried(l)) { store.notify('info', t('aiworkspace.canvas.flowConnectorsNotMoved')); continue }
      if (toFlow && inked(l)) { store.notify('info', t('aiworkspace.canvas.ink.flowNotMoved')); continue }
      key = store.core.order_key_between(key, undefined)
      const placement = movedPlacement(laid, l, 0, 0, '')
      store.noteLayoutIntent(id, placement, key, targetId)
      ops.push({ op: 'tree.move', entity_id: id, new_parent_id: targetId, order_key: key, placement })
    }
    if (ops.length) void store.submit({ editId: `move-surface:${randomId().slice(0, 8)}`, label: t('aiworkspace.canvas.moveToCanvasLabel', { name: target.title ?? target.name ?? '' }), operations: ops }).then((outcome) => { if (outcome.status === 'accepted' || outcome.status === 'saved_locally') setSelectionState(new Set()) })
    setPicker(null)
  }
  // ---- connectors (连接线实现方案 §7): drawing one is one commit; an edit of one is one commit
  const createConnector = (spec: NewConnector, release: { blank: boolean; screen: { x: number; y: number } }) => {
    setTool('select')
    if (insertReason) { store.notify('info', insertReason); return }
    const { op, id } = createConnectorOp(store, laid, surfaceId, spec)
    void store.submit({ editId: `insert:${id}`, label: t('aiworkspace.canvas.insertConnector'), operations: [op] }).then((outcome) => {
      if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
        setSelectionState(new Set([id]))
        if (release.blank && policy.insert) setNextObject({ connectorId: id, at: release.screen, from: spec.start.point, end: spec.end.point })
      } else if (outcome.status === 'rejected') store.notify('error', t('aiworkspace.canvas.connectorCreateFailed', { reason: outcome.detail ? t('aiworkspace.canvas.codeWithDetail', { code: outcome.code, detail: outcome.detail }) : outcome.code }))
    })
  }
  const changeConnector = (id: string, change: ConnectorChange) => {
    const l = laid.get(id)
    if (!l) return
    void connectorChangeOps(store, laid, l, change).then(async (write) => {
      if (!write) return
      if (write.placement) store.noteLayoutIntent(id, write.placement)
      // the line shows its new shape at once; a refused commit puts the old one back
      store.outline.patchLocal(id, write.patch)
      const outcome = await store.submit({ editId: `line:${id}:${randomId().slice(0, 6)}`, label: write.label, operations: write.operations })
      if (outcome.status === 'rejected' || outcome.status === 'conflict') store.outline.patchLocal(id, write.before)
    }, (error: unknown) => store.notify('error', t('aiworkspace.canvas.connectorChangeFailed', { reason: describeError(error) })))
  }
  /** The "next object" picked at the end of a line drawn to blank space: created there, the line's end bound to it. */
  const insertAtLineEnd = (entry: CatalogEntry) => {
    const next = nextObject
    setNextObject(null)
    if (!next) return
    const size = entrySize(entry)
    const dir = axisOf(next.end.x - next.from.x, next.end.y - next.from.y)
    const spot = dir.x > 0 ? { x: next.end.x, y: next.end.y - size.h / 2 } : dir.x < 0 ? { x: next.end.x - size.w, y: next.end.y - size.h / 2 }
      : dir.y > 0 ? { x: next.end.x - size.w / 2, y: next.end.y } : { x: next.end.x - size.w / 2, y: next.end.y - size.h }
    void insert({ entry }, { x: Math.round(spot.x), y: Math.round(spot.y) }, undefined, async (cellId, rect) => {
      const line = store.outline.get(next.connectorId)
      if (!line || line.deleted) return []
      const read = await store.session.read<KeyedContent<CellPayload>>(next.connectorId)
      const revs = read.content.key_revs ?? {}
      // the end takes the new object's anchor facing the start (the side it was placed on)
      const form = formOf(entry.definition)
      const target = { rect, rotation: 0, shape: form.shape, anchors: form.anchors }
      const anchor = facingAnchor(target, next.from)
      if (!anchor) return []
      const end = anchorWorld(target, anchor, next.from)
      const box = boxOf(next.from, end)
      const flipped = Boolean(box.flip.h) !== Boolean(read.content.payload.flip?.h) || Boolean(box.flip.v) !== Boolean(read.content.payload.flip?.v)
      const placement = relativeTo(laid, surfaceId, box.rect, 0, 0)
      store.noteLayoutIntent(next.connectorId, placement)
      return [
        { op: 'entity.set_keys', entity_id: next.connectorId, keys: [
          { key: 'end', value: { entity_id: cellId, anchor }, expect: { rev: revs.end ?? 0 } },
          ...(flipped ? [{ key: 'flip', value: { ...(box.flip.h ? { h: true } : {}), ...(box.flip.v ? { v: true } : {}) }, expect: { rev: revs.flip ?? 0 } }] : []),
        ] },
        { op: 'tree.place', entity_id: next.connectorId, placement },
      ]
    })
  }

  const annotateSelection = () => {
    if (!single || single.type_id !== 'buckyos.cell' || single.view_type === 'note') return
    ui.annotate?.({ target: { entity_id: single.entity_id }, label: single.title ?? single.name ?? single.entity_id })
  }

  // ---- draw.io import, dropped and pasted files (draw.io 导入 TODO §2.3, §2.4, §3)
  const [importBusy] = useState(() => new OneAtATime())
  const canCreateSurfaces = store.session.info().capabilities.includes('structure')
  // a phone does not insert into its canvas: a draw.io file becomes canvases of its own there (UI 框架 PRD §6.1)
  const importReason = (!isFree || phone) && !canCreateSurfaces ? t('aiworkspace.canvas.reason.noCreateCanvas') : phone ? readOnlyReason : insertReason
  const runImport = async (input: { name: string; bytes?: Uint8Array; text?: string }, at: { x: number; y: number } | null): Promise<boolean> => {
    if (importReason) { store.notify('info', importReason); return false }
    if (!importBusy.take()) { store.notify('info', t('aiworkspace.canvas.import.busy')); return false }
    const progress = store.notify('info', t('aiworkspace.canvas.import.progress', { name: input.name }))
    const c = camera.center
    try {
      // an import never lands on what is already there: it goes right of the canvas's objects instead
      const clear = (rect: { x: number; y: number; w: number; h: number }) => {
        const all = surfaceBounds(laid)
        const hit = [...laid.values()].some((l) => !l.isGroup && l.bounds.x < rect.x + rect.w && l.bounds.x + l.bounds.w > rect.x && l.bounds.y < rect.y + rect.h && l.bounds.y + l.bounds.h > rect.y)
        return hit && all ? { x: Math.round(all.x + all.w + 80), y: Math.round(all.y) } : { x: rect.x, y: rect.y }
      }
      const outcome = await importDrawio(store, input, { surfaceId, isFree: isFree && !phone, at, center: camera.toWorld(c.x, c.y), clear })
      if (outcome.surfaceId && outcome.surfaceId !== surfaceId) shell.selectSurface(outcome.surfaceId)
      else if (outcome.created.length) { setSelectionState(new Set(outcome.created)); if (outcome.bounds) camera.fit(outcome.bounds, 60) }
      const { report } = outcome
      if (outcome.error || report.notes.size > 0) importReportsOf(store).show(outcome)
      else store.notify('info', t('aiworkspace.canvas.import.done', { name: outcome.name, pages: t('aiworkspace.drawio.count.pages', { count: report.pages }), objects: t('aiworkspace.drawio.count.objects', { count: report.objects }), lines: t('aiworkspace.drawio.count.lines', { count: report.lines }) }))
      return !outcome.error
    } catch (error) {
      store.notify('error', t('aiworkspace.canvas.import.failed', { reason: describeError(error) }))
      return false
    } finally {
      importBusy.release()
      store.dismissNotice(progress)
    }
  }
  const importCommand: Command = { reason: importReason, run: () => void pickFile.file(DRAWIO_ACCEPT).then((file) => { if (file) void file.arrayBuffer().then((buffer) => runImport({ name: file.name, bytes: new Uint8Array(buffer) }, null)) }) }
  // ---- PDF import (PDF 导入方案 §5): pages on a new canvas, a path through them
  const pdfReason = !canCreateSurfaces ? t('aiworkspace.pdf.reason.noStructure') : store.session.status().kind !== 'live' ? t('aiworkspace.pdf.reason.offline') : null
  const finishPdfImport = (outcome: ImportOutcome) => {
    if (outcome.surfaceId) {
      // the new canvas opens showing all its pages (the window, and so the clear area, is this one's)
      if (outcome.bounds) { const v = camera.fitted(outcome.bounds, 60); store.userState.set(`viewport:${outcome.surfaceId}`, { x: Math.round(v.x), y: Math.round(v.y), zoom: Number(v.zoom.toFixed(3)) }) }
      shell.selectSurface(outcome.surfaceId)
    }
    const pathId = outcome.pathId ?? null
    if (outcome.error || outcome.report.notes.size > 0) importReportsOf(store).show(outcome)
    if (!outcome.error) store.notify('info', t('aiworkspace.pdf.done', { name: outcome.name, summary: outcome.summary ?? '' }), pathId ? { label: t('aiworkspace.pdf.startShow'), run: () => shell.startShow({ pathId }) } : undefined)
  }
  /** Open the PDF import for a file: `ask` first when it was dropped or pasted (insert as a file, or as pages). */
  const openPdfImport = async (file: File, bytes: Uint8Array | null, ask: boolean, at: { x: number; y: number } | null, work?: HandoverWork, after?: AfterFiles) => {
    if (pdfImportsOf(store).busy) { store.notify('info', t('aiworkspace.canvas.import.busy')); return }
    const request: PdfImportRequest = thenAfter({ source: { name: file.name, bytes: bytes ?? new Uint8Array(await file.arrayBuffer()) }, step: ask ? 'ask' : 'options', insertAsFile: () => { void placeFile(file, at, work, after) }, finish: finishPdfImport }, after)
    if (work) work.ask(pdfImportsOf(store), request)
    else pdfImportsOf(store).open(request)
  }
  const importPdfCommand: Command = { reason: pdfReason, run: () => void pickFile.file(PDF_ACCEPT).then((file) => { if (file) void openPdfImport(file, null, false, null) }) }
  // ---- Office documents (Office 导入 TODO §6): a docx as a new flow page, a pptx as pages on a new canvas
  const finishOfficeImport = (outcome: ImportOutcome) => {
    if (outcome.surfaceId === surfaceId) {
      // one document, on this canvas
      setSelectionState(new Set(outcome.created))
      if (!isFree) requestAnimationFrame(() => document.querySelector(`[data-flow-item][data-cell-id="${outcome.created[0]}"]`)?.scrollIntoView({ block: 'nearest' }))
    } else if (outcome.surfaceId) {
      if (outcome.bounds) { const v = camera.fitted(outcome.bounds, 60); store.userState.set(`viewport:${outcome.surfaceId}`, { x: Math.round(v.x), y: Math.round(v.y), zoom: Number(v.zoom.toFixed(3)) }) }
      shell.selectSurface(outcome.surfaceId)
    }
    const pathId = outcome.pathId ?? null
    if (outcome.error || outcome.report.notes.size > 0) importReportsOf(store).show(outcome)
    if (!outcome.error) store.notify('info', t('aiworkspace.office.done', { name: outcome.name, summary: outcome.summary ?? '' }), pathId ? { label: t('aiworkspace.pdf.startShow'), run: () => shell.startShow({ pathId }) } : undefined)
  }
  /** Open the Office import for a file: `ask` first when it was dropped or pasted (insert as a file, or import). */
  const openOfficeImport = async (file: File, bytes: Uint8Array | null, ask: boolean, at: { x: number; y: number } | null, work?: HandoverWork, after?: AfterFiles) => {
    if (officeImportsOf(store).busy || pdfImportsOf(store).busy) { store.notify('info', t('aiworkspace.canvas.import.busy')); return }
    const data = bytes ?? new Uint8Array(await file.arrayBuffer())
    const kind = officeKind(file.name, data)
    if (!kind) { void placeFile(file, at, work, after); return }
    const request: OfficeImportRequest = thenAfter({ source: { name: file.name, bytes: data, kind }, step: ask ? 'ask' : 'options', at, insertAsFile: () => { void placeFile(file, at, work, after) }, finish: finishOfficeImport }, after)
    if (work) work.ask(officeImportsOf(store), request, pdfImportsOf(store))
    else officeImportsOf(store).open(request)
  }
  const importOfficeCommand: Command = { reason: pdfReason, run: () => void pickFile.file(OFFICE_ACCEPT).then((file) => { if (file) void openOfficeImport(file, null, false, null) }) }
  /** Where imported data goes on this canvas: `at`, else the middle of the view; on a flow page after the selected Block (when it sits on the page itself). */
  const importDestination = (at: { x: number; y: number } | null): CanvasDestination => {
    const c = camera.center
    const afterId = !isFree && single && store.outline.get(single.entity_id)?.parent_id === surfaceId ? single.entity_id : null
    return { surfaceId, isFree, contentFolderId: surface.content_folder_id ?? '', at: isFree ? at : null, center: camera.toWorld(c.x, c.y), afterId }
  }
  const officeDestination = (at: { x: number; y: number } | null) => insertReason ?? importDestination(at)
  const finishOfficeRef = useRef({ finish: finishOfficeImport, destination: officeDestination })
  useEffect(() => { finishOfficeRef.current = { finish: finishOfficeImport, destination: officeDestination } })
  useEffect(() => {
    const imports = officeImportsOf(store)
    const finisher = (outcome: ImportOutcome) => finishOfficeRef.current.finish(outcome)
    imports.finisher = finisher
    imports.destination = (at) => finishOfficeRef.current.destination(at)
    return () => { if (imports.finisher === finisher) { imports.finisher = null; imports.destination = null } }
  }, [store])
  // an import started elsewhere (a PDF file Block's "expand into pages") ends on this canvas's terms
  const finishRef = useRef(finishPdfImport)
  useEffect(() => { finishRef.current = finishPdfImport })
  useEffect(() => {
    const finisher = (outcome: ImportOutcome) => finishRef.current(outcome)
    pdfImportsOf(store).finisher = finisher
    return () => { if (pdfImportsOf(store).finisher === finisher) pdfImportsOf(store).finisher = null }
  }, [store])
  // ---- table data import (表格数据导入 TODO §3.5, §4, §5): a TableSource in the content folder, a table Block here
  // a phone's free canvas takes no Block: the table goes into the data only (UI 框架 PRD §6.1)
  const tableToData = phone && isFree
  const tableReason = tableToData ? (store.outline.get('data')?.capabilities.includes('structure') ? readOnlyReason : t('aiworkspace.table.import.noPermission')) : insertReason
  const finishTableImport = (outcome: ImportOutcome) => {
    if (outcome.created.length === 0) return
    setSelectionState(new Set(outcome.created))
    if (outcome.bounds) camera.fit(outcome.bounds, 60)
  }
  /** Open the table import: `ask` first for a dropped or pasted file (a table, or a file). */
  const openTableImport = (source: TableImportSource, ask: boolean, at: { x: number; y: number } | null, file?: File, work?: HandoverWork, after?: AfterFiles) => {
    if (tableReason) { store.notify('info', tableReason); return }
    if (tableImportsOf(store).busy) { store.notify('info', t('aiworkspace.import.busy')); return }
    const request: TableImportRequest = thenAfter({
      source, step: ask && !tableToData ? 'ask' : 'wizard', finish: finishTableImport, insertAsFile: file && !tableToData ? () => { void placeFile(file, at, work, after) } : undefined,
      destination: tableToData ? { folderId: 'data' } : { canvas: importDestination(at) },
    }, after)
    if (work) work.ask(tableImportsOf(store), request)
    else tableImportsOf(store).open(request)
  }
  /** The insert catalog's "From a file…": the picker, the table at the catalog's spot. */
  const importTableAt = (at: { x: number; y: number } | null) => void pickFile.file(TABULAR_ACCEPT).then((file) => {
    if (file) void file.arrayBuffer().then((buffer) => openTableImport({ kind: 'file', name: file.name, bytes: new Uint8Array(buffer) }, false, at))
  })
  const importTableCommand: Command = { reason: tableReason, run: () => importTableAt(null) }
  const exportCommand: Command = {
    reason: !isFree ? t('aiworkspace.canvas.export.onlyFree') : null,
    run: () => {
      void exportSurfaceDrawio(store, surface).then(({ xml, skipped }) => {
        const name = (surface.title ?? surface.name ?? t('aiworkspace.canvas.defaultName')).replace(/[\\/:*?"<>|]/g, '_')
        saveTextFile(`${name}.drawio`, xml)
        const lost = [...skipped.values()].reduce((a, b) => a + b, 0)
        store.notify('info', lost ? t('aiworkspace.canvas.export.doneLossy', { file: `${name}.drawio`, count: lost }) : t('aiworkspace.canvas.export.done', { file: `${name}.drawio` }))
      }, (error: unknown) => store.notify('error', t('aiworkspace.canvas.export.failed', { reason: describeError(error) })))
    },
  }
  /** A file as an asset Block — a picture, a video, a sound, a PDF or any other file — at its own proportions
   * (at most 480 wide or high), centred on `at` or the view (多媒体对象 §3). */
  const insertFile = async (file: File, at: { x: number; y: number } | null, work?: HandoverWork): Promise<{ placed?: Promise<unknown> }> => {
    const entry = registryEntries().find((e) => e.definition.type === 'asset' && !e.variant)
    if (!entry) return {}
    const end = work?.begin()
    const facts = await describeMediaFile(file).catch((error: unknown) => { end?.(false); throw error })
    const size = mediaBlockSize(facts)
    return { placed: insert({ entry: { ...entry, size }, file, facts, handover: !!work }, at ? { x: Math.round(at.x - size.w / 2), y: Math.round(at.y - size.h / 2) } : null).then((placed) => end?.(placed), () => end?.(false)) }
  }
  /** A file inserted as it is after a question about it, then what follows it. */
  const placeFile = async (file: File, at: { x: number; y: number } | null, work?: HandoverWork, after?: AfterFiles) => {
    await (await insertFile(file, at, work)).placed
    after?.(1)
  }
  /** An import's question with what follows the file: an import that ran (pages go on a canvas of their own, a table
   * here), never a question turned down. */
  const thenAfter = <T extends { finish?: (outcome: ImportOutcome) => void }>(request: T, after?: AfterFiles): T => {
    if (!after) return request
    const { finish } = request
    return { ...request, finish: (outcome: ImportOutcome) => { finish?.(outcome); if (!outcome.error) after(outcome.surfaceId === surfaceId ? outcome.bounds ?? 1 : 0) } }
  }
  /** An SVG document as a recolourable SVG shape (§2.4); too large for a Block's configuration, it stays a picture. */
  const insertSvg = (text: string, at: { x: number; y: number } | null, file?: File, work?: HandoverWork) => {
    const parsed = svgShapeFromDocument(text)
    const asPicture = () => { void insertFile(file ?? new File([text], 'image.svg', { type: 'image/svg+xml' }), at, work) }
    if (!parsed) { if (file) asPicture(); else store.notify('info', t('aiworkspace.canvas.svg.unreadable')); return }
    if (parsed.svg.body.length > 48 * 1024) { store.notify('info', t('aiworkspace.canvas.svg.tooLarge')); asPicture(); return }
    const entry = registryEntries().find((e) => e.definition.type === 'shape' && !e.variant)
    if (!entry) return
    const k = Math.min(1, 320 / Math.max(parsed.w, parsed.h, 1))
    const size = { w: Math.max(24, Math.round(parsed.w * k)), h: Math.max(24, Math.round(parsed.h * k)) }
    const config: Record<string, Json> = { shape: 'svg', svg: parsed.svg as unknown as Json, fill: parsed.fill, stroke: parsed.stroke ?? 'none', stroke_width: 1 }
    const end = work?.begin()
    void insert({ entry: { ...entry, size, config }, handover: !!work }, at ? { x: Math.round(at.x - size.w / 2), y: Math.round(at.y - size.h / 2) } : null).then((placed) => end?.(placed), () => end?.(false))
  }
  /** Files dropped, pasted or handed over (`work`: "Import to AI Workspace…" — they land in the middle of the view,
   * one after the other, and a phone takes them by its right to add, TODO aiws-import-quick-entry §3.1). `after`: what
   * goes in once the files did. */
  const handleFiles = async (files: File[], at: { x: number; y: number } | null, work?: HandoverWork, after?: AfterFiles) => {
    const blockReason = work && phone ? phoneInkReason : insertReason
    const placing: (Promise<unknown> | undefined)[] = []
    let asked = false
    let spot = at
    for (const file of files) {
      const { kind, bytes, text } = await classifyFile(file)
      // read once the view is laid out: the middle of what is shown now
      if (work && spot === null && isFree) { const c = camera.center; spot = camera.toWorld(c.x, c.y) }
      if (kind === 'drawio') {
        const end = work?.begin()
        end?.(await runImport({ name: file.name, bytes }, spot))
      }
      // a single table file asks: a table, or a file (表格数据导入 TODO §5.1); several are inserted as files
      else if (kind === 'tabular' && files.length === 1 && !blockReason) { asked = true; openTableImport({ kind: 'file', name: file.name, bytes }, true, spot, file, work, after) }
      // a single PDF asks: a file, or editable pages (Q7); several are inserted as files
      else if (kind === 'pdf' && files.length === 1 && pdfReason === null && !blockReason) { asked = true; await openPdfImport(file, bytes, true, spot, work, after) }
      // a single Office document asks the same: a file, or a document / editable pages (Office 导入 TODO §6)
      else if (kind === 'office' && files.length === 1 && pdfReason === null && !blockReason) { asked = true; await openOfficeImport(file, bytes, true, spot, work, after) }
      else if (blockReason) { store.notify('info', blockReason); return }
      else if (kind === 'svg' && text) insertSvg(text, spot, file, work)
      else {
        // an OPML or Markdown outline becomes a mind map (脑图 TODO M4)
        const decoded = kind === 'other' && file.size < 4 * 1024 * 1024 ? text ?? new TextDecoder().decode(bytes) : ''
        const outline = decoded ? outlineFileKind(file.name, decoded) : null
        if (outline) {
          const c = camera.center
          const at = isFree ? spot ?? camera.toWorld(c.x, c.y) : null
          const end = work?.begin()
          const id = await importOutline(store, { name: file.name, text: decoded }, outline, surfaceId, at ? { x: Math.round(at.x), y: Math.round(at.y) } : null)
          end?.(!!id)
          if (id && isFree) setSelectionState(new Set([id]))
        } else placing.push((await insertFile(file, spot, work)).placed)
      }
      spot = spot ? { x: spot.x + 24, y: spot.y + 24 } : null
    }
    if (!after || asked) return
    await Promise.all(placing)
    after(files.length)
  }
  /** Zone files (a paste or drop of references, the Shell's delivery, "Import to AI Workspace"; 剪贴板规范 §7 cases 1–2):
   * read with this user's own session, then the way of a file dropped here — the same asks (a PDF: as a file, or its
   * pages). False when they could not be read: the caller goes on with the next representation. */
  const importZone = async (items: ZoneContent[], at: { x: number; y: number } | null, work?: HandoverWork, after?: AfterFiles): Promise<boolean> => {
    const blockReason = work && phone ? phoneInkReason : insertReason
    if (blockReason && importReason) { store.notify('info', blockReason); return true }
    const files = items.filter((item) => item.kind === 'file')
    if (files.length < items.length) store.notify('info', t('aiworkspace.canvas.transfer.foldersSkipped', { count: items.length - files.length }))
    if (files.length === 0) { after?.(0); return true }
    const reading = store.notify('info', t('aiworkspace.canvas.transfer.reading', { name: list(files.map(zoneItemName)) }))
    let read: File[]
    try {
      read = await readZoneItems(files)
    } catch (error) {
      store.notify('error', t('aiworkspace.canvas.transfer.readFailed', { reason: describeError(error) }))
      return false
    } finally {
      store.dismissNotice(reading)
    }
    await handleFiles(read, at, work, after)
    return true
  }
  // files handed over from elsewhere ("Import to AI Workspace…") for this canvas go in as if they were dropped here
  const handedOver = useSyncExternalStore(externalImports.subscribe, () => externalImports.snapshot(windowId))
  const handoverHere = handedOver?.target?.workspaceId === store.session.workspaceId && handedOver.target.surfaceId === surfaceId ? handedOver : null
  const pdfAsking = useSyncExternalStore(pdfImportsOf(store).subscribe, pdfImportsOf(store).snapshot)
  const officeAsking = useSyncExternalStore(officeImportsOf(store).subscribe, officeImportsOf(store).snapshot)
  const tableAsking = useSyncExternalStore(tableImportsOf(store).subscribe, tableImportsOf(store).snapshot)
  const otherImport = pdfAsking ?? officeAsking ?? tableAsking
  const handoverReason = phone ? phoneInkReason : insertReason
  const takeRef = useRef({ handleFiles, importZone })
  useEffect(() => { takeRef.current = { handleFiles, importZone } })
  useEffect(() => {
    if (!handoverHere) return
    const blocked = handoverReason ?? (otherImport ? t('aiworkspace.canvas.import.busy') : null)
    if (blocked) { externalImports.block(handoverHere.id, blocked); return }
    const taken = externalImports.take(handoverHere.id, windowId)
    if (!taken) return
    const work = new HandoverWork((placed) => taken.onEnd?.(placed))
    void (async () => {
      if (taken.items?.length) await takeRef.current.importZone(taken.items, null, work)
      if (taken.files?.length) await takeRef.current.handleFiles(taken.files, null, work)
    })().finally(() => {
      externalImports.cancel(handoverHere.id)
      work.looked()
    })
  }, [handoverHere, handoverReason, otherImport, t, windowId])
  /** A library shape dragged from the shape library onto the canvas (§2.4). */
  const dropLibraryShape = async (data: string, at: { x: number; y: number } | null) => {
    const entry = registryEntries().find((e) => e.definition.type === 'shape' && !e.variant)
    let ref: { lib?: string; name?: string } = {}
    try { ref = JSON.parse(data) as typeof ref } catch { return }
    const shape = ref.lib ? (await stencilPack(ref.lib))?.shapes.find((s) => s.name === ref.name) : undefined
    if (!entry || !shape) return
    const { size, config } = libraryShapeConfig(shape)
    void insert({ entry: { ...entry, title: shape.title, size, config } }, at ? { x: Math.round(at.x - size.w / 2), y: Math.round(at.y - size.h / 2) } : null)
  }
  // ---- clipboard (UI improvement §6.4; 剪贴板规范 §2.3, §3): a copy or a cut keeps the clip in a desktop transfer record
  // and writes its handle with the selection's readable text; a paste reads what it carries, layer by layer, and never
  // falls back to an earlier copy
  /** What the selection's Blocks show, read once they are selected: a copy event writes during its dispatch. */
  const selectionKey = [...selection].sort().join(',')
  useEffect(() => { if (selectionKey) readAhead(store, selectionKey.split(',')) }, [selectionKey, store])
  /** The Blocks as the Shell hands them to other Apps (剪贴板规范 §5): each as its text, a resource Block also as its
   * file — read only once the user chose where they go. */
  const shellItems = (ids: string[]): TransferOfferItem[] => ids.map((id) => {
    const facts: SelectionFacts = { datum: (dataId) => knownDatum(store, dataId) }
    const text = async () => {
      await Promise.all(selectionItems(store, [id], facts).missing.map((data) => readDatum(store, data.id)))
      return selectionItems(store, [id], facts).items[0]?.text ?? ''
    }
    const sourceId = store.outline.get(id)?.source_id
    if (!sourceId || !onlyFiles(store, [id])) return { kind: 'text', formats: { 'text/plain': text } }
    const file = async () => assetRef((await store.session.read<AssetContent>(sourceId)).content.payload, store.outline.get(sourceId)?.name ?? undefined)
    return { kind: 'zone-file', formats: { [CONTENT_REFS_FORMAT]: file, 'text/plain': text } }
  })
  const copyCommand = async (kind: 'copy' | 'cut', turn?: ShortcutTurn, event?: ClipboardEvent) => {
    if (turn?.superseded) return
    const ids = topLevel(laid, selection).filter((id) => kind === 'copy' || !(laid.get(id)?.locked ?? store.outline.get(id)?.locked))
    if (ids.length === 0) return
    cancelDeferredCopy()
    // the table Blocks on screen have their rows and this moment's filter: read once, for the clip and for the text
    const tables = new Map<string, TableCopy | Promise<TableCopy>>()
    if (kind === 'copy') for (const id of ids.flatMap((id) => [id, ...store.outline.descendants(id).map((e) => e.entity_id)])) {
      const table = tableCopiesOf(store).get(id)?.()
      if (!table) continue
      if (table instanceof Promise) table.catch(() => undefined)
      tables.set(id, table)
    }
    const clip = makeClip(store, surfaceId, laid, selection, kind, kind === 'copy' ? (id) => tables.get(id) : undefined)
    holdForCopy(store, clip)
    // a copy is also the desktop object other Apps can paste ("Paste desktop object…"); a cut moves Blocks only here
    const offer = desktopTransfers.offer({ purpose: kind, source: { app: AIWS_APP, windowId }, scope: { workspaceId: store.session.workspaceId }, itemKeys: ids, formats: { [CLIP_FORMAT]: clip }, operations: kind === 'cut' ? ['move'] : ['copy'], ...(kind === 'copy' ? { items: shellItems(ids) } : {}) })
    const alone = kind === 'copy' && ids.length === 1 && store.outline.get(ids[0])?.view_type === 'table' ? ids[0] : null
    const represent = (facts: SelectionFacts) => {
      const table: ShownTable | TableCopy | undefined = alone ? facts.table?.(alone) : undefined
      const { items, missing } = table ? { items: [], missing: [] } : selectionItems(store, ids, facts)
      const copy = table && ('html' in table ? table as TableCopy : { ...table, ...tableClipboard(table.fields, table.rows, table.base) })
      return { missing, data: withTransferHandle(selectionRepresentations(items, copy && alone ? { copy, title: objectTitle(store, alone) } : undefined), offer.offerId, { cut: kind === 'cut' }) }
    }
    const known: SelectionFacts = { datum: (id) => knownDatum(store, id), ...(kind === 'copy' ? { table: (id) => { const table = tables.get(id); return table instanceof Promise ? undefined : table } } : {}) }
    const now = represent(known)
    const hereOnly = () => store.notify('info', t('aiworkspace.canvas.clipboard.hereOnly', { names: list([...new Set(now.missing.map((data) => data.label))]) }))
    let wroteHandle = false
    try {
      let immediate = now.data
      const writeEvent = (e: ClipboardEvent) => {
        if (writeTransferEvent(e.clipboardData, immediate)) {
          wroteHandle = true
          e.preventDefault()
        }
        return true
      }
      turn?.claim(writeEvent)
      if (event) writeEvent(event)
      // what is not known yet follows, where the browser takes a clipboard item with its data to come
      const canDefer = !event || (typeof navigator.clipboard?.write === 'function' && typeof ClipboardItem !== 'undefined')
      const complete = async () => {
        const read = await clip
        if (read && kind === 'copy') return represent({ datum: (id) => read.data.get(id), table: (id) => read.shown.get(id) }).data
        await Promise.all(now.missing.map((data) => readDatum(store, data.id)))
        return represent(known).data
      }
      const defer = () => copyDeferredWithCommand(['text/plain', 'text/html', TRANSFER_HANDLE_FORMAT, ...(kind === 'copy' && onlyFiles(store, ids) ? [CONTENT_REFS_FORMAT] : [])], complete().then((data) => { immediate = data; return data }))
      // the browser puts down what the event wrote once the event is over, and Firefox and Safari then refuse a write
      // begun before that
      const written = !now.missing.length || !canDefer ? (event ? null : copyWithCommand(immediate))
        : event ? new Promise<Awaited<ReturnType<typeof defer>>>((resolve) => { setTimeout(() => resolve(defer())) }) : defer()
      const [copied, result] = await Promise.all([clip, written])
      if (!copied || (result && 'cancelled' in result && result.cancelled)) { desktopTransfers.withdraw(offer.offerId); return }
      if (result && !result.ok) throw new Error(t('aiworkspace.canvas.clipboard.writeRefused'))
      if (result && !result.formats.includes('text/html') && !result.formats.includes(TRANSFER_HANDLE_FORMAT)) {
        desktopTransfers.withdraw(offer.offerId)
        store.notify('info', t('aiworkspace.canvas.clipboard.textOnly'))
        return
      }
      if (now.missing.length && !canDefer) { hereOnly(); return }
      const table = alone ? copied.shown.get(alone) : undefined
      if (table) { store.notify('info', tableCopyNotice(table)); return }
      const part = [...copied.shown.values(), ...[...copied.data.values()].flatMap((datum) => (datum.type === 'table' ? [datum] : []))].find((read) => read.rows.length < read.total)
      store.notify('info', [t(kind === 'copy' ? 'aiworkspace.canvas.clipboard.copied' : 'aiworkspace.canvas.clipboard.cut', { count: copied.items.length }), ...(part ? [tableCopyNotice(part)] : [])].join(' '))
    } catch (error) {
      if (now.missing.length && wroteHandle && await clip.catch(() => null)) { hereOnly(); return }
      desktopTransfers.withdraw(offer.offerId)
      store.notify('error', t('aiworkspace.canvas.clipboard.copyFailed', { reason: describeError(error) }))
    }
  }
  const copy: Command = {
    reason: !policy.select ? t('aiworkspace.canvas.reason.cannotSelect') : selection.size === 0 ? t('aiworkspace.canvas.reason.noSelection') : null,
    run: () => copyCommand('copy'),
  }
  const cut: Command = {
    reason: !canLayout ? t(policy.layout ? 'aiworkspace.canvas.reason.noLayoutPermission' : 'aiworkspace.canvas.reason.cannotMove') : selection.size === 0 ? t('aiworkspace.canvas.reason.noSelection') : null,
    run: () => copyCommand('cut'),
  }
  /** What a paste left out, by name and with the reason. */
  const tellLeft = (left: LeftOut[]) => {
    for (const [reason, key] of [['kind', 'aiworkspace.canvas.clipboard.leftKind'], ['export', 'aiworkspace.canvas.clipboard.leftExport'], ['unread', 'aiworkspace.canvas.clipboard.leftUnread']] as const) {
      const names = left.filter((one) => one.reason === reason).map((one) => one.label)
      if (names.length) store.notify('info', t(key, { names: list([...new Set(names)]) }))
    }
  }
  /** Why a paste did not go through, in a sentence. */
  const pasteReason = (outcome: { code: string; errors?: { data?: unknown }[] }, cutting: boolean) => {
    if (outcome.code === 'PERMISSION_DENIED') return t('aiworkspace.canvas.clipboard.reasonDenied')
    if (outcome.code === 'REFERENCE_BROKEN' && !cutting) return t('aiworkspace.canvas.clipboard.reasonGone')
    if (['REVISION_CONFLICT', 'TARGET_DELETED', 'NOT_FOUND', 'REFERENCE_BROKEN'].includes(outcome.code)) return t('aiworkspace.canvas.clipboard.reasonChanged')
    return errorCodeText(outcome.code, outcome.errors?.[0]?.data as Record<string, unknown> | undefined) ?? t('aiworkspace.canvas.clipboard.reasonOther')
  }
  /** A clip: a copy makes new objects, a step further each time, with their data made anew where the original is not at
   * hand (./clipPlace.ts); a cut moves its objects once, held while the commit runs (a paste in another window is told
   * they are moving) and released when it fails. */
  const pasteClip = async (clip: Clip, record: TransferOffer, at: { x: number; y: number } | null) => {
    if (!canLayout) { store.notify('info', insertReason ?? t(policy.layout ? 'aiworkspace.canvas.reason.noLayoutPermission' : 'aiworkspace.canvas.reason.cannotMove')); return }
    const placed = clip.kind === 'copy' ? await placeClip(store, clip, surface.content_folder_id ?? 'data') : undefined
    if (placed?.operations.length && insertReason) { store.notify('info', insertReason); return }
    if (placed && !placed.items.length) { tellLeft(placed.left); return }
    const c = camera.center
    // with a node (or a control) selected the clip hangs under it (脑图方案 §7.2); in a composite it goes beside the
    // selected Block, into a slot, and a selected composite itself is pasted beside on the canvas (扩展控件 P1)
    const composite = selectionControl && isComposite(store.outline.get(selectionControl.containerId))
    const into = !selectionControl || at ? undefined
      : composite ? (selectionControl.nodeId ? { parentId: selectionControl.containerId, after: selectionControl.nodeId } : undefined)
        : { parentId: selectionControl.nodeId ?? selectionControl.containerId }
    const { operations, newIds, label, refused } = pasteOperations(store, placed ? { ...clip, items: placed.items } : clip, { surfaceId, isFree, at, center: camera.toWorld(c.x, c.y), into }, placed)
    if (refused) { store.notify('info', refused); return }
    if (commitOverLimit(operations)) { store.notify('error', t('aiworkspace.canvas.clipboard.tooLarge')); return }
    const cutting = clip.kind === 'cut'
    if (operations.length === 0) {
      store.notify('info', t('aiworkspace.canvas.clipboard.cutGone'))
      if (cutting) { desktopTransfers.withdraw(record.offerId); spendCut(record.offerId) }
      return
    }
    const operationId = randomId('paste')
    if (cutting) {
      const held = desktopTransfers.reserve(record.offerId, clip.ids, operationId)
      if (!held.ok) { store.notify('info', t(held.reason === 'busy' ? 'aiworkspace.canvas.clipboard.cutMoving' : 'aiworkspace.canvas.clipboard.cutSpent')); return }
    }
    await store.submit({ editId: operationId, label, operations }).then((outcome) => {
      if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
        setSelectionState(new Set(newIds))
        if (placed) tellLeft(placed.left)
        setSamePasted(cutting ? [] : operations.flatMap((op) => {
          const shown = op.op === 'entity.create' ? (op.payload as { source_ref?: { entity_id?: string } } | undefined)?.source_ref?.entity_id : undefined
          return shown && store.outline.get(shown)?.type_id === 'buckyos.richtext' && !operations.some((made) => made.new_entity_id === shown || made.entity_id === shown) ? [String(op.entity_id)] : []
        }))
        if (cutting) { desktopTransfers.consume(record.offerId, clip.ids, operationId); spendCut(record.offerId) } else clip.pastes += 1
        return
      }
      // an unknown outcome keeps the cut held: the commit may still have happened
      if (cutting && outcome.status !== 'unknown') desktopTransfers.release(record.offerId, clip.ids, operationId)
      if (outcome.status === 'rejected' || outcome.status === 'conflict') {
        store.notify('error', t(cutting ? 'aiworkspace.canvas.clipboard.pasteFailedCut' : 'aiworkspace.canvas.clipboard.pasteFailed', { reason: pasteReason(outcome, cutting) }))
      }
    }, () => { if (cutting) desktopTransfers.release(record.offerId, clip.ids, operationId) })
  }
  /** A question the paste cannot answer itself (an address as a file or as text; a cut elsewhere copied in). */
  const [asking, setAsking] = useState<PasteQuestion | null>(null)
  const ask = (question: Omit<PasteQuestion, 'resolve'>) => new Promise<string | null>((resolve) => setAsking({ ...question, resolve }))
  const answer = (choice: string | null) => { asking?.resolve(choice); setAsking(null) }
  const textEntry = () => registryEntries().find((e) => e.definition.type === 'richtext' && !e.variant)
  /** Text as a text Block (web addresses as links) where text can be inserted; otherwise what this canvas takes. */
  const insertText = (text: string, at: { x: number; y: number } | null, doc = textDocument(text)) => {
    const entry = textEntry()
    if (!entry || insertReason) { store.notify('info', insertReason ?? t('aiworkspace.canvas.transfer.notAccepted')); return }
    if (!doc) { store.notify('info', t('aiworkspace.canvas.transfer.textTooLong')); return }
    const size = entrySize(entry)
    void insert({ entry, config: { doc: doc as Json } }, at ? { x: Math.round(at.x - size.w / 2), y: Math.round(at.y - size.h / 2) } : null)
  }
  /** What a paste holds as a document of its own: its HTML when that says more than the text does. */
  const richDocument = (reader: TransferReader) => {
    const rich = reader.html ? htmlDocument(store, reader.html) : null
    return rich && (rich.formatted || !reader.text?.trim()) ? rich.doc as unknown as Record<string, unknown> : undefined
  }
  /** The words copied together with files go in below them (a flow page: after them). */
  const wordsBelow = (reader: TransferReader, words: string, at: { x: number; y: number } | null): AfterFiles => {
    const c = camera.center
    const base = at ?? camera.toWorld(c.x, c.y)
    return (files) => {
      const entry = textEntry()
      if (!isFree || !entry) { insertText(words, null, richDocument(reader)); return }
      // a file is centred on its point and at most 480 high, each next one a step further
      const above = typeof files === 'object' ? files : files ? { x: base.x, y: base.y - 240, w: 0, h: 480 + 24 * (files - 1) } : null
      insertText(words, above ? { x: above.x + above.w / 2, y: above.y + above.h + 24 + entrySize(entry).h / 2 } : base, richDocument(reader))
    }
  }
  /**
   * A paste or a drop (`at`: the drop point on a free canvas), in the registered order (剪贴板规范 §2.3): the canvas
   * objects behind the handle it carries → Zone references → a typed table → files (but not the picture a
   * spreadsheet puts beside its table) → an HTML table → text (BuckyOS addresses, TSV, draw.io, SVG, plain text). A layer that does not fit or fails (an
   * unreadable file) hands over to the next one; one representation makes one result.
   */
  const pasteFrom = async (reader: TransferReader, at: { x: number; y: number } | null): Promise<void> => {
    const handle = reader.handle()
    const record = handle ? desktopTransfers.get(handle.offerId) : undefined
    if (handle && !record && isSpentCut(handle.offerId)) { store.notify('info', t('aiworkspace.canvas.clipboard.cutSpent')); return }
    if (record && record.source.app === AIWS_APP && CLIP_FORMAT in record.formats) {
      const own = record.scope?.workspaceId === store.session.workspaceId
      if (own || record.purpose !== 'cut') {
        const clip = await desktopTransfers.read(record.offerId, CLIP_FORMAT).catch(() => null) as Clip | PhotoClip | null | undefined
        // a directory's photos go to another Workspace as the files they are
        if (clip?.kind === 'directory-photo' && own) {
          if (insertReason) { store.notify('info',insertReason); return }
          const c = camera.center
          const center = camera.toWorld(c.x,c.y)
          await insertPhotos(store,surfaceId,clip.files,at ?? {x:Math.round(center.x-160),y:Math.round(center.y-120)}).catch((err) => store.notify('error',describeError(err)))
          return
        }
        if (clip && clip.kind !== 'directory-photo') {
          await pasteClip(clip, record, at).catch((error) => store.notify('error', t('aiworkspace.canvas.clipboard.pasteFailed', { reason: describeError(error) })))
          return
        }
      } else { store.notify('info', t('aiworkspace.canvas.clipboard.cutOtherWorkspace')); return }
    }
    if (insertReason && importReason) { store.notify('info', insertReason); return }
    const refs = reader.contentRefs()
    if (refs) {
      // a cut in another App, or a cut whose record is gone (a reload, another tab): its files can only be copied in,
      // the originals stay (剪贴板规范 §6) — asked, not assumed
      const cutElsewhere = (record?.purpose === 'cut' && !(CLIP_FORMAT in record.formats)) || (handle?.cut === true && !record)
      if (cutElsewhere && await ask({ title: t('aiworkspace.canvas.transfer.copyNotMove'), choices: [{ id: 'copy', label: t('aiworkspace.canvas.transfer.copyIn'), testId: 'aiws-paste-ask-copy' }] }) === null) return
      if (await importZone(refs.items, at, undefined, refs.text ? wordsBelow(reader, refs.text, at) : undefined)) return
    }
    if (reader.typedTable() && reader.html) { openTableImport({ kind: 'clipboard', html: reader.html, text: reader.text ?? null }, false, at); return }
    // a BuckyOS copy that is no typed table is text even when it holds one (a rich text with a table in it)
    const table = handle ? null : clipboardTable(reader)
    if (reader.files.length > 0 && !picturesTable(reader)) { await handleFiles(reader.files, at); return }
    if (table) { openTableImport(table, false, at); return }
    const text = reader.text ?? ''
    const addresses = reader.addresses()
    if (addresses) {
      const choice = await ask({ title: t('aiworkspace.canvas.transfer.addressTitle', { count: addresses.length }), choices: [
        { id: 'file', label: t('aiworkspace.canvas.transfer.asFile'), testId: 'aiws-paste-ask-file' },
        { id: 'text', label: t('aiworkspace.canvas.transfer.asText'), testId: 'aiws-paste-ask-text' }] })
      if (choice === null) return
      // an address that cannot be read is inserted as text, after its reason was told
      if (choice === 'file' && await importZone(addresses.map((source): ZoneContent => ({ origin: 'zone', kind: 'file', source, hints: {} })), at)) return
      insertText(text || (reader.get('text/uri-list') ?? ''), at)
      return
    }
    if (looksLikeDrawio(text)) { void runImport({ name: t('aiworkspace.canvas.import.pastedName'), text }, at); return }
    if (/^\s*(<\?xml[^>]*>\s*)?(<!--[\s\S]*?-->\s*)*<svg[\s>]/i.test(text)) { if (insertReason) store.notify('info', insertReason); else insertSvg(text, at); return }
    const rich = richDocument(reader)
    if (rich || text.trim()) { insertText(text, at, rich); return }
    store.notify('info', t('aiworkspace.canvas.transfer.notAccepted'))
  }
  /** The menu's Paste, or a shortcut the browser fired no paste event for (`turn`): the system clipboard, read on request. */
  const pasteCommand = (at: { x: number; y: number } | null, turn?: ShortcutTurn) => {
    void readClipboardCommand().then((result) => {
      if (!result.ok) {
        if (!turn?.superseded) store.notify('info', t(result.reason === 'denied' ? 'aiworkspace.canvas.clipboard.readDenied' : 'aiworkspace.canvas.clipboard.readUnsupported'))
        return
      }
      const late = (event: ClipboardEvent) => {
        const same = sameClipboard(readTransferEvent(event.clipboardData), result.reader)
        if (same) event.preventDefault()
        return same
      }
      if (turn && !turn.claim(late)) return
      void pasteFrom(result.reader, at)
    })
  }
  const paste: Command = {
    reason: insertReason ?? (canLayout ? null : t('aiworkspace.canvas.reason.noLayoutPermission')),
    run: () => pasteCommand(null),
  }
  // ---- this window as the Shell's transfer target (剪贴板规范 §5): Zone files and this device's files handed over from
  // another App go the way of a paste here; a probe only answers (no read, no import, no layout change)
  const targetId = `canvas:${surfaceId}`
  const delivered = useRef(new Map<string, TransferDeliveryResult>())
  /** A point of the window's content box on this canvas (null: the default place). */
  const pointOf = (at: TransferPoint): { x: number; y: number } | null => {
    if (at === 'focus' || !isFree) return null
    const box = (hostRef.current?.closest('.aiws-root')?.parentElement ?? hostRef.current)?.getBoundingClientRect()
    const r = mainRef.current?.getBoundingClientRect()
    if (!box || !r) return null
    const x = box.left + at.x - r.left
    const y = box.top + at.y - r.top
    return x >= 0 && y >= 0 && x <= r.width && y <= r.height ? camera.toWorld(x, y) : null
  }
  const transferTarget = {
    probe: (probe: TransferProbe): TransferProbeAnswer | null => {
      if (insertReason && importReason) return null
      const accept = probe.items.flatMap((item) => {
        const format = item.kind === 'zone-file' && item.formats.includes(CONTENT_REFS_FORMAT) ? CONTENT_REFS_FORMAT : item.kind === 'local-file' && item.formats.includes('files') ? 'files'
          : item.kind === 'text' && item.formats.includes('text/plain') && insertReason === null ? 'text/plain' : null
        return format && item.operations.includes('copy') ? [{ itemKey: item.itemKey, format, operation: 'copy' as const }] : []
      })
      return accept.length ? { targetId, accept, action: t('aiworkspace.canvas.transfer.insertInto', { name: surface.title ?? surface.name ?? t('aiworkspace.canvas.defaultName') }) } : null
    },
    // taken at once ("accepted": the import may still ask, a read may still fail — told here, in the app): the receipt
    // never waits for bytes; the same operation id gets the same receipt
    deliver: (delivery: TransferDelivery): Promise<TransferDeliveryResult> => {
      const known = delivered.current.get(delivery.operationId)
      if (known) return Promise.resolve(known)
      let result: TransferDeliveryResult
      if (delivery.targetId !== targetId || (insertReason && importReason)) {
        const error = delivery.targetId !== targetId ? 'stale' : insertReason ?? ''
        result = { status: 'failed', items: delivery.items.map((item) => ({ itemKey: item.itemKey, status: 'failed', error })) }
      } else {
        const at = pointOf(delivery.at)
        const zone: ZoneContent[] = []
        const files: File[] = []
        const texts: string[] = []
        const items: TransferDeliveryResult['items'] = []
        for (const item of delivery.items) {
          const refs = item.format === CONTENT_REFS_FORMAT ? zoneItemsOf(item.value) : undefined
          const local = item.format === 'files' ? filesOf(item.value) : undefined
          const text = item.format === 'text/plain' && typeof item.value === 'string' && item.value.trim() ? item.value : undefined
          if (refs?.length) zone.push(...refs)
          else if (local?.length) files.push(...local)
          else if (text) texts.push(text)
          items.push({ itemKey: item.itemKey, status: refs?.length || local?.length || text ? 'accepted' : 'skipped' })
        }
        result = { status: items.some((item) => item.status === 'accepted') ? 'accepted' : 'failed', items }
        void (async () => {
          if (zone.length) await importZone(zone, at)
          if (files.length) await handleFiles(files, at)
          // several texts make one text Block, in their order
          if (texts.length) insertText(texts.join('\n\n'), at)
        })()
      }
      delivered.current.set(delivery.operationId, result)
      return Promise.resolve(result)
    },
    status: (operationId: string) => Promise.resolve(delivered.current.get(operationId) ?? null),
  }
  // the selection as the Shell offers it to other Apps (the window's "drag to another App" handle)
  useEffect(() => {
    if (!windowId || !policy.select || !selectionKey) return
    return offerWindowSelection(AIWS_APP, windowId, { scope: { workspaceId: store.session.workspaceId }, items: shellItems(topLevel(laid, new Set(selectionKey.split(',')))) })
    // eslint-disable-next-line react-hooks/exhaustive-deps -- offered again when the selection (or the layout it is read from) changes
  }, [windowId, selectionKey, policy.select, laid, store])
  const transferTargetRef = useRef(transferTarget)
  useLayoutEffect(() => { transferTargetRef.current = transferTarget })
  useEffect(() => {
    if (!windowId || reading) return
    return registerWindowTransferTarget(windowId, {
      probe: (probe) => transferTargetRef.current.probe(probe),
      deliver: (delivery) => transferTargetRef.current.deliver(delivery),
      status: (operationId) => transferTargetRef.current.status(operationId),
    })
  }, [windowId, reading])
  const remove: Command = { reason: !policy.layout ? t('aiworkspace.canvas.reason.cannotDelete') : selection.size === 0 ? t('aiworkspace.canvas.reason.noSelection') : layoutable.length === 0 ? t('aiworkspace.canvas.reason.noLayoutPermission') : null, run: () => { void deleteSelection() } }

  const fitAll = () => { const b = surfaceBounds(laid); if (b) camera.fit(b); else camera.set({ x: -camera.clearArea.x, y: -camera.clearArea.y, zoom: 1 }) }
  const fitSelection = () => { const b = boundsOf(laid, selection); if (b) camera.fit(b, 80) }

  /** The Block UI's keyboard commands (F2, Shift+F10), set once the section that builds them has run. */
  const blockUiRef = useRef<{ openProperties: (id?: string | null) => void; openSelectionMenu: () => void }>({ openProperties: () => undefined, openSelectionMenu: () => undefined })
  // ---- keyboard (§8.2; UI improvement §7.2, §11): Esc exits layer by layer; shortcuts need the canvas focus and never take text input
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      if (!inFront(windowId)) return
      const target = event.target as HTMLElement | null
      const background = windowBackground(windowId, target)
      if (background && target?.closest('button') && (event.key === 'Enter' || event.key === ' ')) return
      // a guide owns the keys while it runs (第三期规划 §10.4)
      if (reading || shell.guide || ui.openedDocument || event.defaultPrevented || floating.list || floating.fullscreen || target?.closest('.aiws-floating-content, .aiws-floating-frame button')) return
      // F2 is "properties" (UI 框架 PRD §10.2): also from inside a flow Block's editor (it types nothing), for that Block
      if (event.key === 'F2' && !event.isComposing && policy.select && (hostRef.current?.contains(target) || background) && !target?.closest('.aiws-dialog, .aiws-menu, .aiws-popover, .aiws-props-panel')) {
        event.preventDefault()
        const inFlow = !isFree ? target?.closest<HTMLElement>('[data-flow-item][data-cell-id]')?.dataset.cellId : undefined
        blockUiRef.current.openProperties(inFlow ?? undefined)
        return
      }
      if (event.isComposing || target?.closest('input, textarea, select, [contenteditable="true"], [data-role="editor"]')) return
      // Esc while writing drops the stroke under way, else puts the pen down (also from the writing bar's buttons)
      if (event.key === 'Escape' && inkTool && !target?.closest('.aiws-popover, .aiws-dialog, .aiws-menu')) {
        event.preventDefault()
        if (inkControl.busy()) inkControl.cancel(); else setTool('select')
        return
      }
      // a placement or target pick started from a toolbar button is cancelled by Esc even while that button has the focus
      if (event.key === 'Escape' && (placing || annotatePick || tool === 'connector') && !target?.closest('.aiws-popover, .aiws-dialog, .aiws-menu')) { setPlacing(null); setAttach(null); setAnnotatePick(false); setTool((t) => (t === 'connector' ? 'select' : t)); return }
      if (target?.closest('.aiws-panel, .aiws-popover, .aiws-dialog, .aiws-menu, .aiws-side, .aiws-near')) return
      if (!hostRef.current?.contains(target) && !background) return
      const mod = event.ctrlKey || event.metaKey
      if (event.key === 'Escape') {
        if (nextObject) { setNextObject(null); return }
        if (tool === 'connector') { setTool('select'); return }
        if (menu) { setMenu(null); return }
        if (picker) { setPicker(null); return }
        if (placing) { setPlacing(null); return }
        if (annotatePick) { setAttach(null); setAnnotatePick(false); return }
        if (editing) { setEditing(null); return }
        if (selection.size > 0) { setSelectionState(new Set()); return }
        if (cutRecord) { desktopTransfers.withdraw(cutRecord.offerId); if (!desktopTransfers.get(cutRecord.offerId)) spendCut(cutRecord.offerId); return }
        return
      }
      if (placing && event.key === 'Enter') { event.preventDefault(); void insert(placing, null); setPlacing(null); return }
      // a selected text or note takes typing at once (§4.4): the key starts the editor (single-letter shortcuts yield)
      // keys typed while the editor that typing opened is on its way (its text loads, the right to write is being asked for)
      // are passed on to it
      const typing = editing ? (typedFor(store, editing) !== null ? editing : null) : typable
      if (typing && !mod && !event.altKey && event.key.length === 1 && (event.key !== ' ' || editing)) {
        event.preventDefault()
        typeInto(typing, event.key)
        return
      }
      if (!mod && !event.altKey && isFree && (event.key === 'v' || event.key === 'V')) { setTool('select'); setPlacing(null); return }
      if (!mod && !event.altKey && isFree && (event.key === 'h' || event.key === 'H')) { setTool('hand'); setPlacing(null); return }
      if (!mod && !event.altKey && isFree && (event.key === 'l' || event.key === 'L') && insertReason === null) { setTool('connector'); setPlacing(null); return }
      if (!mod && !event.altKey && inkAllowed && (event.key === 'p' || event.key === 'P')) { chooseTool('pen'); return }
      if (!mod && !event.altKey && inkAllowed && (event.key === 'e' || event.key === 'E')) { chooseTool('eraser'); return }
      if (mod && !event.altKey && !event.shiftKey) {
        const key = event.key.toLowerCase()
        // copy, cut and paste are the browser's clipboard events (handled below, which this shortcut hands to the canvas
        // wherever the page's text selection lies); a browser that fires none for it gets the same through the async clipboard
        const shortcut = key === 'c' && copy.reason === null ? 'copy' : key === 'x' && cut.reason === null ? 'cut' : key === 'v' ? 'paste' : null
        if (shortcut) {
          armed.current = shortcut
          afterShortcut(shortcut, (turn) => { armed.current = null; if (shortcut === 'paste') pasteCommand(null, turn); else copyCommand(shortcut, turn) })
          return
        }
      }
      if (!policy.select) return
      // a control takes the keys while it or one of its Blocks is selected (脑图方案 §7.1)
      if (selectionControl && !editing && isFree) {
        const def = controlRegistry.get(store.outline.get(selectionControl.containerId)?.kind)
        if (def?.keys?.(controlCtx(selectionControl.containerId, selectionControl.nodeId), event)) { event.preventDefault(); return }
        if (mod && event.key.toLowerCase() === 'd' && selectionControl.nodeId) { event.preventDefault(); void duplicateNode(selectionControl.nodeId); return }
      }
      if ((event.key === 'Delete' || event.key === 'Backspace') && remove.reason === null) { event.preventDefault(); remove.run(); return }
      if (event.key === 'Enter' && subject && policy.editContent && !editing) { event.preventDefault(); requestIntent(store, subject.entity_id, 'end'); setEditing(subject.entity_id); return }
      // a flow page (流式页交互改进 §2.4): ↑ ↓ walk the Blocks, Ctrl+Shift+↑ ↓ move the selected one
      if (!isFree && !isFloating(single) && (event.key === 'ArrowUp' || event.key === 'ArrowDown') && single) {
        event.preventDefault()
        const direction = event.key === 'ArrowUp' ? -1 : 1
        if (mod && event.shiftKey) { if (canLayoutBlock(single.entity_id)) moveInFlow(store, single, direction, floating.device); return }
        const order = flowOrder(store, surfaceId, floating.device)
        const next = order[order.indexOf(single.entity_id) + direction]
        if (next) setSelectionState(new Set([next]))
        return
      }
      if (event.key.startsWith('Arrow') && layoutable.length > 0 && isFree) {
        event.preventDefault()
        const step = event.shiftKey ? 10 : 1
        const dx = event.key === 'ArrowLeft' ? -step : event.key === 'ArrowRight' ? step : 0
        const dy = event.key === 'ArrowUp' ? -step : event.key === 'ArrowDown' ? step : 0
        // a line with a bound end moves only by its ends (连接线实现方案 §7)
        commitLayout(layoutable.flatMap((id) => { const l = laid.get(id); return l && !l.locked && !hasBoundEnd(l) ? [{ id, placement: movedPlacement(laid, l, dx, dy) }] : [] }))
        return
      }
      if (mod && (event.key === ']' || event.key === '[') && layoutable.length > 0) { event.preventDefault(); reorder(event.key === ']' ? 'front' : 'back'); return }
      if (mod && event.key.toLowerCase() === 'g' && canLayout) { event.preventDefault(); if (event.shiftKey) ungroup(); else group(); return }
      // the Block menu from the keyboard (§10.3): the menu key or Shift+F10
      if ((event.key === 'ContextMenu' || (event.shiftKey && event.key === 'F10')) && single) { event.preventDefault(); blockUiRef.current.openSelectionMenu() }
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  })
  /** The clipboard shortcut the canvas's keys just took: its event is the canvas's. */
  const armed = useRef<'copy' | 'cut' | 'paste' | null>(null)
  const middleUp = useRef(-Infinity)
  useEffect(() => {
    // an editor, a field, a dialog or a panel keeps the platform's own clipboard (剪贴板规范 §3.3)
    const outside = (target: EventTarget | null) => {
      const el = target instanceof Element ? target : null
      if (reading || (isEditableTarget(el) && !el?.closest(TYPE_CATCHER)) || el?.closest('.aiws-floating-content, .aiws-panel, .aiws-popover, .aiws-dialog, .aiws-menu, .aiws-side, .aiws-near')) return true
      return !hostRef.current?.contains(el) && !windowBackground(windowId, el)
    }
    /** Whether this clipboard event is the canvas's: its shortcut was pressed here, or (a browser menu) it targets the canvas. */
    const ours = (event: ClipboardEvent) => {
      const shortcut = armed.current === event.type
      armed.current = null
      return inFront(windowId) && !ui.openedDocument && Boolean(event.clipboardData) && !event.defaultPrevented && (shortcut || !outside(event.target))
    }
    const onCopy = (event: ClipboardEvent) => {
      const kind = event.type === 'cut' ? 'cut' : 'copy'
      if (!ours(event) || !event.clipboardData || (kind === 'cut' ? cut : copy).reason !== null) return
      void copyCommand(kind, undefined, event)
    }
    // a middle click pans the canvas: the selection paste Linux makes of it is not a paste here
    const onMouseUp = (event: MouseEvent) => { if (event.button === 1 && inFront(windowId)) middleUp.current = performance.now() }
    const onPaste = (event: ClipboardEvent) => {
      if (armed.current !== 'paste' && performance.now() - middleUp.current < 500) return
      if (!ours(event) || !event.clipboardData) return
      // the canvas owns this paste: what it carries is read now, before the event is gone
      const reader = readTransferEvent(event.clipboardData)
      event.preventDefault()
      void pasteFrom(reader, null)
    }
    window.addEventListener('copy', onCopy)
    window.addEventListener('cut', onCopy)
    window.addEventListener('paste', onPaste)
    window.addEventListener('mouseup', onMouseUp, true)
    return () => { window.removeEventListener('copy', onCopy); window.removeEventListener('cut', onCopy); window.removeEventListener('paste', onPaste); window.removeEventListener('mouseup', onMouseUp, true) }
  })

  // ---- the properties panel (§10.2): opened by "properties" only; unpinned it closes when the selection moves on
  const prefs = useUserPrefs(shell.client.transport)
  const panelPref = prefs.get<Json>(PROPS_PANEL_KEY, null) as { pinned?: boolean; x?: number; y?: number } | null
  const panelPinned = panelPref?.pinned === true
  /** What the open panel shows: the selected Block (several: their ids), or the page (null). */
  const subjectId = selection.size === 0 ? null : selection.size === 1 ? [...selection][0] : `multi:${[...selection].sort().join(',')}`
  const [propsFor, setPropsFor] = useState<{ id: string | null } | null>(null)
  if (propsFor && !panelPinned && propsFor.id !== subjectId) setPropsFor(null)
  /** The "properties" action (F2): for the Block `id` (selected first), or the page's (null). */
  const openProperties = (id: string | null = subjectId) => {
    // several selected: the panel shows what they share (the selection stays)
    if (id && id !== subjectId && !selection.has(id)) setSelectionState(new Set([id]))
    if (id === null && selection.size > 0) setSelectionState(new Set())
    setPropsFor({ id })
  }
  // the main menu's "properties" (the right panel's former tab) opens the panel instead
  const [sideSeen, setSideSeen] = useState(shell.side)
  if (sideSeen !== shell.side) { setSideSeen(shell.side); if (shell.side === 'inspector') setPropsFor({ id: subjectId }) }
  useEffect(() => { if (shell.side === 'inspector') shell.setSide(null) }, [shell])
  // a pinned panel against the right edge yields to the side drawer there, and comes back when it closes
  const propsShown = propsFor !== null && !(panelPinned && shell.side !== null && shell.side !== 'inspector')
  // a phone's free canvas stays in view mode, and "属性" is a way to write to its Blocks (§6.4, Q12): the panel reads the
  // Block as an editor would, so what may be changed follows the rights and the read-only state, not the mode
  const phoneWrites = phone && isFree
  const phoneBlock = useBlockContext({ cellId: phoneWrites && propsFor ? (subject?.type_id === 'buckyos.cell' ? subject.entity_id : single?.entity_id ?? null) : null, mode: 'edit', view: 'canvas', selected: true })
  const panelBlock = phoneWrites ? phoneBlock : selectedBlock
  // where the Block is on screen: read again when a pan or a zoom has ended, or the page has stopped scrolling
  const [settled, setSettled] = useState(0)
  useEffect(() => {
    if (!propsShown) return
    if (isFree) return camera.onSettle(() => setSettled((n) => n + 1))
    const host = mainRef.current?.querySelector('.aiws-flow-host')
    if (!host) return
    let timer = 0
    const onScroll = () => { window.clearTimeout(timer); timer = window.setTimeout(() => setSettled((n) => n + 1), 120) }
    host.addEventListener('scroll', onScroll, { passive: true })
    return () => { window.clearTimeout(timer); host.removeEventListener('scroll', onScroll) }
  }, [propsShown, isFree, camera])
  const [propsAnchor, setPropsAnchor] = useState<{ x: number; y: number; w: number; h: number } | null>(null)
  useLayoutEffect(() => {
    const anchor = (() => {
      if (!propsShown || !subjectId) return null
      if (floating.boxes.has(subjectId)) return floating.boxes.get(subjectId)!
      if (isFree) { const b = boundsOf(laid, selection); return b ? camera.rectToScreen(b) : null }
      const el = mainRef.current?.querySelector<HTMLElement>(`[data-flow-item][data-cell-id="${subjectId}"]`)
      const area = mainRef.current?.getBoundingClientRect()
      if (!el || !area) return null
      const r = el.getBoundingClientRect()
      return { x: r.left - area.left, y: r.top - area.top, w: r.width, h: Math.min(r.height, 120) }
    })()
    setPropsAnchor((current) => (JSON.stringify(current) === JSON.stringify(anchor) ? current : anchor))
  }, [propsShown, subjectId, isFree, laid, selection, camera, settled, viewportSize, floating.boxes])
  // ---- the Block's tools and menu (UI 框架 PRD §10.3–§10.5): one list of entries — the type's actions, open, collaborate,
  // clipboard, arrange, relations, delete — is the context menu, the toolbar's "more" and a flow page's ⋯; the toolbar
  // shows the Editor's tools while editing, the primary actions, the quick properties and the common zone (comment, lock,
  // AI). Lacking a capability an entry is offered disabled with the reason; meaningless in this mode it is not offered.
  const entries: BlockEntry[] = []
  let quickTools: ToolbarItem[] = []
  const topIds = topLevel(laid, selection)
  const lockable = topIds.length > 0 && topIds.every((id) => canLayoutBlock(id) && store.outline.get(id)?.capabilities.includes('update'))
  const allLocked = topIds.length > 0 && topIds.every((id) => laid.get(id)?.locked ?? store.outline.get(id)?.locked)
  const lockedHere = topIds.every((id) => store.outline.get(id)?.locked)
  const singleLocked = single ? Boolean(laid.get(single.entity_id)?.locked ?? single.locked) : false
  const wishEntry = registryEntries().find((entry) => entry.definition.type === 'wish' && entry.catalog.standard)
  const actionFailed = (error: unknown) => store.notify('error', t('aiworkspace.canvas.extensionActionFailed', { reason: describeError(error) }))
  /** On a flow page the menu keeps the test ids of the ⋮⋮ menu it replaces. */
  const flowId = !isFree && single ? single.entity_id : null
  const published = usePublishedActions(single?.type_id === 'buckyos.container' ? single.entity_id : null)
  if (single && policy.select) {
    const context = selectedBlock.context
    // a control declares its actions and properties as a Block type does (its container is the Block)
    const definition = selectedBlock.resolution?.ok ? context?.definition : single.type_id === 'buckyos.container' ? controlBlockDefinition(single.kind) : undefined
    const source = subject?.source_id ? store.outline.get(subject.source_id) : undefined
    // the type's declared actions and quick properties; a locked object offers reading only (§4.3)
    if (definition && context && !singleLocked) {
      entries.push(...typeEntries(definition, context, store))
      quickTools = quickItems(definition, context, store, isFree && editing === subject?.entity_id)
    }
    // an extension control's declared actions (manifest 4, 控件机制 TODO H2): primary, in the modes they name, to whoever
    // has what they need — also in view mode and before an HTML control runs
    if (!singleLocked && (single.kind === 'composite' || context?.documentDefinition)) {
      const host: ActionHost = single.kind === 'composite'
        ? { instanceId: single.entity_id, mode, title: single.title ?? store.outline.get(single.def_id ?? '')?.title ?? single.entity_id, defaults: (store.outline.get(single.def_id ?? '')?.config_defaults ?? {}) as Record<string, Json>, openEntity: ui.openEntity }
        : { instanceId: single.entity_id, mode, title: context?.documentDefinition?.title ?? single.title ?? single.entity_id, defaults: configDefaults(context?.documentDefinition?.config_schema), openEntity: ui.openEntity, activate: context?.activateEditor }
      const defId = single.kind === 'composite' ? single.def_id ?? '' : context?.payload.def_ref?.entity_id ?? ''
      const declared = declaredActions(single.kind === 'composite' ? store.outline.get(single.def_id ?? '')?.def_actions : context?.documentDefinition?.actions)
      for (const a of declared) {
        if (!actionOffered(a, mode, single.capabilities)) continue
        entries.push({ id: `ext-action-${a.id}`, actionId: `ext.${defId}.${a.id}`, group: 'type', label: a.title, icon: iconByName(a.icon), primary: declaredPrimary(a),
          run: () => { void runAction(store, host, a).catch(actionFailed) } })
      }
    }
    // what a control's body offers (a data control's view menu)
    if (!singleLocked) for (const a of published) entries.push({ id: `control-${a.id}`, actionId: `block.${single.kind}.${a.id}`, group: 'type', label: a.label, icon: a.icon, primary: a.primary, active: a.checked, disabled: a.disabled, run: a.run })
    if (single.kind === 'group' && canLayout && !singleLocked) entries.push({ id: 'ungroup', actionId: 'block.ungroup', group: 'arrange', icon: Ungroup, label: t('aiworkspace.canvas.ungroup'), key: 'Ctrl+Shift+G', primary: mode === 'edit', run: ungroup })
    // a pinned node of another view goes back to the control's layout (§5.5); a text node has the tool on its toolbar
    const pin = laid.get(single.entity_id)?.node?.pinned && single.view_type !== 'mindnode' ? single.entity_id : null
    if (pin && canLayout && !singleLocked) entries.push({ id: 'mindmap-auto', actionId: 'block.mindmap.auto', group: 'type', label: t('aiworkspace.mindmap.backToLayout'), run: () => { void store.submit({ editId: `layout:${pin}`, label: t('aiworkspace.mindmap.backToLayout'), operations: resetLayoutOps(store, [pin]) }) } })
    // a rich text's lists as a mind map beside it (脑图方案 §8)
    if (single.view_type === 'richtext' && source && insertReason === null) entries.push({ id: 'mindmap-from-list', actionId: 'block.richtext.to-mindmap', group: 'type', label: t('aiworkspace.mindmap.fromList'), testId: flowId ? `aiws-to-mindmap-${flowId}` : undefined, run: () => { void richtextToMindmap(store, isFree ? laid : null, single, surfaceId).then((id) => { if (id && isFree) setSelectionState(new Set([id])) }) } })
    // open: expand (the data's own editor, a control's page, an asset's preview), properties
    // a phone opens the data's standard editor full screen (§6.4); a data control's page and an asset's preview as anywhere
    const fullScreen = phone && source && !source.deleted && single.type_id === 'buckyos.cell' && PHONE_EDITORS.has(source.type_id)
    const expand = floating.roots.some((r) => r.entity_id === single.entity_id && r.placement.viewport.fill) ? () => floating.locate(single.entity_id) : fullScreen ? () => setExpanded({ cellId: single.entity_id, sourceId: source.entity_id }) : expandOf(store, single, source, ui.openEntity, ui.openDocument)
    if (expand) entries.push({ id: 'expand', actionId: 'block.expand', group: 'open', icon: Expand, label: t('aiworkspace.blockui.expand'), run: expand })
    if (single.parent_id === surfaceId && viewportAllowed(single)) {
      const pinned = Boolean(single.placement?.viewport)
      if (mode === 'edit') entries.push({ id: 'viewport', actionId: 'block.viewport', group: 'open', testId: 'aiws-menu-viewport',
        label: t(pinned ? 'aiworkspace.float.unpin' : 'aiworkspace.float.pin'),
        disabled: !floating.supported ? t('aiworkspace.float.version') : !floating.editable(single) ? t(singleLocked ? 'aiworkspace.blockui.locked' : 'aiworkspace.canvas.reason.noLayoutPermission') : false,
        run: () => {
          if (pinned) floating.save(single, null)
          else { setPinForm(single.entity_id); openProperties(single.entity_id) }
        } })
      if (isFloating(single)) entries.push({ id: 'hide-floating', actionId: 'block.hide-floating', group: 'open', label: t('aiworkspace.float.hide'),
        run: () => { floating.hide(single.entity_id); setSelectionState(new Set()); setEditingState(null) } })
    }
    entries.push({ id: 'inspector', actionId: 'block.properties', group: 'open', icon: SlidersHorizontal, label: t('aiworkspace.canvas.inspector.title'), key: 'F2', testId: flowId ? `aiws-inspect-${flowId}` : undefined, run: () => openProperties(single.entity_id) })
    const link = typeof selectedBlock.context?.payload.config?.link === 'string' ? selectedBlock.context.payload.config.link : ''
    if (link && selectedBlock.context) { const ctx = selectedBlock.context; entries.push({ id: 'open-link', actionId: 'block.open-link', group: 'open', icon: Link2, label: t('aiworkspace.blockui.openLink'), run: () => openLink(ctx, link) }) }
    // collaborate
    if (isFree && policy.annotate && single.view_type === 'note' && source?.created_by === store.session.principal && !source?.target_id) {
      entries.push({ id: 'attach', actionId: 'block.note.attach', group: 'collab', label: t('aiworkspace.blocks.note.attachTo'), run: () => { setAttach(single); setAnnotatePick(true) } })
    }
    if (policy.annotate && single.type_id === 'buckyos.cell' && single.view_type !== 'note' && ui.annotate) entries.push({ id: 'annotate', actionId: 'block.comment', group: 'collab', common: true, icon: MessageSquarePlus, label: t('aiworkspace.blocks.note.attach'), run: annotateSelection })
    // relations: link, data and dependencies, another view, permissions
    entries.push({ id: 'copy-link', actionId: 'block.copy-link', group: 'relate', icon: Link2, label: t('aiworkspace.blockui.copyLink'), run: () => copyBlockLink(store, surface, single.entity_id) })
    if (source) entries.push({ id: 'relations', actionId: 'block.relations', group: 'relate', label: t('aiworkspace.canvas.relations'), run: () => shell.setSide('relations') })
    if (source && canLayout && !singleLocked) entries.push({ id: 'add-view', actionId: 'block.add-view', group: 'relate', label: t('aiworkspace.canvas.addView'), run: () => setPicker({ kind: 'add-view' }) })
    const manage = single.capabilities.includes('manage')
    entries.push({ id: 'permissions', actionId: 'block.permissions', group: 'relate', icon: Shield, label: t(manage ? 'aiworkspace.blockui.permissions' : 'aiworkspace.blockui.myPermissions'),
      run: () => { if (!openPermissions(store, { entityId: single.entity_id, dataId: source?.entity_id ?? null, readOnly: !manage })) shell.openPermissions() } })
  }
  if (selection.size > 1 && canLayout) entries.push({ id: 'group', actionId: 'block.group', group: 'arrange', icon: Group, label: t('aiworkspace.canvas.group'), key: 'Ctrl+G', primary: mode === 'edit', run: group })
  // the selection as a composite control: its definition in the user's home, built, and an instance in its place
  if (selection.size > 0 && !isFloating(single) && isFree && canLayout && mode === 'edit' && !phone && !nodesSelected && insertReason === null && store.session.status().kind === 'live') {
    entries.push({ id: 'define-control', actionId: 'block.define-control', group: 'arrange', label: t('aiworkspace.ext.define.action'), run: () => setDefining(topLevel(laid, selection).filter((id) => !isConnector(laid.get(id)?.entity))) })
  }
  if (selection.size > 0 && policy.layout && mode === 'edit') {
    const lockReason = lockable ? false : t('aiworkspace.blocks.noPermission')
    entries.push(allLocked
      ? { id: 'unlock', actionId: 'block.unlock', group: 'arrange', common: lockable, icon: LockOpen, label: t('aiworkspace.canvas.lock.unlock'), disabled: lockReason || (lockedHere ? false : t('aiworkspace.canvas.lock.groupLocked')), run: () => { void setLocked(topIds, false) } }
      : { id: 'lock', actionId: 'block.lock', group: 'arrange', common: lockable, icon: Lock, label: t('aiworkspace.canvas.lock.lock'), disabled: lockReason, run: () => { void setLocked(topIds, true) } })
  }
  if (wishEntry && selection.size > 0 && single?.view_type !== 'wish' && policy.insert && insertReason === null && !allLocked) entries.push({ id: 'ai', actionId: 'block.ai', group: 'collab', common: true, icon: Sparkles, label: t('aiworkspace.canvas.wish.forSelection'), ai: true, run: () => pickEntry(wishEntry) })
  // clipboard (a phone has no copy and cut)
  if (selection.size > 0 && policy.select && !phone) {
    entries.push({ id: 'copy', actionId: 'block.copy', group: 'clipboard', label: t('aiworkspace.canvas.clipboard.copy'), key: 'Ctrl+C', run: copy.run })
    if (policy.layout && !allLocked) entries.push({ id: 'cut', actionId: 'block.cut', group: 'clipboard', label: t('aiworkspace.canvas.clipboard.cutAction'), key: 'Ctrl+X', disabled: cut.reason ?? false, run: cut.run })
  }
  if (selection.size > 0 && policy.insert && !allLocked) {
    const shown = single?.view_type === 'richtext' ? store.outline.get(single.source_id ?? '') : undefined
    const document = readableSource(shown) && shown.type_id === 'buckyos.richtext' ? shown : null
    const reason = insertReason ?? (layoutable.length > 0 ? false : t('aiworkspace.canvas.reason.noLayoutPermission'))
    entries.push(selectionControl?.nodeId
      ? { id: 'mindmap-duplicate', actionId: 'block.duplicate', group: 'clipboard', label: t('aiworkspace.mindmap.duplicate'), key: 'Ctrl+D', disabled: reason, run: () => { void duplicateNode(selectionControl.nodeId!) } }
      : { id: 'duplicate', actionId: 'block.duplicate', group: 'clipboard', label: t(document ? 'aiworkspace.documents.makeCopy' : 'aiworkspace.blockui.duplicate'), disabled: reason, run: () => { void duplicateSelection(document ? { source: document, separate: true } : undefined) } })
    if (document && single) {
      entries.push({ id: 'document-again', actionId: 'block.richtext.show-again', group: 'clipboard', label: t('aiworkspace.documents.placeAgain'), disabled: reason, run: () => { void duplicateSelection({ source: document, separate: false }) } })
      if (single.capabilities.includes('update') && placesOf(store, document.entity_id).length > 1) entries.push({ id: 'document-separate', actionId: 'block.richtext.separate', group: 'clipboard', label: t('aiworkspace.documents.separate'), disabled: insertReason ?? false, run: () => { void separateDocuments(store, [single.entity_id], surface.content_folder_id ?? 'data') } })
      if (canCreateSurfaces) entries.push({ id: 'document-canvas', actionId: 'block.richtext.canvas', group: 'clipboard', label: t('aiworkspace.documents.growCanvas'), disabled: readOnlyReason ?? false, run: () => { void growCanvas(single, document) } })
    }
  }
  if (layoutable.length > 0 && !allLocked) {
    if (!nodesSelected && (isFree || isFloating(single))) entries.push({ id: 'front', actionId: 'block.front', group: 'arrange', label: t('aiworkspace.canvas.order.front'), key: 'Ctrl+]', run: () => reorder('front') }, { id: 'back', actionId: 'block.back', group: 'arrange', label: t('aiworkspace.canvas.order.back'), key: 'Ctrl+[', run: () => reorder('back') })
    // a flow page moves a Block up and down among its siblings (流式页交互改进 §2.4)
    if (flowId && single && !isFloating(single)) {
      const siblings = flowChildren(store, single.parent_id ?? surfaceId, floating.device)
      const at = siblings.findIndex((e) => e.entity_id === single.entity_id)
      entries.push(
        { id: 'up', actionId: 'block.move-up', group: 'arrange', label: t('aiworkspace.canvas.flow.moveUp'), key: 'Ctrl+Shift+↑', testId: `aiws-up-${flowId}`, disabled: at <= 0 ? t('aiworkspace.blockui.atTop') : false, run: () => moveInFlow(store, single, -1, floating.device) },
        { id: 'down', actionId: 'block.move-down', group: 'arrange', label: t('aiworkspace.canvas.flow.moveDown'), key: 'Ctrl+Shift+↓', testId: `aiws-down-${flowId}`, disabled: at < 0 || at >= siblings.length - 1 ? t('aiworkspace.blockui.atBottom') : false, run: () => moveInFlow(store, single, 1, floating.device) },
      )
    }
    if (canLayout && surfacesOf(store).length > 1 && !nodesSelected) entries.push({ id: 'move-surface', actionId: 'block.move-to-canvas', group: 'arrange', label: t('aiworkspace.canvas.moveToCanvasMenu'), run: () => setPicker({ kind: 'move-surface' }) })
  }
  if (selection.size > 0 && policy.layout) {
    const deleteReason = layoutable.length === 0 ? t('aiworkspace.canvas.reason.noLayoutPermission') : allLocked ? t('aiworkspace.canvas.lock.groupLocked') : false
    const testId = flowId ? (single?.kind === 'group' ? `aiws-delete-group-${flowId}` : `aiws-delete-block-${flowId}`) : undefined
    entries.push({ id: 'delete', actionId: 'block.delete', group: 'delete', danger: true, label: t(flowId && single?.kind === 'group' ? 'aiworkspace.canvas.flow.deleteGroup' : 'aiworkspace.common.delete'), key: 'Delete', testId, disabled: deleteReason, run: () => { void deleteSelection() } })
  }
  // the toolbar: the Editor's tools (while editing) | primary actions | quick properties | common
  const editorItems = subject && editing === subject.entity_id ? toolbarSink.items() : []
  const nearItems: ToolbarItem[] = []
  const primaryTools = entries.filter((e) => e.primary).map(toolOf)
  for (const part of [editorItems, primaryTools, quickTools, entries.filter((e) => e.common).map(toolOf)]) {
    if (part.length === 0) continue
    if (nearItems.length > 0) nearItems.push({ kind: 'separator', id: `sep-${nearItems.length}` })
    nearItems.push(...part)
  }
  // a phone's menu is a sheet that scrolls: nothing folds there
  const moreItems = menuItemsOf(entries, 'near', !phone)

  // ---- context menu items: a Block's whole menu, or the blank spot's (quick inserts, paste, fit, page settings)
  const blankMenuItems = ({ world, parentId }: MenuState): MenuItem[] => {
    const items: MenuItem[] = []
    const existingNote = { id: 'existing-note', label: t('aiworkspace.blocks.note.existing'), icon: isFree ? StickyNote : undefined, run: () => pickExisting(parentId ?? surfaceId, undefined, world) }
    if (insertReason === null) {
      const layout: MenuItem[] = []
      const data: MenuItem[] = []
      for (const entry of registryEntries()) {
        if (!entry.catalog.standard || entry.catalog.needs !== 'none') continue
        const id = entryId(entry)
        const group = !isFree || entry.group === 'text' || id === 'shape' ? items : entry.group === 'layout' ? layout : data
        group.push({
          id: `insert-${id}`, label: isFree ? entry.title : t('aiworkspace.canvas.insertNamed', { name: entry.title }),
          icon: isFree ? ENTRY_ICONS[id] ?? controlRegistry.get(entry.definition.type)?.icon : undefined,
          run: () => { if (entry.definition.type === 'note') addNote(world, parentId); else void insert({ entry }, world, parentId) },
        })
      }
      const catalog = { id: 'catalog', label: t('aiworkspace.canvas.menu.insertObject'), icon: isFree ? Grid2X2 : undefined, run: () => openCatalog('all', undefined, world, parentId) }
      const addData = { id: 'add-data', label: t('aiworkspace.canvas.menu.addExisting'), icon: isFree ? Database : undefined, run: () => openCatalog('existing', undefined, world, parentId) }
      if (isFree) {
        if (layout.length) items.push({ id: 'insert-layout', label: t('aiworkspace.canvas.menu.drawingLayout'), icon: LayoutDashboard, items: layout })
        if (data.length) items.push({ id: 'insert-data', label: t('aiworkspace.canvas.menu.dataAi'), icon: Database, items: data })
        items.push(catalog, { id: 'sep-existing', separator: true })
        items.push(noteReason === null ? { id: 'reuse', label: t('aiworkspace.canvas.menu.reuse'), icon: Layers, items: [existingNote, addData] } : addData)
      } else {
        if (noteReason === null) items.push(existingNote)
        items.push({ id: 'insert-group', label: t('aiworkspace.canvas.insertGroup'), run: () => insertGroup(parentId ?? surfaceId) }, catalog, addData)
      }
    } else if (noteReason === null) {
      items.push(existingNote, { id: 'insert-note', label: t(policy.insert ? 'aiworkspace.canvas.menu.insertNote' : 'aiworkspace.canvas.menu.addNote'), icon: isFree ? Plus : undefined, run: () => addNote(world, parentId) })
    }
    if (paste.reason === null) items.push({ id: 'paste', label: t('aiworkspace.canvas.clipboard.paste'), icon: isFree ? ClipboardPaste : undefined, run: () => pasteCommand(world) })
    if (items.length) items.push({ id: 'sep', separator: true })
    if (isFree) items.push({ id: 'fit', label: t('aiworkspace.canvas.menu.fitAll'), icon: Expand, run: fitAll })
    items.push({ id: 'page-settings', label: t('aiworkspace.blockui.pageSettings'), icon: isFree ? SlidersHorizontal : undefined, run: () => openProperties(null) })
    return items
  }
  const blockMenu = menu?.blockId ? menuItemsOf(entries, 'menu', !phone) : []
  const menuItems = !menu ? [] : menu.editor ? [...menu.editor, ...(single?.entity_id === menu.blockId && blockMenu.length ? [{ id: 'sep-block', separator: true }, { id: 'block-menu', label: t('aiworkspace.richtext.menu.block'), items: blockMenu }] : [])]
    : menu.blockId ? blockMenu : blankMenuItems(menu)

  // several selected: the first one stands for the layout (the panel shows only the lock of them all)
  const panelSubject = subject ?? selectedEntities[0]
  const subjectLaid = panelSubject ? laid.get(single?.entity_id ?? panelSubject.entity_id) : undefined
  const panelLayout: PanelLayout | null = panelSubject ? {
    laid: subjectLaid,
    reason: !policy.layout ? t(mode === 'view' ? 'aiworkspace.canvas.inspector.viewReadOnly' : 'aiworkspace.canvas.inspector.presentationReadOnly')
      : !canLayoutBlock(single?.entity_id ?? panelSubject.entity_id) ? t('aiworkspace.canvas.reason.noLayoutPermission') : subjectLaid?.locked ? t('aiworkspace.blockui.locked') : null,
    place: (placement) => { const id = single?.entity_id ?? panelSubject.entity_id; commitLayout([{ id, placement }]) },
    setLocked: lockable && mode === 'edit' ? (locked) => { void setLocked(topIds, locked) } : null,
  } : null
  const propertyPanel = propsShown ? (
    <PropertyPanel viewportFields={single && single.parent_id === surfaceId && viewportAllowed(single)
      ? <ViewportFields key={`${single.entity_id}:${single.struct_rev}:${pinForm}`} root={single} floating={floating} initialOpen={pinForm === single.entity_id} /> : null}
      subject={selection.size === 0 ? null : subject ?? selectedEntities[0] ?? null} count={selection.size} selected={selectedEntities.map((e) => e.entity_id)} context={selection.size === 1 ? panelBlock.context : null} resolved={Boolean(panelBlock.resolution?.ok)}
      registryVersion={panelBlock.registryVersion} mode={phoneWrites ? 'edit' : mode} surface={surface} isFree={isFree} layout={panelLayout} anchor={propsAnchor} area={viewportSize} insets={insets}
      pinned={panelPinned} pinAt={typeof panelPref?.x === 'number' && typeof panelPref.y === 'number' ? { x: panelPref.x, y: panelPref.y } : null} phone={phone}
      onPin={(pinned) => { void prefs.set({ [PROPS_PANEL_KEY]: pinned ? { ...(panelPref ?? {}), pinned: true } : null }) }}
      onMove={(at) => { void prefs.set({ [PROPS_PANEL_KEY]: { pinned: true, ...at } }) }}
      onClose={() => setPropsFor(null)} />
  ) : null
  /** The Block menu at the selection (Shift+F10, the menu key): below the near toolbar's place, or the flow Block's top. */
  const openSelectionMenu = () => {
    if (!single) return
    const b = isFree ? boundsOf(laid, selection) : null
    const r = floating.boxes.get(single.entity_id) ?? (b ? camera.rectToScreen(b) : (() => {
      const el = mainRef.current?.querySelector<HTMLElement>(`[data-flow-item][data-cell-id="${single.entity_id}"]`)
      const area = mainRef.current?.getBoundingClientRect()
      if (!el || !area) return null
      const box = el.getBoundingClientRect()
      return { x: box.left - area.left, y: box.top - area.top, w: box.width, h: 0 }
    })())
    if (r) setMenu({ trigger: document.activeElement instanceof HTMLElement ? document.activeElement : undefined, at: { x: Math.round(r.x + 8), y: Math.round(r.y + Math.min(r.h, 40) + 8) }, world: null, blockId: single.entity_id })
  }
  /** A canvas for a document that has outgrown its Block: it shows the same text, more can be put around it. */
  const growCanvas = async (cell: EntityEnvelope, document: EntityEnvelope) => {
    const made = canvasOfDocumentOps(store, document.entity_id, documentTitle(store, cell, document))
    const outcome = await store.submit({ editId: `document-canvas:${made.surfaceId}`, label: t('aiworkspace.documents.growCanvas'), operations: made.operations })
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') shell.selectSurface(made.surfaceId)
  }
  /** Duplicate the selection beside itself (a flow page: right after the Block). */
  const duplicateSelection = async (document?: { source: EntityEnvelope; separate: boolean }) => {
    if (document) await RichTextCollab.settled(store, document.source.entity_id)
    const clip = await makeClip(store, surfaceId, laid, selection, 'copy')
    if (!clip) return
    const c = camera.center
    const into = !isFree && single?.parent_id && !isFloating(single) ? { parentId: single.parent_id, after: single.entity_id } : undefined
    const { operations: copied, newIds, refused } = pasteOperations(store, clip, { surfaceId, isFree, at: isFree ? { x: clip.bounds.x + 24, y: clip.bounds.y + 24 } : null, center: camera.toWorld(c.x, c.y), into })
    if (refused) { store.notify('info', refused); return }
    const operations = document ? duplicateAs(store, copied, document.source, surface.content_folder_id ?? 'data', document.separate) : copied
    if (into) for (const op of operations) delete (op as { placement?: unknown }).placement
    const outcome = await store.submit({ editId: `duplicate:${randomId().slice(0, 8)}`, label: t('aiworkspace.blockui.duplicateLabel', { count: newIds.length }), operations })
    if ((outcome.status === 'accepted' || outcome.status === 'saved_locally') && isFree) setSelectionState(new Set(newIds))
  }

  useLayoutEffect(() => { blockUiRef.current = { openProperties, openSelectionMenu } })

  /** The Block's whole menu from a button (a phone's context window, its full-screen editor): a sheet there. */
  const menuFrom = (anchor: HTMLElement, blockId: string) => {
    if (selection.size !== 1 || !selection.has(blockId)) setSelectionState(new Set([blockId]))
    const area = mainRef.current?.getBoundingClientRect()
    const r = anchor.getBoundingClientRect()
    setMenu({ trigger: anchor, at: { x: Math.round(r.left - (area?.left ?? 0)), y: Math.round(r.bottom - (area?.top ?? 0)) }, world: null, blockId })
  }
  // a Block's content asks for its menu (a data control's title row ⋯): the same menu, here
  const menuFromRef = useRef(menuFrom)
  /** The menu an Editor opens from its text: its own items, then the Block's menu under "文档块". */
  const editorMenu: EditorMenuHost = ({ blockId, at, items, trigger }) => {
    if (store.outline.get(blockId)?.type_id !== 'buckyos.cell') return false
    if (selection.size !== 1 || !selection.has(blockId)) setSelectionState(new Set([blockId]))
    const area = mainRef.current?.getBoundingClientRect()
    setMenu({ trigger, at: { x: Math.round(at.x - (area?.left ?? 0)), y: Math.round(at.y - (area?.top ?? 0)) }, world: null, blockId, editor: items })
    return true
  }
  const editorMenuRef = useRef(editorMenu)
  const editorMenuHost = useCallback<EditorMenuHost>((request) => editorMenuRef.current(request), [])
  useLayoutEffect(() => { menuFromRef.current = menuFrom; editorMenuRef.current = editorMenu })
  useEffect(() => onOpenBlockMenu(store, (blockId, anchor) => menuFromRef.current(anchor, blockId)), [store])
  /** A phone's context window of the selected Block (UI 框架 PRD §6.4), in place of the near toolbar. */
  const contextWindow = (bbox: Rect) => {
    if (!single || inkTool || expanded) return null
    const definition = selectedBlock.resolution?.ok ? selectedBlock.context?.definition : undefined
    const source = subject?.source_id ? store.outline.get(subject.source_id) : undefined
    const control = controlRegistry.get(single.kind)
    const icon = definition?.icon ?? ENTRY_ICONS[single.view_type ?? ''] ?? control?.icon ?? Square
    return <ContextWindow bbox={bbox} viewport={viewportSize} insets={insets} icon={icon} typeTitle={definition?.title ?? control?.title ?? ''}
      title={single.title ?? source?.title ?? source?.name ?? ''} entries={entries} onMore={(anchor) => menuFrom(anchor, single.entity_id)} />
  }

  const near = (bbox: Rect) => phone ? contextWindow(bbox) : <NearToolbar bbox={bbox} items={nearItems} more={moreItems} viewport={viewportSize} insets={insets} />
  const annotateCommand = {
    reason: !canComment ? t('aiworkspace.canvas.annotate.noPermission') : !policy.annotate ? t('aiworkspace.canvas.annotate.notInMode') : null,
    active: annotatePick,
    run: () => {
      if (single?.view_type === 'note' && single.source_id) { ui.showAnnotations(single.source_id, undefined, 'reply'); return }
      if (single && single.view_type !== 'note') { annotateSelection(); return }
      setAttach(null)
      setAnnotatePick((value) => !value)
      shell.setSide('annotations')
    },
  }
  const commands: CanvasCommands = {
    readingStyle: available && (!settings.writeReason || surface.capabilities.includes('structure')) ? () => setStyling(true) : undefined,
    canvasLayout: reading ? toggleReading : undefined,
    isFree, insertReason, noteReason: toolNoteReason, floatingObjects: floating.roots.length ? () => floating.setList(true) : undefined,
    insert: (entry) => {
      if (entry.definition.type === 'connector' && isFree) pickEntry(entry)
      else if (entry.catalog.needs === 'none') void insert({ entry }, null)
      else openCatalog(entry.group === 'extension' ? 'extension' : 'all', entry.key)
    },
    openCatalog: (tab, key) => openCatalog(tab, key),
    copy, cut, paste, remove,
    importDrawio: importCommand,
    importPdf: importPdfCommand,
    importOffice: importOfficeCommand,
    importTable: importTableCommand,
    exportDrawio: exportCommand,
    view: isFree && !reading ? { camera, fitAll, fitSelection, hasSelection: selection.size > 0 } : null,
    canvasTabs: CANVAS_SIDE_TABS,
    addNote: { reason: noteReason, run: () => addNote(null) },
    comment: annotateCommand,
    ink: phone && isFree ? { reason: inkAllowed ? null : phoneInkReason, run: () => chooseTool('pen') } : null,
  }
  const sideContent = (tab: SideTab) => {
    switch (tab) {
      // properties are the floating properties panel now (UI 框架 PRD §10.2)
      case 'inspector': return null
      case 'relations': return single?.source_id ? <RelationsPanel entityId={single.source_id} /> : <div className="aiws-muted">{t('aiworkspace.canvas.side.noDataSelection')}</div>
      case 'annotations': return ui.openedDocument ? null : <AnnotationsPanel parentId={surface.content_folder_id ?? null} noteDraft={noteDraft ? { save: saveNoteDraft, start: noteDraft.start, cancel: () => setNoteDraft(null) } : null}
        existing={existing && { structure: !!store.outline.get(existing.parent)?.capabilities.includes('structure'), cancel: () => setExisting(undefined), pick: (sourceId) => {
          if (store.outline.get(existing.parent)?.kind === STICKY_NOTE_WALL) { void putOnWall(sourceId, existing.parent); return }
          if (noteEntry) void insert({ entry: noteEntry, sourceId }, existing.world ?? null, existing.parent, undefined, existing.after).then((ok) => {
            if (ok) { setExisting(undefined); setSide(null); ui.showAnnotations(sourceId) }
          })
        } }} />
    }
  }
  const sideTabs = CANVAS_SIDE_TABS
  const clipIds = cutRecord && cutRecord.scope?.workspaceId === store.session.workspaceId ? [...cutRecord.remaining].filter((id) => laid.has(id)).join(',') : ''
  const cutIds = useMemo(() => (clipIds ? new Set(clipIds.split(',')) : undefined), [clipIds])

  const placingTitle = placing?.entry.title ?? ''
  return (
    <WallContext.Provider value={{
      surfaceId, widths, locate, fullscreen: floating.fullscreen, canPost: !noteReason && canComment,
      canArrange: (policy.annotate || policy.layout) && !readOnlyNow,
      compose: wall => openDraft({ start: { wall } }), reuse: wall => pickExisting(wall),
      discuss: (cell, reply) => {
        if (!cell.source_id || !cell.parent_id) return
        setThread({ cell: cell.entity_id, wall: cell.parent_id, source: cell.source_id })
        ui.showAnnotations(cell.source_id, undefined, reply ? 'reply' : undefined)
      },
    }}>
    <CanvasOutlineContext.Provider value={shell.phone ? canvasOutline : null}>
    <BudgetContext.Provider value={budget}>
    <ThemeContext.Provider value={theme}>
    <RunModeContext.Provider value={runContext}>
    <EditorMenuContext.Provider value={editorMenuHost}>
      <div className="aiws-canvas-view" data-testid="aiws-canvas-view" data-mode={mode} inert={!!ui.annotationFilter || onWall}>
        <div className="aiws-canvas-body" ref={hostRef} data-testid="aiws-canvas-body">
          <div ref={mainRef} style={themeStyle} data-themed={!!Object.keys(themeStyle).length || undefined} data-fullscreen={floating.fullscreen || undefined} data-edge-to-edge={floating.edges || undefined} data-reading={reading || undefined} className={`aiws-canvas-main${shell.prefs.grid ? '' : ' no-grid'}${showObjectToolbar && !collapsed ? ' has-left-tools' : ''}`}
            onContextMenuCapture={(event) => {
              if (!placing || event.button !== 2) return
              if (!(event.target as Element).closest('.aiws-canvas, .aiws-floating-frame')) return
              event.preventDefault()
              event.stopPropagation()
              setPlacing(null)
            }}
            // a drop takes what a paste takes, at the drop point (剪贴板规范 §4): dragover looks at the types only; a drop an
            // inner target claimed (a text editor, a directory editor) is not taken again
            onDragOver={(event) => {
              if (reading || event.defaultPrevented) return
              const types = transferTypes(event.dataTransfer)
              const content = types.includes('files') || mayCarryContentRefs(types) || types.includes('text/plain')
              if ((content && (insertReason === null || importReason === null)) || (types.includes(SHAPE_DRAG_TYPE) && insertReason === null)) { event.preventDefault(); event.dataTransfer.dropEffect = 'copy' }
            }}
            onDrop={(event) => {
              if (reading || event.defaultPrevented) return
              const r = mainRef.current?.getBoundingClientRect()
              const at = isFree && r ? camera.toWorld(event.clientX - r.left, event.clientY - r.top) : null
              const libraryDrop = event.dataTransfer.getData(SHAPE_DRAG_TYPE)
              if (libraryDrop) { event.preventDefault(); void dropLibraryShape(libraryDrop, at); return }
              const reader = readTransferEvent(event.dataTransfer)
              if (reader.snapshot.types.length === 0) return
              event.preventDefault()
              void pasteFrom(reader, at)
            }}>
            {reading ? <ReadingSurface style={themeStyle} surface={surface} layout={layout} target={body} mode={mode} positions={positions}/> : isFree ? (
              <EditorToolbarContext.Provider value={toolbarSink}>
              <RenderHost surfaceId={surfaceId} mode={mode} camera={camera} laid={laid} index={index} selection={selection} onSelectionChange={setSelection} editing={editing} onEditingChange={setEditing} typeInto={editing ?? typable} onTyped={typeInto}
                canLayout={canLayoutBlock} canMoveNote={canMoveNote} onCommitLayout={commitLayout} onMoveNodes={moveNodes} onOpenEntity={ui.openEntity} gesturesPaused={Boolean(menu || picker || catalog || overlayOpen)} hidden={timedHidden.size ? timedHidden : undefined}
                tool={tool} placing={placing ? { ...entrySize(placing.entry), label: placingTitle } : null}
                ink={inkTool ? { style: inkStyleOf(inkPrefs), touchLock: inkPrefs.touchLock, control: inkControl, fingers: phone && !penSeen } : null}
                onPlace={(world) => {
                  const request = placing
                  setPlacing(null)
                  // the tool button keeps no focus: typing goes to the placed object (标准对象的交互改进 §4.4)
                  if (document.activeElement instanceof HTMLElement && document.activeElement.closest('.aiws-panel')) document.activeElement.blur()
                  if (request) void insert(request, world)
                }}
                onContextMenu={(point, blockId) => { if (!policy.select && !policy.insert) return; setMenu({ at: { x: point.screenX, y: point.screenY }, world: { x: point.worldX, y: point.worldY }, blockId }) }}
                cutIds={cutIds} renderNear={(bbox) => nearHost && createPortal(near(bbox), nearHost)}
                background={surfaceLook.background} formOf={(id) => shapeBook.get(store.outline.get(id))} onConnectorCreate={policy.insert && insertReason === null ? createConnector : undefined} onConnectorChange={changeConnector} />
              <WishLinks mode={mode} camera={camera} laid={laid} />
              </EditorToolbarContext.Provider>
            ) : (
              <div className={'aiws-flow-host' + (Object.keys(themeStyle).length || theme.creators ? ' aiws-themed' : '')} style={themeStyle} data-testid="aiws-flow-host">
                <FlowSurface secondary={secondary} onSecondary={floating.locate} device={floating.device} fullscreen={!!floating.fullscreen} surfaceId={surfaceId} mode={mode} selected={selection} onSelect={setSelection}
                  onInsertMenu={(parentId, at) => setMenu({ at, world: null, blockId: null, parentId })} insertAt={insertFlow} existingNote={pickExisting} insertGroup={insertGroup}
                  onBlockMenu={(id, at) => { setSelection(new Set([id])); setMenu({ at, world: null, blockId: id }) }} />
              </div>
            )}
            <EditorToolbarContext.Provider value={toolbarSink}>
              {!reading && <FloatingBlocks secondary={secondary} floating={floating} mode={mode} design={mode === 'edit' && !runMode.interactive} app={isAppMode(toolbar)}
                selected={single?.entity_id ?? null} editing={editing} edit={setEditing} select={(id) => setSelection(new Set(id ? [id] : []))}
                menu={(id, el) => menuFrom(el, id)} properties={openProperties} near={near} />}
            </EditorToolbarContext.Provider>
            {available && (reading || (!isFree && !!layout.nav.length)) && <ReadingNav id={surfaceId} layout={layout} target={body}
              change={phone && layout.nav.length && !isAppMode(toolbar) ? undefined : commands.canvasLayout}
              customize={phone && layout.nav.length && !isAppMode(toolbar) ? undefined : commands.readingStyle}/>}
            {available && !reading && layout.regions.length > 0 && <button className="aiws-reading-enter" type="button" data-testid="aiws-reading-enter" onClick={toggleReading}>{t('aiworkspace.canvas.reading.enter')}</button>}
            {available && !reading && <SurfaceParams surfaceId={surfaceId}/>}
            {styling && <ReadingSettings surface={surface} onClose={() => setStyling(false)}/>}
            {!floatingWall && (quick?.items?.some(item => item.action !== 'note' || item.target) && quick?.items && quick.relation !== 'hide' && policy.annotate ?
              <QuickActions key={surfaceId} selection={quick.selection} surfaceId={surfaceId} canNote={!noteReason && canComment}
                params={pageParams.loading || pageParams.error ? undefined : pageParams.values} items={quick.items} onNote={start => openDraft({ start })}/> :
              quickNote && quick?.relation !== 'hide' && !noteReason && canComment && <button type="button" className="aiws-note-start is-primary" data-testid="aiws-start-note" title={t('aiworkspace.blocks.note.start')} aria-label={t('aiworkspace.blocks.note.start')}
              onClick={() => openDraft({ start: quickNote.args ?? {} })}><Plus size={24} aria-hidden="true" /></button>)}
            <div className="aiws-near-host" ref={setNearHost} />
            {mode === 'presentation_edit' && (isFree
              ? <PathEditor surface={surface} camera={camera} laid={laid} />
              : (
                <div className="aiws-presentation-placeholder" role="status" data-testid="aiws-presentation-placeholder">
                  <b>{t('aiworkspace.canvas.presentation.flowNoPath')}</b>
                  <div>{t('aiworkspace.canvas.presentation.flowNoPathNote')}</div>
                </div>
              ))}
            {shell.guide && <GuideOverlay key={shell.guide.pathId} camera={camera} surfaceId={surfaceId} />}
            <div className="aiws-chrome-top">
              {/* App mode (UI 框架 PRD §4.6): no title zone; whoever may change the layout gets the collapsed ⋯ */}
              {isAppMode(toolbar) ? <AppModeEntry /> : phone ? (
                <PhoneTitle canvas={commands} navigation={{
                  main: mainRef, layout: isFree && !reading ? laid : null, hidden: timedHidden.size ? timedHidden : undefined, floating: floating.roots,
                  selected: selection, locate: (id, target) => {
                    if (!target) { ui.openEntity(id); return }
                    if (floating.fullscreen) exitFullscreen(store, surfaceId)
                    if (!reading) setSelectionState(new Set([id]))
                    requestAnimationFrame(() => target.scrollIntoView({ block: 'start', inline: 'nearest' }))
                  },
                }} />
              ) : <MainToolbar canvas={commands} />}
              {showingSecondary && !phone && <button className="aiws-panel aiws-flow-return" type="button" data-testid="aiws-viewport-exit"
                onClick={floating.back}>{t('aiworkspace.float.exit')}</button>}
              {!phone && !toolbar.collab.hidden && <ViewToolbar canvas={commands} zone={toolbar.collab} />}
            </div>
            {showObjectToolbar && !showingSecondary && (
              <div className="aiws-chrome-left">
                <ObjectToolbar isFree={isFree} tool={tool} onTool={chooseTool} placingKey={placing?.entry.key ?? (tool === 'connector' ? 'block:connector' : null)} insertReason={insertReason} noteReason={toolNoteReason}
                  onPick={pickEntry} onPickFile={(entry, file) => pick({ entry, file })} onOpenCatalog={(tab, key) => openCatalog(tab, key)} collapsed={collapsed} onCollapsed={setCollapsed}
                  runMode={runMode} objects={insertEntries(toolbar.tools)} />
              </div>
            )}
            {inkTool && (
              <ContextZone>
                <InkBar tool={tool === 'eraser' ? 'eraser' : 'pen'} prefs={inkPrefs} onTool={chooseTool} onPrefs={setInkPrefs} onDone={() => chooseTool('select')} penControls={!phone || penSeen} />
              </ContextZone>
            )}
            {(placing || annotatePick || tool === 'connector') && (
              <div className="aiws-hint" role="status" data-testid="aiws-tool-hint">
                {placing ? t('aiworkspace.canvas.hint.place', { name: placingTitle }) : tool === 'connector' ? t('aiworkspace.canvas.hint.connector')
                  : t(phone ? 'aiworkspace.canvas.hint.annotatePhone' : 'aiworkspace.canvas.hint.annotate')}
              </div>
            )}
            {pastedTogether && !placing && !annotatePick && (
              <div className="aiws-hint has-action" role="status" data-testid="aiws-same-document">
                {t('aiworkspace.documents.samePasted')}
                {insertReason === null && <button type="button" data-testid="aiws-same-document-separate" onClick={() => { setSamePasted([]); void separateDocuments(store, samePasted, surface.content_folder_id ?? 'data') }}>{t('aiworkspace.documents.separate')}</button>}
              </div>
            )}
            {nextObject && <ContextMenu at={nextObject.at} onClose={() => setNextObject(null)}
              items={NEXT_OBJECTS.flatMap((type) => { const entry = registryEntries().find((e) => e.definition.type === type && !e.variant); return entry ? [{ id: `next-${type}`, label: entry.title, run: () => insertAtLineEnd(entry) }] : [] })} />}
            {phone && !isFree && !ui.openedDocument && <FormatBar />}
            <StatusDock />
            {expanded && <ExpandView key={expanded.sourceId} target={expanded} onClose={() => setExpanded(null)} menu={() => (single?.entity_id === expanded.cellId ? menuItemsOf(entries.filter((entry) => entry.id !== 'expand'), 'menu') : [])} />}
            {propertyPanel}
            {menu && <ContextMenu at={menu.at} items={menuItems} onClose={() => setMenu(null)} sheet={phone} testId={menu.editor ? 'aiws-text-menu' : menu.blockId && !isFree ? 'aiws-flow-block-menu' : 'aiws-context-menu'} />}
            {asking && (
              <div className="aiws-modal-backdrop" onPointerDown={(event) => { if (event.target === event.currentTarget) answer(null) }}>
                <div className="aiws-dialog" role="dialog" aria-modal="true" aria-label={asking.title} data-testid="aiws-paste-ask" onKeyDown={(event) => { if (event.key === 'Escape') answer(null) }}>
                  <b>{asking.title}</b>
                  {asking.note && <div className="aiws-muted">{asking.note}</div>}
                  <div className="aiws-dialog-actions">
                    {asking.choices.map((choice, i) => <button key={choice.id} type="button" className={i === 0 ? 'is-primary' : undefined} autoFocus={i === 0} data-testid={choice.testId} onClick={() => answer(choice.id)}>{choice.label}</button>)}
                    <button type="button" data-testid="aiws-paste-ask-cancel" onClick={() => answer(null)}>{t('aiworkspace.common.cancel')}</button>
                  </div>
                </div>
              </div>
            )}
            {defining && defining.length > 0 && <DefineControlDialog ids={defining} laid={laid} surfaceId={surfaceId} onClose={() => setDefining(null)} onDone={(ids) => { setDefining(null); setSelectionState(new Set(ids)) }} />}
            {picker && <Picker kind={picker.kind} selection={selectedEntities} surfaceId={surfaceId} onClose={() => setPicker(null)} onPick={(choice) => {
              if (picker.kind === 'move-surface') moveToSurface(choice)
              else if (picker.kind === 'add-view' && single?.source_id) {
                const def = blockRegistry.get(choice)
                if (def?.catalog) void insert({ entry: { key: `block:${def.type}`, definition: def, catalog: def.catalog, title: def.title, group: def.catalog.group }, sourceId: single.source_id }, null)
                setPicker(null)
              }
            }} />}
            {catalog && (() => {
              // for a mind-map node the entry becomes its child: no placing by click, no bulk imports onto the canvas
              const intoNode = catalog.parentId !== undefined && Boolean(laid.get(catalog.parentId)?.node)
              return (
              <InsertCatalog initialTab={catalog.tab} initialKey={catalog.key} canPlace={isFree && !intoNode} onClose={() => setCatalog(null)} onImport={importReason === null && !intoNode ? () => { setCatalog(null); importCommand.run() } : undefined}
                onImportTable={tableReason === null && !intoNode ? () => { setCatalog(null); importTableAt(catalog.world ?? null) } : undefined}
                onImportAssets={insertReason === null && !intoNode ? async (files, folder, signal) => {
                  try {
                    const items = await store.session.importAssets(files, folder, signal)
                    signal.throwIfAborted()
                    const spot = catalog.world ?? centreSpot({ w: 320, h: 240 })
                    const operations = importedAssetOps(store, surface.content_folder_id!, items, { parentId: catalog.parentId ?? surfaceId, free: isFree, ...spot })
                    const result = await store.submit({ editId: randomId('import'), label: t('aiworkspace.data.tree.importFiles'), operations })
                    if (result.status === 'accepted' || result.status === 'saved_locally') setCatalog(null)
                  } catch (error) {
                    if (!signal.aborted) store.notify('error', t('aiworkspace.data.tree.uploadFailed', { error: describeError(error) }))
                  }
                } : undefined} onInsert={(request, how) => {
                const at = catalog.world
                const parentId = catalog.parentId
                setCatalog(null)
                // a table file chosen for the file entry asks: a table, or a file (§5.1)
                const file = request.file
                if (file && request.entry.definition.type === 'asset' && !request.entry.variant && how === 'center' && !(parentId && laid.get(parentId)?.node)) {
                  void file.arrayBuffer().then((buffer) => {
                    const bytes = new Uint8Array(buffer)
                    if (tabularKind(file.name, bytes)) openTableImport({ kind: 'file', name: file.name, bytes }, true, at, file)
                    else void insert(request, at, parentId, undefined, catalog.afterId)
                  })
                  return
                }
                if (how === 'place') pick(request)
                else void insert(request, at, parentId, undefined, catalog.afterId)
              }} />
              )
            })()}
          </div>
          <SidePanel tabs={sideTabs} render={sideContent} />
        </div>
      </div>
      {onWall && <Composer wall start post={saveNoteDraft} cancel={() => setNoteDraft(null)} about={noteDraft?.start?.about} />}
      {ui.annotationFilter && !ui.openedDocument && <Discussion key={ui.annotationFilter} id={ui.annotationFilter} place={placeNote}
        wallActions={note => currentCell && currentCell.source_id === note.entityId && (policy.annotate || policy.layout) &&
          <WallActions note={note} cell={currentCell} surface={surface} width={wallWidth(currentCell.parent_id ?? undefined)}
            locate={() => { ui.showAnnotations(null); locateCell({ cell: currentCell.entity_id }) }} />} />}
    </EditorMenuContext.Provider>
    </RunModeContext.Provider>
    </ThemeContext.Provider>
    </BudgetContext.Provider>
    </CanvasOutlineContext.Provider>
    </WallContext.Provider>
  )
}

function Picker({ kind, selection, surfaceId, onClose, onPick }: { kind: 'add-view' | 'move-surface'; selection: EntityEnvelope[]; surfaceId: string; onClose: () => void; onPick: (id: string) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [chosen, setChosen] = useState('')
  const single = selection[0]
  const source = single?.source_id ? store.outline.get(single.source_id) : undefined
  const renderers = kind === 'add-view' && source ? blockRegistry.forSource(source.type_id).filter((def) => def.create && def.catalog && def.catalog.needs !== 'definition') : []
  const targets = surfacesOf(store).filter((s) => s.entity_id !== surfaceId)
  return (
    <div className="aiws-modal-backdrop" onPointerDown={(event) => { if (event.target === event.currentTarget) onClose() }}>
      <div className="aiws-dialog" role="dialog" aria-modal="true" aria-label={t(kind === 'add-view' ? 'aiworkspace.canvas.picker.addView' : 'aiworkspace.canvas.picker.moveToCanvas')} data-testid={`aiws-picker-${kind}`} onKeyDown={(event) => { if (event.key === 'Escape') onClose() }}>
        {kind === 'add-view' && (
          <>
            <b>{t('aiworkspace.canvas.picker.addViewTitle', { name: source?.title ?? source?.name ?? '' })}</b>
            <div className="aiws-muted">{t('aiworkspace.canvas.picker.addViewNote')}</div>
            <select aria-label={t('aiworkspace.canvas.catalog.renderer')} data-testid="aiws-picker-renderer" value={chosen} onChange={(event) => setChosen(event.target.value)}><option value="">{t('aiworkspace.canvas.picker.chooseRenderer')}</option>{renderers.map((d) => <option key={d.type} value={d.type}>{d.title}</option>)}</select>
            <div className="aiws-dialog-actions"><button type="button" className="is-primary" data-testid="aiws-picker-confirm" disabled={!chosen} onClick={() => onPick(chosen)}>{t('aiworkspace.canvas.picker.add')}</button><button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button></div>
          </>
        )}
        {kind === 'move-surface' && (
          <>
            <b>{t('aiworkspace.canvas.picker.moveTitle', { count: selection.length })}</b>
            <div className="aiws-muted">{t('aiworkspace.canvas.picker.moveNote')}</div>
            <select aria-label={t('aiworkspace.canvas.picker.targetCanvas')} data-testid="aiws-picker-surface" value={chosen} onChange={(event) => setChosen(event.target.value)}><option value="">{t('aiworkspace.canvas.picker.chooseCanvas')}</option>{targets.map((s) => <option key={s.entity_id} value={s.entity_id}>{s.title ?? s.name ?? s.entity_id}</option>)}</select>
            <div className="aiws-dialog-actions"><button type="button" className="is-primary" data-testid="aiws-picker-confirm" disabled={!chosen} onClick={() => onPick(chosen)}>{t('aiworkspace.canvas.picker.move')}</button><button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button></div>
          </>
        )}
      </div>
    </div>
  )
}
