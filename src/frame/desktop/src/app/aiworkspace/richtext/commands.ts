/* What the toolbar, the `/` menu and the keys of the rich text editor do. One rule for all three: a command that the
 * place does not take (a heading in a list item, a list in a table cell) does nothing and is offered disabled; it never
 * changes a part of the selection. What would take the document past the limits of the shared schema is refused as a
 * whole before it is shown, so the text, the selection and the last valid edit stay (the backend counts the same way). */

import { wrapIn } from 'prosemirror-commands'
import type { Mark, MarkType, Node as PMNode, NodeType, Schema } from 'prosemirror-model'
import { liftListItem, wrapInList } from 'prosemirror-schema-list'
import { EditorState, NodeSelection, Plugin, Selection, TextSelection, type Command, type Transaction } from 'prosemirror-state'
import type { RichTextSchemaDef } from './schema'
import { slashKey } from './slash'
import { STEP_META, isSynced } from './sync'

/** A command whose change is one undo step by itself, however soon typing follows. */
export function asStep(command: Command): Command {
  return (state, dispatch, view) => command(state, dispatch && ((tr) => dispatch(tr.setMeta(STEP_META, true))), view)
}

// ---- blocks

/** Can the text block at `pos` be a `type` where it stands, with everything it holds? */
function takes(doc: PMNode, pos: number, node: PMNode, type: NodeType): boolean {
  const $pos = doc.resolve(pos)
  if (!$pos.parent.canReplaceWith($pos.index(), $pos.index() + 1, type)) return false
  let fits = true
  if (type.spec.code) node.forEach((child) => { if (!child.isText && child.type.name !== 'hard_break') fits = false })
  return fits
}

/** Every text block of the selection becomes a `type`, or none does. The block ids stay: a heading made of a paragraph is the same block. */
export function setBlock(type: NodeType, attrs: Record<string, unknown> = {}): Command {
  return (state, dispatch) => {
    const { from, to } = state.selection
    const found: number[] = []
    let allowed = true
    state.doc.nodesBetween(from, to, (node, pos) => {
      if (!node.isTextblock) return true
      if (node.type === type && Object.entries(attrs).every(([key, value]) => node.attrs[key] === value)) return false
      if (takes(state.doc, pos, node, type)) found.push(pos)
      else allowed = false
      return false
    })
    if (!allowed || found.length === 0) return false
    if (dispatch) {
      const tr = state.tr
      for (const pos of found) {
        const at = tr.mapping.map(pos)
        tr.setBlockType(at + 1, at + 1, type, { ...attrs, block_id: tr.doc.nodeAt(at)?.attrs.block_id as unknown })
      }
      dispatch(tr.scrollIntoView())
    }
    return true
  }
}

/** The text block kind at the caret: `p`, `h1`–`h3`, `code`. */
export function blockKind(state: EditorState): string {
  const parent = state.selection.$from.parent
  return parent.type.name === 'heading' ? `h${String(parent.attrs.level)}` : parent.type.spec.code ? 'code' : 'p'
}

/** The innermost list around the caret. */
function listAt(state: EditorState): { node: PMNode; pos: number } | null {
  const $from = state.selection.$from
  for (let depth = $from.depth; depth > 0; depth--) {
    const node = $from.node(depth)
    if (node.type.name === 'bullet_list' || node.type.name === 'ordered_list') return { node, pos: $from.before(depth) }
  }
  return null
}

export function listKind(state: EditorState): string {
  const name = listAt(state)?.node.type.name
  return name === 'bullet_list' ? 'bullet' : name === 'ordered_list' ? 'ordered' : ''
}

/** Make the selection a list of this kind; a list of the other kind changes, a list of this kind is left. */
export function toggleList(type: NodeType): Command {
  return (state, dispatch) => {
    const at = listAt(state)
    if (!at) return wrapInList(type)(state, dispatch)
    if (at.node.type === type) return liftListItem(state.schema.nodes.list_item)(state, dispatch)
    if (dispatch) dispatch(state.tr.setNodeMarkup(at.pos, type, { block_id: at.node.attrs.block_id as unknown }).scrollIntoView())
    return true
  }
}

export const toQuote = (schema: Schema): Command => wrapIn(schema.nodes.blockquote)

/** Inside a list, Tab never leaves the text, whether or not the item can go deeper. */
export const stayInList: Command = (state) => listAt(state) !== null

/** Insert a divider after the caret's top-level block (or in place of an empty paragraph) and continue below it. */
export function insertDivider(schema: Schema): Command {
  return (state, dispatch) => {
    const { $from } = state.selection
    if ($from.depth < 1) return false
    const top = $from.node(1)
    const empty = top.type === schema.nodes.paragraph && top.content.size === 0
    const from = empty ? $from.before(1) : $from.after(1)
    const to = empty ? $from.after(1) : from
    if (dispatch) {
      const tr = state.tr.replaceWith(from, to, [schema.nodes.horizontal_rule.create(), schema.nodes.paragraph.create()])
      dispatch(tr.setSelection(TextSelection.create(tr.doc, from + 2)).scrollIntoView())
    }
    return true
  }
}

/** The top-level block at `from` in the gap at `to`, selected there; null where it already stands. It stays the same block. */
export function moveBlock(state: EditorState, from: number, to: number): Transaction | null {
  const node = state.doc.nodeAt(from)
  if (!node || (to >= from && to <= from + node.nodeSize)) return null
  const tr = state.tr.delete(from, from + node.nodeSize)
  const at = tr.mapping.map(to)
  tr.insert(at, node)
  return tr.setSelection(NodeSelection.create(tr.doc, at)).scrollIntoView()
}

/** The selected object one block up or down. */
export function moveSelected(direction: -1 | 1): Command {
  return (state, dispatch) => {
    const { selection } = state
    if (!(selection instanceof NodeSelection) || selection.$from.depth > 0) return false
    const $at = state.doc.resolve(direction < 0 ? selection.from : selection.to)
    const other = direction < 0 ? $at.nodeBefore : $at.nodeAfter
    if (!other) return false
    const tr = moveBlock(state, selection.from, $at.pos + direction * other.nodeSize)
    if (tr && dispatch) dispatch(tr)
    return tr !== null
  }
}

/** Other attributes for the block at `pos` (the selected one by default); a selected block stays selected. */
export function setAttrs(attrs: Record<string, unknown>, pos?: number): Command {
  return (state, dispatch) => {
    const { selection } = state
    const at = pos ?? (selection instanceof NodeSelection ? selection.from : -1)
    const node = at < 0 ? null : state.doc.nodeAt(at)
    if (!node || Object.entries(attrs).every(([key, value]) => node.attrs[key] === value)) return false
    if (dispatch) {
      const tr = state.tr.setNodeMarkup(at, undefined, { ...node.attrs, ...attrs })
      if (selection instanceof NodeSelection && selection.from === at) tr.setSelection(NodeSelection.create(tr.doc, at))
      dispatch(tr)
    }
    return true
  }
}

/** A new paragraph right above or below the selected object, with the caret in it. */
export function writeBeside(direction: -1 | 1, text = ''): Command {
  return (state, dispatch) => {
    const { selection, schema } = state
    if (!(selection instanceof NodeSelection) || !selection.node.isBlock || selection.$from.depth > 0) return false
    if (dispatch) {
      const at = direction < 0 ? selection.from : selection.to
      const tr = state.tr.insert(at, schema.nodes.paragraph.create(null, text ? schema.text(text) : null))
      dispatch(tr.setSelection(TextSelection.create(tr.doc, at + 1 + text.length)).scrollIntoView())
    }
    return true
  }
}

/** Arrow keys past the first or the last object of the text make the line to write in. */
export function arrowBeside(direction: -1 | 1): Command {
  return (state, dispatch) => {
    const { selection } = state
    if (!(selection instanceof NodeSelection) || selection.$from.depth > 0) return false
    if (direction < 0 ? selection.from > 0 : selection.to < state.doc.content.size) return false
    return writeBeside(direction)(state, dispatch)
  }
}

export function insertEmbed(schema: Schema, entityId: string): Command {
  return (state, dispatch) => {
    const { $from } = state.selection
    const pos = $from.depth >= 1 ? $from.after(1) : state.doc.content.size
    if (dispatch) dispatch(state.tr.insert(pos, schema.nodes.object_embed.create({ ref: { entity_id: entityId } })).scrollIntoView())
    return true
  }
}

// ---- links

export function insertLink(schema: Schema, entityId: string, label: string): Command {
  return (state, dispatch) => {
    const { $from } = state.selection
    if (!$from.parent.isTextblock || !$from.parent.canReplaceWith($from.index(), $from.indexAfter(), schema.nodes.object_link)) return false
    if (dispatch) dispatch(state.tr.replaceSelectionWith(schema.nodes.object_link.create({ ref: { entity_id: entityId }, label })).scrollIntoView())
    return true
  }
}

/** What was typed as an address of the web, a mailbox or a place on this page; null when it is none. */
export function webAddress(input: string, schemes: string[]): string | null {
  const text = input.trim()
  if (!text || /[\s\p{Cc}]/u.test(text)) return null
  if (schemes.some((scheme) => text.startsWith(scheme) && text.length > scheme.length)) return text
  if (/^[^@/:]+@[^@/:]+\.[^@/:]+$/.test(text)) return `mailto:${text}`
  return /^[\p{L}\p{N}-]+(\.[\p{L}\p{N}-]+)+(:\d+)?([/?#]\S*)?$/u.test(text) ? `https://${text}` : null
}

/** The web link the caret is in, or the first one of the selection, over its whole length. */
export function linkAt(state: EditorState): { from: number; to: number; href: string } | null {
  const { from, to, empty, $from } = state.selection
  const type = state.schema.marks.link
  let mark: Mark | undefined
  if (empty) mark = type.isInSet($from.nodeBefore?.marks ?? []) || type.isInSet($from.nodeAfter?.marks ?? []) || undefined
  else state.doc.nodesBetween(from, to, (node) => { if (!mark && node.isText) mark = type.isInSet(node.marks) || undefined })
  if (!mark) return null
  const found = mark
  let range: { from: number; to: number } | null = null
  let run: { from: number; to: number } | null = null
  const near = () => { if (run && run.from <= to && run.to >= from && !range) range = run; run = null }
  $from.parent.forEach((child, offset) => {
    const at = $from.start() + offset
    if (found.isInSet(child.marks)) run = { from: run ? run.from : at, to: at + child.nodeSize }
    else near()
  })
  near()
  return range ? { ...(range as { from: number; to: number }), href: String(found.attrs.href) } : empty ? null : { from, to, href: String(found.attrs.href) }
}

/** Link the selection, change the address of the link at the caret, or put the address in as linked text. Null removes the link. */
export function setLink(href: string | null): Command {
  return (state, dispatch) => {
    const type = state.schema.marks.link
    const at = linkAt(state)
    const { from, to, empty } = state.selection
    const range = empty ? at : at && at.from <= from && at.to >= to ? at : { from, to }
    if (!range && (href === null || !state.selection.$from.parent.type.allowsMarkType(type))) return false
    if (!dispatch) return true
    const tr = state.tr
    if (!range) tr.replaceSelectionWith(state.schema.text(href as string, [type.create({ href })]), false)
    else {
      tr.removeMark(range.from, range.to, type)
      if (href !== null) tr.addMark(range.from, range.to, type.create({ href }))
    }
    dispatch(tr.removeStoredMark(type).scrollIntoView())
    return true
  }
}

// ---- character formats

/** A mark with attributes (a colour) on the selection, or on what is typed next; `null` takes the mark off. */
export function setMark(type: MarkType, attrs: Record<string, unknown> | null): Command {
  return (state, dispatch) => {
    const { from, to, empty, $from } = state.selection
    if (state.selection instanceof NodeSelection || !$from.parent.type.allowsMarkType(type)) return false
    if (!dispatch) return true
    const tr = state.tr
    if (empty) dispatch(attrs ? tr.addStoredMark(type.create(attrs)) : tr.removeStoredMark(type))
    else dispatch((attrs ? tr.addMark(from, to, type.create(attrs)) : tr.removeMark(from, to, type)).scrollIntoView())
    return true
  }
}

/** The selection without its character formats; a link stays a link. */
export const clearFormat: Command = (state, dispatch) => {
  const { from, to, empty } = state.selection
  const types = Object.values(state.schema.marks).filter((type) => type.name !== 'link')
  if (empty || !types.some((type) => state.doc.rangeHasMark(from, to, type))) return false
  if (dispatch) {
    const tr = state.tr
    for (const type of types) tr.removeMark(from, to, type)
    dispatch(tr.scrollIntoView())
  }
  return true
}

// ---- the `/` line

/** What running `command` from the `/` menu does: the typed `/…` goes and the command runs, in one change. Null when the
 * command does not apply here: then nothing happens. */
export function fromSlash(state: EditorState, command: Command | null): Transaction | null {
  const slash = slashKey.getState(state)
  const tr = slash ? state.tr.delete(slash.from, state.selection.head) : state.tr
  tr.setMeta(slashKey, { close: true })
  if (!command) return tr
  let result: Transaction | null = null
  const done = command(EditorState.create({ doc: tr.doc, selection: tr.selection }), (next) => { result = next })
  if (!done || !result) return done ? tr : null
  const next = result as Transaction
  for (const step of next.steps) tr.step(step)
  return tr.setSelection(Selection.fromJSON(tr.doc, next.selection.toJSON())).setMeta(STEP_META, true).scrollIntoView()
}

// ---- limits

export type LimitName = 'blocks' | 'text' | 'depth' | 'update'
interface Size { blocks: number; text: number; depth: number }

const sizes = new WeakMap<PMNode, Size>()

/** Blocks with an id, UTF-16 units and levels below `node`, counted once per node. */
export function sizeOf(node: PMNode): Size {
  const known = sizes.get(node)
  if (known) return known
  const size: Size = { blocks: 'block_id' in node.attrs ? 1 : 0, text: node.text?.length ?? 0, depth: 0 }
  node.forEach((child) => {
    const inner = sizeOf(child)
    size.blocks += inner.blocks
    size.text += inner.text
    size.depth = Math.max(size.depth, inner.depth + 1)
  })
  sizes.set(node, size)
  return size
}

/** Bytes a new block takes in an update besides its text (measured: 60 to 105). */
const BLOCK_BYTES = 110

/** The limit a change of `before` into `after` would pass; a document already past one may still get smaller. */
export function limitPassed(before: PMNode, after: PMNode, limits: RichTextSchemaDef['limits']): LimitName | null {
  const was = sizeOf(before)
  const now = sizeOf(after)
  if (now.blocks > limits.max_blocks && now.blocks > was.blocks) return 'blocks'
  if (now.text > limits.max_text_utf16 && now.text > was.text) return 'text'
  if (now.depth > limits.max_depth && now.depth > was.depth) return 'depth'
  const blocks = Math.max(0, now.blocks - was.blocks)
  const text = Math.max(0, now.text - was.text)
  if (text * 3 + blocks * BLOCK_BYTES <= limits.max_update_bytes) return null
  const from = before.content.findDiffStart(after.content)
  const end = before.content.findDiffEnd(after.content)
  if (from === null || !end) return null
  const added = after.textBetween(from, Math.max(from, end.b))
  return new TextEncoder().encode(added).length + blocks * BLOCK_BYTES > limits.max_update_bytes ? 'update' : null
}

export function limitsPlugin(limits: RichTextSchemaDef['limits'], onRefused: (limit: LimitName) => void): Plugin {
  return new Plugin({
    filterTransaction(tr, state) {
      if (!tr.docChanged || isSynced(tr)) return true
      const passed = limitPassed(state.doc, tr.doc, limits)
      if (passed) onRefused(passed)
      return passed === null
    },
  })
}
