import { STICKY_NOTE_WALL } from '@controls/stickyNoteWall'
import { useWorkspaceEvent } from '../window'
import { Activity, useCallback, useLayoutEffect, useMemo, useRef, useState, useSyncExternalStore, type PointerEvent, type ReactNode } from 'react'
import { Ellipsis, GripHorizontal, Maximize2 } from 'lucide-react'
import { adjustViewport } from '@controls/viewport'
import { num, viewportFor, type ViewportPlacement } from '@controls/placement'
import type { EntityEnvelope } from '../../api/types'
import type { Floating, Root } from './useFloating'
import { FullscreenInsets, noFullscreenInsets } from './fullscreen'
import { useOutlineVersion, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { EditorToolbarContext } from '../blocks/editorToolbar'
import { BlockBoundary, BlockHost } from '../blocks/BlockHost'
import type { CanvasMode } from '../blocks/registry'
import { controlRegistry } from '../controls/registry'
import { FullscreenData } from '../phone/ExpandView'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { DataFlow } from '../controls/data/DataFlow'
import { projectionCounts } from '../controls/composite/counts'
import { useTimedHidden } from '../controls/composite/visibility'
import { foldBook } from '../controls/folds'
import { useOverlayMounted } from '../shell/popover'
import { layoutSurface } from './layout'
import type { Rect } from './render/camera'

const anchors = [
  ['top-left', 'aiworkspace.float.top-left'], ['top-right', 'aiworkspace.float.top-right'],
  ['bottom-left', 'aiworkspace.float.bottom-left'], ['bottom-right', 'aiworkspace.float.bottom-right'],
] as const
const dimensions = [
  ['dx', 'aiworkspace.float.dx'], ['dy', 'aiworkspace.float.dy'],
  ['w', 'aiworkspace.float.w'], ['h', 'aiworkspace.float.h'],
] as const

export function ViewportFields({ root, floating, initialOpen }: { root: EntityEnvelope; floating: Floating; initialOpen: boolean }) {
  const { t } = useAiwsText()
  const v = root.placement?.viewport
  const [open, setOpen] = useState(Boolean(v) || initialOpen)
  const [draft, setDraft] = useState<ViewportPlacement>(v ?? { anchor: 'bottom-left', dx: 16, dy: 12,
    w: num(root.placement?.w) ?? 336, h: num(root.placement?.h) ?? 56 })
  if (!floating.supported) return <div className="aiws-muted">{t('aiworkspace.float.version')}</div>
  if (!open) return <button type="button" className="aiws-link" disabled={!floating.editable(root)} data-testid="aiws-pin" onClick={() => setOpen(true)}>{t('aiworkspace.float.pin')}</button>
  return <form className="aiws-viewport-fields" onSubmit={(e) => { e.preventDefault(); floating.save(root, draft) }}>
    <fieldset disabled={!floating.editable(root)}>
      <legend>{t('aiworkspace.float.position')}</legend>
      <select aria-label={t('aiworkspace.float.position')} value={draft.anchor} onChange={(e) => setDraft({ ...draft, anchor: e.target.value as ViewportPlacement['anchor'] })}>
        {anchors.map(([k, label]) => <option key={k} value={k}>{t(label)}</option>)}
      </select>
      <div className="aiws-props-grid">{dimensions.map(([k, label]) => <label key={k}>{t(label)}
        <input required type="number" min={k === 'dx' || k === 'dy' ? 0 : 0.001} step="any" data-testid={`aiws-viewport-${k}`} defaultValue={draft[k] ?? 0}
          onChange={(e) => setDraft({ ...draft, [k]: e.target.valueAsNumber })} /></label>)}</div>
      <label>{t('aiworkspace.float.device')}
        <select data-testid="aiws-viewport-device" value={draft.device ?? ''} onChange={(e) => setDraft({ ...draft, device: (e.target.value || undefined) as ViewportPlacement['device'] })}>
          <option value="">{t('aiworkspace.float.all')}</option>
          <option value="desktop">{t('aiworkspace.float.desktop')}</option>
          <option value="phone">{t('aiworkspace.float.phone')}</option>
        </select>
      </label>
      <label>{t('aiworkspace.float.fill')}
        <select data-testid="aiws-viewport-fill" value={draft.fill ?? ''} disabled={draft.role === 'toolbar'} onChange={(e) => setDraft({ ...draft, fill: (e.target.value || undefined) as ViewportPlacement['fill'] })}>
          <option value="">{t('aiworkspace.float.corner')}</option>
          <option value="primary">{t('aiworkspace.float.primary')}</option>
          <option value="alternate">{t('aiworkspace.float.alternate')}</option>
        </select>
      </label>
      {!draft.device && !draft.fill && <>
        <label><input type="checkbox" checked={!!draft.phone} onChange={(e) => setDraft({ ...draft, phone: e.target.checked ? { anchor: 'bottom-left' } : undefined })} />{t('aiworkspace.float.override')}</label>
        {draft.phone && <>
          <select aria-label={t('aiworkspace.float.override')} value={draft.phone.anchor ?? draft.anchor} onChange={(e) => setDraft({ ...draft, phone: { ...draft.phone, anchor: e.target.value as ViewportPlacement['anchor'] } })}>
            {anchors.map(([k, label]) => <option key={k} value={k}>{t(label)}</option>)}
          </select>
          <div className="aiws-props-grid">{dimensions.map(([k, label]) => <label key={k}>{t(label)}
            <input type="number" min={k === 'dx' || k === 'dy' ? 0 : 0.001} step="any" data-testid={`aiws-viewport-phone-${k}`} defaultValue={draft.phone?.[k]} placeholder={String(draft[k] ?? 0)}
              onChange={(e) => setDraft({ ...draft, phone: { ...draft.phone, [k]: e.target.value ? e.target.valueAsNumber : undefined } })} /></label>)}</div>
        </>}
      </>}
      <label><input type="checkbox" disabled={!!draft.fill} checked={draft.role === 'toolbar'} onChange={(e) => setDraft({ ...draft, role: e.target.checked ? 'toolbar' : 'block' })} />{t('aiworkspace.float.toolbar')}</label>
      <div><button type="submit" data-testid="aiws-viewport-apply">{t('aiworkspace.float.apply')}</button>
        {v && <button type="button" onClick={() => floating.save(root, null)}>{t('aiworkspace.float.unpin')}</button>}</div>
    </fieldset>
  </form>
}

function FloatingContent({ root, mode, rect, selected, editing, onEdit }: {
  root: Root; mode: CanvasMode; rect: Rect; selected: boolean; editing: boolean; onEdit: (active: boolean) => void
}) {
  const store = useStore()
  const version = useOutlineVersion()
  const counts = projectionCounts(store), folds = foldBook(store)
  const countVersion = useSyncExternalStore(counts.subscribe, counts.snapshot)
  const foldVersion = useSyncExternalStore(folds.subscribe, folds.snapshot)
  const { w, h } = rect
  const laid = useMemo(() => layoutSurface(store.outline, root.parent_id!, undefined, (id) => folds.folded(id),
    (id, name) => counts.get(id, name), { root, w, h }),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- mutable outline, projection counts and folds publish revisions
    [root, store, counts, folds, w, h, version, countVersion, foldVersion])
  const hidden = useTimedHidden(laid, mode)
  const [active, setActive] = useState<string | null>(null)
  const [previous, setPrevious] = useState({ mode, selected })
  if (previous.mode !== mode || previous.selected !== selected) {
    setPrevious({ mode, selected })
    setActive(null)
  }
  return [...laid].map(([id, l]) => {
    if (hidden.size && store.outline.ancestors(id).some((ancestor) => hidden.has(ancestor))) return null
    const primary = id === root.entity_id
    const box = primary ? { ...l.rect, w, h } : l.rect
    const def = controlRegistry.get(l.control?.kind)
    const Chrome = def?.Chrome
    const isActive = primary ? editing || active === id : active === id
    return <div key={id} data-block-id={id} data-view={l.entity.view_type} className={`aiws-frame-block${l.control ? ' is-control' : ''}${l.node ? ' is-node' : ''}`}
      style={{ left: box.x, top: box.y, width: box.w, height: box.h, rotate: l.rotation ? `${l.rotation}deg` : undefined }}
      onDoubleClick={() => { if (!l.locked && mode === 'edit' && !l.isGroup && l.entity.view_type !== 'html') setActive(id) }}>
      {primary && root.placement.viewport.fill && root.source_id && (root.view_type === 'table' || root.view_type === 'directory')
        ? <FullscreenData target={{ cellId: id, sourceId: root.source_id }} />
        : def?.Body ? <DataFlow containerId={id} mode={mode} height={box.h} host={primary && root.placement.viewport.fill ? 'page' : 'flow'} />
        : Chrome ? <Chrome container={l} laid={laid} mode={mode} zoom={1} />
        : !l.isGroup && <BlockHost cellId={id} mode={mode} view="canvas" lod="full" size={{ w: box.w, h: box.h }} zoom={1}
          selected={primary && selected} editorActive={isActive} onActivate={() => setActive(id)}
          onDeactivate={() => { setActive(null); if (primary) onEdit(false) }} />}
    </div>
  })
}

interface LayerProps {
  secondary?: readonly Root[]
  floating: Floating
  mode: CanvasMode
  design: boolean
  app: boolean
  selected: string | null
  editing: string | null
  select: (id: string | null) => void
  edit: (id: string | null) => void
  menu: (id: string, anchor: HTMLElement) => void
  properties: (id: string) => void
  near: (rect: Rect) => ReactNode
}

interface Gesture {
  startX: number; startY: number; resize: boolean; root: Root; box: Rect; pointer: number
}

function FloatingFrame({ root, box, ...props }: LayerProps & { root: Root; box: Rect }) {
  const { t } = useAiwsText()
  const { floating, mode, design, edit, select, menu } = props
  const id = root.entity_id, v = viewportFor(root.placement.viewport, floating.device)!
  const selected = props.selected === id
  const editing = props.editing === id
  const capture = design && !selected && !v.fill
  const enabled = design && selected && !v.fill && floating.editable(root)
  const frame = useRef<HTMLDivElement>(null)
  const drag = useRef<Gesture | null>(null)
  const [preview, setPreview] = useState<Rect | null>(null)
  const cancel = useCallback(() => {
    drag.current = null
    setPreview(null)
  }, [])
  const { outline } = useStore()
  const { conflict } = floating
  const dragging = preview !== null
  if (dragging && !enabled) setPreview(null)
  const ownsEvent = useWorkspaceEvent()
  useLayoutEffect(() => {
    if (!dragging) { drag.current = null; return }
    const off = outline.subscribe(() => {
      if (drag.current && drag.current.root.struct_rev !== outline.get(id)?.struct_rev) {
        cancel()
        conflict()
      }
    })
    const escape = (e: KeyboardEvent) => { if (ownsEvent(e) && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancel() } }
    window.addEventListener('blur', cancel)
    window.addEventListener('keydown', escape, true)
    return () => { off(); window.removeEventListener('blur', cancel); window.removeEventListener('keydown', escape, true) }
  }, [ownsEvent, dragging, cancel, outline, id, conflict])
  const update = (event: PointerEvent<HTMLButtonElement>, done: boolean) => {
    const g = drag.current
    if (!g || event.pointerId !== g.pointer) return
    const dx = event.clientX - g.startX, dy = event.clientY - g.startY
    const old = g.root.placement.viewport
    const next = adjustViewport(old, dx, dy, g.resize)
    if (done) {
      cancel()
      if (dx || dy) floating.save(g.root, next)
      return
    }
    const dw = g.resize ? next.w - old.w : 0, dh = g.resize ? next.h - old.h : 0
    setPreview({ x: g.box.x + (g.resize ? old.anchor.endsWith('right') ? -dw : 0 : dx),
      y: g.box.y + (g.resize ? old.anchor.startsWith('bottom') ? -dh : 0 : dy),
      w: Math.max(1, g.box.w + dw), h: Math.max(1, g.box.h + dh) })
  }
  const begin = (e: PointerEvent<HTMLButtonElement>, resize: boolean) => {
    if (e.button || drag.current) return
    e.preventDefault()
    e.currentTarget.setPointerCapture(e.pointerId)
    drag.current = { root, box, startX: e.clientX, startY: e.clientY, resize, pointer: e.pointerId }
    setPreview(box)
  }
  const handle = (resize: boolean) => {
    return <button type="button" className={resize ? 'aiws-floating-resize' : 'aiws-floating-move'} data-testid={`aiws-float-${resize ? 'resize' : 'move'}-${id}`}
      aria-label={t(resize ? 'aiworkspace.float.resize' : 'aiworkspace.float.move')}
      onPointerDown={(e) => begin(e, resize)} onPointerMove={(e) => update(e, false)} onPointerUp={(e) => update(e, true)}
      onLostPointerCapture={cancel} onPointerCancel={cancel}>{resize ? <Maximize2 size={13} /> : <GripHorizontal size={16} />}</button>
  }
  const rect = preview ?? box
  const width = v.anchor.endsWith('right') ? rect.x + rect.w - floating.safe.x : floating.safe.x + floating.safe.w - rect.x
  const limit = v.anchor.startsWith('bottom') ? rect.y + rect.h - floating.safe.y : floating.safe.y + floating.safe.h - rect.y
  const choose = () => { frame.current?.focus({ preventScroll: true }); select(id) }
  return <div className="aiws-floating-frame" tabIndex={0} ref={frame} data-floating-id={id} data-anchor={v.anchor} data-fill={v.fill} data-selected={design && selected || undefined}
    data-testid={`aiws-floating-${id}`} aria-label={root.title ?? root.name ?? id}
    style={{ left: rect.x, top: rect.y, width: rect.w, height: rect.h, ...(v.role === 'toolbar' && { '--aiws-expand-limit': limit + 'px', '--aiws-expand-width': width + 'px' }) }}
    onDragOver={(e) => e.stopPropagation()} onDrop={(e) => e.stopPropagation()}
    onContextMenu={(e) => {
      if (!design || e.defaultPrevented || (e.target as HTMLElement).closest('input, textarea, [contenteditable=true]')) return
      e.preventDefault()
      choose()
      menu(id, e.currentTarget)
    }}
    onKeyDown={(e) => {
      if (e.defaultPrevented || e.nativeEvent.isComposing) return
      if (v.fill && floating.back && e.key === 'Escape' && !editing && !(e.target as HTMLElement).closest('input, textarea, [contenteditable=true], [role=dialog]')) {
        e.preventDefault()
        e.stopPropagation()
        floating.back()
        return
      }
      if (e.key === 'Escape' && e.target !== e.currentTarget && !(e.target as HTMLElement).closest('.aiws-popover, .aiws-dialog, .aiws-menu')) {
        if (editing) edit(null)
        frame.current?.focus({ preventScroll: true })
        e.stopPropagation()
        return
      }
      if (e.target !== e.currentTarget) return
      if (design && e.key === 'Enter' && !selected) { e.preventDefault(); e.stopPropagation(); choose() }
      if (!enabled || !e.key.startsWith('Arrow')) return
      e.preventDefault()
      e.stopPropagation()
      const d = e.shiftKey ? 10 : 1
      floating.save(root, adjustViewport(v, e.key === 'ArrowLeft' ? -d : e.key === 'ArrowRight' ? d : 0, e.key === 'ArrowUp' ? -d : e.key === 'ArrowDown' ? d : 0))
    }}>
    <div className="aiws-floating-content" inert={capture}>
      <BlockBoundary resetKey={`${id}:${root.content_rev}`} fallback={(error, reset) => <button type="button" onClick={reset}>{error.message} · {t('aiworkspace.common.retry')}</button>}>
        <FloatingContent root={root} rect={rect} mode={mode} selected={selected} editing={editing} onEdit={(active) => edit(active ? id : null)} />
      </BlockBoundary>
    </div>
    {capture && <div className="aiws-floating-select" onPointerDown={choose} />}
    {design && selected && <>
      {enabled && handle(false)}
      {enabled && handle(true)}
      <button type="button" className="aiws-floating-more" data-testid={`aiws-floating-more-${id}`} aria-label={t('aiworkspace.blockui.menu')} onClick={(e) => menu(id, e.currentTarget)}><Ellipsis size={16} /></button>
    </>}
  </div>
}

function ObjectList({ floating, properties, select, selected }: LayerProps) {
  const { t } = useAiwsText()
  const dialog = useRef<HTMLDialogElement>(null)
  useOverlayMounted()
  useLayoutEffect(() => {
    const el = dialog.current!
    el.showModal()
    return () => el.close()
  }, [])
  const ordered = [...floating.roots].reverse().sort((a, b) => Number(b.placement.viewport.role === 'toolbar') - Number(a.placement.viewport.role === 'toolbar'))
  return <dialog ref={dialog} className="aiws-dialog aiws-floating-list" data-testid="aiws-floating-list" aria-label={t('aiworkspace.float.list')}
    onCancel={() => floating.setList(false)} onKeyDown={(e) => e.stopPropagation()}>
    <h3>{t('aiworkspace.float.list')}</h3>
    {ordered.map((e) => {
      const id = e.entity_id
      const shown = floating.boxes.has(id)
      return <div key={id}><strong>{e.title ?? e.name ?? id}</strong>
        <button type="button" data-testid={`aiws-locate-${id}`} onClick={() => { select(id); floating.locate(id) }}>{t(shown ? 'aiworkspace.float.focus' : 'aiworkspace.float.restore')}</button>
        {shown && <button type="button" data-testid={`aiws-hide-${id}`} onClick={() => { if (selected === id) select(null); floating.hide(id) }}>{t('aiworkspace.float.hide')}</button>}
        <button type="button" onClick={() => { floating.setList(false); properties(id) }}>{t('aiworkspace.canvas.inspector.title')}</button>
      </div>
    })}
    <button type="button" onClick={() => floating.setList(false)}>{t('aiworkspace.common.close')}</button>
  </dialog>
}

export function FloatingBlocks(props: LayerProps) {
  const { t } = useAiwsText()
  const { floating: f, app, design, selected } = props
  useMobileBackHandler(f.device === 'phone' ? f.back ?? null : null)
  if (!f.roots.length) return null
  const selectedBox = selected && f.boxes.get(selected)
  const fullDirectory = f.edges && f.roots.some(root => root.entity_id === f.fullscreen && root.view_type === 'directory')
  return <>
    <div className="aiws-floating-safe" aria-hidden="true" />
    {(['block','toolbar'] as const).map((role) => <div key={role} className="aiws-floating-layer" data-layer={role}>
      {f.roots.map((root) => {
        if ((root.placement.viewport.role ?? 'block') !== role) return null
        const box = f.boxes.get(root.entity_id)
        if (f.fullscreen && root.placement.viewport.fill) {
          if (!box && props.secondary?.includes(root)) return null
          if (!box && (root.kind === STICKY_NOTE_WALL || (fullDirectory && root.view_type === 'directory'))) return null
          const active = f.boxes.get(f.fullscreen)
          return active && <Activity key={root.entity_id} mode={box ? 'visible' : 'hidden'}>
            <EditorToolbarContext.Provider value={null}>
              <FullscreenInsets.Provider value={box ? f.insets : noFullscreenInsets}>
                <FloatingFrame {...props} root={root} box={active} />
              </FullscreenInsets.Provider>
            </EditorToolbarContext.Provider>
          </Activity>
        }
        return box && <FloatingFrame key={root.entity_id} {...props} root={root} box={box} />
      })}
    </div>)}
    {f.fullscreen && f.device === 'desktop' && !props.secondary?.some(item => item.entity_id === f.fullscreen) && <button type="button" className="aiws-floating-restore aiws-panel" data-testid="aiws-viewport-exit" onClick={f.back}>{t('aiworkspace.float.exit')}</button>}
    {design && selectedBox && props.near(selectedBox)}
    {app && f.roots.some((r) => !props.secondary?.includes(r) && !f.boxes.has(r.entity_id) && (!f.fullscreen || !r.placement.viewport.fill)) && <button type="button" className="aiws-floating-restore aiws-panel" onClick={() => f.setList(true)}>{t('aiworkspace.float.list')}</button>}
    {f.list && <ObjectList {...props} />}
  </>
}
