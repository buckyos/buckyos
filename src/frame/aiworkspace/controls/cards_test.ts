import { cardBands, cardFields, type CardConfig } from './cards.ts'
import { assert, assertEquals } from './test_assert.ts'

const visible = ['session', 'track', 'start', 'slot', 'speaker', 'room', 'day', 'badge'].map((field_id, i) => ({ field_id,
  type: ['text', 'text', 'text', 'select', 'person', 'object_ref', 'date', 'object_ref'][i],
  ref_purpose: i === 5 ? 'record' : i === 7 ? 'image' : undefined }))
const config: CardConfig = { mode: 'grouped', title: 'session', date: 'day', group: 'track', common: 'Both', time: 'start', period: 'slot', thumbnail: 'badge' }
const row = (record_id: string, track = 'A', day = 'D5') => ({ record_id, values: { track, day, session: record_id } })

Deno.test('Card roles resolve by visible id and type, independent of column order', () => {
  const fields = cardFields(config, [...visible].reverse())
  assert(fields)
  assertEquals([fields.title.field_id, fields.period?.field_id, fields.thumbnail?.field_id], ['session', 'slot', 'badge'])
  assertEquals(cardFields(config, visible.slice(1)), null)
  assertEquals(cardFields({ ...config, title: 'badge' }, visible), null)
  assertEquals(cardFields({ ...config, thumbnail: 'room' }, visible)?.thumbnail, undefined)
  assertEquals(cardFields(config, visible.filter(f => f.field_id !== 'track'))?.mode, 'timeline')
  assertEquals(cardFields({ title: 'session', mode: 'grouped' }, visible, { field: 'track', common: 'Both' })?.group?.field_id, 'track')
})

Deno.test('Only summary cards opt into the actions menu and inline amount', () => {
  const summary = { mode: 'summary', title: 'session' }
  const options = { actions: 'menu', amount_position: 'status' }
  const defaults = cardFields(summary, visible)
  assertEquals(cardFields({ ...summary, ...options }, visible), { ...defaults, ...options })
  assertEquals(cardFields({ ...summary, actions: true, amount_position: 'above' }, visible), defaults)
  assertEquals(cardFields({ ...config, ...options }, visible), cardFields(config, visible))
})

Deno.test('Parallel sessions preserve split and reunion order, common rows appear once', () => {
  const rows = [row('one'), row('two', 'B'), row('three'), row('four'), row('dinner', 'Both'), row('later'), row('next', 'A', 'D6')]
  const fields = cardFields(config, visible)!
  const bands = cardBands(rows, fields, false, 2)
  assertEquals(bands.map(b => [b.date, b.common, b.groups.map(g => g.rows.map(r => r.record_id))]),
    [['D5', false, [['one', 'three', 'four'], ['two']]], [null, true, [['dinner']]], [null, false, [['later']]], ['D6', false, [['next']]]])
  const narrow = cardBands(rows.slice(0, 5), fields, true, 1)
  assertEquals(narrow.map(b => [b.date, b.groups[0].count]), [[null, 3], [null, 1], [null, 1]])
  assertEquals(cardBands([], fields, false, 2), [])
})

Deno.test('Group by record identity or people set, long lists keep IDs and counts across measured chunks', () => {
  const many = Array.from({ length: 1250 }, (_, i) => ({ record_id: String(i), values: {
    room: { entity_id: 'rooms', selector: { record_id: String(i % 3) } },
    speaker: i % 2 ? ['a', 'b'] : ['b', 'a'],
  } }))
  for (const group of ['room', 'speaker']) {
    const bands = cardBands(many, cardFields({ ...config, group }, visible)!, false, 2)
    const chunks = bands.flatMap(b => b.groups)
    assert(chunks.every(g => g.rows.length <= 16))
    assertEquals(chunks.filter(g => g.first).map(g => g.count), group === 'room' ? [417, 417, 416] : [1250])
    assertEquals(new Set(chunks.flatMap(g => g.rows.map(r => r.record_id))).size, many.length)
  }
})

Deno.test('A summary tree keeps its depth-first order even on a wide display and degrades each optional role separately', () => {
  const fields = [...visible, { field_id: 'cost', type: 'decimal' }, { field_id: 'estimate', type: 'number' }]
  const card = { mode: 'summary', title: 'session', end_date: 'day', kind: 'slot', assignee: 'speaker', paid: 'cost', quote: 'estimate', currency: 'track' }
  const resolved = cardFields(card, fields)!
  assertEquals([resolved.end_date?.field_id, resolved.kind?.field_id, resolved.assignee?.field_id, resolved.paid?.field_id,
    resolved.quote?.field_id, resolved.currency?.field_id], ['day', 'slot', 'speaker', 'cost', 'estimate', 'track'])
  const limited = cardFields({ ...card, assignee: 'track', kind: 'room', end_date: 'start' }, visible)!
  assert(!limited.assignee && !limited.kind && !limited.end_date && !limited.quote && !limited.paid && limited.currency)
  const rows = [row('parent'), row('child', 'B'), row('other')].map((r, i) => ({ ...r, tree: { depth: i === 1 ? 1 : 0 } }))
  for (const style of [resolved, cardFields(config, fields)!]) {
    const bands = cardBands(rows, style, false, 2)
    assertEquals(bands.map(b => b.groups.map(g => g.rows.map(r => r.record_id))), [[['parent']], [['child']], [['other']]])
  }
  assertEquals(cardBands(rows, resolved, false, 2).map(b => b.date ?? null), [null, null, null])
})
