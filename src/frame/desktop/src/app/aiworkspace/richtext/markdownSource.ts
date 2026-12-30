/* Markdown source of a rich text (流式页交互改进 §4): the "notepad" input mode edits plain Markdown text while
 * the document stays the collaborative rich text.
 *
 * The source is cut into segments, one per top-level block (or, after an edit, one per group of blocks the
 * edit produced), with the gaps between them kept verbatim:
 *
 *   text = gap₀ + seg₀ + gap₁ + seg₁ + … + segₙ₋₁ + gapₙ
 *
 * An edit (old text → new text) is reduced to the changed range (common prefix / suffix); only the segments
 * it touches are parsed again. What they stood for when the text was taken (`snap`), what they parse to now and
 * what the document holds meanwhile are merged (merge.ts): a colleague's change of the same block, a block put in
 * between or moved away stays, and where both wrote over the same words the document keeps theirs and the edit
 * is handed back as a conflict. The text the user typed is never rewritten under the caret; changes from
 * elsewhere are worked into the segments whose blocks changed (`rebase`).
 *
 * Conversion uses the core's CommonMark + GFM converter (the same one wish results go through). Object links
 * are written `[label](entity:<id>)`; an embedded Block is `![嵌入 · name](embed:<cell id>)`, a picture
 * `![description](image:<asset id> "caption"){width=60%}`. */

import { Fragment, Node as PMNode, Slice, type Schema } from 'prosemirror-model'
import type { EditorView } from 'prosemirror-view'
import { Selection, TextSelection } from 'prosemirror-state'
import { randomId } from '../api/ids'
import type { AstNode } from '../api/types'
import type { AiwsCore } from '../api/wasm'
import { aiwsT } from '../i18n'
import { newBlockId } from './blockId'
import { mergeBlocks, mergeText, moveOffset, type JsonNode, type MergeConflict } from './merge'
import { patchDoc } from './patch'

export interface MdSeg {
  text: string
  /** Top-level block ids this text stands for (in document order); empty for text that produced no block. */
  ids: string[]
  /** The blocks as they were when the text was taken (JSON), to notice a change from elsewhere. */
  snap: string
}

export interface MdSource { gaps: string[]; segs: MdSeg[] }

export interface MdCodec {
  toMd: (node: PMNode) => string
  parse: (markdown: string) => JsonNode[]
}

/** The addresses of objects of the workspace in Markdown: a link to one, a Block or a picture shown in the text. */
const ADDRESS = /\]\(((?:entity|embed|image):([a-z0-9][a-z0-9_-]{0,63}))[)\s]/g

// CommonMark treats underscores inside words (including identifiers such as chat_route) literally.
const INLINE_SYNTAX = /[\\`*[\]~<]|&(?=(?:#\w+|[a-zA-Z]\w*);)|(?<![\p{L}\p{N}])_|_(?![\p{L}\p{N}])/gu
const whitespaceEntity = (char: string) => `&#x${char.charCodeAt(0).toString(16)};`

/** The core's readable Markdown export writes text literally. The editable source must also parse
 * back to the same text, including a list marker or significant indentation after a hard break. */
function prepareSource(node: AstNode) {
  if (node.type === 'code_block' || !node.content) return
  let lineStart = true
  for (const [i, child] of node.content.entries()) {
    const lineEnd = i + 1 === node.content.length || node.content[i + 1].type === 'hard_break'
    if (child.type === 'text' && child.text && !child.marks?.some((mark) => mark.type === 'code')) {
      let text = child.text.replace(INLINE_SYNTAX, '\\$&')
      if (lineStart) {
        text = text.replace(/^([#>+=-])/, '\\$1').replace(/^(\d{1,9})([.)])(?=\s|$)/, '$1\\$2')
      }
      if (lineStart || child.marks?.length) text = text.replace(/^\s/u, whitespaceEntity)
      if (lineEnd || child.marks?.length) text = text.replace(/\s$/u, whitespaceEntity)
      child.text = text.replace(/[\r\n]/g, whitespaceEntity)
    } else if (child.type === 'hard_break' && node.type !== 'table_cell') {
      // A backslash also works on a completely empty line. At the end of a paragraph an empty
      // link emits no text but keeps CommonMark from discarding the terminal line break.
      node.content[i] = { type: 'text', text: i + 1 === node.content.length ? '\\\n[]()' : '\\\n' }
    } else prepareSource(child)
    lineStart = child.type === 'hard_break'
  }
}

/** `known` says whether an address (`entity:…`, `embed:…`, `image:…`) typed in the source
 * means something here. One that does not stays the words it is: it would make the backend refuse the whole edit. */
export function markdownCodec(core: AiwsCore, nameOf: (entityId: string) => string, known: (address: string) => boolean = () => true): MdCodec {
  return {
    toMd: (node) => {
      if (node.type.name === 'object_embed') {
        const id = String((node.attrs.ref as { entity_id?: string } | null)?.entity_id ?? '')
        return `![${aiwsT('aiworkspace.richtext.markdown.embed', { name: nameOf(id).replace(/[[\]]/g, '') })}](embed:${id})`
      }
      const block = node.toJSON() as AstNode
      prepareSource(block)
      return core.richtext_to_markdown(JSON.stringify({ type: 'doc', content: [block] })).replace(/\s+$/, '')
    },
    parse: (markdown) => {
      if (!markdown.trim()) return []
      const links: Record<string, { entity_id: string }> = {}
      for (const [, address, id] of markdown.matchAll(ADDRESS)) if (known(address)) links[address] = { entity_id: id }
      return (JSON.parse(core.markdown_to_richtext(markdown, `m${randomId().slice(0, 8)}`, JSON.stringify(links))) as JsonNode).content ?? []
    },
  }
}

const snapOf = (nodes: PMNode[]) => JSON.stringify(nodes.map((node) => node.toJSON()))
const idOf = (node: PMNode): string | null => (typeof node.attrs.block_id === 'string' ? node.attrs.block_id : null)

export function sourceText(source: MdSource): string {
  let out = source.gaps[0] ?? ''
  source.segs.forEach((seg, i) => { out += seg.text + (source.gaps[i + 1] ?? '') })
  return out
}

/** One segment per top-level block, separated by a blank line. */
export function buildSource(doc: PMNode, codec: MdCodec): MdSource {
  const segs: MdSeg[] = []
  doc.forEach((node) => {
    const id = idOf(node)
    segs.push({ text: codec.toMd(node), ids: id ? [id] : [], snap: snapOf([node]) })
  })
  const gaps = segs.length === 0 ? [''] : ['', ...segs.slice(1).map(() => '\n\n'), '']
  return { gaps, segs }
}

/** Top-level blocks by id, with position and index. */
function topLevel(doc: PMNode): Map<string, { node: PMNode; pos: number; index: number }> {
  const out = new Map<string, { node: PMNode; pos: number; index: number }>()
  doc.forEach((node, pos, index) => { const id = idOf(node); if (id && !out.has(id)) out.set(id, { node, pos, index }) })
  return out
}

const bare = (value: unknown): string => JSON.stringify(value, (k, v: unknown) => (k === 'block_id' ? undefined : v))
const TEXT_BLOCKS = new Set(['paragraph', 'heading', 'code_block'])

/** New blocks keep the ids of the blocks they replace where they correspond: same content first, then — between those —
 * in order, a text also when it became another kind of text. So a paragraph that was only retyped, or made a heading,
 * keeps its annotations. Applied to children of kept containers. */
function keepIds(next: JsonNode[], old: JsonNode[]) {
  const carries = (node: JsonNode) => Boolean(node.attrs && 'block_id' in node.attrs)
  const places = new Map<string, number[]>()
  old.forEach((node, j) => { const text = bare(node); const list = places.get(text); if (list) list.push(j); else places.set(text, [j]) })
  const pairs = new Map<number, number>()
  const used = new Set<number>()
  let last = -1
  next.forEach((node, i) => {
    if (!carries(node)) return
    const list = places.get(bare(node))
    const at = list?.findIndex((j) => j > last) ?? -1
    if (!list || at < 0) return
    const [j] = list.splice(at, 1)
    pairs.set(i, j)
    used.add(j)
    last = j
  })
  // content that moved within the text
  next.forEach((node, i) => {
    if (pairs.has(i) || !carries(node)) return
    const j = places.get(bare(node))?.find((at) => !used.has(at))
    if (j !== undefined) { pairs.set(i, j); used.add(j) }
  })
  let cursor = 0
  next.forEach((node, i) => {
    const pair = pairs.get(i)
    if (pair !== undefined) { cursor = Math.max(cursor, pair + 1); return }
    if (!carries(node)) return
    let found = -1
    for (let j = cursor; j < old.length && !used.has(j); j++) {
      if (old[j].type === node.type) { found = j; break }
      if (found < 0 && TEXT_BLOCKS.has(old[j].type) && TEXT_BLOCKS.has(node.type)) found = j
    }
    if (found >= 0) { pairs.set(i, found); used.add(found); cursor = found + 1 }
  })
  for (const [i, j] of pairs) {
    const id = old[j].attrs?.block_id
    if (typeof id === 'string') next[i].attrs = { ...next[i].attrs, block_id: id }
    if (next[i].content && old[j].content) keepIds(next[i].content, old[j].content)
  }
}

/** Cut a text that stands by itself into pieces that parse alone to what they parse to together, so a later edit in a
 * long paste concerns one paragraph of it. Null when it does not come apart (a list, link definitions, one block). */
function pieces(text: string, whole: JsonNode[], codec: MdCodec): { texts: string[]; gaps: string[]; nodes: JsonNode[][] } | null {
  if (whole.length < 2) return null
  const texts: string[] = []
  const gaps: string[] = ['']
  let fence = ''
  let from = 0
  let at = 0
  const lines = text.split('\n')
  for (let i = 0; i < lines.length; i++) {
    const line = lines[i]
    const mark = /^ {0,3}(```+|~~~+)/.exec(line)?.[1][0]
    if (mark && !fence) fence = mark
    else if (mark && mark === fence) fence = ''
    if (!fence && !line.trim() && at > from) {
      let end = at + line.length + 1
      let next = i + 1
      while (next < lines.length && !lines[next].trim()) { end += lines[next].length + 1; next++ }
      // an indented line, or an item after a blank line, may belong to the block above
      if (next < lines.length && !/^(\s|[-*+]\s|\d+[.)]\s)/.test(lines[next])) {
        texts.push(text.slice(from, at - 1))
        gaps.push(text.slice(at - 1, end))
        from = end
      }
      at = end
      i = next - 1
      continue
    }
    at += line.length + 1
  }
  if (from >= text.length || texts.length === 0) return null
  texts.push(text.slice(from))
  gaps.push('')
  const nodes = texts.map((piece) => codec.parse(piece))
  return bare(nodes.flat()) === bare(whole) ? { texts, gaps, nodes } : null
}

function commonPrefix(a: string, b: string): number {
  const max = Math.min(a.length, b.length)
  let i = 0
  while (i < max && a.charCodeAt(i) === b.charCodeAt(i)) i++
  return i
}

function commonSuffix(a: string, b: string, limit: number): number {
  let i = 0
  while (i < limit && a.charCodeAt(a.length - 1 - i) === b.charCodeAt(b.length - 1 - i)) i++
  return i
}

/** The changed range of an edit: `[from, oldTo)` of the old text became `[from, newTo)` of the new one. */
export function changedRange(before: string, after: string): { from: number; oldTo: number; newTo: number } {
  const from = commonPrefix(before, after)
  const tail = commonSuffix(before, after, Math.min(before.length, after.length) - from)
  return { from, oldTo: before.length - tail, newTo: after.length - tail }
}

const snapNodes = (seg: MdSeg): JsonNode[] => (seg.snap ? JSON.parse(seg.snap) as JsonNode[] : [])

/** Apply `base → next` to the editor. Markdown edits keep the spelling the user typed. Saving as plain
 * text regenerates editable Markdown for the affected blocks. A failed conversion leaves the document intact. */
export function applyEdit(view: EditorView, source: MdSource, base: string, next: string, codec: MdCodec, parseMode: 'markdown' | 'plain' = 'markdown'): { source: MdSource; conflicts: MergeConflict[] } | null {
  if (base === next) return { source, conflicts: [] }
  const schema: Schema = view.state.schema
  const { from: p, oldTo } = changedRange(base, next)
  const delta = next.length - base.length
  const starts: number[] = []
  const ends: number[] = []
  let at = 0
  source.segs.forEach((seg, i) => {
    at += source.gaps[i].length
    starts.push(at)
    at += seg.text.length
    ends.push(at)
  })
  let touched = source.segs.map((_, i) => i).filter((i) => starts[i] <= oldTo && ends[i] >= p)
  if (touched.length === 0 && source.segs.length > 0) {
    let before = -1
    source.segs.forEach((_, i) => { if (ends[i] < p) before = i })
    touched = [Math.max(0, before)]
  }
  const first = touched[0] ?? 0
  const last = touched[touched.length - 1] ?? -1
  const hasSegs = source.segs.length > 0
  const regionStart = hasSegs ? Math.min(starts[first], p) : 0
  const regionEndOld = hasSegs ? Math.max(ends[last], oldTo) : base.length
  const regionText = next.slice(regionStart, regionEndOld + delta)

  let parsed: JsonNode[]
  let parts: { texts: string[]; gaps: string[]; nodes: JsonNode[][] }
  if (parseMode === 'plain') {
    const content: JsonNode[] = []
    for (const [index, line] of regionText.split('\n').entries()) {
      if (index) content.push({ type: 'hard_break' })
      if (line) content.push({ type: 'text', text: line })
    }
    parsed = [{ type: 'paragraph', attrs: { block_id: newBlockId() }, content }]
    parts = { texts: [regionText], gaps: ['', ''], nodes: [parsed] }
  } else {
    try {
      parsed = codec.parse(regionText)
      const apart = pieces(regionText, parsed, codec)
      parts = apart ?? { texts: [regionText], gaps: ['', ''], nodes: [parsed] }
      if (apart) parsed = apart.nodes.flat()
    } catch { return null }
  }
  // what the touched text stood for when it was taken: my edit is the difference to that, not to the document as it is now
  const was = touched.flatMap((i) => (source.segs[i] ? snapNodes(source.segs[i]) : []))
  keepIds(parsed, was)
  try { for (const json of parsed) PMNode.fromJSON(schema, json).check() } catch { return null }

  const doc = view.state.doc
  const blocks = topLevel(doc)
  const oldIds = touched.flatMap((i) => source.segs[i]?.ids ?? [])
  const present = oldIds.map((id) => blocks.get(id))
  const intact = present.length > 0 && present.every((b, i) => b !== undefined && (i === 0 || b.index === (present[i - 1] as { index: number }).index + 1))
    && snapOf(present.map((b) => (b as { node: PMNode }).node)) === JSON.stringify(was)
  let conflicts: MergeConflict[] = []
  const blank = () => schema.nodes.paragraph.create({ block_id: newBlockId() })
  let target: PMNode
  try {
    if (intact) {
      const nodes = parsed.map((node) => PMNode.fromJSON(schema, node))
      const [head, tail] = [present[0], present[present.length - 1]] as { node: PMNode; pos: number }[]
      const to = tail.pos + tail.node.nodeSize
      if (nodes.length === 0 && head.pos === 0 && to === doc.content.size) nodes.push(blank())
      target = doc.copy(doc.content.cut(0, head.pos).append(Fragment.fromArray(nodes)).append(doc.content.cut(to)))
    } else {
      // someone changed, moved or removed a touched block, or put one in between: three versions of the whole text
      const others = source.segs.map((seg, i) => (touched.includes(i) ? null : snapNodes(seg)))
      const all = (mine: JsonNode[]) => (hasSegs ? others.flatMap((nodes, i) => nodes ?? (i === first ? mine : [])) : mine)
      const merged = mergeBlocks(all(was), all(parsed), (doc.toJSON() as JsonNode).content ?? [])
      conflicts = merged.conflicts
      target = merged.content.length > 0 ? PMNode.fromJSON(schema, { type: 'doc', content: merged.content }) : doc.copy(Fragment.from(blank()))
      target.check()
    }
  } catch { return null }
  const tr = patchDoc(view.state.tr, target)
  if (tr.docChanged) view.dispatch(tr)
  if (view.state.doc === doc && !doc.eq(target)) return null // the document refused it (its limits)

  const segs = parts.nodes.map((nodes, i): MdSeg => {
    const kept = nodes.map((node) => PMNode.fromJSON(schema, node))
    const text = parseMode === 'plain' ? kept.map(codec.toMd).join('\n\n') : parts.texts[i]
    return { text, ids: kept.map(idOf).filter((id): id is string => Boolean(id)), snap: snapOf(kept) }
  })
  if (!hasSegs) return { source: { gaps: parts.gaps, segs }, conflicts }
  const gapStart = starts[first] - source.gaps[first].length
  const gapBefore = regionStart < starts[first] ? base.slice(gapStart, regionStart) : source.gaps[first]
  const gapEnd = ends[last] + source.gaps[last + 1].length
  const gapAfter = regionEndOld > ends[last] ? base.slice(regionEndOld, gapEnd) : source.gaps[last + 1]
  return {
    source: {
      gaps: [...source.gaps.slice(0, first), gapBefore, ...parts.gaps.slice(1, -1), gapAfter, ...source.gaps.slice(last + 2)],
      segs: [...source.segs.slice(0, first), ...segs, ...source.segs.slice(last + 1)],
    },
    conflicts,
  }
}

/** Bring the source up to date with the document after changes made elsewhere: segments whose blocks did not
 * change keep their text exactly; a change is worked into the text as it is spelled; blocks the source does not know
 * are added after their predecessor. A reordering from elsewhere regenerates everything. */
export function rebase(doc: PMNode, source: MdSource, codec: MdCodec): MdSource {
  const schema = doc.type.schema
  const blocks = topLevel(doc)
  const owner = new Map<string, number>()
  source.segs.forEach((seg, i) => seg.ids.forEach((id) => owner.set(id, i)))
  // the known blocks must still come in the order of their segments
  let lastSeg = -1
  let ordered = true
  doc.forEach((node) => {
    const i = owner.get(idOf(node) ?? '')
    if (i === undefined) return
    if (i < lastSeg) ordered = false
    lastSeg = i
  })
  if (!ordered) return buildSource(doc, codec)
  const segs = source.segs.map((seg): MdSeg => {
    const nodes = seg.ids.map((id) => blocks.get(id)).filter((b): b is { node: PMNode; pos: number; index: number } => Boolean(b)).sort((a, b) => a.index - b.index).map((b) => b.node)
    if (nodes.length === seg.ids.length && snapOf(nodes) === seg.snap) return seg
    if (nodes.length === 0) return { text: '', ids: [], snap: '' }
    const text = nodes.map(codec.toMd).join('\n\n')
    const was = snapNodes(seg).map((node) => codec.toMd(PMNode.fromJSON(schema, node))).join('\n\n')
    return { text: mergeText(was, seg.text, text) ?? text, ids: nodes.map((node) => idOf(node) as string), snap: snapOf(nodes) }
  })
  const gaps = [...source.gaps]
  // unknown blocks (added elsewhere): a new segment after the segment of the block before them
  const inserts: { after: number; node: PMNode }[] = []
  let previous = -1
  doc.forEach((node) => {
    const id = idOf(node)
    const i = id ? owner.get(id) : undefined
    if (i !== undefined) { previous = i; return }
    inserts.push({ after: previous, node })
  })
  // from the last to the first, so earlier indices stay valid; same anchor → keep document order
  for (let k = inserts.length - 1; k >= 0; k--) {
    const { after, node } = inserts[k]
    const id = idOf(node)
    const seg: MdSeg = { text: codec.toMd(node), ids: id ? [id] : [], snap: snapOf([node]) }
    segs.splice(after + 1, 0, seg)
    gaps.splice(after + 1 === 0 ? 1 : after + 1, 0, '\n\n')
  }
  if (segs.length > 0 && gaps.length !== segs.length + 1) return buildSource(doc, codec)
  return { gaps, segs }
}

// ---- the selection in both forms

const MARK = '\ue000'

/** Editor position → source offset: the block is written once more with a mark at the caret. */
export function offsetAt(doc: PMNode, source: MdSource, pos: number, codec: MdCodec): number {
  const $pos = doc.resolve(pos)
  const top = $pos.depth > 0 ? $pos.node(1) : $pos.nodeAfter ?? $pos.nodeBefore
  const id = top ? idOf(top) : null
  let at = 0
  for (const [i, seg] of source.segs.entries()) {
    at += source.gaps[i].length
    const index = id ? seg.ids.indexOf(id) : -1
    if (index < 0) { at += seg.text.length; continue }
    const nodes = seg.ids.map((known) => topLevel(doc).get(known)?.node).filter((node): node is PMNode => Boolean(node))
    const plain = nodes.map(codec.toMd)
    let marked: string | null = null
    if ($pos.parent.isTextblock && top) {
      const inside = pos - $pos.start(1)
      const text = doc.type.schema.text(MARK, $pos.marks().filter((mark) => mark.type.name === 'code' || (mark.isInSet($pos.nodeBefore?.marks ?? []) && mark.isInSet($pos.nodeAfter?.marks ?? []))))
      try { marked = codec.toMd(top.replace(inside, inside, new Slice(Fragment.from(text), 0, 0))) } catch { marked = null }
    }
    const before = plain.slice(0, index).map((text) => `${text}\n\n`).join('')
    const caret = marked?.indexOf(MARK) ?? -1
    const offset = before.length + (caret >= 0 ? caret : pos <= $pos.before(1) + 1 && $pos.depth > 0 ? 0 : plain[index]?.length ?? 0)
    return at + moveOffset(plain.join('\n\n'), seg.text, offset)
  }
  return at
}

/** Source offset → editor position: the segment is parsed once more with a mark at the caret; null outside of any block. */
export function positionAt(doc: PMNode, source: MdSource, offset: number, codec: MdCodec): number | null {
  let at = 0
  let index = source.segs.length - 1
  let inside = source.segs[index]?.text.length ?? 0
  for (const [i, seg] of source.segs.entries()) {
    at += source.gaps[i].length
    if (offset <= at + seg.text.length || i === source.segs.length - 1) { index = i; inside = Math.max(0, Math.min(offset - at, seg.text.length)); break }
    // in the blank between two blocks: the end of the one above
    if (offset < at + seg.text.length + source.gaps[i + 1].length) { index = i; inside = seg.text.length; break }
    at += seg.text.length
  }
  const seg = source.segs[index]
  if (!seg || seg.ids.length === 0) return null
  const blocks = topLevel(doc)
  let whole: string
  try { whole = bare(codec.parse(seg.text)) } catch { return null }
  const lineStart = seg.text.lastIndexOf('\n', inside - 1) + 1
  const marker = /^\s*(?:(?:[-*+]|\d+[.)]|#{1,6}|>)\s+)+/.exec(seg.text.slice(lineStart))?.[0].length ?? 0
  const wanted = Math.max(inside, lineStart + marker)
  // between the characters of a mark (`*|*`) a letter would change what the text means: the nearest place where it does not
  for (const shift of [0, 1, -1, 2, -2, 3, -3]) {
    const place = wanted + shift
    if (place < lineStart || place > seg.text.length) continue
    let marked: JsonNode[]
    try { marked = codec.parse(`${seg.text.slice(0, place)}${MARK}${seg.text.slice(place)}`) } catch { continue }
    if (bare(marked).replace(MARK, '').replace(/,\{"type":"text","text":""\}|\{"type":"text","text":""\},?/, '') !== whole) continue
    for (const [i, json] of marked.entries()) {
      const found = markIn(json)
      const block = blocks.get(seg.ids[i])
      if (found === null || !block) continue
      return Math.min(block.pos + found, block.pos + block.node.nodeSize - 1)
    }
  }
  const end = blocks.get(seg.ids[seg.ids.length - 1])
  return end ? Selection.near(doc.resolve(end.pos + end.node.nodeSize), -1).head : null
}

/** Position of the mark counted from before `node`, or null. */
function markIn(node: JsonNode): number | null {
  if (typeof node.text === 'string') { const at = node.text.indexOf(MARK); return at < 0 ? null : at }
  let size = 1
  for (const child of node.content ?? []) {
    const found = markIn(child)
    if (found !== null) return size + found
    size += sizeOf(child)
  }
  return null
}

const sizeOf = (node: JsonNode): number => (typeof node.text === 'string' ? node.text.length : node.content === undefined && !TEXT_BLOCKS.has(node.type) && node.type !== 'table_cell' ? 1 : 2 + (node.content ?? []).reduce((sum, child) => sum + sizeOf(child), 0))

export function selectionFrom(doc: PMNode, source: MdSource, range: { start: number; end: number; backward: boolean }, codec: MdCodec): Selection {
  const start = positionAt(doc, source, range.start, codec)
  const end = range.end === range.start ? start : positionAt(doc, source, range.end, codec)
  if (start === null || end === null) return Selection.near(doc.resolve(Math.min(start ?? end ?? doc.content.size, doc.content.size)), -1)
  const [anchor, head] = range.backward ? [end, start] : [start, end]
  return TextSelection.between(doc.resolve(anchor), doc.resolve(head))
}
