import { cardFields, cardLook, plainCardLines } from './cards.ts'
import { bindDefinition, bindRoles, boardColumns, boardField, createValues, displayPatch, effectiveSorts, formPlan, placeCheckin, resolveDisplay, resolveForm, type DisplayDef, type FormDef, type RoleSpec } from './tabledefs.ts'
import { assert, assertEquals } from './test_assert.ts'

const places = [
  { field_id: 'title', type: 'text', required: true }, { field_id: 'category', type: 'select', required: true, options: [{ option_id: 'food', color: 'orange' }, { option_id: 'sight', color: '#227767' }] },
  { field_id: 'address', type: 'text' }, { field_id: 'lat', type: 'number' }, { field_id: 'lon', type: 'number' }, { field_id: 'note', type: 'text' }, { field_id: 'url', type: 'text' },
  { field_id: 'cover', type: 'object_ref', ref_purpose: 'image' }, { field_id: 'open', type: 'boolean' },
]
const form: FormDef = { id: 'place-edit', schema_id: 'buckyos.place@1', fields: ['title', 'category', 'address', { editor: 'map-point', fields: { lat: 'lat', lon: 'lon' } }, 'note', 'url'] }
const display: DisplayDef = {
  id: 'restaurants', schema_id: 'buckyos.place@1', filter: { op: 'cmp', field_id: 'category', operator: 'eq', value: 'food' }, sorts: [{ field_id: 'title', direction: 'asc' }],
  fixed: ['filter', 'sorts'], form: 'place-edit', create_defaults: { category: 'food' },
  config: { layout: 'cards', card: { mode: 'summary', style: 'compact', title: 'title', summary: 'address', status: 'category', action: 'open', appearance: { heading: 'serif', primary: '#227767' } } },
}
const table = { form: 'place-edit', forms: [form, { id: 'short', fields: ['title'] }], displays: [display] }

Deno.test('Check-in styles select an exact title, inherit valid values independently and copy only local references', () => {
  const timezone = { entity_id: 'schedule', selector: { kind: 'table_cell', record_id: 'summary', field_id: 'region' } }
  const config = { checkin: {
    tz: 'UTC', timezone_source: timezone, media: { entity_id: 'media' },
    notes: { arrive: 'Hello', leave: 'Bye' },
    palette: { paper: '#fafafa', stamp_inks: { classic: '#112233', ticket: '#112244' } },
    by_title: { Park: {
      notes: { arrive: '' }, tz: 'invalid', timezone_source: { entity_id: 'other', selector: { kind: 'table_record' } },
      cover: { entity_id: 'unsafe', workspace_id: 'other' }, motif: { entity_id: 'art', tint: true },
      palette: { paper: '#fff', stamp_inks: { ticket: '#335566', petal: 'url(x)' } },
    } },
  } }
  const style = placeCheckin(config, ' Park ')
  assertEquals(style.timezone_source, timezone)
  assertEquals(style.tz, 'UTC')
  assertEquals(style.notes, { arrive: '', leave: 'Bye' })
  assertEquals(style.motif, { entity_id: 'art', tint: true })
  assertEquals(style.cover, undefined)
  assertEquals(style.palette, { paper: '#fafafa', stamp_inks: { classic: '#112233', ticket: '#335566' } })
  style.palette!.stamp_inks!.classic = 'changed'
  style.media!.entity_id = 'other'
  assertEquals(placeCheckin(config, 'park').palette, config.checkin.palette)
  assertEquals(config.checkin.media.entity_id, 'media')
  assertEquals(placeCheckin({}, 'Park'), {})
})

Deno.test('The form of a record: the entry, then the Block, then the table; a name that is gone falls through', () => {
  assertEquals(resolveForm(table, {}, null)?.id, 'place-edit')
  assertEquals(resolveForm(table, { form: 'short' }, null)?.id, 'short')
  assertEquals(resolveForm(table, { form: 'short' }, 'place-edit')?.id, 'place-edit')
  assertEquals(resolveForm(table, { form: 'gone' }, 'also-gone')?.id, 'place-edit')
  assertEquals(resolveForm({ forms: [form] }, {}, null), null)
  assertEquals(resolveForm(null, null, 'x'), null)
  assertEquals(resolveDisplay(table, 'restaurants')?.id, 'restaurants')
  assertEquals(resolveDisplay(table, 'x'), null)
})

Deno.test('A form asks its entries in order, pairs the coordinates, and never hides what a new record needs', () => {
  const plan = formPlan(form, places, 'edit')
  assertEquals(plan.entries.map(e => e.kind === 'field' ? e.field.field_id : [e.editor, e.fields.lat.field_id, e.fields.lon.field_id]), ['title', 'category', 'address', ['map-point', 'lat', 'lon'], 'note', 'url'])
  assertEquals(plan.problems, [])
  // a required field the form leaves out is still asked when a record is added — unless the caller gives it
  const short = table.forms[1] as FormDef
  assertEquals(formPlan(short, places, 'create').entries.map(e => e.kind === 'field' && e.field.field_id), ['title', 'category'])
  assertEquals(formPlan(short, places, 'create', { given: { category: 'food' } }).entries.length, 1)
  assertEquals(formPlan(short, places, 'edit').entries.length, 1)
  // computed columns are never asked; without a form every other field is
  assertEquals(formPlan(null, places, 'create', { skip: f => f.field_id === 'cover' }).entries.length, places.length - 1)
  // a field that is gone, an editor whose field has another type: said, and the rest still works
  const broken = formPlan({ id: 'b', fields: ['title', 'gone', { editor: 'map-point', fields: { lat: 'lat', lon: 'address' } }, { editor: 'nope', fields: {} }] }, places, 'edit')
  assertEquals(broken.entries.map(e => e.kind === 'field' && e.field.field_id), ['title', 'lat', 'address'])
  assertEquals(broken.problems, [{ item: 'gone', reason: 'missing' }, { item: 'map-point.lon', reason: 'type' }, { item: 'nope', reason: 'editor' }])
  // the entries of one use, groups
  const uses = formPlan({ id: 'u', fields: ['title'], create: [{ group: '位置', fields: ['address', { editor: 'map-point', fields: { lat: 'lat', lon: 'lon' } }] }, 'title', 'category'] }, places, 'create')
  assertEquals(uses.entries.map(e => [e.kind, e.group ?? null]), [['field', '位置'], ['editor', '位置'], ['field', null], ['field', null]])
})

Deno.test('Two point editors stay independent, and optional place roles are rebound or dropped', () => {
  const exit = { editor: 'map-point', fields: { lat: 'exit_lat', lon: 'exit_lon' } }
  const spec: FormDef = { ...form, fields: [...form.fields!, exit], prefill_title_from: 'ref',
    stamp: { field: 'seal', directory: { entity_id: 'library' } } }
  const columns = [...places, ...['exit_lat', 'exit_lon'].map(field_id => ({ field_id, type: 'number' }))]
  const points = formPlan(spec, columns, 'edit').entries.flatMap(entry => entry.kind === 'editor'
    ? [[entry.fields.lat.field_id, entry.fields.lon.field_id]] : [])
  assertEquals(points, [['lat', 'lon'], ['exit_lat', 'exit_lon']])
  const roles = { ref: { types: ['object_ref'] }, seal: { types: ['text'] } }
  const bound = bindDefinition(spec, { ref: 'place', seal: 'stamp_id' }, roles)
  assertEquals(bound.prefill_title_from, 'place')
  assertEquals(bound.stamp, { field: 'stamp_id', directory: { entity_id: 'library' } })
  const omitted = bindDefinition(spec, {}, roles)
  assert(!('prefill_title_from' in omitted) && !('stamp' in omitted))
})

Deno.test('A reusable definition binds by role to tables with other field ids', () => {
  const roles: Record<string, RoleSpec> = {
    title: { types: ['text'], required: true }, category: { types: ['select'], required: true, options: ['food'] }, address: { types: ['text'] },
    lat: { types: ['number'] }, lon: { types: ['number'] }, note: { types: ['text'] }, url: { types: ['text'] },
  }
  // the place table: every role is a field of its own name
  const own = bindRoles(roles, places, {}, { required: 'buckyos.place@1', table: 'buckyos.place@1' })
  assert(own.ok)
  assertEquals(bindDefinition(display, own.fields, roles), display)
  // a venue table with ids of its own, no note and no url
  const venues = [{ field_id: 'name', type: 'text' }, { field_id: 'kind', type: 'select', options: [{ option_id: 'food' }, { option_id: 'hall' }] }, { field_id: 'addr', type: 'text' }, { field_id: 'y', type: 'number' }, { field_id: 'x', type: 'number' }]
  const mapping = { title: 'name', category: 'kind', address: 'addr', lat: 'y', lon: 'x' }
  const bound = bindRoles(roles, venues, mapping)
  assert(bound.ok)
  assertEquals(bound.problems, [])
  const venueForm = bindDefinition(form, bound.fields, roles)
  assertEquals(venueForm.fields, ['name', 'kind', 'addr', { editor: 'map-point', fields: { lat: 'y', lon: 'x' } }])
  const venueDisplay = bindDefinition(display, bound.fields, roles)
  assertEquals(venueDisplay.filter, { op: 'cmp', field_id: 'kind', operator: 'eq', value: 'food' })
  assertEquals(venueDisplay.sorts, [{ field_id: 'name', direction: 'asc' }])
  assertEquals(venueDisplay.create_defaults, { kind: 'food' })
  assertEquals(venueDisplay.config?.card, { mode: 'summary', style: 'compact', title: 'name', summary: 'addr', status: 'kind', action: 'open', appearance: { heading: 'serif', primary: '#227767' } })
  // a required schema binds only to a table of it; a required role that is missing names itself
  assertEquals(bindRoles(roles, venues, mapping, { required: 'buckyos.place@1', table: null }).ok, false)
  const missing = bindRoles(roles, venues, { ...mapping, title: 'gone' })
  assertEquals([missing.ok, missing.problems], [false, [{ role: 'title', reason: 'missing' }]])
  const wrong = bindRoles(roles, venues, { ...mapping, lat: 'addr' })
  assertEquals([wrong.ok, wrong.problems], [true, [{ role: 'lat', reason: 'type', field_id: 'addr' }]])
  assertEquals(bindRoles(roles, [venues[0], { ...venues[1], options: [{ option_id: 'hall' }] }], mapping).problems[0], { role: 'category', reason: 'options', field_id: 'kind' })
})

Deno.test('Applying a display writes the Block; a new record starts with what is declared, not with the filter', () => {
  const patch = displayPatch(display, { item_fields: { a: 1 }, form: 'old', layout: 'grid' })
  assertEquals(patch.filter, display.filter)
  assertEquals(patch.sorts, display.sorts)
  assertEquals(patch.config, { item_fields: { a: 1 }, form: 'place-edit', layout: 'cards', display: 'restaurants', card: display.config?.card, fixed: ['filter', 'sorts'], create_defaults: { category: 'food' } })
  // a display without them takes the earlier ones away
  assertEquals(displayPatch({ id: 'all' }, patch.config).config, { item_fields: { a: 1 }, layout: 'cards', display: 'all', card: display.config?.card })
  assertEquals(createValues(places, patch.config), { category: 'food' })
  assertEquals(createValues(places, patch.config, { category: 'sight', title: '东山', gone: 1 }), { category: 'sight', title: '东山' })
  assertEquals(createValues(places, {}, {}), {})
  assertEquals(createValues(places, { create_defaults: { cover: 'x', title: 't' } }, {}, f => f.field_id === 'cover'), { title: 't' })
  // the reader's order under a fixed one
  const saved = [{ field_id: 'title', direction: 'asc' }]
  assertEquals(effectiveSorts(saved, null, ['sorts']), saved)
  assertEquals(effectiveSorts(saved, [{ field_id: 'address', direction: 'desc' }, { field_id: 'title', direction: 'desc' }], ['filter', 'sorts']), [...saved, { field_id: 'address', direction: 'desc' }])
  assertEquals(effectiveSorts(saved, [{ field_id: 'address', direction: 'desc' }], undefined), [{ field_id: 'address', direction: 'desc' }])
})

Deno.test('A card\'s look: fixed values, the record\'s case, the option\'s own colour; nothing a cell says is a style', () => {
  const fields = cardFields(display.config!.card, places)!
  assertEquals([fields.style, fields.status?.field_id], ['compact', 'category'])
  assertEquals(cardFields({ mode: 'summary', title: 'title', style: 'poster' }, places)?.style, undefined)
  const row = (values: Record<string, unknown>) => ({ record_id: 'r', values })
  assertEquals(cardLook(fields.appearance, row({}), places), { primary: '#227767', heading: 'serif' })
  const appearance = {
    accent: { field_id: 'category' }, primary: 'red', ink: 'javascript:alert(1)', border: { field_id: 'title' },
    heading: { field_id: 'category', cases: { food: 'serif', sight: 'comic' }, default: 'sans' }, body: { field_id: 'open', cases: { true: 'mono' } },
    radius: 99, spacing: { field_id: 'title', cases: { 大: 24 }, default: 2 }, size: 'big', shadow: { field_id: 'gone', default: 3 },
  }
  assertEquals(cardLook(appearance, row({ category: 'food', open: true, title: '大' }), places), { accent: 'orange', heading: 'serif', body: 'mono', radius: 32, spacing: 24 })
  // an option that is not a case, a value the property does not take: the default; no value: the default
  assertEquals(cardLook(appearance, row({ category: 'sight', open: false, title: 'x' }), places), { accent: '#227767', heading: 'sans', radius: 32, spacing: 4 })
  assertEquals(cardLook(appearance, row({}), places), { heading: 'sans', radius: 32, spacing: 4 })
  // the field is not shown: the mapping is off, the others hold
  assertEquals(cardLook(appearance, row({ category: 'food', open: true }), places.filter(f => f.field_id !== 'category')), { body: 'mono', radius: 32, spacing: 4 })
  assertEquals(cardLook('x', row({}), places), {})
  // a plain card: the first three values, `0` and `false` among them
  assertEquals(plainCardLines(places, row({ title: 'T', category: '', address: 'A', lat: 0, lon: null, note: [], url: 'u', open: false }), 'title').map(f => f.field_id), ['address', 'lat', 'url'])
})

Deno.test('A board lays the same rows out by a select field', () => {
  const field = boardField({ card: { status: 'category' } }, places)!
  assertEquals(field.field_id, 'category')
  assertEquals(boardField({ board: { field: 'title' } }, places)?.field_id, 'category')
  assertEquals(boardField({}, places.filter(f => f.type !== 'select')), undefined)
  const rows = [['a', 'food'], ['b', 'sight'], ['c', 'food'], ['d', null], ['e', 'gone']].map(([record_id, category]) => ({ record_id, values: { category } }))
  assertEquals(boardColumns(rows, field).map(c => [c.key, c.rows.map(r => r.record_id)]), [['food', ['a', 'c']], ['sight', ['b']], [null, ['d', 'e']]])
  assertEquals(boardColumns(rows.slice(0, 3), field).length, 2)
})

Deno.test('A look never makes a card unreadable', async () => {
  const { contrast, readableLook } = await import('./cards.ts')
  const hex = (c: string): [number, number, number] | null => /^#[0-9a-f]{6}$/i.test(c) ? [1, 3, 5].map(i => parseInt(c.slice(i, i + 2), 16)) as [number, number, number] : null
  const light = { card: hex('#ffffff')!, ink: hex('#1f2328')!, accent: hex('#9a3412')!, primary: hex('#1d4ed8')! }
  assertEquals(Math.round(contrast([0, 0, 0], [255, 255, 255])), 21)
  // colours that read stay
  assertEquals(readableLook({ accent: '#9a3412', heading: 'serif', radius: 14 }, light, hex), { accent: '#9a3412', heading: 'serif', radius: 14 })
  // a pale accent and a pale ink on a white card: the theme's show through
  assertEquals(readableLook({ accent: '#fde68a', ink: '#cccccc', primary: 'nonsense' }, light, hex), {})
  // a dark card: the theme's dark ink would not read, so the text turns white; a light accent of the look is kept
  assertEquals(readableLook({ card: '#14213d', accent: '#fca311' }, light, hex), { card: '#14213d', accent: '#fca311', ink: '#ffffff', primary: '#ffffff' })
  assertEquals(readableLook({ card: 'nonsense', ink: '#000000' }, light, hex), { ink: '#000000' })
  // a dark theme
  const dark = { card: hex('#16181d')!, ink: hex('#e6e6e6')!, accent: hex('#f0b35b')!, primary: hex('#8ab4f8')! }
  assertEquals(readableLook({ ink: '#222222', accent: '#227767' }, dark, hex), { accent: '#227767' })
  assertEquals(readableLook({ card: '#fff7e6' }, dark, hex), { card: '#fff7e6', ink: '#111111', accent: '#111111', primary: '#111111' })
})

Deno.test('A point is a pair: both or neither, in range, zero is a place', async () => {
  const { answers, parsePoint, pointText } = await import('./tabledefs.ts')
  assertEquals(parsePoint('', ' '), { ok: true, point: null })
  assertEquals(parsePoint('0', '0'), { ok: true, point: { lat: 0, lon: 0 } })
  assertEquals(parsePoint(' 35.0036 ', '135.7786'), { ok: true, point: { lat: 35.0036, lon: 135.7786 } })
  assertEquals(parsePoint('35', ''), { ok: false, reason: 'both' })
  assertEquals(parsePoint('', '135'), { ok: false, reason: 'both' })
  assertEquals(parsePoint('north', '135'), { ok: false, reason: 'number' })
  assertEquals(parsePoint('90.1', '0'), { ok: false, reason: 'range' })
  assertEquals(parsePoint('-90', '-180'), { ok: true, point: { lat: -90, lon: -180 } })
  assertEquals(parsePoint('0', '180.5'), { ok: false, reason: 'range' })
  assertEquals(pointText(35.00361234567, 135.7786), { lat: '35.003612', lon: '135.7786', half: false })
  assertEquals(pointText(0, 0), { lat: '0', lon: '0', half: false })
  assertEquals(pointText(35, null), { lat: '35', lon: '', half: true })
  assertEquals(pointText(undefined, undefined), { lat: '', lon: '', half: false })
  const request = { id: 'q2', kind: 'geo-point' as const, field: { source_id: 'places', fields: { lat: 'lat', lon: 'lon' } } }
  assertEquals([answers(request, { id: 'q2' }), answers(request, { id: 'q1' }), answers(null, { id: 'q2' })], [true, false, false])
})

Deno.test('Pasting a point requires two decimal coordinates in latitude, longitude order and leaves single numbers to the input', async () => {
  const { parsePointPaste } = await import('./tabledefs.ts')
  assertEquals(parsePointPaste(' 19.516899, -99.172532\n'), { lat: 19.516899, lon: -99.172532 })
  assertEquals(parsePointPaste(' -90 ， +180 '), { lat: -90, lon: 180 })
  assertEquals(parsePointPaste('0, 0'), { lat: 0, lon: 0 })
  assertEquals(parsePointPaste(' -.5 , .25 '), { lat: -0.5, lon: 0.25 })
  for (const value of ['0', ' -99.172532 ', '+15']) assertEquals(parsePointPaste(value), undefined)
  for (const value of ['', ',42', '35，', '91, 40', '-99, 19', '0,-180.00001', '12,34,56', '1,2,', '35 135', '12;34',
    '0x10,20', 'NaN,10', '1e1,2', 'https://maps.google.com/?q=1,2', '<b>1,2</b>']) assertEquals(parsePointPaste(value), null, value)
})

Deno.test('A display is offered only where the table has what it names', async () => {
  const { displayProblems } = await import('./tabledefs.ts')
  const dated: DisplayDef = { id: 'dates', config: { tree_date_field: 'day' }, sorts: [{ field_id: 'clock', direction: 'asc' }] }
  const mapped = bindDefinition(dated, { day: 'date' }, { day: { types: ['date'] } })
  assertEquals(mapped.config?.tree_date_field, 'date')
  assertEquals(displayPatch(mapped).sorts, [{ field_id: 'date', direction: 'asc' }])
  assertEquals(displayProblems(mapped, [{ field_id: 'date', type: 'text' }, { field_id: 'clock', type: 'text' }]), ['date'])
  assertEquals(displayProblems(display, places), [])
  const noFood = places.map(f => f.field_id === 'category' ? { ...f, options: [{ option_id: 'sight' }] } : f)
  assertEquals(displayProblems(display, noFood), ['category=food'])
  assertEquals(displayProblems(display, places.filter(f => f.field_id !== 'address' && f.field_id !== 'title')), ['title', 'address'])
  assertEquals(displayProblems({ id: 'x', filter: { op: 'and', args: [{ op: 'cmp', field_id: 'category', operator: 'in', value: ['food', 'bar'] }, { op: 'not', arg: { op: 'cmp', field_id: 'gone', operator: 'empty' } }] } }, places), ['category=bar', 'gone'])
  assertEquals(displayProblems({ id: 'x', filter: { op: 'cmp', field_id: 'category', operator: 'eq', value: '$param' } }, places), [])
})

Deno.test('Card roles and appearance resolve in a reusable display and invalid mappings report the affected fields', async () => {
  const { displayProblems } = await import('./tabledefs.ts')
  const roles = { owner: { types: ['person'] }, expense: { types: ['decimal'] }, genre: { types: ['select'] }, finish: { types: ['date'] } }
  const spec = { id: 'events', config: { card: { title: 'title', mode: 'summary', assignee: 'owner', kind: 'genre', end_date: 'finish',
    paid: 'expense', appearance: { accent: { field_id: 'genre' } } } } }
  const result = bindDefinition(spec, { owner: 'author', genre: 'category', finish: 'lat' }, roles)
  assertEquals(result.config.card, { title: 'title', mode: 'summary', assignee: 'author', kind: 'category', end_date: 'lat', appearance: { accent: { field_id: 'category' } } })
  assertEquals(displayProblems(result, places), ['author', 'lat'])
  assertEquals(displayProblems(result, [...places.map(f => f.field_id === 'lat' ? { ...f, type: 'date' } : f), { field_id: 'author', type: 'person' }]), [])
})
