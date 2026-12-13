import { useCallback, useContext, useMemo, useSyncExternalStore } from 'react'
import { num } from '@controls/placement'
import type { BlockDefRead, CellPayload, EntityEnvelope, KeyedContent } from '../../api/types'
import { aiwsT } from '../../i18n'
import { useEntity, useLoad, useReadOnlyReason, useStore, useVersion, useWorkspaceUi } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { RunModeContext } from '../../state/runMode'
import { useFilePicker } from '../shell/filePicker'
import { EditorToolbarContext } from './editorToolbar'
import { blockRegistry, modePolicy, type BlockDefinition, type CanvasMode, type DataState, type RenderContext, type Resolution, type ToolbarItem } from './registry'

const COARSE = '(pointer: coarse)'
function subscribePointer(listener: () => void) {
  const query = window.matchMedia(COARSE)
  query.addEventListener('change', listener)
  return () => query.removeEventListener('change', listener)
}
/** Touch when the primary pointer is coarse (handle sizes, affordances on selection, §4.3). */
export function usePointerType(): 'mouse' | 'touch' {
  return useSyncExternalStore(subscribePointer, () => (window.matchMedia(COARSE).matches ? 'touch' : 'mouse'), () => 'mouse')
}

export interface BlockContextOptions {
  cellId: string | null
  mode: CanvasMode
  view: RenderContext['view']
  selected?: boolean
  hovered?: boolean
  editorActive?: boolean
  onSelect?: (id: string) => void
  onActivate?: () => void
  onDeactivate?: () => void
  size?: { w: number; h: number }
  zoom?: number
  depth?: number
}

const MISSING_DEF: BlockDefinition = {
  type: 'missing', version: 0, get title() { return aiwsT('aiworkspace.blocks.missing') }, accepts: [], allowNoSource: true, defaultSize: { w: 240, h: 120 }, cost: { editor: false, html: false },
  Static: () => null,
}

function dataStateOf(payload: CellPayload, source: EntityEnvelope | undefined): DataState {
  if (!payload.source_ref) return 'none'
  if (!source || source.deleted) return 'missing'
  if (!source.capabilities.includes('read')) return 'unreadable'
  if (source.degraded) return 'degraded'
  return 'ready'
}

export function useBlockContext(options: BlockContextOptions) {
  const { cellId, mode, view, depth = 0 } = options
  const { t } = useAiwsText()
  const store = useStore()
  const ui = useWorkspaceUi()
  const cellEntity = useEntity(cellId ?? '')
  const version = useVersion(`e:${cellId ?? ''}`)
  const load = useCallback(() => cellId ? store.readBatched<KeyedContent<CellPayload>>(cellId) : Promise.resolve(null), [store, cellId])
  const read = useLoad(load, version)
  const current = read.data?.entity_id === cellId ? read.data : null
  const cell = cellEntity ?? current
  const payload = current?.content.payload
  const source = useEntity(payload?.source_ref?.entity_id ?? '')
  const registryVersion = useSyncExternalStore(blockRegistry.subscribe, blockRegistry.snapshot)
  const defId = payload?.def_ref?.entity_id
  const defVersion = useVersion(`e:${defId ?? ''}`)
  const loadDefinition = useCallback(() => defId ? store.readBatched<BlockDefRead>(defId) : Promise.resolve(null), [store, defId])
  const definitionRead = useLoad(loadDefinition, `${defId ?? ''}:${defVersion}`)
  const documentDefinition = definitionRead.data?.entity_id === defId ? definitionRead.data?.content.payload : undefined
  const resolution = useMemo<Resolution | null>(() => {
    if (!payload?.view) return null
    const registered = blockRegistry.get(payload.view.type, payload.view.version ?? 1)
    if (registered?.definitionKind && defId && !documentDefinition && !definitionRead.error) return null
    if (registered?.definitionKind && definitionRead.data?.degraded) return { ok: false, reason: 'invalid_definition', detail: t('aiworkspace.blocks.resolve.defDataVersion') }
    return blockRegistry.resolve(payload, source?.type_id, documentDefinition)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [payload, source?.type_id, documentDefinition, definitionRead.error, definitionRead.data?.degraded, defId, registryVersion, t])
  const readOnlyNow = useReadOnlyReason()
  const toolbarSink = useContext(EditorToolbarContext)
  const runMode = useContext(RunModeContext)
  const pointerType = usePointerType()
  const picker = useFilePicker((message) => store.notify('error', message))
  if (!cell || !payload) return { cell, context: null, resolution, error: read.error, registryVersion }
  const dataState = dataStateOf(payload, source)
  const policy = modePolicy(mode)
  // on stage only the Blocks marked "operable on stage" take input (第三期规划 §10.2)
  const editable = policy.editContent && (mode !== 'show' || payload.presentation?.live === true)
  // run mode (Q27): the canvas runs its Blocks (on stage only the operable ones). An HTML Block runs code: it mounts in
  // run mode (view mode included, within the `html` budget) or by "Run once" while editing — never on a stage that does
  // not run (a public session, a replay: its snapshot only)
  const interactive = runMode.interactive && depth === 0 && mode !== 'print' && (mode !== 'show' || payload.presentation?.live === true)
  const html = Boolean(resolution?.ok && resolution.definition.cost.html)
  const activatable = depth === 0 && (html ? interactive || (editable && mode !== 'show') : editable)
  const isTable = payload.view?.type === 'table'
  const editsSource = isTable || payload.view?.type === 'directory'
  const readOnlyReason = readOnlyNow ? readOnlyNow
    : depth > 0 ? t('aiworkspace.blocks.readOnly.embedded')
      : !policy.writes ? mode === 'view' ? t('aiworkspace.blocks.readOnly.viewMode') : mode === 'print' ? t('aiworkspace.printrender.readOnly') : t('aiworkspace.blocks.readOnly.pathEdit')
        : !editable ? t('aiworkspace.blocks.readOnly.show')
        : !cell.capabilities.includes('update') && !editsSource ? t('aiworkspace.blocks.noPermission')
          : dataState === 'missing' || dataState === 'unreadable' || dataState === 'degraded' ? t('aiworkspace.blocks.readOnly.dataUnavailable')
            : source && !source.capabilities.some((c) => c === 'update' || c === 'append' || (isTable && c === 'structure')) ? t('aiworkspace.blocks.readOnly.noDataPermission') : null
  const context: RenderContext = {
    cell, payload, keyRevs: current.content.key_revs, source, definition: resolution?.ok ? resolution.definition : MISSING_DEF, documentDefinition, depth,
    mode, view, selected: Boolean(options.selected), hovered: Boolean(options.hovered), editorActive: Boolean(options.editorActive) && activatable, interactive,
    capabilities: cell.capabilities, readOnlyReason, dataState, size: options.size ?? { w: num(cell.placement?.w) ?? 320, h: num(cell.placement?.h) ?? 200 }, zoom: options.zoom ?? 1,
    activateEditor: () => { if (activatable && resolution?.ok) options.onActivate?.() },
    selectBlock: options.onSelect ? () => options.onSelect?.(cell.entity_id) : undefined, deactivateEditor: () => options.onDeactivate?.(), openEntity: ui.openEntity,
    setEditorToolbar: (items: ToolbarItem[] | null) => toolbarSink?.set(`block:${cellId}`, items), pointerType,
    annotate: ui.annotate, showAnnotations: ui.showAnnotations, pickFile: picker.file,
  }
  const availableResolution: Resolution | null = dataState === 'missing' || dataState === 'unreadable' || dataState === 'degraded'
    ? { ok: false, reason: 'data_unavailable', detail: t(dataState === 'missing' ? 'aiworkspace.blocks.data.missing' : dataState === 'unreadable' ? 'aiworkspace.blocks.data.unreadable' : 'aiworkspace.blocks.data.degraded') }
    : resolution
  return { cell, context, resolution: availableResolution, error: read.error, registryVersion }
}
