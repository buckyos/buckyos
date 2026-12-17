import type { Rect } from '../canvas/render/camera'

const GAP = 12

export function besideRect(a: Rect, size: { w: number; h: number }, area: { w: number; h: number }, insets: { top: number; right: number; bottom: number; left: number }, fallbackY?: number) {
  const minX = insets.left + 8, maxX = area.w - insets.right - 8, minY = insets.top + 8, maxY = area.h - insets.bottom - 8
  const clampY = (y: number) => Math.max(minY, Math.min(y, maxY - size.h))
  const clampX = (x: number) => Math.max(minX, Math.min(x, maxX - size.w))
  if (a.x + a.w + GAP + size.w <= maxX) return { x: a.x + a.w + GAP, y: clampY(a.y) }
  if (a.x - GAP - size.w >= minX) return { x: a.x - GAP - size.w, y: clampY(a.y) }
  if (a.y + a.h + GAP + size.h <= maxY) return { x: clampX(a.x), y: a.y + a.h + GAP }
  if (a.y - GAP - size.h >= minY) return { x: clampX(a.x), y: a.y - GAP - size.h }
  return { x: clampX(maxX - size.w), y: clampY(fallbackY ?? minY) }
}
