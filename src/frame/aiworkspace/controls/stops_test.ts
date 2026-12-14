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
