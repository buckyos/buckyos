import { assertEquals } from './test_assert.ts'
import { placeItem, projectStops } from './map.ts'
import { currentStops, lastDay, scheduleFilter, scheduleGroup, scheduleGroups, STOP_FIELDS as f, selectedStops, stopFields, stopOrder, tagsOf, type StopRow } from './stops.ts'

const row = (record_id: string, values: StopRow['values']): StopRow => ({ record_id, values })
const ref = (entity_id: string, record_id: string) => ({ entity_id, selector: { kind: 'table_record', record_id } })
const day = (s: string) => /^D\d+$/.test(s) ? Number(s.slice(1)) : null
const base = { day: 'all', route: '', tag: '', member: '', group: '' }
const ids = (rows: StopRow[]) => rows.map(r => r.record_id)

Deno.test('A01–A03. Relative stops keep day zero, include empty days and order by time, manual order and id', () => {
  const all = [row('late', { date: 'D2' }), row('none', {}), row('zero', { date: 'D0' }),
    row('meet', { date: 'D1', time: '15:00' }), row('early', { date: 'D1', period: 'morning' }),
    ...['c','b','a'].map(id => row(id, { date: 'D1', period: 'noon', order: id === 'c' ? 1 : 2 }))]
  assertEquals(ids(all.sort(stopOrder(f, day))), ['zero', 'early', 'c', 'a', 'b', 'meet', 'late', 'none'])
  assertEquals([lastDay([], f, day, ''), lastDay(all, f, day, ''), lastDay(all, f, day, 'D4')], [0, 2, 4])
  assertEquals(scheduleFilter(base, f, []), null)
  assertEquals(scheduleFilter({ ...base, day: 'D0' }, f, []), { op: 'cmp', field_id: 'date', operator: 'eq', value: 'D0' })
  assertEquals(scheduleFilter({ ...base, day: 'none' }, f, []), { op: 'cmp', field_id: 'date', operator: 'is_empty' })
})

Deno.test('A06. Personal filters use a real record set including an empty set, mapped fields and whole group participants', () => {
  const places = Array.from({ length: 1201 }, (_, i) => row(String(i), { tags: i === 1200 ? 'garden,shop' : 'shop' }))
  const mapped = stopFields({ place: 'location' })
  assertEquals(scheduleFilter({ ...base, tag: 'museum' }, mapped, places), { op: 'cmp', field_id: 'location', operator: 'in', value: [] })
  assertEquals(scheduleFilter({ ...base, member: 'a', tag: 'garden', route: 'north' }, mapped, places), { op: 'and', args: [
    { op: 'or', args: [{ op: 'cmp', field_id: 'audience', operator: 'eq', value: 'all' }, { op: 'cmp', field_id: 'members', operator: 'eq', value: 'a' }] },
    { op: 'cmp', field_id: 'route', operator: 'eq', value: 'north' }, { op: 'cmp', field_id: 'location', operator: 'in', value: ['1200'] },
  ] })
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
  assertEquals(ids(selectedStops(rows, choices, 'other', 'choices')), ['I2','I3','I4','I7'])
  assertEquals(places[0].day, 44)
})

Deno.test('O01. Next visit at 14:50 is the 15:00 meeting, overlapping routes remain distinct, no inferred arrival', () => {
  const itinerary = selectedStops(rows, choices, 'plan', 'choices')
  const at = (row: StopRow) => row.values.time ? Date.parse('2027-03-25T' + row.values.time + ':00+09:00') : null
  const now = Date.parse('2027-03-25T14:50:00+09:00')
  const before = currentStops(itinerary, f, 1, day, now, at)
  assertEquals(ids(before.current), [])
  assertEquals(ids(before.next), ['I7'])
  assertEquals(currentStops(itinerary, f, null, day, now, at).nearest, 1)
  const more = ['a','b','c'].map(id => row(id, { date: 'D1', time: '14:00', duration_min: 60, members: [id], audience: id === 'b' ? 'members' : 'all' }))
  assertEquals(ids(currentStops(more, f, 1, day, now, at, 'a').current), ['a', 'c'])
})

Deno.test('A03. A text-only parallel route can navigate to its address without materializing a place or a pin', () => {
  const parallel = rows.map(item => item.record_id === 'I4' ? row('I4', { ...item.values, route: 'street' }) : item)
  const projection = projectStops(places, parallel, choices, 'plan', 'choices', f, day, () => null)
  assertEquals(projection.routes.map(r => r.route), ['park', 'museum', 'street'])
  assertEquals(projection.routes[2].navigation.map(s => s.title), ['Arcade', 'P4', 'P1'])
  assertEquals(projection.targets.has('I4'), false)
})

Deno.test('V03. A named group includes the single shared meeting and intersects an independent route', () => {
  const group = scheduleGroup({ field: 'stream', common: 'both' })!
  assertEquals(scheduleGroup({ field: 'stream' }), undefined)
  assertEquals(scheduleGroup({ field: 42, common: 'both' }), undefined)
  const fields = stopFields({ route: 'leg', date: 'when' })
  const rows = ['a', 'b', 'a', 'a', 'both', 'a'].map((stream, index) => row('r' + index, {
    when: index === 5 ? 'D7' : 'D5', stream, leg: index === 2 || index === 3 ? 'walk' : '',
  }))
  assertEquals(scheduleGroups(rows, group, ''), ['a', 'b'])
  type Clause = { op: 'cmp'; field_id: string; value?: unknown } | { op: 'and' | 'or'; args: Clause[] }
  const matches = (r: StopRow, filter: Clause): boolean => {
    if (filter.op === 'cmp') return r.values[filter.field_id] === filter.value
    const check = (clause: Clause) => matches(r, clause)
    return filter.op === 'or' ? filter.args.some(check) : filter.args.every(check)
  }
  const show = (selected: string, day = 'D5', route = '') => {
    const filter = scheduleFilter({ ...base, day, route, group: selected }, fields, [], group)!
    return ids(rows.filter(r => matches(r, filter)))
  }
  assertEquals(['', 'a', 'b', ''].map(id => show(id).length), [5, 4, 2, 5])
  assertEquals(show('b'), ['r1', 'r4'])
  assertEquals(show('a', 'D5', 'walk'), ['r2', 'r3'])
  assertEquals(show('b', 'D7'), [])
  assertEquals(tagsOf(['urban park', 'river']), ['urban park', 'river'])
  assertEquals(tagsOf('park,river bridge'), ['park', 'river', 'bridge'])
})

Deno.test('V03. A departure-day visit retains D0 separately from a regular day 1 pin', () => {
  const zero = [row('zero', { date: 'D0', place: ref('places', 'P1') })]
  const projection = projectStops(places, zero, [], 'plan', 'choices', f, day, () => null)
  assertEquals(projection.routes.map(g => [g.key, g.day]), [['day:0', 0]])
  assertEquals(projection.places[0].day, 0)
  assertEquals(places[0].day, 44)
})
