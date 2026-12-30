/* The Markdown source mode against a document that changes meanwhile (R1), its selection in both forms (R9) and the cost
 * of one more character in a long paste (E6). */

import { EditorState, type Transaction } from 'prosemirror-state'
import type { EditorView } from 'prosemirror-view'
import type { Node as PMNode } from 'prosemirror-model'
import { applyEdit, buildSource, markdownCodec, rebase, sourceText, type MdSource } from '../../src/app/aiworkspace/richtext/markdownSource'
import { buildRichTextSchema } from '../../src/app/aiworkspace/richtext/schema'
import { core, expect, test } from './fixtures'

const schema = buildRichTextSchema(JSON.parse(core().richtext_schema()))
const codec = markdownCodec(core() as never, (id) => id)

const equal = (a: unknown, b: unknown, what?: string) => expect(a, what).toEqual(b)
const doc = (markdown: string): PMNode => schema.nodeFromJSON({ type: 'doc', content: codec.parse(markdown) })
const shown = (view: EditorView): string[] => { const out: string[] = []; view.state.doc.forEach((node) => out.push(node.textContent)); return out }

/** As much of an editor view as the source mode uses. */
function editor(start: PMNode): EditorView {
  const view = { state: EditorState.create({ doc: start }), dispatch: (tr: Transaction) => { view.state = view.state.apply(tr) } }
  return view as unknown as EditorView
}

function edit(view: EditorView, source: MdSource, next: string): { source: MdSource; conflicts: number } {
  const applied = applyEdit(view, source, sourceText(source), next, codec)
  if (!applied) throw new Error('not applied')
  equal(sourceText(applied.source), next, 'the text stays as typed')
  return { source: applied.source, conflicts: applied.conflicts.length }
}
const put = (view: EditorView, at: number, node: PMNode) => view.dispatch(view.state.tr.insert(at, node))
const paragraph = (id: string, text: string) => schema.nodes.paragraph.create({ block_id: id }, schema.text(text))

test('a suffix typed over an older text keeps the prefix a colleague put in', () => {
  const view = editor(doc('甲乙丙'))
  const source = buildSource(view.state.doc, codec)
  view.dispatch(view.state.tr.insertText('BOB-', 1))
  const done = edit(view, source, '甲乙丙123')
  equal([shown(view), done.conflicts], [['BOB-甲乙丙123'], 0])
  equal(sourceText(rebase(view.state.doc, done.source, codec)), 'BOB-甲乙丙123')
})

test('an edit over two paragraphs keeps the one put in between', () => {
  const view = editor(doc('标题\n\n第一段\n\n第二段'))
  let source = buildSource(view.state.doc, codec)
  source = edit(view, source, '标题\n\n第一段改\n\n第二段').source
  const first = view.state.doc.child(0).nodeSize + view.state.doc.child(1).nodeSize
  put(view, first, paragraph('agent', '插入'))
  const done = edit(view, source, '标题\n\n第一段又改\n\n第二段也改')
  equal([shown(view), done.conflicts], [['标题', '第一段又改', '插入', '第二段也改'], 0])
  equal(sourceText(rebase(view.state.doc, done.source, codec)), '标题\n\n第一段又改\n\n插入\n\n第二段也改')
})
