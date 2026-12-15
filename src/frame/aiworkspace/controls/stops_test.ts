import { assertEquals } from './test_assert.ts'
import { placeItem, projectStops } from './map.ts'
import { selectedStops, stopFields, stopOrder, tagsOf, type StopRow } from './stops.ts'

const row = (record_id: string, values: StopRow['values']): StopRow => ({ record_id, values })
const ref = (entity_id: string, record_id: string) => ({ entity_id, selector: { kind: 'table_record', record_id } })
const day = (s: string) => /^D\d+$/.test(s) ? Number(s.slice(1)) : null
const f = stopFields({
  date: 'date', time: 'time', period: 'period', order: 'order', place: 'place', location_text: 'location_text',
  choice: 'choice', selected: 'selected', route: 'route', period_hours: { morning: 6, noon: 12 },
})
const ids = (rows: StopRow[]) => rows.map(r => r.record_id)

Deno.test('A01–A03. Relative stops keep day zero, include empty days and order by time, manual order and id', () => {
  const all = [row('late', { date: 'D2' }), row('none', {}), row('zero', { date: 'D0' }),
    row('meet', { date: 'D1', time: '15:00' }), row('early', { date: 'D1', period: 'morning' }),
    ...['c','b','a'].map(id => row(id, { date: 'D1', period: 'noon', order: id === 'c' ? 1 : 2 }))]
  assertEquals(ids(all.sort(stopOrder(f, day))), ['zero', 'early', 'c', 'a', 'b', 'meet', 'late', 'none'])

})

Deno.test('Only configured columns and slot names affect the order', () => {
  const input = [row('a', { time: '01:00', phase: 'close' }), row('b', { period: 'night', phase: 'open' })]
  const mapped = stopFields({ period: 'phase', period_hours: { open: 7, close: 21 } })
  assertEquals(ids([...input].sort(stopOrder(mapped, day))), ['b', 'a'])
  assertEquals(ids([...input].sort(stopOrder(stopFields({}), day))), ['a', 'b'])
  assertEquals(tagsOf(['urban park', 'river']), ['urban park', 'river'])
  assertEquals(tagsOf('park,river bridge'), ['park', 'river', 'bridge'])
})

const places = ['P1','P2','P3','P4'].map(id => ({ ...placeItem(id, { title: id, day: 44 }), key: 'places/' + id, sourceId: 'places' }))
const rows = [
  row('I2', { place: ref('places','P1'), route: 'park', period: 'morning', date: 'D1' }),
  row('I3', { place: ref('places','P2'), route: 'museum', period: 'morning', date: 'D1' }),
  row('I4', { location_text: 'Arcade', period: 'morning', date: 'D1' }),
  row('I5', { place: ref('places','P3'), time: '12:00', date: 'D1', choice: ref('choices', 'G1') }),
  row('I6', { place: ref('places','P4'), time: '12:30', date: 'D1', choice: ref('choices', 'G1') }),
  row('I7', { place: ref('places','P1'), time: '15:00', date: 'D1' }),
]
const choices = [row('G1', { selected: ref('plan','I6') })]

Deno.test('A07–A08. Six visits project to four pins, repeated visits survive, alternatives stay out of navigation', () => {
  const projection = projectStops(places, rows, choices, 'plan', 'choices', f, day, () => null)
  assertEquals(projection.places.length, 4)
  assertEquals(ids(projection.visits.get('places/P1')!), ['I2', 'I7'])
  assertEquals(ids(projection.missing), ['I4'])
  assertEquals(projection.routes.map(g => [g.day, g.route, g.places.map(p => p.id)]), [
    [1,'park',['P1','P4','P1']], [1,'museum',['P2','P4','P1']],
  ])
  assertEquals(ids(selectedStops(rows, choices, 'other', 'choices', f.choice, f.selected)), ['I2','I3','I4','I7'])
  assertEquals(places[0].day, 44)
})

Deno.test('A03. A text-only parallel route can navigate to its address without materializing a place or a pin', () => {
  const parallel = rows.map(item => item.record_id === 'I4' ? row('I4', { ...item.values, route: 'street' }) : item)
  const projection = projectStops(places, parallel, choices, 'plan', 'choices', f, day, () => null)
  assertEquals(projection.routes.map(r => r.route), ['park', 'museum', 'street'])
  assertEquals(projection.routes[2].navigation.map(s => s.title), ['Arcade', 'P4', 'P1'])
  assertEquals(projection.targets.has('I4'), false)
})

Deno.test('V03. A departure-day visit retains D0 separately from a regular day 1 pin', () => {
  const zero = [row('zero', { date: 'D0', place: ref('places', 'P1') })]
  const projection = projectStops(places, zero, [], 'plan', 'choices', f, day, () => null)
  assertEquals(projection.routes.map(g => [g.key, g.day]), [['day:0', 0]])
  assertEquals(projection.places[0].day, 0)
  assertEquals(places[0].day, 44)
})

const visitFields = stopFields({
  ...f, view_order: true, origin: 'from', destination: 'to', kind: 'type', segment_kind: 'leg',
  exit_lat: 'exitY', exit_lon: 'exitX', audience: 'scope', all_value: 'everyone', group_ids: 'teams', members: 'invitees', method: 'mode',
})
const halls = [1, 2, 3, 4].map(i => {
  const id = 'P' + i
  return { ...placeItem(id, { title: 'Hall', lat: i, lon: 0, ...(i === 2 ? { exitY: 0, exitX: 1 } : {}) }, visitFields), sourceId: 'places', key: 'places/' + id }
})
const agenda = (rows: StopRow[]) => projectStops(halls, rows, choices, 'plan', 'choices', visitFields, day, () => null)
const visit = (id: string, p: number, values = {}) => row(id, { date: 'D0', scope: 'everyone', place: ref('places', 'P' + p), ...values })

Deno.test('View order preserves manual time conflicts, removes tree context, duplicates and alternatives with no selection', () => {
  const input = [
    { ...visit('parent', 1), tree: { context: true } },
    visit('late', 2, { time: '15:00' }), visit('early', 3, { time: '09:00' }),
    visit('child', 2, { duration: 45 }), visit('child', 2), visit('I5', 4, { choice: ref('choices', 'G1') }),
  ]
  assertEquals(ids([...input].sort(stopOrder(visitFields, day))), ids(input))
  const view = agenda(input)
  assertEquals(ids([...view.confirmed]), ['late', 'early', 'child'])
  assertEquals(view.places.map(p => p.id), ['P2', 'P3'])
  assertEquals(ids(view.visits.get('places/P2')!), ['late', 'child'])
  assertEquals(view.routes[0].places.map(p => p.id), ['P2', 'P3', 'P2'])
  assertEquals(view.arrows.map(({ start, end }) => [start.lat, start.lon, end.lat, end.lon]), [[0, 1, 3, 0], [3, 0, 2, 0]])
})

Deno.test('No sequence arrow crosses a day boundary, a missing visit or two parallel groups', () => {
  const scoped = (id: string, place: number, team: string) => visit(id, place, { scope: 'teams', teams: [team] })
  const view = agenda([
    scoped('a', 1, 'one'), scoped('b', 2, 'two'), scoped('c', 3, 'two'), visit('missing', 5), visit('join', 1),
    visit('tomorrow', 2, { date: 'D1' }), visit('unscheduled', 3, { date: '' }), visit('later', 4, { date: '' }),
  ])
  assertEquals(view.arrows.map(arrow => [arrow.group, arrow.start.lat, arrow.end.lat]), [['day:0', 0, 3]])
  assertEquals(view.routes[0].disconnected, true)
  assertEquals(ids(view.missing), ['missing'])
})

Deno.test('A leg only uses explicit endpoint references and never inherits a visit or a missing end', () => {
  const view = agenda([
    visit('begin', 1), visit('other', 4, { from: ref('places', 'P2'), to: ref('places', 'P3') }),
    visit('open', 2, { type: 'leg', mode: 'walking', from: ref('places', 'P1') }),
    visit('return', 2, { type: 'leg', mode: 'driving', to: ref('places', 'P3') }),
    visit('custom', 2, { type: 'leg', mode: 'ferry', from: ref('places', 'P2'), to: ref('places', 'P1') }),
  ])
  assertEquals(view.targets.get('other')?.id, 'P2')
  assertEquals(view.places.map(p => p.id), ['P1', 'P2', 'P3'])
  assertEquals(view.segments.map(s => [s.from?.id ?? null, s.to?.id ?? null]), [['P1', null], [null, 'P3'], ['P2', 'P1']])
  assertEquals(view.segments[2].mode, undefined)
  assertEquals(view.segments[2].method, 'ferry')
  assertEquals(ids(view.missing), ['open', 'return'])
  assertEquals(view.arrows, [])
})
