/* BlockHost (phase two §5, §8.3, §10.2): the lifecycle of one Block. It reads the Cell, resolves the
 * Renderer in the registry, decides which implementation runs for the current canvas sub-mode and
 * state (static / simplified / view / editor), enforces the mode policy, keeps the mount budget for
 * expensive implementations, and localises every failure: a missing renderer, unreadable data or a
 * throwing component becomes a fallback inside this Block, never a broken workspace. */

import { Component, type ErrorInfo, type ReactNode, memo, useContext, useEffect } from 'react'
import { TriangleAlert } from 'lucide-react'
import { describeError } from '../../api/session'
import type { CellPayload, EntityEnvelope } from '../../api/types'
import { INK_VIEW } from '../../ink/model'
import { useStore } from '../../state/hooks'
import { useParamConfig } from '../controls/schedule/params'
import { useAiwsText } from '../../useAiwsText'
import { AssetBlobImage } from '../extensions/AssetBlobImage'
import { linkAffordance, shapeOf, sourceLabel } from './affordances'
import { useBudgetSlot, type MountBudget } from './budget'
import { BlockMetaContext } from './editorToolbar'
import type { CanvasMode, RenderContext } from './registry'
import { blockStyle, ThemeContext } from '../canvas/theme'
import { TripPanel } from '../trip/TripPanel'
import { useBlockContext } from './useBlockContext'

export type Lod = 'full' | 'simplified' | 'placeholder'

export interface BlockHostProps {
  cellId: string
  mode: CanvasMode
  view: 'canvas' | 'source'
  selected?: boolean
  hovered?: boolean
  /** The host that owns selection decides activation (double-click / "edit content"); the source view activates at once. */
  editorActive?: boolean
  onSelect?: (id: string) => void
  onActivate?: () => void
  onDeactivate?: () => void
  size?: { w: number; h: number }
  zoom?: number
  lod?: Lod
  /** Embedded inside rich text: always static, never an editor. */
  depth?: number
}

interface BoundaryProps { children: ReactNode; fallback: (error: Error, reset: () => void) => ReactNode; resetKey: string }
interface BoundaryState { error: Error | null; key: string }

export class BlockBoundary extends Component<BoundaryProps, BoundaryState> {
  state: BoundaryState = { error: null, key: this.props.resetKey }
  static getDerivedStateFromProps(props: BoundaryProps, state: BoundaryState): Partial<BoundaryState> | null {
    return props.resetKey !== state.key ? { error: null, key: props.resetKey } : null
  }
  static getDerivedStateFromError(error: Error): Partial<BoundaryState> { return { error } }
  componentDidCatch(error: Error, info: ErrorInfo) { console.error('[aiworkspace] block renderer failed', error, info.componentStack) }
  render() {
    if (this.state.error) return this.props.fallback(this.state.error, () => this.setState({ error: null }))
    return this.props.children
  }
}

/** The generic read-only fallback (D6, §10.3): raw content stays visible and exportable; the warning is a corner
 * badge whose explanation shows on hover (标准对象的交互改进 §4.1). */
export function GenericFallback({ cell, payload, reason, detail, source }: { cell: EntityEnvelope; payload: CellPayload | null; reason: string; detail: string; source?: EntityEnvelope }) {
  const { t } = useAiwsText()
  const version = payload?.view.version ? ` v${payload.view.version}` : ''
  return (
    <div className="aiws-block-fallback" data-testid={`aiws-block-fallback-${cell.entity_id}`} data-reason={reason}>
      <span className="aiws-fallback-badge" title={detail} aria-label={detail}><TriangleAlert size={12} aria-hidden="true" /></span>
      <div className="aiws-block-fallback-title">{cell.title ?? payload?.title ?? cell.entity_id}</div>
      <div className="aiws-fallback-detail">{detail}</div>
      {payload && <div className="aiws-muted">{source
        ? t('aiworkspace.blocks.fallback.rendererData', { type: payload.view.type, version, name: source.name ?? source.entity_id, dataType: source.type_id })
        : t('aiworkspace.blocks.fallback.renderer', { type: payload.view.type, version })}</div>}
      {reason === 'unsupported_api' && payload?.config?.snapshot?.object_id && <AssetBlobImage objectId={payload.config.snapshot.object_id} mediaType={payload.config.snapshot.media_type} size={payload.config.snapshot.size} alt={payload.title ?? t('aiworkspace.extension.snapshotAlt')} />}
      {payload?.config && <details><summary>{t('aiworkspace.blocks.fallback.rawConfig')}</summary><pre>{JSON.stringify(payload.config, null, 2)}</pre></details>}
    </div>
  )
}

/** What a printed page shows of a Block it cannot render: nothing for content it may not read, the snapshot of an HTML
 * Block this host is too old for, else a neutral placeholder. */
function PrintBlank({ cellId, reason, payload }: { cellId: string; reason: string; payload: CellPayload | null }) {
  const { t } = useAiwsText()
  const unreadable = reason === 'data_unavailable' || reason === 'read_failed'
  const snapshot = reason === 'unsupported_api' ? payload?.config?.snapshot : undefined
  return (
    <div className="aiws-print-blank" data-testid={`aiws-block-fallback-${cellId}`} data-reason={reason}>
      {snapshot?.object_id ? <AssetBlobImage objectId={snapshot.object_id} mediaType={snapshot.media_type} size={snapshot.size} alt="" /> : unreadable ? null : t('aiworkspace.printrender.unprintable')}
    </div>
  )
}

/** Memoised: pans and overlay updates re-render the frame list only; a Block re-renders when its own props change. */
export const BlockHost = memo(function BlockHost(props: BlockHostProps) {
  const { t } = useAiwsText()
  const { cell, context, resolution, error, registryVersion } = useBlockContext(props)
  // a printed page names nothing it cannot show (打印 TODO §3.4): what cannot be read stays empty
  if (props.mode === 'print' && ((!context && error) || resolution?.ok === false)) return <PrintBlank cellId={props.cellId} reason={resolution?.ok === false ? resolution.reason : 'read_failed'} payload={context?.payload ?? null} />
  if (!context && error) return <div className="aiws-block-fallback" data-testid={`aiws-block-fallback-${props.cellId}`} data-reason="read_failed"><div className="aiws-error" role="alert">{t('aiworkspace.blocks.readFailed', { error })}</div></div>
  if (!context && cell?.view_type === INK_VIEW) return null
  if (!context) return <div className="aiws-block-loading" data-testid={`aiws-block-loading-${props.cellId}`}>{t('aiworkspace.blocks.loading')}</div>
  if (!resolution) return <div className="aiws-block-loading">{t('aiworkspace.blocks.loadingDefinition')}</div>
  if (!resolution.ok) return <GenericFallback cell={context.cell} payload={context.payload} reason={resolution.reason} detail={resolution.detail} source={context.source} />
  return <ResolvedBlock context={context} lod={props.lod ?? 'full'} registryVersion={registryVersion} />
})

function ResolvedBlock({ context: base, lod, registryVersion }: { context: RenderContext; lod: Lod; registryVersion: number }) {
  const { cell, mode, definition: def, dataState, depth } = base
  const { t } = useAiwsText()
  const store = useStore()
  const theme = useContext(ThemeContext)
  const metaSink = useContext(BlockMetaContext)
  const wantsEditor = base.editorActive && Boolean(def.Editor)
  const budgetKind: keyof MountBudget | null = wantsEditor ? (def.cost.html ? 'html' : def.cost.editor ? 'editors' : null) : null
  const slot = useBudgetSlot(budgetKind)
  const usesParams = ['html', 'declarative', 'table'].includes(base.payload.view.type)
  const resolved = useParamConfig(cell.entity_id, usesParams ? base.payload.config : undefined)
  const config = usesParams ? resolved : base.payload.config
  const context = { ...base, payload: config === base.payload.config ? base.payload : { ...base.payload, config }, editorActive: wantsEditor && slot }
  // a hovered or selected Block tells the overlay its outline, resize rule and affordances (§4.2)
  const published = metaSink !== null && depth === 0 && (base.hovered || base.selected)
  useEffect(() => {
    if (!metaSink) return
    if (!published) { metaSink.set(cell.entity_id, null); return }
    let affordances = def.hover ? [] : sourceLabel(context)
    try { if (def.hover) affordances = def.hover(context, store) } catch (error) { console.error('[aiworkspace] hover affordances failed', error) }
    affordances = [...affordances, ...linkAffordance(context)]
    metaSink.set(cell.entity_id, { shape: shapeOf(context), aspect: def.resize?.aspect ?? 'free', affordances, context })
  })
  useEffect(() => () => metaSink?.set(cell.entity_id, null), [metaSink, cell.entity_id])
  let Impl = def.Static
  let role: 'static' | 'simplified' | 'view' | 'editor' = 'static'
  if (lod === 'simplified' && def.Simplified) { Impl = def.Simplified; role = 'simplified' }
  if (wantsEditor && slot && def.Editor) { Impl = def.Editor; role = 'editor' }
  else if (depth === 0 && (mode === 'view' || mode === 'show') && def.View && lod !== 'simplified') { Impl = def.View; role = 'view' }
  const budgetNote = wantsEditor && !slot ? t('aiworkspace.blocks.budgetNote') : null
  return (
    <div className="aiws-block-body" style={blockStyle(theme, def.type, base.payload.config)} data-styled={!!(base.payload.config?.tokens || base.payload.config?.look) || undefined} data-testid={`aiws-block-${cell.entity_id}`} title={typeof base.payload.config?.tooltip === 'string' && role !== 'editor' ? base.payload.config.tooltip : undefined} data-role={role} data-renderer={def.type} data-mode={mode} data-data-state={dataState} data-chrome={def.chrome ?? 'clip'}>
      {budgetNote && <div className="aiws-warning" data-testid="aiws-block-budget">{budgetNote}</div>}
      <BlockBoundary resetKey={`${cell.entity_id}:${role}:${cell.content_rev}:${registryVersion}`} fallback={(error, reset) => (
        <div className="aiws-block-fallback" data-testid={`aiws-block-fallback-${cell.entity_id}`} data-reason="renderer_error">
          <div className="aiws-error" role="alert">{t('aiworkspace.blocks.rendererFailed', { type: def.type, error: describeError(error) })}</div>
          <button type="button" className="aiws-link" onClick={reset}>{t('aiworkspace.common.retry')}</button>
        </div>
      )}>
        {def.type === 'richtext' && !depth && mode !== 'print' && cell.parent_id && (base.payload.config?.trip_bar || base.payload.config?.trip_panel)
          ? <TripPanel surfaceId={cell.parent_id} kind={base.payload.config.trip_bar ? 'bar' : String(base.payload.config.trip_panel)} />
          : <Impl {...context} />}
      </BlockBoundary>
    </div>
  )
}
