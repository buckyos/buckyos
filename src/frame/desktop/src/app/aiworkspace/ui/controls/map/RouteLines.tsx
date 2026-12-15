import type { ReactElement } from 'react'
import { Bike, Bus, Car, ChevronRight, Footprints, Plane, Ship, TrainFront, TramFront } from 'lucide-react'
import { located, routeArc, routeGeometry, screenPoint, type Camera, type DayGroup, type LatLon, type MapRoute, type Point, type SequenceArrow, type Size, type TravelMode, type Walk } from '@controls/map'
import { useAiwsText } from '../../../useAiwsText'
import { walkingText } from './walkingText'
import { arrowPosition, type visitLayout } from './visitLayout'

function walkLabel(points: Point[], size: Size, pins: Point[], labels: Point[]) {
  const lengths = points.map((p, i) => i ? Math.hypot(p.x - points[i - 1].x, p.y - points[i - 1].y) : 0)
  const length = lengths.reduce((n, d) => n + d, 0)
  if (length < 54) return null
  let remaining = length / 2
  for (let i = 1; i < points.length; i++) {
    if (remaining > lengths[i]) { remaining -= lengths[i]; continue }
    const a = points[i - 1], b = points[i], t = remaining / lengths[i]
    const midX = a.x + (b.x - a.x) * t, midY = a.y + (b.y - a.y) * t
    for (const [dx, dy] of [[0, -28], [0, 28], [90, 0], [-90, 0], [65, -36], [-65, 36], [65, 36], [-65, -36]]) {
      const x = midX + dx, y = midY + dy
      if (x < 84 || x > size.w - 84 || y < 16 || y > size.h - 38 || (x > size.w - 142 && y < 200)) continue
      if (pins.some((p) => Math.abs(p.x - x) < 96 && y >= p.y - 52 && y <= p.y + 16)) continue
      if (points.some((p, j) => {
        const q = points[j - 1]
        return q && Math.min(q.x, p.x) < x + 76 && Math.max(q.x, p.x) > x - 76 && Math.min(q.y, p.y) < y + 16 && Math.max(q.y, p.y) > y - 16
      })) continue
      if (!labels.some((p) => Math.abs(p.x - x) < 164 && Math.abs(p.y - y) < 30)) return { x, y }
    }
    break
  }
  return null
}

type Layout = ReturnType<typeof visitLayout>
const methods = new Map(Object.entries({
  bicycling: Bike, driving: Car, transit: Bus, walking: Footprints, train: TrainFront, rail: TrainFront, metro: TramFront, subway: TramFront,
  flight: Plane, plane: Plane, air: Plane, bus: Bus, taxi: Car, ferry: Ship, ship: Ship,
}))

export function RouteLines({ containerId, cam, size, groups, routes, colors, mode, pins, sequence, onSelect, overview }: {
  containerId: string; cam: Camera; size: Size; groups: DayGroup[]; routes: MapRoute[]; colors: Map<string, string>; mode?: TravelMode; pins: LatLon[]; sequence?: SequenceArrow[]; onSelect?: (record: string) => void; overview?: Layout
}) {
  const text = useAiwsText()
  const project = (p: LatLon) => screenPoint(cam, size, p.lat, p.lon)
  const lines: { key: string; group: string; points: LatLon[]; mode?: TravelMode; method?: string; walk?: Walk; record?: string; title?: string; hint?: boolean; color?: string; completed?: boolean; arrival?: number }[] = []
  const arrows: ReactElement[] = []
  const transfers: ReactElement[] = []
  sequence?.forEach(({ group, start, end, color, completed, arrival }, i) => {
    lines.push({ key: 'sequence:' + i, group, points: [start, end], hint: true, color, completed, arrival })
  })
  const transferPoints: Point[] = []
  const planned = new Set(routes.map((r) => r.group))
  for (const g of groups) {
    if (sequence || !g.key || planned.has(g.key) || mode === 'walking') continue
    const points = g.places.filter(located)
    if (points.length > 1) lines.push({ key: g.key, group: g.key, points, mode })
  }
  for (const r of routes) {
    r.segments.forEach((segment, i) => {
      const points = routeGeometry(segment)
      const key = `route:${r.index}:${i}`
      if (points.length) lines.push({ key, group: r.group, points, mode: segment.mode, method: r.method, record: r.record, title: segment.line, color: r.color, completed: r.completed, arrival: r.arrival, walk: typeof segment.walk === 'object' ? segment.walk : undefined })
      if (i < r.segments.length - 1 && segment.to?.lat != null && segment.to.lon != null) {
        const at = project({ lat: segment.to.lat, lon: segment.to.lon })
        transferPoints.push(at)
        transfers.push(<circle key={key} cx={at.x} cy={at.y} r={4} fill="white" stroke={colors.get(r.group)} strokeWidth={2.5} />)
      }
    })
  }
  if (!lines.length) return null
  lines.sort((a, b) => Number(a.mode === 'walking') - Number(b.mode === 'walking'))
  const markers = lines.some((l) => l.walk) ? [...pins.map(project), ...transferPoints] : []
  const labels: (Point & { key: string; value: string; color?: string })[] = []
  const shapes = lines.map((line) => {
    const points = line.points.map(project)
    if (line.walk && !overview) {
      const at = walkLabel(points, size, markers, labels)
      if (at) labels.push({ ...at, key: line.key, value: walkingText(text, line.walk), color: colors.get(line.group) })
    }
    const walk = line.mode === 'walking'
    const arc = (overview || line.mode || line.record) && !walk
    const color = line.color ?? colors.get(line.group)
    const opacity = overview ? line.completed ? 0.23 : 1 : undefined
    if (line.record || line.hint) {
      const at = overview && line.arrival ? overview.positions.get(line.arrival) : arrowPosition(points, !!arc)
      const style = { ...at, color, opacity }
      const icon = overview
        ? <svg viewBox="0 0 18 18" width={18} height={18} aria-hidden="true"><polygon points="3,3 17,9 3,15 6,9" fill="currentColor" stroke="white" strokeWidth={2} strokeLinejoin="round" paintOrder="stroke fill" /></svg>
        : <ChevronRight size={18} strokeWidth={3} aria-hidden="true" />
      if (at && at.left >= 0 && at.left <= size.w && at.top >= 0 && at.top <= size.h) {
        const record = line.record
        const Icon = methods.get(line.mode || line.method?.toLowerCase() || '')
        const point = overview && Icon && arrowPosition(points, !!arc, overview, { x: at.left, y: at.top })
        if (point && Icon) {
          arrows.push(<span key={line.key + '-mode'} className="aiws-map-vehicle" aria-hidden="true"
            style={{ left: point.left, top: point.top, color, opacity }}><Icon size={14} /></span>)
        }
        arrows.push(record && onSelect ?
          <button type="button" key={line.key} className="aiws-map-arrow" data-arrival={line.arrival} style={style}
            aria-label={line.title || text.t('aiworkspace.map.showRoute')} data-testid={'aiws-map-arrow-' + record} onClick={() => onSelect(record)}>{icon}</button> :
          <span key={line.key} aria-hidden="true" className="aiws-map-arrow" data-arrival={line.arrival} style={style}>{icon}</span>)
      }
    }
    const shape = arc ? <path d={points.slice(1).map((p, i) => routeArc(points[i], p)).join(' ')} />
      : <polyline points={points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ')} />
    return (
      <g key={line.key} data-route={line.key} data-mode={line.mode} data-arrival={line.arrival} opacity={opacity} strokeDasharray={line.hint && !overview ? '2 7' : walk ? '6 8' : undefined}>
        <g stroke="white" strokeWidth={walk ? 7 : 6} opacity={0.85}>{shape}</g>
        <g stroke={color} strokeWidth={walk ? 4 : 3} opacity={arc && !overview ? 0.76 : 1}>{shape}</g>
      </g>
    )
  })
  return <>
    <svg className="aiws-map-routes" aria-hidden="true" data-testid={`aiws-map-routes-${containerId}`}>
      {shapes}
      {transfers}
    </svg>
    {arrows}
    {labels.map((label) => (
      <span key={label.key} className="aiws-map-walk-label" style={{ left: label.x, top: label.y }}>
        <Footprints size={13} color={label.color} aria-hidden="true" />{label.value}
      </span>
    ))}
  </>
}
