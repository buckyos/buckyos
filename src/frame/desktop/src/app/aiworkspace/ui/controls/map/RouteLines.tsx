import type { ReactElement } from 'react'
import { located, routeArc, screenPoint, segmentPoints, type Camera, type DayGroup, type LatLon, type MapRoute, type Size, type TravelMode } from '@controls/map'

export function RouteLines({ containerId, cam, size, groups, routes, colors, mode }: {
  containerId: string; cam: Camera; size: Size; groups: DayGroup[]; routes: MapRoute[]; colors: Map<string, string>; mode?: TravelMode
}) {
  const project = (p: LatLon) => screenPoint(cam, size, p.lat, p.lon)
  const lines: { key: string; group: string; points: LatLon[]; mode?: TravelMode }[] = []
  const transfers: ReactElement[] = []
  const planned = new Set(routes.map((r) => r.group))
  for (const g of groups) {
    if (!g.key || planned.has(g.key)) continue
    const points = g.places.filter(located)
    if (points.length > 1) lines.push({ key: g.key, group: g.key, points, mode })
  }
  for (const r of routes) {
    r.segments.forEach((segment, i) => {
      const points = segmentPoints(segment)
      if (!points.length) return
      const key = `route:${r.index}:${i}`
      lines.push({ key, group: r.group, points, mode: segment.mode })
      if (i < r.segments.length - 1) {
        const at = project(points[points.length - 1])
        transfers.push(<circle key={key} cx={at.x} cy={at.y} r={4} fill="white" stroke={colors.get(r.group)} strokeWidth={2.5} />)
      }
    })
  }
  if (!lines.length) return null
  lines.sort((a, b) => Number(a.mode === 'walking') - Number(b.mode === 'walking'))
  return (
    <svg className="aiws-map-routes" aria-hidden="true" data-testid={`aiws-map-routes-${containerId}`}>
      {lines.map((line) => {
        const points = line.points.map(project)
        const walk = line.mode === 'walking'
        const arc = line.mode && !walk
        const shape = arc ? <path d={points.slice(1).map((p, i) => routeArc(points[i], p)).join(' ')} />
          : <polyline points={points.map((p) => `${p.x.toFixed(1)},${p.y.toFixed(1)}`).join(' ')} />
        return (
          <g key={line.key} data-route={line.key} data-mode={line.mode} strokeDasharray={walk ? '6 8' : undefined}>
            <g stroke="white" strokeWidth={walk ? 7 : 6} opacity={0.85}>{shape}</g>
            <g stroke={colors.get(line.group)} strokeWidth={walk ? 4 : 3} opacity={arc ? 0.76 : 1}>{shape}</g>
          </g>
        )
      })}
      {transfers}
    </svg>
  )
}
