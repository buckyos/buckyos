import { fitCamera, panCamera, routeGeometry, screenPoint, type Camera, type LatLon, type MapRoute, type Point, type SequenceArrow, type Size, type StickerBox } from '@controls/map'
import type { Place } from './PlaceDetail'

type Insets = { top: number; bottom: number; left: number; right: number }
type Pin = Point & { place: Place; nearby: Place[]; label?: StickerBox; extra: number }

function pathPoint(a: Point, b: Point, length: number, t: number, arc: boolean) {
  const dx = b.x - a.x, dy = b.y - a.y
  const bend = arc ? 2 * Math.min(0.3, 64 / Math.max(1, length)) : 0
  const x = a.x + dx * t + dy * bend * t * (1 - t), y = a.y + dy * t - dx * bend * t * (1 - t)
  const turn = bend * (1 - 2 * t)
  return { x, y, angle: Math.atan2(dy - dx * turn, dx + dy * turn) }
}

export function arrowPosition(points: Point[], arc: boolean, layout?: { fits: (box: StickerBox, round?: boolean) => boolean; compact: boolean }, avoid?: Point) {
  const lengths = points.slice(1).map((b, i) => Math.hypot(b.x - points[i].x, b.y - points[i].y))
  const total = lengths.reduce((a, b) => a + b, 0)
  if (total < 6 || (avoid && total < 90)) return
  const offsets = !layout ? [0.5] : avoid ? [0.38, 0.62, 0.28, 0.72] : [0.64, 0.5, 0.36, 0.24, 0.76, 0.12, 0.88, 0.46, 0.54]
  for (const fraction of offsets) {
    let remaining = total * fraction
    for (const [i, length] of lengths.entries()) {
      if (remaining > length || !length) { remaining -= length; continue }
      const a = points[i], b = points[i + 1], t = remaining / length
      const { x: left, y: top, angle } = pathPoint(a, b, length, t, arc)
      const radius = avoid ? 13 : layout?.compact && total < 70 ? 2 : layout?.compact ? 4 : 7
      if (layout && (!layout.fits({ x: left - radius, y: top - radius, w: radius * 2, h: radius * 2 }, true) ||
        (avoid && Math.hypot(left - avoid.x, top - avoid.y) < 24))) break
      return { left, top, transform: 'translate(-50%, -50%) rotate(' + angle + 'rad)' }
    }
  }
}

function centralArea(size: Size, insets: Insets) {
  const w = size.w - insets.left - insets.right
  const h = size.h - insets.top - insets.bottom
  const extra = w > 600 && h < 360 ? Math.min(72, Math.max(0, insets.bottom - 20)) : 0
  return { w, h, extra, flank: 190 }
}

export function visitTools(size: Size, insets: Insets): StickerBox {
  const button = 44, gap = 8
  const column = 4 * button + 2 * gap
  const wrap = size.h - insets.top - insets.bottom < column + 2 * gap
  const w = wrap ? 2 * button + gap : button
  return { x: size.w - insets.right - 12 - w, y: insets.top + gap, w, h: wrap ? w : column }
}

export function underTools(point: Point, tools: StickerBox) {
  return point.x + 36 > tools.x && point.y - 22 < tools.y + tools.h && point.y + 22 > tools.y
}

export function fitVisits(points: LatLon[], size: Size, insets: Insets, tools: StickerBox) {
  const fitted = fitArea(points, size, insets)
  if (!points.some(p => underTools(screenPoint(fitted, size, p.lat, p.lon), tools))) return fitted
  return fitArea(points, size, { ...insets, right: size.w - tools.x })
}

function fitArea(points: LatLon[], size: Size, insets: Insets) {
  const { top, bottom, left, right } = insets
  const { w, h, extra, flank } = centralArea(size, insets)
  const fit = fitCamera(points, { w, h }, { padding: Math.min(36, h / 7), maxZoom: 16 })
  if (extra) {
    const central = fitCamera(points, { w: w - 2 * flank, h: h + extra }, { padding: 26, maxZoom: 16 })
    if (central.zoom > fit.zoom) return panCamera(central, (left - right) / 2, (top - bottom + extra) / 2)
  }
  return panCamera(fit, (left - right) / 2, (top - bottom) / 2)
}

const pinRadius = (size: Size) => size.w <= 350 || size.h <= 460 ? 14 : 17

export function nearbyGroups(places: Place[], cam: Camera, size: Size) {
  const radius = pinRadius(size)
  const groups: (Point & { places: Place[] })[] = []
  for (const place of places) {
    if (place.lat == null || place.lon == null) continue
    const at = screenPoint(cam, size, place.lat, place.lon)
    if (at.x < -22 || at.y < -22 || at.x > size.w + 22 || at.y > size.h + 22) continue
    const group = groups.find(p => Math.hypot(p.x - at.x, p.y - at.y) < 2 * radius - 3)
    if (group) group.places.push(place)
    else groups.push({ ...at, places: [place] })
  }
  return groups
}

export function visitLayout(places: Place[], cam: Camera, size: Size, insets: Insets, selected: string | null, arrows: SequenceArrow[], routes: MapRoute[], tools: StickerBox) {
  const { left, top } = insets
  const { extra, flank } = centralArea(size, insets)
  const radius = pinRadius(size)
  const right = size.w - insets.right, bottom = size.h - insets.bottom
  const groups = nearbyGroups(places.filter(p => p.visit), cam, size)
  const priority = (p: Place) => p.visit?.current ? 2 : p.key === selected ? 1 : 0
  const pins: Pin[] = []
  for (const { x, y, places: nearby } of groups) {
    const shown = [...nearby].sort((a, b) => priority(b) - priority(a)).slice(0, 2)
    shown.sort((a, b) => a.visit!.number - b.visit!.number)
    shown.forEach((place, i) => {
      pins.push({ x: x + (shown.length === 1 ? 0 : i ? 15 : -15), y, place, nearby, extra: i ? nearby.length - 2 : 0 })
    })
  }
  const occupied: StickerBox[] = pins.map(({ x, y }) => ({ x: x - radius, y: y - radius, w: 2 * radius, h: 2 * radius }))
  occupied.push(tools)
  const fits = ({ x, y, w, h }: StickerBox, round = false) => x >= left + 4 && x + w <= right - 4 && y >= top + 4 &&
    y + h <= bottom - 4 + (x >= left + flank && x + w <= right - flank ? extra : 0) &&
    !occupied.some((b, i) => round && i < pins.length
      ? Math.hypot(pins[i].x - x - w / 2, pins[i].y - y - h / 2) < radius + w / 2
      : b.x < x + w + 1 && b.x + b.w + 1 > x && b.y < y + h + 1 && b.y + b.h + 1 > y)
  const paths: Point[] = []
  const compact = radius < 16
  const positions = new Map<number, NonNullable<ReturnType<typeof arrowPosition>>>()
  const project = ({ lat, lon }: LatLon) => screenPoint(cam, size, lat, lon)
  const reserve = (points: Point[], arc: boolean, arrival?: number) => {
    if (points.length < 2 || !arrival) return
    const at = arrowPosition(points, arc, { fits, compact })
    if (at) {
      positions.set(arrival, at)
      occupied.push({ x: at.left - 6, y: at.top - 6, w: 12, h: 12 })
    }
    if (arc) {
      const [a, b] = points
      const length = Math.hypot(a.x - b.x, a.y - b.y)
      for (let i = 1; i < 10; i++) paths.push(pathPoint(a, b, length, i / 10, true))
    } else for (let i = 1; i < points.length; i += Math.ceil(points.length / 32)) paths.push(points[i])
  }
  for (const { start, end, arrival } of arrows) reserve([project(start), project(end)], true, arrival)
  for (const route of routes) for (const segment of route.segments) {
    reserve(routeGeometry(segment).map(project), segment.mode !== 'walking', route.arrival)
  }
  const crossings = ({ x, y, w, h }: StickerBox) => paths.reduce((n, p) =>
    p.x > x - 6 && p.x < x + w + 6 && p.y > y - 6 && p.y < y + h + 6 ? n + 1 : n, 0)
  const named = new Set<string>()
  for (const pin of [...pins].sort((a, b) => priority(b.place) - priority(a.place))) {
    const { x, y, place } = pin
    const id = place.sourceId + '/' + place.id
    if (!place.title || (named.has(id) && !place.visit?.current)) continue
    const text = [...place.title.slice(0, 30)].reduce((sum, c) => sum + (c.charCodeAt(0) > 255 ? 13 : 7), 0)
    const width = Math.min(160, text + (place.visit?.current ? 50 : 34))
    const gap = place.visit?.current ? 28 : 21
    const h = 24
    for (const w of [width, Math.min(width, 82), place.visit?.current ? 42 : Math.min(width, 60)]) {
      const center = Math.max(left + 4, Math.min(right - w - 4, x - w / 2))
      const choices = [[x + gap, y - h / 2], [x - gap - w, y - h / 2], [center, y - gap - h], [center, y + gap]]
      const box = choices.map(([x, y]) => ({ x, y, w, h })).filter(box => fits(box))
        .sort((a, b) => crossings(a) - crossings(b))[0]
      if (!box) continue
      pin.label = box
      named.add(id)
      occupied.push(box)
      break
    }
  }
  return { pins, fits, compact, positions }
}
