import { useCallback, useLayoutEffect, useMemo, useState, type RefObject } from 'react'
import { arrangeViewport } from '@controls/viewport'
import { viewportFor, viewportAllowed, type ViewportDevice, withViewport, type ViewportPlacement } from '@controls/placement'
import { PROTOCOL_VERSION, type EntityEnvelope } from '../../api/types'
import { randomId } from '../../api/ids'
import { useOutlineVersion, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { canFill, useFullscreen, useFullscreenBack, exitFullscreen, showFullscreen } from './fullscreen'
import { useShell } from '../shell/shellContext'
import type { Rect } from './render/camera'

export type Root = EntityEnvelope & { placement: { viewport: ViewportPlacement } }
type Save = (root: EntityEnvelope, viewport: ViewportPlacement | null) => void
const obstacles = '.aiws-chrome-top [role=toolbar], .aiws-chrome-left > .aiws-panel, .aiws-status-row > *, .aiws-status-dock .aiws-alert, .aiws-app-mode-button, .aiws-chrome-top > .aiws-panel, .aiws-phone-title, .aiws-floating-restore, .aiws-note-start'
const overlays = '.aiws-status-panel, .aiws-status-row, .aiws-status-dock, .aiws-quick-menu, .aiws-reading-nav, .aiws-context-zone > *'
const measured = obstacles + ', ' + overlays

function bottomLeftSpace(safe: Rect, height: number, blocked: Rect[]) {
  const left = safe.x + 10, target = 44, gap = 8
  let end = safe.y + safe.h - 12, width = safe.w - 20
  for (const rect of blocked.toSorted((a, b) => b.y - a.y)) {
    if (rect.y >= end + gap || rect.y + rect.h <= end - target - 4 || rect.x + rect.w <= left) continue
    const available = rect.x - gap - left
    if (available < 3 * target && rect.y - gap - target >= safe.y) {
      end = rect.y - gap
      width = safe.w - 20
    } else width = Math.min(width, available)
  }
  return { left, bottom: height - end, width: Math.max(0, width) }
}

function useSafeArea(main: RefObject<HTMLDivElement | null>, enabled: boolean) {
  const [area, setArea] = useState({ safe: { x: 0, y: 0, w: 0, h: 0 }, bars: [] as Rect[], covers: [] as Rect[], insetTop: 0, visibleBottom: 0, width: 0, height: 0 })
  useLayoutEffect(() => {
    const host = main.current
    const inset = host?.querySelector<HTMLElement>('.aiws-floating-safe')
    if (!enabled || !host || !inset) return
    const vv = window.visualViewport
    const update = () => {
      const box = host.getBoundingClientRect(), pad = inset.getBoundingClientRect()
      const l = Math.max(pad.left, vv?.offsetLeft ?? 0), t = Math.max(pad.top, vv?.offsetTop ?? 0)
      const r = Math.min(pad.right, vv ? vv.offsetLeft + vv.width : pad.right)
      const visibleBottom = Math.min(box.bottom, vv ? vv.offsetTop + vv.height : box.bottom)
      const b = Math.min(pad.bottom, visibleBottom)
      const safe = { x: l - box.left, y: t - box.top, w: Math.max(0, r - l), h: Math.max(0, b - t) }
      const bars: Rect[] = [], covers: Rect[] = []
      for (const el of host.querySelectorAll<HTMLElement>(measured)) {
        const rect = el.getBoundingClientRect()
        const css = getComputedStyle(el)
        if (!rect.width || !rect.height || css.visibility === 'hidden' || rect.bottom <= t || rect.top >= b || rect.left >= r || rect.right <= l) continue
        const bounds = { x: rect.left - box.left, y: rect.top - box.top, w: rect.width, h: rect.height }
        if (css.opacity !== '0' && el.matches(obstacles)) bars.push(bounds)
        else if (css.pointerEvents !== 'none') covers.push(bounds)
      }
      const insetTop = Math.max(0, pad.top - Math.max(box.top, vv?.offsetTop ?? 0))
      const next = { safe, bars, covers, insetTop, visibleBottom: visibleBottom - box.top, width: box.width, height: box.height }
      setArea((last) => JSON.stringify(last) === JSON.stringify(next) ? last : next)
    }
    const size = new ResizeObserver(update)
    const watch = () => {
      size.disconnect()
      for (const el of [host, inset, ...host.querySelectorAll(measured)]) size.observe(el)
      update()
    }
    const structure = new MutationObserver(watch)
    structure.observe(host, { childList: true, attributes: true, attributeFilter: ['data-edge-to-edge'] })
    for (const zone of host.querySelectorAll('.aiws-chrome-top,.aiws-chrome-left,.aiws-status-dock')) {
      structure.observe(zone, { childList: true, subtree: true, attributes: true, attributeFilter: ['class', 'hidden'] })
    }
    watch()
    vv?.addEventListener('resize', update)
    vv?.addEventListener('scroll', update)
    return () => {
      size.disconnect()
      structure.disconnect()
      vv?.removeEventListener('resize', update)
      vv?.removeEventListener('scroll', update)
    }
  }, [main, enabled])
  return area
}

type Target = { entity_id: string }
type FullscreenLayout = { extend_to_top?: Target | Target[]; extend_to_bottom?: Target | Target[]; extend_to_edges?: Target | Target[] }

export function useFloating(main: RefObject<HTMLDivElement | null>, surfaceId: string, enabled: boolean, canLayout: boolean, config: FullscreenLayout, inactive?: ReadonlySet<string>) {
  const store = useStore()
  const { t } = useAiwsText()
  const version = useOutlineVersion()
  const [hidden, setHidden] = useState(new Set<string>())
  const [list, setList] = useState(false)
  const [wanted, setWanted] = useState<string | null>(null)
  const { phone } = useShell()
  const device: ViewportDevice = !enabled ? 'print' : phone ? 'phone' : 'desktop'
  const requested = useFullscreen(store, surfaceId)
  const fullscreen = enabled ? requested : null
  const roots = useMemo(() => enabled ? store.outline.childrenOf(surfaceId).filter((e): e is Root => {
    const v = viewportFor(e.placement?.viewport, device)
    return !inactive?.has(e.entity_id) && !e.deleted && !e.path_only && !!v && (!v.fill || canFill(store, e, device))
  }) : [],
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the outline is mutable and publishes a revision
    [enabled, store, surfaceId, version, device, inactive])
  const { safe, bars, covers, insetTop, visibleBottom, width, height } = useSafeArea(main, roots.length > 0)
  const target = device === 'phone' && roots.find(r => r.entity_id === fullscreen)
  const matches = (value?: Target | Target[]) => !!target && (Array.isArray(value) ? value : [value]).some(ref => ref?.entity_id === fullscreen)
  const edges = matches(config.extend_to_edges)
  const extendTop = edges || matches(config.extend_to_top) && !!target && (target.view_type === 'html' || target.kind === 'map')
  const extendBottom = edges || matches(config.extend_to_bottom)
  const { boxes, insets } = useMemo(() => {
    const items = roots.filter(r => !hidden.has(r.entity_id)).map(r =>
      ({ id: r.entity_id, viewport: viewportFor(r.placement.viewport, device)! }))
    const area = edges ? { ...safe, h: Math.max(0, safe.h - 10) } : safe
    const boxes = arrangeViewport(items, area, bars, fullscreen)
    const box = fullscreen && boxes.get(fullscreen)
    // Report the space gained by extending the background beyond the unobstructed viewport.
    const left = edges && box ? box.x : 0
    const right = edges && box ? width - box.x - box.w : 0
    const top = edges && box ? box.y : extendTop && box && box.y === safe.y ? insetTop : 0
    const frameBottom = edges ? height : visibleBottom
    const bottom = extendBottom && box ? Math.max(0, frameBottom - box.y - box.h) : 0
    if (fullscreen && box && (left || right || top || bottom)) {
      boxes.set(fullscreen, { x: box.x - left, w: box.w + left + right, y: box.y - top, h: box.h + top + bottom })
    }
    // A floating shortcut can sit above the bottom toolbar without covering the whole row.
    let toolbarBottom = 0
    if (extendBottom && box) {
      for (const { id, viewport } of items) {
        if (viewport.role !== 'toolbar' || !viewport.anchor.startsWith('bottom')) continue
        const toolbar = boxes.get(id)
        if (toolbar) toolbarBottom = Math.max(toolbarBottom, frameBottom - toolbar.y)
      }
    }
    const blocked = [...bars, ...covers]
    if (edges) for (const [id, rect] of boxes) if (id !== fullscreen) blocked.push(rect)
    const bottomLeft = edges && box
      ? bottomLeftSpace(safe, height, blocked)
      : { left: 10, bottom: 14, width: box ? Math.max(0, box.w - 20) : 0 }
    return { boxes, insets: { top, bottom, left, right, toolbarBottom, bottomLeft } }
  }, [roots, hidden, safe, bars, covers, device, fullscreen, extendTop, extendBottom, insetTop, visibleBottom, edges, width, height])
  const phoneHome = device === 'phone' && store.outline.get(surfaceId)?.layout?.mode === 'free'
    ? roots.find(root => root.placement.viewport.device === 'phone' && root.placement.viewport.fill === 'primary')?.entity_id
    : undefined
  const back = useFullscreenBack(store, surfaceId, fullscreen, phoneHome)
  const supported = store.session.info().protocol_version === PROTOCOL_VERSION && store.core.protocol_version?.() === PROTOCOL_VERSION
  const editable = (e: EntityEnvelope) => canLayout && supported && e.capabilities.includes('structure') && !e.locked && e.struct_rev !== undefined
    && e.parent_id === surfaceId && viewportAllowed(e)
  const conflict = useCallback(() => {
    store.notify('info', t('aiworkspace.float.conflict'))
    void store.outline.reload().catch(() => undefined)
  }, [store, t])
  const save: Save = (root, viewport) => {
    if (!editable(root)) return
    if (store.outline.get(root.entity_id)?.struct_rev !== root.struct_rev) { conflict(); return }
    void store.submit({ editId: `viewport:${root.entity_id}:${randomId()}`, label: t(viewport ? 'aiworkspace.float.move' : 'aiworkspace.float.unpin'),
      operations: [{ op: 'tree.place', entity_id: root.entity_id, expect: { rev: root.struct_rev }, placement: withViewport(root.placement, viewport) }],
    }).then((result) => { if (result.status === 'conflict') conflict() })
  }
  const locate = useCallback((id: string) => {
    if (roots.some((r) => r.entity_id === id && r.placement.viewport.fill)) showFullscreen(store, id, device)
    setHidden((prev) => { const next = new Set(prev); next.delete(id); return next })
    setWanted(id)
    setList(false)
  }, [store, roots, device])
  const hide = (id: string) => {
    if (id === fullscreen) exitFullscreen(store, surfaceId)
    else setHidden((prev) => new Set(prev).add(id))
  }
  useLayoutEffect(() => {
    if (!wanted || !safe.w) return
    const next = requestAnimationFrame(() => {
      const el = main.current?.querySelector<HTMLElement>(`[data-floating-id="${CSS.escape(wanted)}"]`)
      if (el) el.focus({ preventScroll: true })
      else { setList(true); store.notify('info', t('aiworkspace.float.blocked')) }
      setWanted(null)
    })
    return () => cancelAnimationFrame(next)
  }, [wanted, safe, main, store, t])
  return { roots, boxes, safe, fullscreen, edges, insets, device, back, supported, hidden, hide, list, setList, locate, save, editable, conflict }
}

export type Floating = ReturnType<typeof useFloating>
