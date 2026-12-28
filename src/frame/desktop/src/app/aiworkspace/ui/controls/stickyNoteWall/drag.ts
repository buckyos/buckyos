import { useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { wallGrid } from '@controls/stickyNoteWall'
import type { EntityEnvelope } from '../../../api/types'

type Point = { x: number; y: number }
type Drag = {
  cell: EntityEnvelope; initial: Point; start: Point; last: Point; scroll: number; point: Point
  active: boolean; moved: boolean; pointer?: number
}

const coords = (event: MouseEvent | Touch) => ({ x: event.clientX, y: event.clientY })

export function useWallDrag(ref: RefObject<HTMLDivElement | null>, width: number, enabled: boolean,
  getCell: (id: string) => EntityEnvelope | undefined, save: (cell: EntityEnvelope, point: Point) => void) {
  const [preview, setPreview] = useState<{ id: string; point: Point }>()
  const callbacks = useRef({ getCell, save })
  useLayoutEffect(() => { callbacks.current = { getCell, save } })
  useLayoutEffect(() => {
    const scroll = ref.current
    if (!scroll || !enabled) return
    const grid = wallGrid(width)
    let drag: Drag | undefined
    let timer = 0, frame = 0, ignore = 0
    const stop = (commit = false, event?: Event) => {
      const d = drag
      drag = undefined
      window.clearTimeout(timer)
      cancelAnimationFrame(frame)
      if (!d?.active) return
      if (event?.cancelable) event.preventDefault()
      ignore = performance.now() + 360
      setPreview(undefined)
      if (commit && d.moved && callbacks.current.getCell(d.cell.entity_id)) callbacks.current.save(d.cell, d.point)
    }
    const cancel = () => stop()
    const paint = (d: Drag) => {
      const scale = scroll.getBoundingClientRect().width / scroll.clientWidth || 1
      const dx = (d.last.x - d.start.x) / scale, dy = (d.last.y - d.start.y) / scale
      const anchor = grid.anchor(d.initial.x + dx, d.initial.y + dy + scroll.scrollTop - d.scroll)
      const point = grid.project(anchor.x, anchor.y)
      if (d.point.x !== point.x || d.point.y !== point.y) {
        d.point = point
        setPreview({ id: d.cell.entity_id, point })
      }
    }
    const follow = () => {
      const d = drag
      if (!d?.active) return
      const box = scroll.getBoundingClientRect()
      const edge = Math.min(78, box.height * .15)
      const top = d.last.y - box.top, bottom = box.bottom - d.last.y
      if (d.moved && Math.min(top, bottom) < edge) {
        scroll.scrollTop += (top < bottom ? -10 : 10) * Math.min(1, 1 - Math.min(top, bottom) / edge)
        paint(d)
      }
      frame = requestAnimationFrame(follow)
    }
    const lift = () => {
      if (!drag || Math.abs(scroll.scrollTop - drag.scroll) > 5) return cancel()
      drag.active = true
      setPreview({ id: drag.cell.entity_id, point: drag.initial })
      frame = requestAnimationFrame(follow)
    }
    const begin = (target: EventTarget | null, point: Point, pointer?: number) => {
      ignore = 0
      if (drag || !(target instanceof Element) || target.closest('button, a, input, textarea, select')) return
      const el = target.closest<HTMLElement>('[data-wall-cell]')
      const cell = el && callbacks.current.getCell(el.dataset.wallCell!)
      if (!el || !cell) return
      const initial = { x: el.offsetLeft, y: el.offsetTop }
      drag = { cell, initial, start: point, last: point, scroll: scroll.scrollTop, point: initial, active: false, moved: false, pointer }
      if (pointer === undefined) timer = window.setTimeout(lift, 480)
    }
    const move = (e: Event, point: Point) => {
      const d = drag
      if (!d) return
      const distance = Math.hypot(point.x - d.start.x, point.y - d.start.y)
      if (!d.active) {
        if (d.pointer === undefined) { if (distance > 8) cancel(); return }
        if (distance < 4) return
        lift()
        if (!d.active) return
        scroll.setPointerCapture(d.pointer)
      }
      if (e.cancelable) e.preventDefault()
      d.last = point
      d.moved ||= distance > 4
      paint(d)
    }
    const down = (e: PointerEvent) => { if (e.pointerType !== 'touch' && !e.button) begin(e.target, coords(e), e.pointerId) }
    const update = (e: PointerEvent) => { if (drag?.pointer === e.pointerId) move(e, coords(e)) }
    const up = (e: PointerEvent) => { if (drag?.pointer === e.pointerId) stop(e.type === 'pointerup', e) }
    const touch = (e: TouchEvent) => {
      if (e.touches.length !== 1) return cancel()
      if (e.type === 'touchstart') begin(e.target, coords(e.touches[0]))
      else move(e, coords(e.touches[0]))
    }
    const end = (e: TouchEvent) => stop(e.type === 'touchend', e)
    const key = (e: KeyboardEvent) => {
      if (drag && e.key === 'Escape') { e.preventDefault(); e.stopPropagation(); cancel() }
    }
    const click = (e: MouseEvent) => {
      if (performance.now() < ignore && e.detail) { e.preventDefault(); e.stopPropagation() }
    }
    const controller = new AbortController()
    const { signal } = controller
    scroll.addEventListener('pointerdown', down, { signal })
    window.addEventListener('pointermove', update, { signal })
    window.addEventListener('pointerup', up, { signal })
    window.addEventListener('pointercancel', up, { signal })
    scroll.addEventListener('touchstart', touch, { signal, passive: true })
    scroll.addEventListener('touchmove', touch, { signal, passive: false })
    scroll.addEventListener('touchend', end, { signal, passive: false })
    scroll.addEventListener('touchcancel', cancel, { signal })
    window.addEventListener('keydown', key, { signal, capture: true })
    window.addEventListener('blur', cancel, { signal })
    scroll.addEventListener('click', click, { signal, capture: true })
    return () => { controller.abort(); cancel() }
  }, [enabled, ref, width])
  return preview
}
