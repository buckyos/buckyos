import { assert, assertEquals } from './test_assert.ts'
import { stopFields } from './stops.ts'
import {
  dayGroups, isSubactivity, mapDayFilter, mapVisits, projectStops, placeSticker, unreferencedPlaces, fitCamera, fromWorld, GOOGLE_MAPS, isTileTemplate, navigateHere, navigationLegs, OSM_TILE_URL, panCamera, placeItem, pointAt, screenPoint,
  mapRoutes, matchesStops, routeArc, routeGeometry, segmentPoints, stopText, tileTemplate, tileUrl, toWorld, visibleTiles, walkingResponse, walkingTotal, withDayWalks, zoomCamera, type NavStop,
} from './map.ts'

const near = (a: number, b: number, eps = 1e-6) => Math.abs(a - b) < eps

Deno.test('map: a routed walk follows the full road geometry and uses network distance and time', () => {
  const a = { ...placeItem('a', { day: 1, lat: 35, lon: 135 }), sourceId: 'places' }
  const b = { ...placeItem('b', { day: 1, lat: 35.01, lon: 135.01 }), sourceId: 'places' }
  const points = [{ lat: 35, lon: 135 }, { lat: 35.01, lon: 135 }, { lat: 35.01, lon: 135.01 }]
  const route = { geometry: { type: 'LineString', coordinates: points.map(({ lat, lon }) => [lon, lat]) }, distance: 2024.3, duration: 1531 }
  const walk = walkingResponse({ code: 'Ok', routes: [route] })!
  assertEquals(walk.points.map(({ lat, lon }) => ({ lat, lon })), points)
  assertEquals([walk.metres, walk.seconds], [2024.3, 1531])
  assert(matchesStops(walk, points))
  assert(!matchesStops(walk, [points[0], { lat: 34, lon: 135 }, points[2]]))
  for (const response of [null, { code: 'NoRoute' }, { code: 'Ok', routes: [] }, ...[
    { distance: -1 }, { duration: NaN }, { distance: 0 }, { duration: 0 }, { geometry: { type: 'LineString', coordinates: [[135, 35], [135, 91]] } },
  ].map((patch) => ({ code: 'Ok', routes: [{ ...route, ...patch }] }))]) assertEquals(walkingResponse(response), undefined)
  const raw = { from: 'a', to: 'b', mode: 'walking' }
  const routes = mapRoutes([raw, { ...raw, walk }, { ...raw, mode: 'transit', segments: [
    { mode: 'walking', to: 'b', walk }, { mode: 'transit', to: 'a' }, { mode: 'walking' },
  ] }], [a, b])
  assertEquals(routeGeometry(routes[0].segments[0]), [])
  assertEquals(routeGeometry(routes[1].segments[0]), walk.points)
  assertEquals(routeGeometry(mapRoutes([{ ...raw, walk }], [a, { ...b, lat: 36 }])[0].segments[0]), [])
  routes[0].segments[0].walk = 'pending'
  routes[2].segments[2].walk = 'failed'
  assertEquals(walkingTotal(routes.flatMap((r) => r.segments)), { metres: 4048.6, seconds: 3062, total: 4, ready: 2, pending: 1, failed: 1, idle: 0 })
})

Deno.test('map: automatic walks follow visiting order without bridging missing coordinates or overriding explicit routes', () => {
  const places = ['a', 'b', 'c', 'd', 'e'].map((id, i) => ({ ...placeItem(id, { day: i < 3 ? 1 : 2, order: id, lat: i === 1 ? null : 35, lon: 135 + i }), sourceId: 'places' }))
  const routes = mapRoutes([{ mode: 'driving', from: 'e', to: 'd' }], places)
  const all = withDayWalks(routes, dayGroups(places.reverse()))
  assertEquals(all.map((r) => [r.mode, r.from?.id, r.to?.id]), [['driving', 'e', 'd'], ['walking', 'a', 'b'], ['walking', 'b', 'c']])
  assertEquals(all.slice(1).map((r) => segmentPoints(r.segments[0])), [[], []])
})

Deno.test('map: routes keep their order, walks follow intermediate points, transit joins at stops', () => {
  const a = { ...placeItem('a', { title: 'Hotel', day: 1, lat: 35, lon: 135 }), sourceId: 'places' }
  const b = { ...placeItem('b', { title: 'Market', day: 2, lat: 35.2, lon: 135.2 }), sourceId: 'places' }
  const c = { ...placeItem('c', { title: 'Station', lat: 35.1, lon: 135.1 }), sourceId: 'stations' }
  const corner = { lat: 35.03, lon: 135.02 }
  const stop = { lat: 35.17, lon: 135.18, title: 'West' }
  const routes = mapRoutes([
    { mode: 'walking', from: 'a', to: 'b', path: [corner, null, { lat: 999, lon: 2 }] },
    { mode: 'transit', from: 'a', to: 'b', segments: [
      { mode: 'walking', path: [corner], to: { entity_id: 'stations', record_id: 'c' } },
      { mode: 'transit', line: 'Bus 5', to: stop, path: [corner] },
      { mode: 'walking' },
    ] },
    { mode: 'driving', from: 'b', to: 'a' },
  ], [a, b, c])
  assertEquals(routes.map((r) => [r.group, r.mode]), [['day:1', 'walking'], ['day:1', 'transit'], ['day:2', 'driving']])
  assertEquals(segmentPoints(routes[0].segments[0]), [a, corner, b])
  assertEquals(routes[1].segments.map(segmentPoints), [[a, corner, c], [c, stop], [stop, b]])
  assertEquals(routes[1].segments[1].line, 'Bus 5')
  assertEquals(segmentPoints(routes[2].segments[0]), [b, a])
  assertEquals(routeArc({ x: 0, y: 0 }, { x: 100, y: 0 }), 'M0.0,0.0 Q50.0,-30.0 100.0,0.0')
  assert(!routeArc({ x: 1, y: 1 }, { x: 1, y: 1 }).includes('NaN'))
})

Deno.test('map: no ambiguous place matches or invented paths across missing stops', () => {
  const a = { ...placeItem('a', { lat: 0, lon: 0 }), sourceId: 'places' }
  const b = { ...placeItem('b', { lat: 3, lon: 4 }), sourceId: 'places' }
  const c = { ...placeItem('c', { title: 'Unlocated' }), sourceId: 'places' }
  const ref = { entity_id: 'places', record_id: 'a' }
  const routes = mapRoutes([
    null, { mode: 'invalid' }, { from: 'a', to: 'b', mode: 'walking' },
    { from: ref, to: 'b', mode: 'transit', segments: [
      { mode: 'walking', to: 'gone' }, { mode: 'transit', to: 'c' }, { mode: 'walking' },
    ] },
    { from: ref, to: 'b', mode: 'bicycling' },
  ], [a, b, c, { ...a, sourceId: 'other' }])
  assertEquals(routes.map((r) => r.index), [2, 3, 4])
  assertEquals(routes[0].from, null)
  assertEquals(routes[1].segments.map(segmentPoints), [[], [], []])
  assertEquals(segmentPoints(routes[2].segments[0]), [a, b])
  assertEquals(mapRoutes({}, [a]), [])
})

Deno.test('map: Web Mercator there and back, pan and zoom keep the place under the finger', () => {
  const kyoto = { lat: 35.0116, lon: 135.7681 }
  const w = toWorld(kyoto.lat, kyoto.lon, 12)
  const back = fromWorld(w.x, w.y, 12)
  assert(near(back.lat, kyoto.lat) && near(back.lon, kyoto.lon), JSON.stringify(back))
  // zoom 0: the world is one 256 px tile, (0, 0) in its middle
  assertEquals(toWorld(0, 0, 0), { x: 128, y: 128 })
  const size = { w: 400, h: 300 }
  const cam = { ...kyoto, zoom: 13 }
  assertEquals(screenPoint(cam, size, kyoto.lat, kyoto.lon), { x: 200, y: 150 })
  const moved = panCamera(cam, 50, -20)
  const p = screenPoint(moved, size, kyoto.lat, kyoto.lon)
  assert(near(p.x, 250, 1e-6) && near(p.y, 130, 1e-6), JSON.stringify(p))
  const anchor = { x: 300, y: 80 }
  const under = pointAt(cam, size, anchor.x, anchor.y)
  const zoomed = zoomCamera(cam, size, 15.5, anchor)
  const q = screenPoint(zoomed, size, under.lat, under.lon)
  assert(near(q.x, anchor.x, 1e-6) && near(q.y, anchor.y, 1e-6), JSON.stringify(q))
  assertEquals(zoomCamera(cam, size, 40).zoom, 19)
})

Deno.test('map: fitting the pins, only the visible tiles', () => {
  const size = { w: 720, h: 520 }
  const points = [{ lat: 34.9671, lon: 135.7727 }, { lat: 35.0394, lon: 135.7292 }, { lat: 35.005, lon: 135.7649 }]
  const cam = fitCamera(points, size, { padding: 48 })
  for (const pt of points) {
    const s = screenPoint(cam, size, pt.lat, pt.lon)
    assert(s.x >= 48 - 1e-6 && s.x <= 672 + 1e-6 && s.y >= 48 - 1e-6 && s.y <= 472 + 1e-6, JSON.stringify(s))
  }
  assertEquals(fitCamera([points[0]], size).zoom, 15)
  assertEquals(fitCamera([], size), { lat: 20, lon: 0, zoom: 2 })
  // the tiles cover the map exactly, the whole level used is the nearest one
  const tiles = visibleTiles({ lat: 0, lon: 0, zoom: 2 }, { w: 512, h: 512 })
  assertEquals(tiles.map((t) => `${t.z}/${t.x}/${t.y}`).sort(), ['2/1/1', '2/1/2', '2/2/1', '2/2/2'])
  assert(tiles.every((t) => t.size === 256 && t.left >= 0 && t.top >= 0))
  const scaled = visibleTiles({ lat: 35, lon: 135.7, zoom: 12.4 }, size)
  assert(scaled.every((t) => t.z === 12 && near(t.size, 256 * 2 ** 0.4)))
  const covered = scaled.every((t) => t.left < size.w && t.top < size.h && t.left + t.size > 0 && t.top + t.size > 0)
  assert(covered && scaled.length <= 12, `${scaled.length} tiles`)
  // across the antimeridian the column numbers wrap; nothing above the pole
  const wrapped = visibleTiles({ lat: 80, lon: 179.9, zoom: 2 }, { w: 512, h: 512 })
  assert(wrapped.every((t) => t.x >= 0 && t.x < 4 && t.y >= 0 && t.y < 4))
})

Deno.test('map: tile addresses are https templates, OpenStreetMap by default', () => {
  assertEquals(tileTemplate(undefined), OSM_TILE_URL)
  assertEquals(tileTemplate('http://tiles.example/{z}/{x}/{y}.png'), OSM_TILE_URL)
  assertEquals(tileTemplate('https://tiles.example/{z}/{x}.png'), OSM_TILE_URL)
  assert(isTileTemplate('https://tiles.example/styles/{z}/{x}/{y}@2x.png?key=abc'))
  assertEquals(tileUrl(OSM_TILE_URL, 13, 7284, 3226), 'https://tile.openstreetmap.org/13/7284/3226.png')
})

Deno.test('map: places by day, each day in its order', () => {
  const items = [
    placeItem('a', { title: 'Hotel', day: 1, order: 'a' }),
    placeItem('b', { title: 'Inari', day: 3, order: 'm', lat: 34.9671, lon: 135.7727, date: '2027-04-14' }),
    placeItem('c', { title: 'Market', day: 3, order: 'f' }),
    placeItem('d', { title: 'Someday', date: '2027-05-01' }),
    placeItem('e', { title: 'Loose' }),
    placeItem('f', { title: 'Bad', day: 0, lat: 120, url: 'javascript:x' }),
  ]
  const groups = dayGroups(items)
  assertEquals(groups.map((g) => g.key), ['day:1', 'day:3', 'date:2027-05-01', ''])
  assertEquals(groups[1].places.map((p) => p.id), ['c', 'b'])
  assertEquals(groups[1].date, '2027-04-14')
  assertEquals(groups[3].places.map((p) => p.id), ['f', 'e'])
  assertEquals([items[5].day, items[5].lat, items[5].url], [null, null, null])
})

Deno.test('navigation: one place; a day cut into links that respect the waypoint limit, each starting where the last ended', () => {
  assertEquals(navigateHere({ lat: 34.9671, lon: 135.7727, title: 'Inari' }), 'https://www.google.com/maps/dir/?api=1&destination=34.9671%2C135.7727')
  assertEquals(navigateHere({ title: 'Nishiki Market', address: 'Nakagyo Ward, Kyoto' }, { mode: 'walking' }),
    'https://www.google.com/maps/dir/?api=1&destination=Nakagyo+Ward%2C+Kyoto&travelmode=walking')
  assertEquals(navigateHere({ title: ' ' }), null)
  assertEquals(stopText({ lat: 35.123456789, lon: 135 }), '35.123457,135')

  const stops: NavStop[] = Array.from({ length: 10 }, (_, i) => ({ lat: 35 + i / 100, lon: 135 }))
  const parse = (url: string) => {
    const q = new URL(url).searchParams
    return { origin: q.get('origin'), waypoints: q.get('waypoints')?.split('|') ?? [], destination: q.get('destination'), mode: q.get('travelmode') }
  }
  const text = (i: number) => stopText(stops[i])
  // a phone: at most 3 waypoints a link (Google Maps URLs on mobile browsers); from where the device is
  const phone = navigationLegs(stops, { platform: 'mobile', mode: 'transit' })
  assertEquals(phone.map((l) => [l.from, l.to]), [[null, 3], [3, 7], [7, 9]])
  assertEquals(parse(phone[0].url), { origin: null, waypoints: [0, 1, 2].map(text), destination: text(3), mode: 'transit' })
  assertEquals(parse(phone[1].url), { origin: text(3), waypoints: [4, 5, 6].map(text), destination: text(7), mode: 'transit' })
  assertEquals(parse(phone[2].url), { origin: text(7), waypoints: [text(8)], destination: text(9), mode: 'transit' })
  assert(phone[1].url.includes('waypoints=35.04%2C135%7C35.05%2C135%7C35.06%2C135'), phone[1].url)
  // a computer: 9 waypoints a link, so ten places from here are one link, eleven are two
  const desk = navigationLegs(stops, { platform: 'desktop' })
  assertEquals(desk.map((l) => [l.from, l.to]), [[null, 9]])
  assertEquals(parse(desk[0].url).waypoints.length, 9)
  const eleven = navigationLegs([...stops, { title: 'Kyoto Tower' }], { platform: 'desktop' })
  assertEquals(eleven.map((l) => [l.from, l.to]), [[null, 9], [9, 10]])
  assertEquals(parse(eleven[1].url), { origin: text(9), waypoints: [], destination: 'Kyoto Tower', mode: null })
  // starting at the first place instead: it is the origin
  const fromFirst = navigationLegs(stops, { platform: 'mobile', fromHere: false })
  assertEquals(fromFirst.map((l) => [l.from, l.to]), [[0, 4], [4, 8], [8, 9]])
  for (const [legs, platform] of [[phone, 'mobile'], [fromFirst, 'mobile'], [eleven, 'desktop']] as const) {
    for (const leg of legs) assert(parse(leg.url).waypoints.length <= GOOGLE_MAPS.maxWaypoints(platform))
    for (let i = 1; i < legs.length; i++) assertEquals(legs[i].from, legs[i - 1].to)
  }
  // stops named by long addresses (each Japanese character is 9 in the link): fewer waypoints a link, under 2,048 characters
  const addresses: NavStop[] = Array.from({ length: 10 }, (_, i) => ({ title: `P${i}`, address: `京都府京都市東山区清水一丁目二百九十四番地${i}号` }))
  const long = navigationLegs(addresses, { platform: 'desktop' })
  assert(long.length > 1, String(long.length))
  assertEquals(long[0].from, null)
  assertEquals(long[long.length - 1].to, 9)
  for (const leg of long) assert(leg.url.length <= GOOGLE_MAPS.maxUrlLength, String(leg.url.length))
  for (let i = 1; i < long.length; i++) assertEquals(long[i].from, long[i - 1].to)
  // places with nothing to name are left out; one place is one link
  const sparse = navigationLegs([{ title: '' }, { title: 'Kyoto Station' }, { lat: null, lon: null }], { platform: 'mobile' })
  assertEquals(sparse.map((l) => [l.from, l.to]), [[null, 1]])
  assertEquals(navigationLegs([], { platform: 'mobile' }), [])
})

Deno.test('map: old positive day numbers, dated groups and unscheduled places use the same keys as the pins', () => {
  assertEquals([1, '2028-02-29', 'none', 'all', 0, '2027-02-29', 'D0'].map(mapDayFilter), ['day:1', 'date:2028-02-29', '', null, null, null, null])
  const places = [{ key: 'places/1' }, { key: 'places/2' }, { key: 'extra/1' }]
  const visits = [{ record_id: 'hidden', values: { venue: { entity_id: 'places', selector: { kind: 'table_record', record_id: '1' } } } }]
  assertEquals(unreferencedPlaces(places, visits, 'venue'), places.slice(1))
})

Deno.test('map: sticker offsets survive zoom, avoid another pin and collapse on a small map', () => {
  const at = { x: 185, y: 180 }, size = { w: 550, h: 395 }
  const saved = { x: 25, y: -125 }
  const blocked = [{ x: 254, y: 105, w: 28, h: 36 }]
  const one = placeSticker(at, size, [], saved)
  assertEquals([one.box.x, one.box.y, one.compact], [210, 55, false])
  const moved = placeSticker(at, size, blocked, saved)
  assert(moved.box.x + moved.box.w < blocked[0].x)
  assertEquals(placeSticker(at, size, [], saved), one)
  assertEquals(placeSticker(at, { w: 190, h: 200 }, []).compact, true)
})

Deno.test('map: walking from exits to entrances preserves only matching walks and excludes missing legs from totals', () => {
  const fields = stopFields({ view_order: true, place: 'room', date: 'day', origin: 'from', destination: 'to', kind: 'type',
    segment_kind: 'leg', method: 'mode', method_modes: { foot: 'walking' }, exit_lat: 'y', exit_lon: 'x', path: 'via', walk: 'walk', walk_asset: 'file' })
  const room = (id: string, lat: number, extra = {}) => ({
    ...placeItem(id, { title: 'Room', lat, lon: 0, ...extra }, fields), sourceId: 'rooms', key: 'rooms/' + id,
  })
  const ref = (record_id: string) => ({ entity_id: 'rooms', selector: { kind: 'table_record', record_id } })
  const via = [{ lat: 0.015, lon: 0 }]
  const leg = (from: string, to: string, patch = {}) => ({ record_id: from,
    values: { from: ref(from), to: ref(to), mode: 'walking', day: 'D1', type: 'leg', ...patch } })
  const project = (north: number | null, a = {}, b = {}) => projectStops(
    [room('a', 0), room('b', .01, { y: north, x: 0 }), room('c', .03)],
    [leg('a', 'b', a), leg('b', 'c', { via, ...b }), leg('c', 'a', { mode: 'transit' })], [], 'agenda', '', fields, () => 1, () => null)
  const view = project(.012)
  assertEquals(view.places.map(p => p.lat), [0, .01, .03])
  assertEquals(view.segments.map(s => segmentPoints(s.segments[0]).map(p => p.lat)), [[0, .01], [.012, .015, .03], [.03, 0]])
  const [a, b] = view.segments.map(route => ({ walk: { input: route.input, metres: 121, seconds: 100,
    points: segmentPoints(route.segments[0]).map(({ lat, lon }) => ({ lat, lon })) } }))
  const summary = (projection: typeof view) => walkingTotal(projection.segments.flatMap(route => route.segments))
  assertEquals(summary(project(.012, a, b)).metres, 242)
  assertEquals(summary(project(.012, a, { ...b, mode: 'foot' })).metres, 242)
  const moved = project(.0121, a, b)
  assertEquals(summary(moved).metres, 121)
  assertEquals(routeGeometry(moved.segments[1].segments[0]), [])
  assertEquals(summary(project(.012, a, { ...b, via: [{ lat: .01501, lon: 0 }] })).metres, 121)
  assertEquals(summary(project(.012, a, { ...b, mode: 'driving' })).metres, 121)
  assertEquals(summary(project(.012, a, { ...b, to: ref('a') })).metres, 121)
  assertEquals(segmentPoints(project(null).segments[1].segments[0]), [])
  const file = { entity_id: 'asset' }
  const full = { file, walk: { input: b.walk.input, metres: 121, seconds: 100 } }
  assertEquals(project(.012, a, full).segments[1].asset, 'asset')
  assertEquals(project(.013, a, full).segments[1].asset, undefined)
})

const fields = stopFields({
  view_order: true, date: 'when', place: 'at', origin: 'from', destination: 'to', kind: 'type', segment_kind: 'journey',
  method: 'mode', path: 'via', walk: 'walk', walk_asset: 'asset', exit_lat: 'exit', exit_lon: 'east',
  audience: 'scope', all_value: 'all', members: 'members', group_ids: 'groups', choice: 'option', selected: 'pick',
})
const placeRef = (record_id: string, entity_id = 'venues') => ({ entity_id, selector: { kind: 'table_record', record_id } })
const stop = (record_id: string, when: string, place?: string, values = {}) => ({
  record_id, values: { when, scope: 'all', at: place && placeRef(place), ...values },
})
const venues = ['a', 'b', 'c', 'd', 'e', 'f', 'g', 'unknown'].map((id, i) => ({
  ...placeItem(id, { lat: id === 'unknown' ? null : i, lon: i, ...(id === 'c' ? { exit: 2.1, east: 2 } : {}) }, fields),
  sourceId: 'venues', key: 'venues/' + id,
}))
const palette = { D0: '#149d89', D1: '#eb8a39', D2: '#4f80dc' }
const dates = ['2026-12-19', '2026-12-20', '2026-12-21']
const dayNumber = (when: string) => /^D\d+$/.test(when) ? Number(when.slice(1)) : dates.includes(when) ? dates.indexOf(when) : null
const overview = (rows: ReturnType<typeof stop>[], current = '', day = 'all', travel = true) =>
  projectStops(venues, rows, [{ record_id: 'choice', values: { pick: placeRef('two', 'agenda') } }], 'agenda', 'options', fields,
    dayNumber, when => dates[dayNumber(when) ?? -1] ?? null, { current, travel, day, colors: palette })

Deno.test('map overview: seven visits keep their day colours, numbers, arrival progress and routed walk at every range', () => {
  const via = [{ lat: 2.2, lon: 2.3 }]
  const leg = { type: 'journey', from: placeRef('c'), to: placeRef('d'), mode: 'walking', via }
  const sample = (value = {}) => [
    stop('one', 'D0', 'a'), stop('two', dates[0], 'b'), stop('three', dates[1], 'c'),
    stop('walk', 'D1', undefined, { ...leg, ...value }), stop('four', 'D1', 'd'),
    stop('five', 'D2', 'e'), stop('six', 'D2', 'f'), stop('seven', 'D2', 'g'),
  ]
  const pending = overview(sample()).segments[0]
  assertEquals(routeGeometry(pending.segments[0]), [])
  const walk = { input: pending.input, metres: 800, seconds: 620, points: [{ lat: 2.1, lon: 2 }, ...via, { lat: 3, lon: 3 }] }
  const rows = sample({ walk })
  const all = overview(rows, 'two')
  assertEquals(all.places.map(p => p.id), ['a', 'b', 'c', 'd', 'e', 'f', 'g'])
  assertEquals(all.places.map(p => p.visit?.record), ['one', 'two', 'three', 'four', 'five', 'six', 'seven'])
  assertEquals(all.places.map(p => p.visit?.dayNumber), [1, 2, 1, 2, 1, 2, 3])
  assertEquals(all.places.filter(p => p.visit?.current).map(p => p.visit?.number), [2])
  assertEquals(all.arrows.map(a => [a.arrival, a.color]), [
    [2, palette.D0], [3, palette.D1], [5, palette.D2], [6, palette.D2], [7, palette.D2],
  ])
  const done = (view: typeof all) => [...view.arrows, ...view.segments].filter(a => a.completed).map(a => a.arrival).sort()
  assertEquals(done(all), [2])
  assertEquals(done(overview(rows, 'five')), [2, 3, 4, 5])
  assertEquals(done(overview(rows, 'walk')), [2, 3])
  assertEquals(done(overview(rows, 'five', 'all', false)), [])
  assertEquals(done(overview(rows, 'invalid')), [])
  const second = overview(rows, 'five', dates[1])
  assertEquals(second.places.map(p => p.visit?.dayNumber), [1, 2])
  assertEquals(second.places.map(p => [p.visit?.number, p.visit?.color, p.visit?.current]), [[3, palette.D1, false], [4, palette.D1, false]])
  assertEquals(second.arrows, [])
  assertEquals(done(second), [4])
  assertEquals(second.segments.map(r => [r.arrival, r.color, r.mode]), [[4, palette.D1, 'walking']])
  assertEquals(routeGeometry(second.segments[0].segments[0]), walk.points)
  assertEquals(overview(rows, 'five', 'D1').places, second.places)
  assertEquals(overview(rows, 'five', 'D7').places, [])
  const asset = { entity_id: 'foot' }
  const stale = overview(sample({ walk, asset, via: [{ lat: 2.20001, lon: 2.3 }] })).segments[0]
  assertEquals([routeGeometry(stale.segments[0]), stale.asset], [[], undefined])
})

Deno.test('map overview: repeated visits, selected alternatives, shared transfer endpoints and foreign-day routes', () => {
  const rows = [
    { ...stop('parent', 'D0', 'f'), tree: { context: true } },
    stop('one', 'D0', 'a'), stop('one', 'D0', 'a'),
    stop('other', 'D0', 'f', { option: placeRef('choice', 'options') }),
    stop('two', 'D0', 'b', { option: placeRef('choice', 'options') }),
    stop('to-hub', 'D0', undefined, { type: 'journey', mode: 'flight', from: placeRef('b'), to: placeRef('c') }),
    stop('home', 'D1', undefined, { type: 'journey', mode: 'transit', from: placeRef('c'), to: placeRef('a') }),
    stop('again', 'D1', 'a'), stop('after', 'D1', 'd'),
  ]
  const all = overview(rows, 'home')
  assertEquals(all.places.map(p => [p.id, p.visit?.number]), [['a', 1], ['b', 2], ['c', 3], ['a', 4], ['d', 5]])
  assertEquals(all.targets.get('again')?.visit?.number, 4)
  assert(all.targets.get('again')?.key !== all.targets.get('one')?.key)
  assertEquals(all.targets.get('home')?.visit?.current, true)
  assertEquals(all.arrows.map(a => [a.arrival, a.completed]), [[2, true], [5, false]])
  assertEquals(all.segments.map(r => [r.arrival, r.method, r.color, r.completed]), [[3, 'flight', palette.D0, true], [4, 'transit', palette.D1, false]])
  assertEquals(overview(rows, '', 'D1').segments, [])
  const inline = Function(isSubactivity.toString() + '\nreturn ' + mapVisits.toString())() as typeof mapVisits
  const sequence = inline([...all.confirmed], fields, when => when)
  assertEquals(sequence.numbers.get('to-hub'), [2, 3])
  assertEquals(sequence.numbers.get('home'), [3, 4])
  assertEquals(sequence.visits.map(v => v.record), all.places.map(p => p.visit?.record))
})

Deno.test('map overview: top-level visits stay connected across nested activities, child transfers and filtered parents', () => {
  const parent = { ...placeRef('park', 'agenda'), version: { mode: 'live_head' } }
  const children = [
    stop('flowers', 'D0', 'e', { parent }),
    { ...stop('path', 'D0', undefined, { type: 'journey', from: placeRef('e'), to: placeRef('f') }), tree: { depth: 1 } },
    { ...stop('note', 'D0'), tree: { depth: 2 } },
  ]
  const park = { ...stop('park', 'D0', 'a', { parent: null }), tree: { depth: 0 } }
  const context = { ...park, tree: { depth: 0, context: true } }
  const rows = [context, park, ...children, stop('lunch', 'D0', 'b'),
    stop('ride', 'D0', undefined, { type: 'journey', from: placeRef('b'), to: placeRef('c') }),
    stop('nested', 'D0', 'g', { parent: placeRef('ride', 'agenda') }), stop('hotel', 'D0', 'c')]
  const all = overview(rows, 'flowers')
  assertEquals(all.places.map(p => [p.visit?.record, p.visit?.dayNumber, p.visit?.current]),
    [['park', 1, false], ['lunch', 2, false], ['hotel', 3, false]])
  assertEquals(all.arrows.map(a => a.arrival), [2])
  assertEquals(all.segments.map(s => [s.record, s.arrival]), [['ride', 3]])
  assertEquals(all.missing, [])
  assertEquals([...all.targets.keys()], ['park', 'lunch', 'ride', 'hotel'])
  assertEquals([...all.confirmed].map(r => r.record_id), rows.slice(1).map(r => r.record_id))
  const matched = [context, ...children]
  assertEquals(overview(matched).places, [])
  assertEquals(mapVisits(matched, fields, when => when).numbers.size, 0)
  const plain = projectStops(venues, rows, [], 'agenda', 'options', fields, dayNumber, () => null)
  assert(plain.targets.has('flowers'))
  assert(plain.segments.some(s => s.record === 'path'))
})

Deno.test('map overview: a shared overnight arrival takes the new day before labels are assigned', () => {
  const rows = [
    stop('night', 'D0', undefined, { type: 'journey', from: placeRef('a'), to: placeRef('b') }),
    stop('breakfast', dates[1], 'b'), stop('garden', 'D1', 'c'), stop('later', '', 'd'),
    stop('repeated', dates[0], 'a'), stop('unscheduled', '', 'b'),
  ]
  const all = overview(rows, 'breakfast')
  assertEquals(all.places.map(p => [p.visit?.day, p.visit?.dayNumber, p.visit?.number]), [
    ['D0', 1, 1], ['D1', 1, 2], ['D1', 2, 3], ['none', 1, 4], ['D0', 2, 5], ['none', 2, 6],
  ])
  assertEquals(all.segments.map(s => [s.arrival, s.color, s.completed]), [[2, palette.D1, true]])
  assertEquals(overview(rows, '', 'D1').places.map(p => p.visit?.dayNumber), [1, 2])
  assertEquals(overview(rows, '', 'D0').places.map(p => p.visit?.number), [1, 5])
})

Deno.test('map overview: parallel groups, unknown scope, gaps, absent references and unlocated stops break the route', () => {
  const branch = (id: string, group: string) => stop(id, 'D0', id, { scope: 'group', groups: [group] })
  const rows = [
    branch('a', 'east'), branch('b', 'west'), branch('c', 'west'), stop('no-place', 'D0'), stop('d', 'D0', 'd'),
    stop('no-coordinates', 'D0', 'unknown'), stop('e', 'D0', 'e'), stop('unsure', 'D0', 'f', { scope: 'pending' }),
    stop('g', 'D0', 'g'), stop('after-gap', 'D2', 'a'), stop('later', '', 'b'), stop('last', '', 'c'),
  ]
  const all = overview(rows, 'later')
  assertEquals(all.arrows.map(a => [a.start.lat, a.start.lon, a.end.lat, a.completed]), [[1, 1, 2, false]])
  assertEquals(all.missing.map(r => r.record_id), ['no-place'])
  assertEquals(overview(rows, '', 'none').places.map(p => p.visit?.number), [10, 11])
})

Deno.test('map overview: filtering either branch keeps a single shared dinner without joining parallel outings', () => {
  const group = (id: string, branch: string) => stop(id, 'D5', id, { scope: 'group', groups: [branch] })
  const rows = [group('a', 'west'), group('b', 'east'), group('c', 'west'), group('d', 'west'), stop('dinner', 'D5', 'e')]
  const links = (selection: typeof rows) => overview(selection, '', 'D5').arrows.map(a => [a.start.lat, a.end.lat])
  assertEquals(links(rows), [[2.1, 3], [3, 4]])
  assertEquals(links([rows[1], rows[4]]), [[1, 4]])
  assertEquals(links([rows[0], ...rows.slice(2)]), [[0, 2], [2.1, 3], [3, 4]])
  assertEquals(overview(rows, '', 'D7').places, [])
})

Deno.test('map overview: undated transfers share stops, incomplete legs cannot advance the current visit', () => {
  const rows = [stop('a', '', 'a'), stop('leg', '', undefined, { type: 'journey', from: placeRef('a'), to: placeRef('b') }),
    stop('b', '', 'b'), stop('c', '', 'c')]
  const unscheduled = overview(rows, '', 'none')
  assertEquals(unscheduled.places.map(p => p.visit?.record), ['a', 'b', 'c'])
  assertEquals(unscheduled.segments.map(r => r.arrival), [2])
  assertEquals(unscheduled.arrows, [])
  const partial = overview([stop('first', 'D0', 'a'), stop('next', 'D0', 'b'),
    stop('incomplete', 'D0', undefined, { type: 'journey', to: placeRef('c') }), stop('third', 'D0', 'c')], 'incomplete')
  assertEquals(partial.arrows.map(a => [a.arrival, a.completed]), [[2, false]])
  assertEquals(partial.segments, [])
  assert(!partial.places.some(p => p.visit?.current))
})
