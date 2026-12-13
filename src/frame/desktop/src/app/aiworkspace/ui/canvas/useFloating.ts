import { useCallback, useLayoutEffect, useMemo, useState, type RefObject } from 'react'
import { arrangeViewport } from '@controls/viewport'
import { viewportAllowed, withViewport, type ViewportPlacement } from '@controls/placement'
import { PROTOCOL_VERSION, type EntityEnvelope } from '../../api/types'
import { randomId } from '../../api/ids'
import { useOutlineVersion, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import type { Rect } from './render/camera'

export type Root = EntityEnvelope & { placement: { viewport: ViewportPlacement } }
type Save = (root: EntityEnvelope, viewport: ViewportPlacement | null) => void
const obstacles = '.aiws-chrome-top [role=toolbar], .aiws-chrome-left > .aiws-panel, .aiws-status-row > *, .aiws-app-mode-button, .aiws-chrome-top > .aiws-panel, .aiws-phone-title, .aiws-floating-restore'

function useSafeArea(main: RefObject<HTMLDivElement | null>, enabled: boolean) {
  const [area, setArea] = useState<{ safe: Rect; bars: Rect[] }>({ safe: { x: 0, y: 0, w: 0, h: 0 }, bars: [] })
  useLayoutEffect(() => {
    const host = main.current
    const inset = host?.querySelector<HTMLElement>('.aiws-floating-safe')
    if (!enabled || !host || !inset) return
    const vv = window.visualViewport
    const update = () => {
      const box = host.getBoundingClientRect(), pad = inset.getBoundingClientRect()
      const l = Math.max(pad.left, vv?.offsetLeft ?? 0), t = Math.max(pad.top, vv?.offsetTop ?? 0)
      const r = Math.min(pad.right, vv ? vv.offsetLeft + vv.width : pad.right)
      const b = Math.min(pad.bottom, vv ? vv.offsetTop + vv.height : pad.bottom)
      const safe = { x: l - box.left, y: t - box.top, w: Math.max(0, r - l), h: Math.max(0, b - t) }
      const bars: Rect[] = []
      for (const el of host.querySelectorAll<HTMLElement>(obstacles)) {
        const rect = el.getBoundingClientRect()
        const css = getComputedStyle(el)
        if (!rect.width || !rect.height || css.visibility === 'hidden' || css.opacity === '0' || rect.bottom <= t || rect.top >= b || rect.left >= r || rect.right <= l) continue
        bars.push({ x: rect.left - box.left, y: rect.top - box.top, w: rect.width, h: rect.height })
      }
      const next = { safe, bars }
      setArea((last) => JSON.stringify(last) === JSON.stringify(next) ? last : next)
    }
    const size = new ResizeObserver(update)
    const watch = () => {
      size.disconnect()
      for (const el of [host, inset, ...host.querySelectorAll(obstacles)]) size.observe(el)
      update()
    }
    const structure = new MutationObserver(watch)
    structure.observe(host, { childList: true })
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

export function useFloating(main: RefObject<HTMLDivElement | null>, surfaceId: string, enabled: boolean, canLayout: boolean) {
  const store = useStore()
  const { t } = useAiwsText()
  const version = useOutlineVersion()
  const [hidden, setHidden] = useState(new Set<string>())
  const [list, setList] = useState(false)
  const [wanted, setWanted] = useState<string | null>(null)
  const roots = useMemo(() => enabled ? store.outline.childrenOf(surfaceId).filter((e): e is Root => !e.deleted && !e.path_only && Boolean(e.placement?.viewport)) : [],
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the outline is mutable and publishes a revision
    [enabled, store, surfaceId, version])
  const { safe, bars } = useSafeArea(main, roots.length > 0)
  const boxes = useMemo(() => arrangeViewport(roots.filter((r) => !hidden.has(r.entity_id)).map((r) => ({ id: r.entity_id, viewport: r.placement.viewport })), safe, bars), [roots, hidden, safe, bars])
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
    setHidden((prev) => { const next = new Set(prev); next.delete(id); return next })
    setWanted(id)
    setList(false)
  }, [])
  const hide = (id: string) => setHidden((prev) => new Set(prev).add(id))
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
  return { roots, boxes, safe, supported, hidden, hide, list, setList, locate, save, editable, conflict }
}

export type Floating = ReturnType<typeof useFloating>
