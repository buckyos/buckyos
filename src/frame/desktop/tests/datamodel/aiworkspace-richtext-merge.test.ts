/* Three-way merge of rich text blocks (src/app/aiworkspace/richtext/merge.ts):
 *   deno test tests/datamodel/aiworkspace-richtext-merge.test.ts */

import { mergeBlocks, type JsonNode } from '../../src/app/aiworkspace/richtext/merge.ts'

const p = (id: string, text: string, marks?: string[]): JsonNode => ({ type: 'paragraph', attrs: { block_id: id }, ...(text ? { content: [{ type: 'text', ...(marks ? { marks: marks.map((type) => ({ type })) } : {}), text }] } : {}) })
const ul = (id: string, ...items: JsonNode[]): JsonNode => ({ type: 'bullet_list', attrs: { block_id: id }, content: items.map((item, i) => ({ type: 'list_item', attrs: { block_id: `${id}-i${i}` }, content: [item] })) })
const plain = (nodes: JsonNode[]): string[] => nodes.map((node) => node.text ?? (node.content ?? []).map((child) => plain([child]).join('')).join(node.type.endsWith('list') ? '|' : ''))
const ids = (nodes: JsonNode[]) => nodes.map((node) => node.attrs?.block_id)

function equal(actual: unknown, expected: unknown, message = '') {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`${message}\n  actual   ${JSON.stringify(actual)}\n  expected ${JSON.stringify(expected)}`)
}

Deno.test('changes at both ends of one paragraph are both kept', () => {
  const base = [p('a', '甲'), p('b', '末段的话。')]
  const { content, conflicts } = mergeBlocks(base, [p('a', '甲'), p('b', '末段的话。继续写')], [p('a', '甲'), p('b', 'BOB-末段的话。')])
  equal(plain(content), ['甲', 'BOB-末段的话。继续写'])
  equal(conflicts, [])
})

Deno.test('two insertions at the same place are both kept, theirs first', () => {
  const { content, conflicts } = mergeBlocks([p('a', '出口')], [p('a', '出口A')], [p('a', '出口B')])
  equal(plain(content), ['出口BA'])
  equal(conflicts, [])
})

Deno.test('a passage both rewrote stays as it is and is reported', () => {
  const { content, conflicts } = mergeBlocks([p('a', '从东口出去')], [p('a', '从西口出去')], [p('a', '从南口出去')])
  equal(plain(content), ['从南口出去'])
  equal(conflicts.map((item) => [item.block_id, plain([item.mine])[0]]), [['a', '从西口出去']])
})

Deno.test('text continued after a rewritten passage is reported, not glued on', () => {
  const { content, conflicts } = mergeBlocks([p('a', '甲乙')], [p('a', '甲乙，半句话')], [p('a', '完全不同')])
  equal(plain(content), ['完全不同'])
  equal(conflicts.length, 1)
})

Deno.test('the same change on both sides is made once', () => {
  equal(plain(mergeBlocks([p('a', '旧')], [p('a', '新')], [p('a', '新')]).content), ['新'])
  equal(plain(mergeBlocks([p('a', '甲乙丙')], [p('a', '甲X乙丙')], [p('a', '甲X乙丙丁')]).content), ['甲X乙丙丁'])
})

Deno.test('a moved block keeps what I wrote in it', () => {
  const base = [p('a', '甲'), p('b', '乙')]
  const { content, conflicts } = mergeBlocks(base, [p('a', '甲，半句话'), p('b', '乙')], [p('b', '乙'), p('a', '甲')])
  equal(ids(content), ['b', 'a'])
  equal(plain(content), ['乙', '甲，半句话'])
  equal(conflicts, [])
})

Deno.test('a block moved into a list is found there', () => {
  const base = [p('a', '甲'), ul('l', p('x', '一'))]
  const theirs = [{ ...ul('l', p('x', '一')), content: [{ type: 'list_item', attrs: { block_id: 'l-i0' }, content: [p('x', '一'), p('a', '甲')] }] }]
  const { content, conflicts } = mergeBlocks(base, [p('a', '甲甲'), ul('l', p('x', '一'))], theirs)
  equal(plain(content), ['一甲甲'])
  equal(conflicts, [])
})

Deno.test('a deleted block I changed is reported; one I left alone just goes', () => {
  const base = [p('a', '甲'), p('b', '乙')]
  const gone = mergeBlocks(base, [p('a', '甲改'), p('b', '乙')], [p('b', '乙')])
  equal(plain(gone.content), ['乙'])
  equal(gone.conflicts.map((item) => [item.block_id, item.theirs]), [['a', null]])
  equal(mergeBlocks(base, base, [p('b', '乙')]).conflicts, [])
})

Deno.test('my deletion holds unless they changed the block', () => {
  const base = [p('a', '甲'), p('b', '乙'), p('c', '丙')]
  equal(plain(mergeBlocks(base, [p('a', '甲'), p('c', '丙')], [p('a', '甲2'), p('b', '乙'), p('c', '丙')]).content), ['甲2', '丙'])
  equal(plain(mergeBlocks(base, [p('a', '甲'), p('c', '丙')], [p('a', '甲'), p('b', '乙改'), p('c', '丙')]).content), ['甲', '乙改', '丙'])
})

Deno.test('blocks both added stay with their neighbours', () => {
  const base = [p('a', '甲'), p('b', '乙')]
  const { content } = mergeBlocks(base, [p('a', '甲'), p('m', '我的'), p('b', '乙')], [p('a', '甲'), p('b', '乙'), p('t', '他的')])
  equal(plain(content), ['甲', '我的', '乙', '他的'])
})

Deno.test('my reordering applies when they did not reorder, theirs wins otherwise', () => {
  const base = [p('a', '甲'), p('b', '乙'), p('c', '丙')]
  equal(plain(mergeBlocks(base, [p('c', '丙'), p('a', '甲'), p('b', '乙')], [p('a', '甲'), p('n', '新'), p('b', '乙改'), p('c', '丙')]).content), ['丙', '甲', '新', '乙改'])
  equal(ids(mergeBlocks(base, [p('c', '丙'), p('a', '甲'), p('b', '乙')], [p('b', '乙'), p('a', '甲'), p('c', '丙')]).content), ['b', 'a', 'c'])
})

Deno.test('marks and words merge apart', () => {
  const { content, conflicts } = mergeBlocks([p('a', '重点在这')], [p('a', '重点在这', ['strong'])], [p('a', '重点在这里')])
  equal(content[0].content, [{ type: 'text', marks: [{ type: 'strong' }], text: '重点在这' }, { type: 'text', text: '里' }])
  equal(conflicts, [])
})

Deno.test('a paragraph I made a heading keeps their words', () => {
  const heading: JsonNode = { type: 'heading', attrs: { block_id: 'a', level: 2 }, content: [{ type: 'text', text: '标题' }] }
  const { content } = mergeBlocks([p('a', '标题')], [heading], [p('a', '标题（改）')])
  equal([content[0].type, content[0].attrs, plain(content)], ['heading', { block_id: 'a', level: 2 }, ['标题（改）']])
})

Deno.test('list items merge inside a list both changed', () => {
  const base = [ul('l', p('x', '一'), p('y', '二'))]
  const mine = [{ ...ul('l', p('x', '一一'), p('y', '二')), content: [...(ul('l', p('x', '一一'), p('y', '二')).content as JsonNode[]), { type: 'list_item', attrs: { block_id: 'm' }, content: [p('mz', '三')] }] }]
  const { content, conflicts } = mergeBlocks(base, mine, [ul('l', p('x', '一'), p('y', '二二'))])
  equal(plain(content), ['一一|二二|三'])
  equal(conflicts, [])
})

Deno.test('settled blocks are taken as they are now', () => {
  const base = [p('a', '甲'), p('b', '乙')]
  // the CRDT already merged `a`; only `b` was replaced under my edit
  const { content } = mergeBlocks(base, [p('a', '甲我'), p('b', '乙我'), p('n', '新')], [p('a', '甲他我'), p('n', '新'), p('b', '他乙')], { settled: (id) => id !== 'b' })
  equal(plain(content), ['甲他我', '新', '他乙我'])
})

Deno.test('surrogate pairs are one character', () => {
  const { content } = mergeBlocks([p('a', '😀路线')], [p('a', '😀路线😃')], [p('a', '🎉😀路线')])
  equal(plain(content), ['🎉😀路线😃'])
})
