/* Three-way merge of rich text documents (editor JSON), by block id.
 *
 *   base    what my edit started from
 *   mine    base + my edit
 *   theirs  what the document is now
 *
 * Used where the CRDT cannot merge by itself: text typed as Markdown source against a base that moved on, and edits
 * whose block was replaced in the CRDT meanwhile (moved, rewritten or deleted by somebody else). Blocks nobody but one
 * side touched are taken from that side; a text both changed is merged by characters, and so are its marks. Where both
 * wrote over the same characters, or one side removed what the other changed, `theirs` stays and the block is reported:
 * the caller keeps `mine` for the user. */

export type JsonMark = { type: string; attrs?: Record<string, unknown> }
export type JsonNode = { type: string; attrs?: Record<string, unknown>; content?: JsonNode[]; text?: string; marks?: JsonMark[]; [key: string]: unknown }

export interface MergeConflict {
  block_id: string
  base: JsonNode | null
  mine: JsonNode
  /** What the document holds instead; null when the block is gone. */
  theirs: JsonNode | null
}

export interface MergeResult { content: JsonNode[]; conflicts: MergeConflict[] }

export interface MergeOptions {
  /** Blocks (null: the document) whose list of children already holds what I changed in it. */
  settled?: (blockId: string | null) => boolean
}

const key = (value: unknown) => JSON.stringify(value ?? null)
const same = (a: unknown, b: unknown) => a === b || key(a) === key(b)
const idOf = (node: JsonNode): string | null => (typeof node.attrs?.block_id === 'string' ? node.attrs.block_id : null)
const isInline = (node: JsonNode | undefined) => node === undefined || node.type === 'text' || !('block_id' in (node.attrs ?? {})) && node.content === undefined
/** A block holding text (or nothing yet), as opposed to one holding blocks. */
const holdsText = (node: JsonNode) => (node.content ?? []).every(isInline)

function index(nodes: JsonNode[], out = new Map<string, JsonNode>()): Map<string, JsonNode> {
  for (const node of nodes) {
    const id = idOf(node)
    if (id && !out.has(id)) out.set(id, node)
    if (node.content && !holdsText(node)) index(node.content, out)
  }
  return out
}

// ---- inline content

/** One character, or one inline atom. */
interface Unit { value: string; atom?: JsonNode; marks: JsonMark[] }

function units(node: JsonNode): Unit[] {
  const out: Unit[] = []
  for (const child of node.content ?? []) {
    const marks = child.marks ?? []
    if (typeof child.text === 'string') for (const char of child.text) out.push({ value: char, marks })
    else out.push({ value: ` ${key({ type: child.type, attrs: child.attrs })}`, atom: child, marks })
  }
  return out
}

function inline(list: Unit[]): JsonNode[] {
  const out: JsonNode[] = []
  let last = ''
  for (const unit of list) {
    if (unit.atom) {
      const atom: JsonNode = { ...unit.atom }
      if (unit.marks.length > 0) atom.marks = unit.marks
      else delete atom.marks
      out.push(atom)
      last = ''
      continue
    }
    const marks = key(unit.marks)
    const previous = out.at(-1)
    if (previous && last === marks) previous.text = `${previous.text}${unit.value}`
    else out.push({ type: 'text', ...(unit.marks.length > 0 ? { marks: unit.marks } : {}), text: unit.value })
    last = marks
  }
  return out
}

/** `[from, to)` of the old sequence became `ins`; `at`: where `ins` starts in the new one. */
interface Hunk { from: number; to: number; at: number; end: number }

const MAX_EDITS = 600

/** Myers' shortest edit script, with a cap: past it the changed middle counts as rewritten. */
function diff(a: readonly string[], b: readonly string[]): Hunk[] {
  let head = 0
  while (head < a.length && head < b.length && a[head] === b[head]) head++
  let tail = 0
  while (tail < a.length - head && tail < b.length - head && a[a.length - 1 - tail] === b[b.length - 1 - tail]) tail++
  const n = a.length - head - tail
  const m = b.length - head - tail
  if (n === 0 && m === 0) return []
  const whole = [{ from: head, to: head + n, at: head, end: head + m }]
  if (n === 0 || m === 0) return whole
  const max = Math.min(n + m, MAX_EDITS)
  const trace: Int32Array[] = []
  const v = new Int32Array(2 * max + 3).fill(0)
  const offset = max + 1
  let edits = -1
  outer: for (let d = 0; d <= max; d++) {
    trace.push(v.slice())
    for (let k = -d; k <= d; k += 2) {
      let x = k === -d || (k !== d && v[offset + k - 1] < v[offset + k + 1]) ? v[offset + k + 1] : v[offset + k - 1] + 1
      let y = x - k
      while (x < n && y < m && a[head + x] === b[head + y]) { x++; y++ }
      v[offset + k] = x
      if (x >= n && y >= m) { edits = d; break outer }
    }
  }
  if (edits < 0) return whole
  // walk back: matched pairs
  const matched: [number, number][] = []
  let x = n
  let y = m
  for (let d = edits; d > 0; d--) {
    const row = trace[d]
    const k = x - y
    const from = k === -d || (k !== d && row[offset + k - 1] < row[offset + k + 1]) ? k + 1 : k - 1
    const px = row[offset + from]
    const py = px - from
    while (x > px && y > py) { x--; y--; matched.push([x, y]) }
    x = px
    y = py
  }
  while (x > 0 && y > 0) { x--; y--; matched.push([x, y]) }
  matched.reverse()
  const hunks: Hunk[] = []
  let i = 0
  let j = 0
  for (const [mx, my] of [...matched, [n, m] as [number, number]]) {
    if (mx > i || my > j) hunks.push({ from: head + i, to: head + mx, at: head + j, end: head + my })
    i = mx + 1
    j = my + 1
  }
  return hunks
}

/** Hunks a few equal characters apart are one rewrite: single characters that happen to match are not what was kept. */
function coalesce(hunks: Hunk[]): Hunk[] {
  const size = (hunk: Hunk) => Math.max(hunk.to - hunk.from, hunk.end - hunk.at)
  let list = hunks
  for (;;) {
    const at = list.findIndex((hunk, i) => i > 0 && hunk.from - list[i - 1].to <= Math.min(size(list[i - 1]), size(hunk)))
    if (at < 0) return list
    const merged = { from: list[at - 1].from, to: list[at].to, at: list[at - 1].at, end: list[at].end }
    list = [...list.slice(0, at - 1), merged, ...list.slice(at + 1)]
  }
}

const rewrites = (hunk: Hunk) => hunk.to > hunk.from && hunk.end > hunk.at

/** Do two changes of the same text collide? Text put at the edge of a passage the other side rewrote does, too:
 * what it followed is not there any more. */
function collide(a: Hunk, b: Hunk): boolean {
  if (a.from === a.to && b.from === b.to) return false
  const touch = a.to === b.from || b.to === a.from
  if (touch) return (a.from === a.to && rewrites(b)) || (b.from === b.to && rewrites(a))
  if (a.to <= b.from || b.to <= a.from) return false
  return !(a.at === a.end && b.at === b.end) // both only removed: the union is what both wanted
}

function mergeMarks(base: JsonMark[], mine: JsonMark[], theirs: JsonMark[]): JsonMark[] {
  if (same(base, mine)) return theirs
  if (same(base, theirs)) return mine
  const has = (list: JsonMark[], mark: JsonMark) => list.some((item) => same(item, mark))
  const kept = theirs.filter((mark) => has(mine, mark) || !has(base, mark))
  return [...kept, ...mine.filter((mark) => !has(base, mark) && !kept.some((item) => item.type === mark.type))]
}

/** The text of a block both sides changed, or null when they wrote over each other. */
function mergeInline(base: JsonNode, mine: JsonNode, theirs: JsonNode): JsonNode[] | null {
  const b = units(base)
  const m = units(mine)
  const t = units(theirs)
  const values = (list: Unit[]) => list.map((unit) => unit.value)
  const mineHunks = coalesce(diff(values(b), values(m)))
  const theirHunks = coalesce(diff(values(b), values(t)))
  const equal = (x: Hunk, y: Hunk) => x.from === y.from && x.to === y.to && same(values(m.slice(x.at, x.end)), values(t.slice(y.at, y.end)))
  const doubled = new Set<Hunk>()
  for (const x of mineHunks) {
    for (const y of theirHunks) {
      if (equal(x, y)) { doubled.add(x); continue }
      if (collide(x, y)) return null
    }
  }
  const mineMarks = b.map((unit) => unit.marks)
  const theirMarks = b.map((unit) => unit.marks)
  const align = (hunks: Hunk[], side: Unit[], marks: JsonMark[][]) => {
    let i = 0
    let j = 0
    for (const hunk of [...hunks, { from: b.length, to: b.length, at: side.length, end: side.length }]) {
      while (i < hunk.from) { marks[i] = side[j].marks; i++; j++ }
      i = hunk.to
      j = hunk.end
    }
  }
  align(mineHunks, m, mineMarks)
  align(theirHunks, t, theirMarks)
  const removed = new Uint8Array(b.length)
  const added = new Map<number, Unit[]>()
  const put = (at: number, list: Unit[]) => { if (list.length > 0) added.set(at, [...(added.get(at) ?? []), ...list]) }
  for (const hunk of theirHunks) { removed.fill(1, hunk.from, hunk.to); put(hunk.from, t.slice(hunk.at, hunk.end)) }
  for (const hunk of mineHunks) { removed.fill(1, hunk.from, hunk.to); if (!doubled.has(hunk)) put(hunk.from, m.slice(hunk.at, hunk.end)) }
  const out: Unit[] = []
  for (let i = 0; i <= b.length; i++) {
    out.push(...(added.get(i) ?? []))
    if (i < b.length && !removed[i]) out.push({ ...b[i], marks: mergeMarks(b[i].marks, mineMarks[i], theirMarks[i]) })
  }
  return inline(out)
}

/** Three-way merge of plain text; null when both sides wrote over the same characters. */
export function mergeText(base: string, mine: string, theirs: string): string | null {
  if (mine === base) return theirs
  if (theirs === base) return mine
  const node = (text: string): JsonNode => ({ type: 'text', content: text ? [{ type: 'text', text }] : [] })
  const merged = mergeInline(node(base), node(mine), node(theirs))
  return merged && merged.map((part) => part.text ?? '').join('')
}

/** Where an offset of one text is in another version of it. */
export function moveOffset(from: string, to: string, offset: number): number {
  const a = Array.from(from)
  const b = Array.from(to)
  const at = Array.from(from.slice(0, offset)).length
  let shift = 0
  for (const hunk of diff(a, b)) {
    if (hunk.to <= at && !(hunk.from === hunk.to && hunk.from === at)) shift = hunk.end - hunk.to
    else if (hunk.from < at) return b.slice(0, Math.min(hunk.end, hunk.at + at - hunk.from)).join('').length
  }
  return b.slice(0, at + shift).join('').length
}

// ---- blocks

export function mergeBlocks(base: JsonNode[], mine: JsonNode[], theirs: JsonNode[], options: MergeOptions = {}): MergeResult {
  const settled = options.settled ?? (() => false)
  const b = index(base)
  const m = index(mine)
  const t = index(theirs)
  const conflicts: MergeConflict[] = []
  const placed = new Set<string>()
  const changed = (id: string) => m.has(id) && !same(b.get(id), m.get(id))
  const report = (id: string) => { if (!conflicts.some((item) => item.block_id === id)) conflicts.push({ block_id: id, base: b.get(id) ?? null, mine: m.get(id) as JsonNode, theirs: t.get(id) ?? null }) }

  const mergeNode = (id: string): JsonNode => {
    const before = b.get(id)
    const my = m.get(id)
    const their = t.get(id)
    if (!their) return my as JsonNode
    if (!my || !before || (same(my, before) && !hasOwn(before) && !hasOwn(their))) return their
    if (same(their, my)) return their
    const type = my.type !== before.type && their.type === before.type ? my.type : their.type
    const attrs: Record<string, unknown> = {}
    const from = type === my.type && type !== their.type ? my.attrs ?? {} : { ...my.attrs, ...their.attrs }
    for (const name of Object.keys(from)) {
      const mineValue = my.attrs?.[name]
      const theirValue = their.attrs?.[name]
      attrs[name] = type !== their.type || (type === my.type && !same(mineValue, before.attrs?.[name]) && same(theirValue, before.attrs?.[name])) ? mineValue : theirValue
    }
    const shell: JsonNode = { ...their, type, ...(Object.keys(attrs).length > 0 ? { attrs } : {}) }
    delete shell.content
    if (settled(id) && holdsText(their)) return their
    if (same(my.content, before.content)) return { ...shell, ...(their.content ? { content: mergeList(before.content ?? [], my.content ?? [], their.content, id) } : {}) }
    if (holdsText(before) && holdsText(my) && holdsText(their)) {
      const text = same(their.content, before.content) ? my.content ?? [] : mergeInline(before, my, their)
      if (text === null) { report(id); return their }
      return { ...shell, ...(text.length > 0 ? { content: text } : {}) }
    }
    if (holdsText(before) || holdsText(my) || holdsText(their)) { report(id); return their }
    return { ...shell, content: mergeList(before.content ?? [], my.content ?? [], their.content ?? [], id) }
  }
  /** Blocks inside a kept block may still have been touched on my side. */
  const hasOwn = (node: JsonNode): boolean => !holdsText(node) && [...index(node.content ?? []).keys()].some(changed)

  const mergeList = (before: JsonNode[], my: JsonNode[], their: JsonNode[], parent: string | null): JsonNode[] => {
    // rows and cells of a table carry no id: the table is taken from the side that changed it
    if ([...before, ...my, ...their].some((node) => idOf(node) === null)) {
      if (same(my, before)) return their
      if (same(their, before)) return my
      if (parent) report(parent)
      return their
    }
    const ids = (list: JsonNode[]) => list.map((node) => idOf(node) as string)
    const known = new Set(ids(before))
    const order = (list: string[], other: Set<string>) => list.filter((id) => known.has(id) && other.has(id)).join(' ')
    const mineSet = new Set(ids(my))
    const theirSet = new Set(ids(their))
    const theyMoved = order(ids(before), theirSet) !== order(ids(their), known)
    const mineLeads = !settled(parent) && !theyMoved && order(ids(before), mineSet) !== order(ids(my), known)
    const lead = mineLeads ? ids(my) : ids(their)
    const follow = mineLeads ? ids(their) : ids(my)
    const out: string[] = []
    for (const id of lead) {
      if (placed.has(id)) continue
      if (mineLeads) {
        // gone (or moved elsewhere) on their side
        if (!theirSet.has(id) && known.has(id)) { if (changed(id) && !t.has(id)) report(id); continue }
        if (t.has(id) && !theirSet.has(id)) continue
      } else if (b.has(id) && !m.has(id) && !settled(parent) && same(b.get(id), t.get(id))) continue // I deleted it, they left it as it was
      else if (known.has(id) && !mineSet.has(id) && m.has(id) && !settled(parent)) continue // I moved it elsewhere
      placed.add(id)
      out.push(id)
    }
    if (!settled(parent) || mineLeads) {
      follow.forEach((id, i) => {
        if (placed.has(id) || out.includes(id)) return
        if (known.has(id)) {
          if (mineLeads) { if (!m.has(id) && !same(b.get(id), t.get(id))) { /* they changed what I deleted: it stays */ } else return }
          else { if (changed(id) && !t.has(id)) report(id); return }
        } else if (!mineLeads && t.has(id)) return
        let at = -1
        for (let j = i - 1; j >= 0 && at < 0; j--) at = out.indexOf(follow[j])
        placed.add(id)
        out.splice(at + 1, 0, id)
      })
    }
    return out.map(mergeNode)
  }

  const content = mergeList(base, mine, theirs, null)
  // what I changed and is nowhere in the document any more
  for (const id of m.keys()) if (b.has(id) && !t.has(id) && changed(id) && holdsText(m.get(id) as JsonNode) && !placed.has(id)) report(id)
  return { content: content.length > 0 ? content : theirs, conflicts }
}
