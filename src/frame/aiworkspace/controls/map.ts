/* The official map control (官网京都故事 TODO T18–T20): the places of standard place tables (`buckyos.place@1`;
 * schemas/standard-tables.md) as pins on a slippy map of raster tiles (OpenStreetMap's by default), a day's places joined
 * in their order, and links that hand a place or a day's route to a navigation app. What every reader shares: the
 * catalogue entry and the self-description an Agent reads, the Web Mercator arithmetic, the tile addresses, the grouping
 * of places into days and the navigation links (one small function per provider). The Desktop draws and drives it. */

import type { ControlDescriptor } from './catalog.ts'
import { recordAt, selectedStops, shareScope, stopEndpoints, stopOrder, textOf, visibleStops, type StopFields, type StopRow } from './stops.ts'
import type { Template } from './projection.ts'

export const MAP_KIND = 'map'
/** The place tables a map shows (a list binding). */
export const PLACES_BINDING = 'places'
export const PLACE_SCHEMA_ID = 'buckyos.place@1'
export const PLACE_CATEGORIES = ['sight', 'food', 'lodging', 'transport', 'shop', 'other'] as const

// ---- tiles (OpenStreetMap Tile Usage Policy: this address, the attribution always shown, no prefetching)

export const OSM_TILE_URL = 'https://tile.openstreetmap.org/{z}/{x}/{y}.png'
export const OSM_ATTRIBUTION = '© OpenStreetMap contributors'
export const OSM_COPYRIGHT_URL = 'https://www.openstreetmap.org/copyright'
export const TILE_SIZE = 256
export const MIN_ZOOM = 1
export const MAX_ZOOM = 19

/** A tile address template: https, `{z}`, `{x}` and `{y}`, at most 512 characters, no spaces. */
export function isTileTemplate(value: unknown): value is string {
  return typeof value === 'string' && value.length <= 512 && value.startsWith('https://') && !/\s/.test(value)
    && value.includes('{z}') && value.includes('{x}') && value.includes('{y}')
}

/** The template a map's `config.tile_url` names, else OpenStreetMap's. */
export function tileTemplate(configured: unknown): string {
  return isTileTemplate(configured) ? configured : OSM_TILE_URL
}

export function tileUrl(template: string, z: number, x: number, y: number): string {
  return template.replaceAll('{z}', String(z)).replaceAll('{x}', String(x)).replaceAll('{y}', String(y))
}

// ---- Web Mercator (EPSG:3857): world pixels at a zoom, 256 px tiles

export interface LatLon { lat: number; lon: number }
export interface Point { x: number; y: number }
export interface Size { w: number; h: number }
/** What a map shows: its centre and a zoom (fractional while pinching). */
export interface Camera { lat: number; lon: number; zoom: number }

const MAX_LAT = 85.05112878
const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v))
export const worldSize = (zoom: number) => TILE_SIZE * 2 ** zoom

export function toWorld(lat: number, lon: number, zoom: number): Point {
  const s = worldSize(zoom)
  const sin = Math.sin((clamp(lat, -MAX_LAT, MAX_LAT) * Math.PI) / 180)
  return { x: ((lon + 180) / 360) * s, y: (0.5 - Math.log((1 + sin) / (1 - sin)) / (4 * Math.PI)) * s }
}

export function fromWorld(x: number, y: number, zoom: number): LatLon {
  const s = worldSize(zoom)
  const n = Math.PI - (2 * Math.PI * clamp(y, 0, s)) / s
  return { lat: (180 / Math.PI) * Math.atan(Math.sinh(n)), lon: ((((x / s) * 360) % 360) + 360) % 360 - 180 }
}

/** Where a place is drawn in a map of `size` (pixels from its top-left). */
export function screenPoint(cam: Camera, size: Size, lat: number, lon: number): Point {
  const c = toWorld(cam.lat, cam.lon, cam.zoom)
  const p = toWorld(lat, lon, cam.zoom)
  let dx = p.x - c.x
  const s = worldSize(cam.zoom)
  // the nearer copy of the world (a place across the antimeridian)
  if (dx > s / 2) dx -= s
  else if (dx < -s / 2) dx += s
  return { x: dx + size.w / 2, y: p.y - c.y + size.h / 2 }
}

/** The place under a point of the map. */
export function pointAt(cam: Camera, size: Size, x: number, y: number): LatLon {
  const c = toWorld(cam.lat, cam.lon, cam.zoom)
  return fromWorld(c.x + x - size.w / 2, c.y + y - size.h / 2, cam.zoom)
}

/** The map dragged by (dx, dy) screen pixels. */
export function panCamera(cam: Camera, dx: number, dy: number): Camera {
  const c = toWorld(cam.lat, cam.lon, cam.zoom)
  const at = fromWorld(c.x - dx, c.y - dy, cam.zoom)
  return { ...at, zoom: cam.zoom }
}

/** Another zoom, the place under `anchor` (default: the centre) staying where it is. */
export function zoomCamera(cam: Camera, size: Size, zoom: number, anchor?: Point): Camera {
  const z = clamp(zoom, MIN_ZOOM, MAX_ZOOM)
  if (!anchor) return { ...cam, zoom: z }
  const under = pointAt(cam, size, anchor.x, anchor.y)
  const p = toWorld(under.lat, under.lon, z)
  const centre = fromWorld(p.x - (anchor.x - size.w / 2), p.y - (anchor.y - size.h / 2), z)
  return { ...centre, zoom: z }
}

/** The world when there is nothing to show. */
export const WORLD_CAMERA: Camera = { lat: 20, lon: 0, zoom: 2 }

/** The camera showing every point with `padding` around them (one point: at `single` zoom). */
export function fitCamera(points: readonly LatLon[], size: Size, opts: { padding?: number; maxZoom?: number; single?: number } = {}): Camera {
  if (points.length === 0) return { ...WORLD_CAMERA }
  const padding = opts.padding ?? 48
  const maxZoom = opts.maxZoom ?? 17
  if (points.length === 1) return { lat: points[0].lat, lon: points[0].lon, zoom: Math.min(maxZoom, opts.single ?? 15) }
  let minX = Infinity, maxX = -Infinity, minY = Infinity, maxY = -Infinity
  for (const p of points) {
    const { x, y } = toWorld(p.lat, p.lon, 0)
    minX = Math.min(minX, x)
    maxX = Math.max(maxX, x)
    minY = Math.min(minY, y)
    maxY = Math.max(maxY, y)
  }
  const w = Math.max(1, size.w - 2 * padding), h = Math.max(1, size.h - 2 * padding)
  const zx = maxX > minX ? Math.log2(w / (maxX - minX)) : maxZoom
  const zy = maxY > minY ? Math.log2(h / (maxY - minY)) : maxZoom
  const zoom = clamp(Math.floor(Math.min(zx, zy, maxZoom) * 4) / 4, MIN_ZOOM, MAX_ZOOM)
  const centre = fromWorld((minX + maxX) / 2, (minY + maxY) / 2, 0)
  return { ...centre, zoom }
}

export interface TileSpot { key: string; z: number; x: number; y: number; left: number; top: number; size: number }

/** The tiles that cover the map now, and where each is drawn: whole zoom levels (the nearest one, scaled), only what is
 * visible — no border of tiles fetched ahead. */
export function visibleTiles(cam: Camera, size: Size): TileSpot[] {
  const z = clamp(Math.round(cam.zoom), 0, MAX_ZOOM)
  const scale = 2 ** (cam.zoom - z)
  const tile = TILE_SIZE * scale
  const c = toWorld(cam.lat, cam.lon, z)
  // the map's top-left in world pixels of level z
  const x0 = c.x - size.w / 2 / scale, y0 = c.y - size.h / 2 / scale
  const n = 2 ** z
  const out: TileSpot[] = []
  const first = { x: Math.floor(x0 / TILE_SIZE), y: Math.max(0, Math.floor(y0 / TILE_SIZE)) }
  const last = { x: Math.floor((x0 + size.w / scale - 1e-6) / TILE_SIZE), y: Math.min(n - 1, Math.floor((y0 + size.h / scale - 1e-6) / TILE_SIZE)) }
  for (let ty = first.y; ty <= last.y; ty++) {
    for (let tx = first.x; tx <= last.x; tx++) {
      const wrapped = ((tx % n) + n) % n
      out.push({ key: `${z}/${tx}/${ty}`, z, x: wrapped, y: ty, left: (tx * TILE_SIZE - x0) * scale, top: (ty * TILE_SIZE - y0) * scale, size: tile })
    }
  }
  return out
}

// ---- places, by day and order

export interface PlaceItem {
  id: string
  visit?: MapVisit & { current: boolean; color: string }
  title: string
  address: string | null
  lat: number | null
  lon: number | null
  exit?: { lat: number | null; lon: number | null }
  category: string | null
  day: number | null
  date: string | null
  order: string | null
  note: string | null
  url: string | null
}

const str = (v: unknown) => (typeof v === 'string' && v.trim() ? v : null)
const coord = (v: unknown, max: number) => (typeof v === 'number' && Number.isFinite(v) && Math.abs(v) <= max ? v : null)

/** A place record's values as the map reads them (out-of-range values count as absent). */
export function placeItem(recordId: string, values: Record<string, unknown>, fields?: StopFields): PlaceItem {
  const day = typeof values.day === 'number' && Number.isInteger(values.day) && values.day >= 1 ? values.day : null
  const url = str(values.url)
  const lat = fields?.exit_lat ? values[fields.exit_lat] : null
  const lon = fields?.exit_lon ? values[fields.exit_lon] : null
  return {
    id: recordId, title: str(values.title) ?? '', address: str(values.address), lat: coord(values.lat, 90), lon: coord(values.lon, 180),
    ...(lat == null && lon == null ? {} : { exit: { lat: coord(lat, 90), lon: coord(lon, 180) } }),
    category: str(values.category), day, date: str(values.date), order: str(values.order), note: str(values.note),
    url: url && /^https?:\/\//.test(url) ? url : null,
  }
}

export const located = (p: PlaceItem): p is PlaceItem & { lat: number; lon: number } => p.lat !== null && p.lon !== null

/** Which day a place belongs to: `day:<n>`, else `date:<YYYY-MM-DD>`, else `''` (not planned). */
export function dayKey(p: Pick<PlaceItem, 'day' | 'date'>): string {
  return p.day !== null ? `day:${p.day}` : p.date ? `date:${p.date}` : ''
}

export function mapDayFilter(day: unknown): string | null {
  if (typeof day === 'number' && Number.isInteger(day) && day >= 1) return `day:${day}`
  if (day === 'none') return ''
  if (typeof day === 'string' && /^\d{4}-\d{2}-\d{2}$/.test(day)) {
    const instant = Date.parse(day)
    if (Number.isFinite(instant) && new Date(instant).toISOString().slice(0, 10) === day) return `date:${day}`
  }
  return null
}

/** In their order: order keys first (as text, as the core compares them), then the rest by name. */
export function byOrder(a: PlaceItem, b: PlaceItem): number {
  if (a.order !== null && b.order !== null && a.order !== b.order) return a.order < b.order ? -1 : 1
  if ((a.order === null) !== (b.order === null)) return a.order === null ? 1 : -1
  return a.title.localeCompare(b.title) || (a.id < b.id ? -1 : a.id > b.id ? 1 : 0)
}

export interface DayGroup<T extends PlaceItem = PlaceItem> { key: string; day: number | null; date: string | null; places: T[]; navigation?: NavStop[]; disconnected?: boolean }

/** The places by day — day 1, 2, … then dated ones by date, then those not planned — each day in its order. */
export function dayGroups<T extends PlaceItem>(places: readonly T[]): DayGroup<T>[] {
  const groups = new Map<string, DayGroup<T>>()
  for (const p of places) {
    const key = dayKey(p)
    let g = groups.get(key)
    if (!g) { g = { key, day: p.day, date: p.day === null ? p.date : null, places: [] }; groups.set(key, g) }
    if (g.date === null && p.date) g.date = p.date
    g.places.push(p)
  }
  const rank = (g: DayGroup<T>) => (g.day !== null ? 0 : g.key ? 1 : 2)
  return [...groups.values()]
    .map((g) => ({ ...g, places: g.places.sort(byOrder) }))
    .sort((a, b) => rank(a) - rank(b) || (a.day ?? 0) - (b.day ?? 0) || (a.date ?? '').localeCompare(b.date ?? ''))
}

export function unreferencedPlaces<P extends { key: string }>(places: readonly P[], allVisits: readonly StopRow[], field: string, fields?: StopFields): P[] {
  const used = new Set<string>()
  for (const row of allVisits) {
    const ends = fields?.view_order ? stopEndpoints(row, fields) : null
    for (const value of ends ? [ends.start, ends.end] : [row.values[field]]) {
      const table = textOf((value as { entity_id?: string } | null)?.entity_id)
      if (table) used.add(table + '/' + recordAt(value, table))
    }
  }
  return places.filter(p => !used.has(p.key))
}

export function projectStops<P extends PlaceItem & { sourceId: string; key: string }, R extends StopRow>(
  places: readonly P[], rows: readonly R[], groups: readonly StopRow[], source: string, choices: string, fields: StopFields,
  day: (s: string) => number | null, date: (s: string) => string | null, overview?: MapOverview,
) {
  if (fields.view_order) return projectViewStops(places, rows, groups, source, choices, fields, day, date, overview)
  const byKey = new Map(places.map(p => [p.key, p]))
  const confirmed = new Set(selectedStops(rows, groups, source, choices, fields.choice, fields.selected))
  const pins = new Map<string, P>()
  const visits = new Map<string, R[]>()
  const targets = new Map<string, P>()
  const missing: R[] = []
  const byDay = new Map<string, { day: number | null; date: string | null; visits: { place: P | null; stop: NavStop; route: string }[] }>()
  for (const row of [...rows].sort(stopOrder(fields, day))) {
    const value = row.values[fields.place]
    const sourceId = textOf((value as { entity_id?: string } | null)?.entity_id)
    const p = byKey.get(sourceId + '/' + recordAt(value, sourceId))
    const when = textOf(row.values[fields.date])
    const dateInfo = { day: day(when), date: date(when) }
    const placed = p ? { ...p, ...dateInfo } : null
    if (placed) {
      if (!pins.has(placed.key)) pins.set(placed.key, placed)
      const list = visits.get(placed.key) ?? []
      list.push(row)
      visits.set(placed.key, list)
      targets.set(row.record_id, placed)
    } else missing.push(row)
    const key = dayKey(dateInfo)
    const address = textOf(row.values[fields.location_text])
    if (!confirmed.has(row) || !key || (!placed && !address)) continue
    const group = byDay.get(key) ?? { ...dateInfo, visits: [] }
    group.visits.push({ place: placed, stop: placed ?? { address, title: address }, route: textOf(row.values[fields.route]) })
    byDay.set(key, group)
  }
  const routes: (DayGroup<P> & { route: string; navigation: NavStop[] })[] = []
  for (const [key, group] of byDay) {
    const names = new Set(group.visits.map(v => v.route).filter(Boolean))
    if (!names.size) names.add('')
    for (const route of names) {
      const sequence = group.visits.filter(v => !v.route || v.route === route)
      routes.push({
        key: route ? key + '/' + route : key, route, day: group.day, date: group.date,
        places: sequence.flatMap(v => v.place ? [v.place] : []), navigation: sequence.map(v => v.stop),
      })
    }
  }
  return { places: [...pins.values()], visits, confirmed, targets, missing, routes, segments: [] as MapRoute[], arrows: [] as SequenceArrow[] }
}

// ---- navigation: a place, or a day in order, handed to a maps app (one small function per provider)

import type { NavStop, TravelMode } from './navigation.ts'
export * from './navigation.ts'
export const TRAVEL_MODES: readonly TravelMode[] = ['driving', 'walking', 'bicycling', 'transit']
export const MAP_PHONE_PROPERTIES = {
  phone_overview: { type: 'boolean', default: false, title: 'Full-screen visit overview on phones' },
  phone_presenter: { type: 'object', properties: { entity_id: { type: 'string' } }, required: ['entity_id'], title: 'HTML control supplying visit progress and day colours' },
  phone_prepare_walks: { type: 'string', minLength: 1, title: 'Action label for requesting a walking path from visit details' },
}

const recordId = { type: 'string', minLength: 1, title: 'Unique record id in the bound place tables' }
const recordRef = { type: 'object', required: ['entity_id', 'record_id'], properties: { entity_id: { type: 'string' }, record_id: { type: 'string' } } }
const placeRef = { oneOf: [recordId, recordRef] }
const coordinate = {
  type: 'object', required: ['lat', 'lon'],
  properties: { lat: { type: 'number', minimum: -90, maximum: 90 }, lon: { type: 'number', minimum: -180, maximum: 180 } },
}
const walkingPath = { type: 'array', title: 'Intermediate stops for pedestrian routing, in order', items: coordinate }
const walkResult = {
  type: 'object', title: 'Precomputed pedestrian route, including both ends', required: ['points', 'metres', 'seconds'],
  properties: {
    points: { type: 'array', minItems: 2, items: coordinate },
    metres: { type: 'number', exclusiveMinimum: 0 }, seconds: { type: 'number', exclusiveMinimum: 0 },
  },
}
const transferStop = { ...coordinate, properties: { ...coordinate.properties, title: { type: 'string' } } }
export const MAP_ROUTES_SCHEMA = {
  type: 'array', title: 'Point-to-point routes in display order',
  items: {
    type: 'object', required: ['from', 'to', 'mode'],
    properties: {
      from: placeRef, to: placeRef, mode: { enum: [...TRAVEL_MODES] }, path: walkingPath, walk: walkResult,
      segments: {
        type: 'array', title: 'Transit segments, each starting where the previous one ends',
        items: {
          type: 'object', required: ['mode'],
          properties: {
            mode: { enum: [...TRAVEL_MODES] }, line: { type: 'string' }, path: walkingPath, walk: walkResult,
            to: { title: 'Transfer stop (omit on the final segment)', oneOf: [recordId, recordRef, transferStop] },
          },
        },
      },
    },
  },
}

type RoutePlace = PlaceItem & { sourceId: string }
export type RouteStop = RoutePlace | (LatLon & { title: string })
export interface Walk {
  points: LatLon[]
  metres: number
  seconds: number
}
export type WalkState = Walk | 'pending' | 'failed' | 'missing' | 'idle'
export interface RouteSegment {
  from: RouteStop | null
  to: RouteStop | null
  mode?: TravelMode
  line: string
  path: LatLon[]
  walk?: WalkState
}
interface Arrival { color?: string; completed?: boolean; arrival?: number }
export interface MapRoute extends Arrival {
  record?: string
  input?: string
  asset?: string
  index: number
  group: string
  from: RoutePlace | null
  to: RoutePlace | null
  mode?: TravelMode
  method?: string
  segments: RouteSegment[]
}

const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const validMode = (v: unknown): v is TravelMode => TRAVEL_MODES.includes(v as TravelMode)
const validPoint = (v: unknown): v is LatLon & { title?: unknown } => object(v) && coord(v.lat, 90) !== null && coord(v.lon, 180) !== null
const positive = (n: unknown): n is number => typeof n === 'number' && Number.isFinite(n) && n > 0

export interface SequenceArrow extends Arrival { group: string; start: LatLon; end: LatLon }

export interface MapOverview {
  day?: string
  current?: string
  travel?: boolean
  colors?: Record<string, string>
}

export interface MapVisit {
  number: number
  dayNumber: number
  record: string
  records: string[]
  source: string
  place: string
  day: string
}

export function isSubactivity(row: StopRow): boolean {
  const parent = row.values.parent as { selector?: { kind?: string; record_id?: string } } | undefined
  return (row.tree?.depth ?? 0) > 0 || (parent?.selector?.kind === 'table_record' && !!parent.selector.record_id)
}

export function mapVisits(rows: readonly StopRow[], fields: StopFields, key: (when: string) => string) {
  const visits: MapVisit[] = []
  const numbers = new Map<string, number[]>()
  const links: { from: MapVisit; to: MapVisit; record?: string }[] = []
  const ref = (value: unknown) => {
    const r = value as { entity_id?: string; selector?: { kind?: string; record_id?: string } } | undefined
    if (r?.entity_id && r.selector?.kind === 'table_record' && r.selector.record_id) {
      return { source: r.entity_id, place: r.selector.record_id }
    }
  }
  const scopeOf = (values: StopRow['values']) => {
    const audience = values[fields.audience]
    if (!fields.audience || (fields.all_value && audience === fields.all_value)) return null
    const ids = [fields.group_ids, fields.members].flatMap(field => {
      const v = values[field]
      return (Array.isArray(v) ? v : [v]).filter(Boolean).map(id => field + '/' + id)
    })
    return !audience && !ids.length ? null : ids
  }
  const adjacent = (a: string, b: string) => {
    if (a === b) return true
    if (a.startsWith('D') && b.startsWith('D')) return Number(b.slice(1)) === Number(a.slice(1)) + 1
    if (!/^\d{4}-\d\d-\d\d$/.test(a) || !/^\d{4}-\d\d-\d\d$/.test(b)) return false
    return Date.parse(b) - Date.parse(a) === 86400000
  }
  let previous: { end: MapVisit; segment: boolean; scope: string[] | null } | undefined
  for (const row of rows) {
    const { record_id: record, values, tree } = row
    if (tree?.context || isSubactivity(row) || numbers.has(record)) continue
    const day = key(String(values[fields.date] ?? ''))
    const segment = !!fields.segment_kind && values[fields.kind] === fields.segment_kind
    const first = values[fields.origin] ?? (segment ? undefined : values[fields.place])
    const origin = ref(first)
    const destination = ref(values[fields.destination] ?? (segment ? undefined : first))
    const scope = scopeOf(values)
    const prior = previous?.scope
    const connected = previous && adjacent(previous.end.day, day) && prior?.length !== 0 && scope?.length !== 0 &&
      (!scope || !prior || scope.some(id => prior.includes(id))) ? previous.end : undefined
    const add = (at: { source: string; place: string }) => {
      const visit = { ...at, day, number: visits.length + 1, dayNumber: 0, record, records: [record] }
      visits.push(visit)
      return visit
    }
    let start: MapVisit | undefined
    if (origin) {
      if (connected && (segment || previous?.segment) && connected.source === origin.source && connected.place === origin.place) {
        start = connected
        start.records.push(record)
        if (!segment) {
          start.record = record
          start.day = day
        }
      } else {
        start = add(origin)
        if (connected && day !== 'none') links.push({ from: connected, to: start })
      }
    }
    let end = start
    if (!destination) end = undefined
    else if (segment || destination.source !== start?.source || destination.place !== start?.place) {
      end = add(destination)
      if (start && (segment || day !== 'none')) links.push({ from: start, to: end, record: segment ? record : undefined })
    }
    const stops = start ? [start.number] : []
    if (end && end !== start) stops.push(end.number)
    numbers.set(record, stops)
    previous = end ? { end, segment, scope } : undefined
  }
  const counts = new Map<string, number>()
  for (const visit of visits) {
    visit.dayNumber = (counts.get(visit.day) ?? 0) + 1
    counts.set(visit.day, visit.dayNumber)
  }
  return { visits, numbers, links }
}

function projectViewStops<P extends PlaceItem & { sourceId: string; key: string }, R extends StopRow>(
  places: readonly P[], rows: readonly R[], groups: readonly StopRow[], source: string, choices: string, fields: StopFields,
  day: (s: string) => number | null, date: (s: string) => string | null, overview?: MapOverview,
) {
  const byKey = new Map(places.map(p => [p.key, p]))
  const pins = new Map<string, P>()
  const visits = new Map<string, R[]>()
  const targets = new Map<string, P>()
  const missing: R[] = []
  const confirmed = new Set(selectedStops(visibleStops(rows), groups, source, choices, fields.choice, fields.selected))
  const byDay = new Map<string, DayGroup<P> & { route: string; navigation: NavStop[] }>()
  const explicit = new Set<string>()
  const segments: MapRoute[] = []
  const arrows: SequenceArrow[] = []
  if (overview) {
    const ordered = [...confirmed]
    const rowsById = new Map(ordered.map(row => [row.record_id, row]))
    const keyOf = (when: string) => {
      if (!when || when === 'none') return 'none'
      const n = day(when)
      return n == null ? when : 'D' + n
    }
    const filter = overview.day && overview.day !== 'all' ? keyOf(overview.day) : null
    const sequence = mapVisits(ordered, fields, keyOf)
    const active = overview.travel && overview.current ? rowsById.get(overview.current) : undefined
    const current = active && stopEndpoints(active, fields).start ? sequence.numbers.get(active.record_id)?.[0] : undefined
    const progress = current && sequence.visits[current - 1].day !== 'none' ? current : 0
    const points = new Map<number, P>()
    for (const visit of sequence.visits) {
      if (filter && visit.day !== filter) continue
      const place = byKey.get(visit.source + '/' + visit.place)
      if (!place) continue
      const when = textOf(rowsById.get(visit.record)!.values[fields.date])
      const info = { day: day(when), date: date(when) }
      const key = dayKey(info)
      const group = byDay.get(key) ?? { ...info, key, places: [], route: '', navigation: [] }
      const color = overview.colors?.[visit.day]
      const endpoint = sequence.numbers.get(visit.record)!.indexOf(visit.number)
      const pin = { ...place, ...info, key: place.key + '/' + visit.record + '/' + endpoint,
        visit: { ...visit, color: color && /^#[0-9a-f]{6}$/i.test(color) ? color : '#6b7280', current: current === visit.number } }
      points.set(visit.number, pin)
      pins.set(pin.key, pin)
      visits.set(pin.key, visit.records.map(id => rowsById.get(id)!))
      for (const id of visit.records) if (!targets.has(id)) targets.set(id, pin)
      group.places.push(pin)
      group.navigation.push(pin)
      byDay.set(key, group)
    }
    for (const row of confirmed) {
      if (filter && keyOf(textOf(row.values[fields.date])) !== filter) confirmed.delete(row)
      else if (sequence.numbers.has(row.record_id) && !targets.has(row.record_id)) missing.push(row)
    }
    for (const { from, to, record } of sequence.links) {
      const a = points.get(from.number), b = points.get(to.number)
      if (!a || !b || !located(a) || !located(b)) continue
      const start = exitPoint(a)
      if (!start || !located(start)) continue
      const group = dayKey(b)
      const style = { arrival: to.number, color: b.visit!.color, completed: to.number <= progress }
      if (record) {
        const route = routeOfStop(rowsById.get(record)!, fields, start, b, group, segments.length)
        segments.push({ ...route, ...style })
      } else if (start.lat !== b.lat || start.lon !== b.lon) {
        arrows.push({ group, start, end: b, ...style })
      }
    }
    return { places: [...pins.values()], visits, confirmed, targets, missing, routes: [...byDay.values()], segments, arrows }
  }
  let previous: { key: string; row: R; end: P | null } | undefined
  for (const row of confirmed) {
    const when = textOf(row.values[fields.date])
    const dateInfo = { day: day(when), date: date(when) }
    const key = dayKey(dateInfo)
    const resolve = (value: unknown): P | null => {
      const id = textOf((value as { entity_id?: string } | null)?.entity_id)
      const place = byKey.get(id + '/' + recordAt(value, id))
      return place ? { ...place, ...dateInfo } : null
    }
    const endpoints = stopEndpoints(row, fields)
    const first = resolve(endpoints.start), last = resolve(endpoints.end)
    const target = first ?? last
    if (target) targets.set(row.record_id, target)
    if (!first || !last) missing.push(row)
    const stops = [first, last].filter((p, i): p is P => !!p && (!i || p.key !== first?.key))
    for (const p of stops) {
      if (!pins.has(p.key)) pins.set(p.key, p)
      const list = visits.get(p.key) ?? []
      list.push(row)
      visits.set(p.key, list)
    }
    const start = endpoints.segment ? exitPoint(first) : first
    const end = endpoints.segment ? last : exitPoint(last)
    const group = byDay.get(key) ?? { ...dateInfo, key, places: [], route: '', navigation: [] }
    group.places.push(...stops)
    const address = textOf(row.values[fields.location_text])
    const connected = previous?.key === key && shareScope(previous.row, row, fields)
    if (!key || (!connected && group.navigation.length) || (!address && (!start || !end))) group.disconnected = true
    if (start) group.navigation.push(start)
    else if (address) group.navigation.push({ address, title: address })
    if (end && (end.key !== start?.key || start.lat !== end.lat || start.lon !== end.lon)) group.navigation.push(end)
    byDay.set(key, group)
    if (endpoints.segment) {
      explicit.add(key)
      segments.push(routeOfStop(row, fields, start, end, key, segments.length))
    } else if (key && connected && start && located(start) && previous?.end && located(previous.end)) {
      arrows.push({ group: key, start: previous.end, end: start })
    }
    previous = { key, row, end }
  }
  return { places: [...pins.values()], visits, confirmed, targets, missing, routes: [...byDay.values()], segments,
    arrows: arrows.filter(arrow => !explicit.has(arrow.group)) }
}

export function exitPoint<P extends PlaceItem>(place: P | null): P | null {
  return place?.exit ? { ...place, ...place.exit } : place
}

function routeOfStop(row: StopRow, fields: StopFields, from: RoutePlace | null, to: RoutePlace | null, group: string, index: number): MapRoute {
  const method = textOf(row.values[fields.method])
  const mapped = fields.method_modes?.[method] ?? method
  const mode = validMode(mapped) ? mapped : undefined
  const value = row.values[fields.path]
  const path = object(value) ? value.points : value ?? []
  const valid = Array.isArray(path) && path.every(validPoint)
  const segment: RouteSegment = { from, to, mode, line: textOf(row.values[fields.title]), path: mode === 'walking' && valid ? path : [] }
  const record = row.record_id
  const route: MapRoute = { index, group, record, from, to, mode, method, segments: [segment] }
  if (mode !== 'walking' || !from || !to) return route
  if (!valid) {
    segment.walk = 'failed'
    return route
  }
  const points = segmentPoints(segment)
  if (!points.length) return route
  route.input = JSON.stringify([record, mode, from.sourceId, from.id, to.sourceId, to.id, points.map(({ lat, lon }) => [lat, lon])])
  const stored = row.values[fields.walk]
  if (object(stored) && stored.input === route.input) {
    const walk = readWalk(stored)
    if (walk && matchesStops(walk, points)) segment.walk = walk
    else if (!stored.points) {
      const asset = row.values[fields.walk_asset]
      if (object(asset) && !asset.workspace_id && textOf(asset.entity_id)) route.asset = textOf(asset.entity_id)
    }
  }
  return route
}

export function readWalk(value: unknown): Walk | undefined {
  if (!object(value) || !positive(value.metres) || !positive(value.seconds)) return
  if (!Array.isArray(value.points) || value.points.length < 2 || !value.points.every(validPoint)) return
  return { points: value.points, metres: value.metres, seconds: value.seconds }
}

export function walkingResponse(data: unknown): Walk | undefined {
  if (!object(data) || data.code !== 'Ok' || !Array.isArray(data.routes)) return
  const route = data.routes[0]
  if (!object(route) || !object(route.geometry) || route.geometry.type !== 'LineString' || !Array.isArray(route.geometry.coordinates)) return
  const points = route.geometry.coordinates.map((p: unknown) => Array.isArray(p) ? { lon: p[0], lat: p[1] } : null)
  return readWalk({ points, metres: route.distance, seconds: route.duration })
}

export function mapRoutes(value: unknown, places: readonly RoutePlace[]): MapRoute[] {
  if (!Array.isArray(value) || !value.length) return []
  const byId = new Map<string, RoutePlace | null>()
  const bySource = new Map<string, RoutePlace>()
  for (const place of places) {
    byId.set(place.id, byId.has(place.id) ? null : place)
    bySource.set(`${place.sourceId}/${place.id}`, place)
  }
  const resolve = (ref: unknown) => {
    if (typeof ref === 'string') return byId.get(ref) ?? null
    if (!object(ref) || !str(ref.entity_id) || !str(ref.record_id)) return null
    return bySource.get(`${ref.entity_id}/${ref.record_id}`) ?? null
  }
  const routes: MapRoute[] = []
  value.forEach((route: unknown, index) => {
    if (!object(route) || !validMode(route.mode)) return
    const from = resolve(route.from), to = resolve(route.to)
    const group = from ? dayKey(from) : to ? dayKey(to) : ''
    const parts = route.mode === 'transit' && Array.isArray(route.segments) && route.segments.length ? route.segments : [route]
    let start: RouteStop | null = from
    const segments: RouteSegment[] = []
    for (const [i, part] of parts.entries()) {
      if (!object(part) || !validMode(part.mode)) return
      const end = i === parts.length - 1 ? to
        : validPoint(part.to) ? { lat: part.to.lat, lon: part.to.lon, title: str(part.to.title) ?? '' } : resolve(part.to)
      const path = part.mode === 'walking' && Array.isArray(part.path) ? part.path.filter(validPoint) : []
      const segment: RouteSegment = { from: start, to: end, mode: part.mode, line: str(part.line) ?? '', path }
      if (part.mode === 'walking') {
        const walk = readWalk(part.walk)
        if (walk && validPoint(start) && validPoint(end) && matchesStops(walk, segmentPoints(segment))) segment.walk = walk
      }
      segments.push(segment)
      start = end
    }
    routes.push({ index, group, from, to, mode: route.mode, segments })
  })
  return routes
}

export function segmentPoints({ from, to, path }: RouteSegment): LatLon[] {
  return validPoint(from) && validPoint(to) ? [from, ...path, to] : []
}

export function matchesStops(walk: Walk, stops: LatLon[]): boolean {
  const near = (a: LatLon, b: LatLon) => Math.hypot(a.lat - b.lat, (a.lon - b.lon) * Math.cos(a.lat * Math.PI / 180)) * 111_320 <= 150
  if (stops.length < 2 || !near(stops[0], walk.points[0]) || !near(stops[stops.length - 1], walk.points[walk.points.length - 1])) return false
  let index = 0
  for (const stop of stops.slice(1, -1)) {
    while (index < walk.points.length && !near(stop, walk.points[index])) index++
    if (index === walk.points.length) return false
  }
  return true
}

export function routeGeometry(segment: RouteSegment): LatLon[] {
  if (segment.mode !== 'walking') return segmentPoints(segment)
  return typeof segment.walk === 'object' ? segment.walk.points : []
}

export function withDayWalks(routes: MapRoute[], groups: readonly DayGroup<RoutePlace>[]): MapRoute[] {
  const planned = new Set(routes.map((r) => r.group))
  const result = [...routes]
  for (const { key, places } of groups) {
    if (!key || planned.has(key)) continue
    for (let i = 1; i < places.length; i++) {
      const from = places[i - 1], to = places[i]
      result.push({ index: -result.length - 1, group: key, from, to, mode: 'walking',
        segments: [{ from, to, mode: 'walking', path: [], line: '' }] })
    }
  }
  return result
}

export function walkingTotal(segments: readonly RouteSegment[]) {
  let metres = 0, seconds = 0, total = 0, ready = 0, pending = 0, failed = 0, idle = 0
  for (const { mode, walk } of segments) {
    if (mode !== 'walking') continue
    total++
    if (typeof walk === 'object') {
      metres += walk.metres
      seconds += walk.seconds
      ready++
    } else if (walk === 'pending') pending++
    else if (walk === 'failed') failed++
    else if (walk === 'idle') idle++
  }
  return { metres, seconds, total, ready, pending, failed, idle }
}

export function routeArc(a: Point, b: Point): string {
  const dx = b.x - a.x, dy = b.y - a.y
  const bend = Math.min(0.3, 64 / Math.max(1, Math.hypot(dx, dy)))
  const cx = (a.x + b.x) / 2 + dy * bend, cy = (a.y + b.y) / 2 - dx * bend
  return `M${a.x.toFixed(1)},${a.y.toFixed(1)} Q${cx.toFixed(1)},${cy.toFixed(1)} ${b.x.toFixed(1)},${b.y.toFixed(1)}`
}

// ---- the template a pin is projected with (shape + label; Q1) — part of the public contract (contracts.ts)

/** A map pin: a drop whose tip is the place, with its number in the day. */
const PIN_SVG = { viewBox: '0 0 28 36', body: '<path d="M14 35C14 35 2 21.6 2 13.5a12 12 0 0 1 24 0C26 21.6 14 35 14 35z" style="fill:var(--aiws-shape-fill);stroke:var(--aiws-shape-stroke);stroke-width:2"/>' }

export const PIN_TEMPLATE: Template = {
  nodes: [
    { id: 'pin', view: 'shape', role: 'body', config: { shape: 'svg', svg: PIN_SVG, fill: '{{item.color}}', stroke: '{{item.stroke}}' } },
    { id: 'num', view: 'label', role: 'body', box: { x: 2, y: 4, w: 24, h: 19 }, config: { value: '{{item.number}}', font_size: 12, font_color: '#ffffff', weight: 'bold', align: 'center', valign: 'middle' } },
  ],
}
/** The pin's box around the place (its tip at the bottom centre). */
export const PIN_SIZE = { w: 28, h: 36 }

export type StickerBox = Point & Size
export function placeSticker(at: Point, size: Size, occupied: readonly StickerBox[], saved?: Point) {
  const fits = (box: StickerBox) => box.x >= 4 && box.y >= 4 && box.x + box.w <= size.w - 48 && box.y + box.h <= size.h - 28 &&
    !occupied.some(b => box.x + box.w + 3 > b.x && b.x + b.w + 3 > box.x && box.y + box.h + 3 > b.y && b.y + b.h + 3 > box.y)
  for (const compact of [false, true]) {
    const w = compact ? 82 : 148, h = compact ? 38 : 82
    const offsets = [
      ...(saved ? [saved] : []),
      { x: 20, y: -52 }, { x: -20 - w, y: -52 },
      { x: -w / 2, y: 8 }, { x: -w / 2, y: -42 - h },
      { x: 20, y: 8 }, { x: -20 - w, y: 8 },
    ]
    for (const { x, y } of offsets) {
      const box = { x: at.x + x, y: at.y + y, w, h }
      if (fits(box)) return { box, compact }
    }
  }
  return { box: { x: clamp(at.x + 20, 4, size.w - 86), y: clamp(at.y - 52, 4, size.h - 66), w: 82, h: 38 }, compact: true }
}

const MAP_AGENT = `# map — the map control

A \`buckyos.container\` with \`kind: "map"\`. It shows the place tables (\`schema_id: "buckyos.place@1"\`) listed in
\`bindings.places\` (a list, \`[{ "entity_id": … }, …]\`) as pins on an OpenStreetMap map: tapping a pin opens the place;
the route list shows trips and transfers. A person can show one day, navigate a route or go through a day's
places in order in Google Maps. **The places are the table's records**: write the table, never Blocks.

## The table (fields by id)

| field | type | meaning |
| --- | --- | --- |
| \`title\` | text, required | the place's name |
| \`address\` | text | street address |
| \`lat\` / \`lon\` | number | WGS 84 decimal degrees (\`lat\` −90…90, \`lon\` −180…180). There is no geocoding service: **look the coordinates up yourself** (a web search, the place's page) and write both in one operation; a place without them is listed under the map, not pinned |
| \`category\` | select | \`sight\`, \`food\`, \`lodging\`, \`transport\`, \`shop\`, \`other\` |
| \`day\` | number | the trip day it belongs to: 1, 2, … |
| \`date\` | date | the day's date (\`YYYY-MM-DD\`), when known |
| \`order\` | text | an order key (base-36 fractional index, as \`order_key\`): the visiting order within its day |
| \`note\` | text | |
| \`url\` | text | an http(s) link (the place's site, a booking page) |
| \`ext\` | json object | anything else; kept as it is |

An event (\`buckyos.calendar@1\`) or a booking that takes place at a place names it in \`ext.place\`:
\`{ "entity_id": "<place table>", "record_id": "<place>" }\`.

## The control

\`payload: { kind: "map", layout: { mode: "data" }, title?, bindings: { places: [{ entity_id }, …] }, config? }\` with a numeric
placement. \`config\`: \`day\` (positive day number, date-only group YYYY-MM-DD, \`none\` for unscheduled places or
\`all\` by default), \`lines\` (show route lines, default true),
\`travel_mode\` (\`driving\` | \`walking\` | \`bicycling\` | \`transit\`; absent: the maps app chooses), \`tile_url\` (another
raster tile address, \`https://…/{z}/{x}/{y}.png\`; absent: OpenStreetMap's), \`tile_attribution\` (its credit, shown next to
"© OpenStreetMap contributors", which is always shown).

## Place details

Pins close together share one panel. A title selects a place by its table and record IDs. Overview uses
\`note\` and \`url\` by default. Set \`config.place_detail.overview\` to e.g.
\`{"description":"intro","attachments":["manual"],"links":["site","booking"]}\` with field IDs.
Set \`config.place_detail.cover\` to a place image field and bind \`photos\` to a directory for linked photos.
Neither a visits table nor an extension is required. Sharing a place sends a record link and grants no access.

To add actions, title lines or tabs, name a trusted HTML instance on the same canvas, for example
\`config.place_detail: {"presenter":{"entity_id":"inspector"},"actions":["report"],"images":["sign"]}\`.
On a supporting API 8 host, register \`await aiws.placeDetail(mapId, render, onAction)\`, or pass null for
render to unregister. Bind the same place tables and any visits, photos and footprints to the instance as
whole entities. The host calls render with \`{mapId,place,records,routes,focus?,number?,canCommit}\` where references are
\`{entity_id,selector:{kind:"table_record",record_id}}\`. \`canCommit\` tells whether this instance can currently
submit changes. For actions that write data, also check write access to the target table. Return plain data, e.g.
\`{titleLines:["Inspector: Li"],actions:[{id:"report",icon:"clipboard",label:"Report"}],tabs:[{id:"log",title:"Log",rows:[{title:"Checked",time:"09:00"}]}]}\`.
Action targets are \`[{label,record}]\` from this place and its records. Only a user action triggers
\`onAction({mapId,place,action,target?})\`. Verify current permissions and revisions there before writing.
A missing or slow presenter leaves the built-in details available.

## Visits

With optional \`bindings.stops\` map the visit fields explicitly, for example
\`config.stop_fields: { "place": "room", "date": "when", "title": "topic", "time": "begin", "order": "position" }\`.
The place field references a record in a bound places table. Multiple visits to a place share a pin.
For alternative records, map \`choice\` to a reference into \`bindings.choices\` and \`selected\` to its reverse reference.
Only the selected alternative joins navigation. \`route\` groups routes and \`period_hours\` orders named time slots.
Bind stops with \`selector: { "kind": "table_view", "cell_id": "agenda" }\` to follow a saved table view,
including its typed canvas parameters. For a custom HTML list on the same surface, bind stops with a
\`table_query\` selector including its filter, optional \`tree: true\` and \`sorts\`. Set \`config.list\` to
\`{ "entity_id": "agenda" }\` where agenda has the same table as its source. The map uses the list's
\`filter_presets\` and photo bindings and sends the selected visit to its \`aiws.on("record", handler)\`.
The place tags field accepts text or
multi-select options with labels, icons and colors. Set \`config.show_unreferenced\` to include places that have
no visit in the entire table when no personal schedule filter is active. These pins do not join any route.

## Visits in view order

Set \`stop_fields.view_order: true\` for an ordered view of activities. Map \`origin\`, \`destination\`, \`kind\` and
\`method\` to visit fields. Set \`segment_kind\` to the option ID that identifies explicit travel segments. Enter
a travel mode per segment. Optional \`method_modes\` maps local mode names to travel modes, e.g.
\`{ "foot": "walking" }\`. The view order takes precedence over time fields. The map omits context ancestors,
unselected alternatives and duplicate record IDs, and numbers pins in first-visit order. Place category option
colours apply to pins. With \`bindings.palette\`, \`route_param\` names the personal parameter holding its record ID and
\`route_color\` names its hex colour column. Set \`default_color\` for the default route.

Map \`exit_lat\` / \`exit_lon\` to optional place columns. The pin and entrance are the place coordinates. The exit
defaults to that entrance. Ordinary visits start at the origin or place entrance, and leave at the destination
or same place exit. Segments start at the origin exit and finish at the destination entrance. Each needs both
references. On days without segments, dotted arrows only indicate sequence. Configure \`audience\`, \`all_value\`,
\`group_ids\` and \`members\` to break that sequence across parallel groups. Set \`order_label\` for a custom legend.

For an ordered view with a linked list, \`config.phone_overview: true\` enables a full-screen phone map.
Visit labels start at 1 each day in the filtered itinerary. Unscheduled visits have their own sequence.
Only top-level activities contribute visits. Subactivities and ancestors shown only for context leave the
route between top-level activities intact. An explicit segment shares its endpoints with adjacent visits.
Other adjacent visits on the same or consecutive days have schematic arcs, except across gaps or parallel
groups. A day selection keeps the same labels and only shows links within the day.
Places without top-level visits in the full selected plan appear as subtle pins. They never affect the fitted
view or route. Hiding visits with a day or member filter does not turn their places into unplanned pins.
Set \`config.phone_presenter\` to the reference of an HTML control on this canvas supplying day colours and progress.
Tapping a pin opens visit details without changing progress. Set \`config.phone_prepare_walks\` to label
the action for requesting an unprepared walking path from these details.

Map \`path\` to a JSON waypoint array and \`walk\` to a JSON result column. Map \`walk_asset\` to an object reference
targeting buckyos.asset-ref for geometry over 16 KiB. Set \`prepare_walks\` to a button label on an editing map.
Only pressing the button sends walking coordinates to the configured routing service. The result stores points,
metres, seconds and an input key covering the record, mode, references and coordinates. For larger results,
the cell holds the summary and the asset holds the full JSON up to the offline asset limit of 8 MiB.
Browsing reads matching results without contacting the routing service or writing to the table.
Unprepared walks have no route geometry or estimate. For the same estimates in a table's mapped cards,
set the same \`stop_fields\` on its cell and bind \`places\` and any \`choices\` there as single references.
The estimate does not change the duration entered by the person.

## Routes

Set the map's \`config.routes\` to an ordered list. Each route has \`from\` and \`to\` (place record ids, or
\`{ "entity_id": "<table>", "record_id": "<place>" }\` when an id occurs in several bound tables) and a
\`mode\` from the travel modes above. Routes belong to the departure day. A day with no routes keeps its
automatic connections in visiting order.

\`\`\`json
{ "routes": [
  { "from": "hotel", "to": "park", "mode": "walking", "path": [{ "lat": 35.002, "lon": 135.764 }] },
  { "from": "park", "to": "market", "mode": "transit", "segments": [
    { "mode": "walking", "to": "station" },
    { "mode": "transit", "line": "Bus 5", "to": { "title": "East gate", "lat": 35.004, "lon": 135.766 } },
    { "mode": "walking" }
  ] }
] }
\`\`\`

Transit segments start at the departure place, then at the preceding stop. Give each intermediate segment
a \`to\` place or a stop with coordinates. The last ends at the route destination. Use \`line\` for the service name.
Walking routes and walking segments use pedestrian routing. Optional WGS 84 \`path\` points are ordered waypoints.
If you already have a pedestrian routing result, provide \`walk: {points: [{lat, lon}, …], metres, seconds}\`
on that walk, with the full path including both ends. Omit it when unknown or when changing stops. Never invent
geometry or estimates. The map draws dashed routed walks and reports walking distance and estimated time,
including walks during transit. Unrouted walks are flagged and excluded from totals. Other modes use arcs.
To change an existing map, write \`routes\` with \`entity.set_props\` on \`config\`, guarding \`p:config.routes\`.

## Place one

\`buckyos aiws place map --workspace <ws> --surface <canvas> [--bind "places=<t1>,<t2>"]\` runs the control's on_bind: no
place table → one is created on the canvas, otherwise every place table of the workspace is shown unless you give the list.

## By hand (doc.commit)

Only when the command is not at hand: the control and its places in one Commit (the table as \`buckyos aiws\` creates a
standard table, every field above in its type).

\`\`\`json
{ "op": "entity.create", "entity_id": "map1", "type_id": "buckyos.container", "parent_id": "<surface>", "order_key": "d",
  "placement": { "x": 40, "y": 40, "w": 720, "h": 520 }, "payload": { "kind": "map", "layout": { "mode": "data" }, "bindings": { "places": [{ "entity_id": "<place table>" }] } } }
{ "op": "table.insert_records", "source_id": "<place table>", "records": [
  { "record_id": "p1", "values": { "title": "Fushimi Inari Taisha", "lat": 34.9671, "lon": 135.7727, "category": "sight", "day": 3, "order": "i" } },
  { "record_id": "p2", "values": { "title": "Nishiki Market", "lat": 35.005, "lon": 135.7649, "category": "food", "day": 3, "order": "r" } }] }
\`\`\`

The placement is numbers (never \`"auto"\`): a data control is sized like a Block.
`

export const MAP_CONTROL: ControlDescriptor = {
  kind: MAP_KIND,
  title: 'Map',
  summary: 'Map of place tables with daily pins, point-to-point routes, transit transfers, dashed pedestrian routes, walking distances, time estimates and navigation.',
  when: 'To show places of a place table (buckyos.place@1) on a canvas: a trip, visits, a delivery round, venues.',
  formats: [],
  agent: MAP_AGENT,
}
