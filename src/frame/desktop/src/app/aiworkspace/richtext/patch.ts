/* Take an editor document to another one with small steps: blocks are paired by id, and of a changed text only the
 * characters between the first and the last difference are replaced. Selections, decorations and everything else that
 * maps through a transaction then stays where it was, whoever made the change. */

import { Fragment, Slice, type Node as PMNode } from 'prosemirror-model'
import type { Transaction } from 'prosemirror-state'
import { ReplaceStep } from 'prosemirror-transform'

const idOf = (node: PMNode): string | null => (typeof node.attrs.block_id === 'string' ? node.attrs.block_id : null)
const children = (node: PMNode): PMNode[] => { const out: PMNode[] = []; node.forEach((child) => out.push(child)); return out }

function patchNode(tr: Transaction, old: PMNode, next: PMNode, start: number) {
  if (old.isTextblock || next.isTextblock || old.isAtom) {
    const from = old.content.findDiffStart(next.content)
    if (from === null) return
    const end = old.content.findDiffEnd(next.content as Fragment)
    if (!end) return
    const overlap = Math.max(0, from - Math.min(end.a, end.b))
    tr.step(new ReplaceStep(start + from, start + end.a + overlap, next.slice(from, end.b + overlap)))
    return
  }
  const before = children(old)
  const after = children(next)
  let head = 0
  while (head < before.length && head < after.length && before[head] === after[head]) head++
  let tail = 0
  while (tail < before.length - head && tail < after.length - head && before[before.length - 1 - tail] === after[after.length - 1 - tail]) tail++
  // pairs in both orders: a block that stayed is patched in place, one that moved is taken out and put in
  const pairs: [number, number][] = []
  const at = new Map<string, number>()
  for (let i = head; i < before.length - tail; i++) { const id = idOf(before[i]); if (id) at.set(id, i) }
  let last = head - 1
  const sameCount = before.length === after.length
  for (let j = head; j < after.length - tail; j++) {
    const id = idOf(after[j])
    const i = id ? at.get(id) : sameCount ? j : undefined
    if (i === undefined || i <= last || before[i].type !== after[j].type) continue
    pairs.push([i, j])
    last = i
  }
  const starts: number[] = []
  let pos = start
  for (const child of before) { starts.push(pos); pos += child.nodeSize }
  starts.push(pos)
  let i = before.length - tail
  let j = after.length - tail
  for (let k = pairs.length; k >= 0; k--) {
    const [pi, pj] = k > 0 ? pairs[k - 1] : [head - 1, head - 1]
    if (i > pi + 1 || j > pj + 1) tr.step(new ReplaceStep(starts[pi + 1], starts[i], new Slice(Fragment.from(after.slice(pj + 1, j)), 0, 0)))
    if (k === 0) break
    const [a, b] = [before[pi], after[pj]]
    if (a !== b) {
      patchNode(tr, a, b, starts[pi] + 1)
      if (!a.hasMarkup(b.type, b.attrs, b.marks)) tr.setNodeMarkup(starts[pi], b.type, b.attrs, b.marks)
    }
    i = pi
    j = pj
  }
}

/** Steps of `tr` that make its document `next`. */
export function patchDoc(tr: Transaction, next: PMNode): Transaction {
  const doc = tr.doc
  if (doc.eq(next)) return tr
  try {
    patchNode(tr, doc, next, 0)
    if (tr.doc.eq(next)) return tr
  } catch { /* replaced as a whole below */ }
  return tr.step(new ReplaceStep(0, tr.doc.content.size, new Slice(next.content, 0, 0)))
}
