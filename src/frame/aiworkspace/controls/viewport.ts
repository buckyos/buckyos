import type { ViewportPlacement } from './placement.ts'
import type { Rect } from './tree.ts'

const GAP = 8
const clamp = (n: number, lo: number, hi: number) => Math.min(Math.max(n, lo), hi)
const right = (r: Rect) => r.x + r.w
const bottom = (r: Rect) => r.y + r.h

export function anchored(p: ViewportPlacement, safe: Rect): Rect {
  const w = Math.min(p.w, safe.w), h = Math.min(p.h, safe.h)
  const dx = p.dx ?? 0, dy = p.dy ?? 0
  return { x: clamp(p.anchor.endsWith('right') ? right(safe) - dx - w : safe.x + dx, safe.x, right(safe) - w),
    y: clamp(p.anchor.startsWith('bottom') ? bottom(safe) - dy - h : safe.y + dy, safe.y, bottom(safe) - h), w, h }
}

export function adjustViewport(p: ViewportPlacement, dx: number, dy: number, resize = false): ViewportPlacement {
  const x = p.anchor.endsWith('right') ? -dx : dx
  const y = p.anchor.startsWith('bottom') ? -dy : dy
  return resize ? { ...p, w: Math.max(1, p.w + x), h: Math.max(1, p.h + y) }
    : { ...p, dx: Math.max(0, (p.dx ?? 0) + x), dy: Math.max(0, (p.dy ?? 0) + y) }
}

// Work in distances from the anchor. For each possible starting edge, sweep the obstacles
// downwards, narrowing the free strip as needed. Prefer full size, then area, distance and horizontal movement.
function fit(p: ViewportPlacement, safe: Rect, obstacles: Rect[]): Rect | null {
  const start = anchored(p, safe)
  const east = p.anchor.endsWith('right'), south = p.anchor.startsWith('bottom')
  const local = (r: Rect) => ({ ...r, x: east ? right(safe) - right(r) : r.x - safe.x, y: south ? bottom(safe) - bottom(r) : r.y - safe.y })
  const origin = local(start)
  const blocks = obstacles.map(local).sort((a, b) => a.y - b.y)
  const xs = new Set([origin.x, ...blocks.map((b) => right(b) + GAP)])
  const ys = new Set([origin.y, ...blocks.map((b) => bottom(b) + GAP)])
  let best: Rect | null = null
  let area = 0, distance = Infinity, vertical = Infinity
  for (const x of xs) for (const y of ys) {
    if (x < origin.x || y < origin.y || x >= safe.w || y >= safe.h) continue
    const cost = Math.hypot(x - origin.x, y - origin.y)
    if (area === start.w * start.h && cost > distance) continue
    let w = Math.min(start.w, safe.w - x)
    const maxH = Math.min(start.h, safe.h - y)
    const consider = (h: number) => {
      if (w < Math.min(44, p.w) || h < Math.min(36, p.h)) return
      if (w * h < area || (w * h === area && (cost > distance || (cost === distance && y >= vertical)))) return
      area = w * h
      distance = cost
      vertical = y
      best = { x: east ? right(safe) - x - w : safe.x + x, y: south ? bottom(safe) - y - h : safe.y + y, w, h }
    }
    for (const b of blocks) {
      if (b.y >= y + maxH + GAP || w <= 0) break
      if (bottom(b) + GAP <= y || right(b) + GAP <= x || b.x >= x + w + GAP) continue
      consider(b.y - GAP - y)
      w = b.x - GAP - x
    }
    consider(maxH)
    if (distance === 0 && area === start.w * start.h) return start
  }
  return best
}

export interface FloatingItem { id: string; viewport: ViewportPlacement }

/** Input is in stable tree order. The returned list is painted back to front. */
export function arrangeViewport(items: FloatingItem[], safe: Rect, obstacles: Rect[], fullscreen?: string | null) {
  const placed = new Map<string, Rect>()
  const blocked = [...obstacles]
  const bodies = items.filter((i) => i.viewport.fill)
  const body = fullscreen === undefined ? bodies.find((i) => i.viewport.fill === 'primary') : bodies.find((i) => i.id === fullscreen)
  items = items.filter((i) => !i.viewport.fill)
  const layers = [items.filter((i) => i.viewport.role === 'toolbar'), items.filter((i) => i.viewport.role !== 'toolbar')]
  for (const layer of layers) {
    const higher = [...blocked]
    for (const { id, viewport } of [...layer].reverse()) {
      let r = fit(viewport, safe, blocked)
      if (!r && blocked.length > higher.length) {
        const overlap = fit(viewport, safe, higher)
        // A completely occluded frame cannot be reached, even via the App-mode restore action.
        if (overlap && !blocked.slice(higher.length).some((peer) =>
          peer.x <= overlap.x && peer.y <= overlap.y && right(peer) >= right(overlap) && bottom(peer) >= bottom(overlap))) r = overlap
      }
      if (r) { placed.set(id, r); blocked.push(r) }
    }
  }
  if (body && safe.w && safe.h) {
    let top = safe.y, end = bottom(safe)
    for (const r of [...obstacles, ...items.filter((i) => i.viewport.role === 'toolbar').flatMap((i) => placed.get(i.id) ?? [])]) {
      if (r.h > safe.h / 2) continue
      if (r.y < safe.y + safe.h / 2) top = Math.max(top, bottom(r) + GAP)
      else end = Math.min(end, r.y - GAP)
    }
    placed.set(body.id, end - top >= Math.min(120, safe.h / 2) ? { ...safe, y: top, h: end - top } : safe)
  }
  return placed
}
