import { cardFields, cardRoles, isRendererRef } from './cards.ts'
import { cardInput, cardProgram, rendererRoles, validateCardNode } from './cardRenderer.ts'
import { bindDefinition, displayPatch, displayProblems, type FieldLike } from './tabledefs.ts'
import { assert, assertEquals } from './test_assert.ts'

function rejects(fn: () => unknown) {
  try { fn() } catch (e) { assert(e instanceof Error); return }
  throw new Error('Expected rejection')
}

const columns: FieldLike[] = [
  { field_id: 'name', type: 'text' },
  { field_id: 'price', type: 'number' },
  { field_id: 'badge', type: 'object_ref', ref_purpose: 'image' },
  { field_id: 'payment', type: 'select', options: [{ option_id: 'included' }] },
  { field_id: 'note', type: 'text' },
]
const specs = { billing: { types: ['select'], required: true, options: ['included'] }, note: { types: ['text'] } }
const ref = { entity_id: 'reservation', version: 1, fields: { billing: 'payment' } }
const base = { mode: 'summary', title: 'name', thumbnail: 'badge', paid: 'price' }
const config = { ...base, renderer: ref }

Deno.test('A renderer is strictly local, versioned and ignored outside summary cards', () => {
  assert(isRendererRef(ref))
  assertEquals(cardFields(config, columns)?.renderer, ref)
  assertEquals(cardFields({ ...config, mode: 'timeline' }, columns)?.renderer, undefined)
  for (const renderer of [null, [], 'renderer', { ...ref, workspace_id: 'elsewhere' }, { ...ref, fields: { x: {} } },
    { ...ref, version: 2 }, { ...ref, source: 'return 1' }, { ...ref, entity_id: '' }]) {
    assertEquals(cardFields({ ...base, renderer }, columns), cardFields(base, columns))
  }
})

Deno.test('Only visible, explicitly bound, type-compatible role values enter the worker', () => {
  const mapped = cardFields(config, columns)!
  const roles = rendererRoles(mapped, columns, specs)
  const values = { name: 'Hotel', price: 0, badge: { entity_id: 'private-id' }, payment: 'included', note: 'unbound', hidden: 'secret' }
  const record = { tree: { depth: 1, has_children: false }, values }
  assertEquals(cardInput(roles, record, false), {
    row: { title: 'Hotel', thumbnail: true, paid: 0, billing: 'included' }, isChild: true, depth: 1, hasChildren: false, folded: false,
  })
  assertEquals(Object.keys(rendererRoles(mapped, columns.slice(0, 1), {})), ['title'])
  rejects(() => rendererRoles(mapped, columns.filter(f => f.field_id !== 'payment'), specs))
  rejects(() => rendererRoles(mapped, columns.map(f => ({ ...f, options: [] })), specs))
  rejects(() => rendererRoles(mapped, columns.map(f => ({ ...f, type: 'text' })), specs))
  rejects(() => rendererRoles(cardFields(base, columns)!, columns, specs))
})

Deno.test('Display rebinding follows field identities and preserves the renderer reference and appearance', () => {
  const card = { ...base, renderer: ref, appearance: { radius: 8 } }
  const display = { id: 'd', config: { layout: 'cards', card } }
  const rebound = bindDefinition(display, { payment: 'category', name: 'subject' }, { payment: specs.billing, name: { types: ['text'] } })
  assertEquals(rebound.config.card, { ...card, title: 'subject', renderer: { ...ref, fields: { billing: 'category' } } })
  assertEquals(displayProblems(rebound, columns), ['subject', 'category'])
  assertEquals(displayPatch(display, { card: { title: 'old' }, keep: true }).config, { card, keep: true, display: 'd', layout: 'cards' })
})

Deno.test('Referenced code requires trust, the card marker and a compatible host and role contract', () => {
  const js = 'function render() { return <DefaultCard /> }'
  const html = { js, api_version: 8, html: JSON.stringify({ card_renderer: 1, roles: specs }) }
  const def = { trusted: { by: 'author', rev: 4 }, kind: 'html', html }
  assertEquals(cardProgram(def), { roles: specs, source: js, css: '' })
  rejects(() => cardProgram({ ...def, trusted: false }))
  rejects(() => cardProgram({ ...def, kind: 'composite' }))
  rejects(() => cardProgram({ ...def, html: { ...html, api_version: 9 } }))
  for (const text of ['<script>', '{}', '{"card_renderer":2}', '{"card_renderer":1,"roles":{"title":{"types":["text"]}}}',
    '{"card_renderer":1,"roles":{"__proto__":{"types":["text"]}}}', '{"card_renderer":1,"roles":{"x":{"types":null}}}']) {
    rejects(() => cardProgram({ ...def, html: { ...html, html: text } }))
  }
})

Deno.test('Host validates nodes again, including nested tags, action names, attributes and output limits', () => {
  const valid = { tag: 'article', className: 'card first', children: [
    { tag: 'Field', name: 'title' }, { tag: 'Amount', prefix: '分摊' }, { tag: 'Action', name: 'more' }, '<script>',
  ] }
  assertEquals(validateCardNode(valid, cardRoles), valid)
  for (const value of [null, [], { tag: 'img' }, { tag: 'Field', name: 'other' }, { tag: 'Action', name: 'fetch' },
    { tag: 'Field', name: 'title', onClick: 'close' }, { tag: 'DefaultCard', children: [] },
    { tag: 'div', className: 'x,body' }, { tag: 'div', style: {} }, { tag: 'div', children: [{ tag: 'DefaultCard' }] },
    { tag: 'br', children: ['child'] }, { tag: 'Amount', prefix: 'a'.repeat(65) }, 'x'.repeat(8193),
    { tag: 'section', children: Array(128).fill('') }, Array(13).fill(0).reduce(node => ({ tag: 'div', children: [node] }), 'x')]) {
    rejects(() => validateCardNode(value, cardRoles))
  }
})
