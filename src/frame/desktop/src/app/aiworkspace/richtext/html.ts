/* Rich text and what other places read or bring (剪贴板规范 §2.2, §2.3): a document as HTML, HTML as a document of the
 * shared schema, and references that mean nothing here. A reference to an object this workspace cannot read would make
 * the core refuse the whole edit: a link keeps the words it showed, an embedded Block its title, never an id. */

import { DOMParser as SchemaParser, DOMSerializer, Node as PMNode, Slice } from 'prosemirror-model'
import { plainText as plainInline } from '@controls/inline'
import type { AstNode, Json, Reference } from '../api/types'
import { aiwsT } from '../i18n'
import type { WorkspaceStore } from '../state/store'
import { blockRegistry } from '../ui/blocks/registry'
import { documentTitle } from '../ui/documents/preview'
import { newBlockId } from './blockId'
import { webAddresses } from './inputRules'

/** The words an object goes by: a Block's title, else its data's title or name, else what kind of Block it is. */
export function objectTitle(store: WorkspaceStore, id: string): string {
  const entity = store.outline.get(id)
  if (!entity) return ''
  const source = entity.source_id ? store.outline.get(entity.source_id) : undefined
  const text = source ?? entity
  if (text.type_id === 'buckyos.richtext') return documentTitle(store, source ? entity : null, text)
  const title = entity.title ?? source?.title
  return (title ? plainInline(title) : '') || source?.name || entity.name || (entity.view_type ? blockRegistry.get(entity.view_type)?.title : '') || ''
}

/** The objects a node of the text can show; a link goes to any. */
const SHOWS: Record<string, string | undefined> = { object_embed: 'buckyos.cell', image: 'buckyos.asset-ref' }

/** Can this workspace show what `ref` names in a node of this type? `known`: pictures of this page the workspace does not have yet. */
function readable(store: WorkspaceStore, ref: Partial<Reference> | null | undefined, type: string, known?: (id: string) => boolean): boolean {
  if (!ref?.entity_id) return false
  if (ref.workspace_id && ref.workspace_id !== store.session.workspaceId) return type !== 'image'
  const entity = store.outline.get(ref.entity_id)
  if (!entity) return type === 'image' && (known?.(ref.entity_id) ?? false)
  return !entity.deleted && (!SHOWS[type] || entity.type_id === SHOWS[type])
}

const ADDRESS_NODE: Record<string, string> = { entity: 'object_link', embed: 'object_embed', image: 'image' }

/** Can the text show what an address of its Markdown source names (`image:<id>`)? What it refers to already stays, whatever became of it. */
export function knownAddress(store: WorkspaceStore, address: string, doc: () => AstNode, known?: (id: string) => boolean): boolean {
  const [kind, id] = address.split(':')
  return readable(store, { entity_id: id }, ADDRESS_NODE[kind], known) || JSON.stringify(doc()).includes(`"entity_id":"${id}"`)
}

const isEmbed = (node: AstNode) => SHOWS[node.type] !== undefined
const isReference = (node: AstNode) => isEmbed(node) || node.type === 'object_link'

/** `nodes` with every reference given by `place`: where it points to now, or the words that stand for it. */
export function placeReferences(nodes: AstNode[], place: (ref: Reference, node: AstNode) => Reference | string): AstNode[] {
  return nodes.map((node) => {
    if (!isReference(node)) return node.content ? { ...node, content: placeReferences(node.content, place) } : node
    const to = place(node.attrs?.ref as unknown as Reference, node)
    if (typeof to !== 'string') return { ...node, attrs: { ...node.attrs, ref: to as unknown as Json } }
    const text: AstNode = { type: 'text', text: to || aiwsT('aiworkspace.richtext.unavailableObject'), ...(node.marks ? { marks: node.marks } : {}) }
    return isEmbed(node) ? { type: 'paragraph', attrs: { block_id: newBlockId() }, content: [text] } : text
  })
}

/** The assets the pictures of a document refer to. */
export function pictureIds(node: AstNode): string[] {
  if (node.type === 'image') return [String((node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ?? '')]
  return (node.content ?? []).flatMap(pictureIds)
}

/** The objects its links go to. */
export function linkIds(node: AstNode): string[] {
  if (node.type === 'object_link') return [String((node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ?? '')]
  return (node.content ?? []).flatMap(linkIds)
}

/** The label a link shows (an id is no label); what a picture is described with. */
export const linkLabel = (node: AstNode): string => {
  if (node.type === 'image') return String(node.attrs?.caption || node.attrs?.alt || '')
  const label = String(node.attrs?.label ?? '')
  return label === (node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ? '' : label
}

/** `nodes` without the references this workspace cannot read: the words that stand for them. */
export const localize = (store: WorkspaceStore, nodes: AstNode[], known?: (id: string) => boolean): AstNode[] =>
  placeReferences(nodes, (ref, node) => (readable(store, ref, node.type, known) ? ref : linkLabel(node)))

/** A pasted slice without the references this workspace cannot read (those that came as Markdown text; HTML was
 * handled with the titles it carries, `localizeHtml`). */
export function localizeSlice(store: WorkspaceStore, slice: Slice, known?: (id: string) => boolean): Slice {
  let foreign = false
  slice.content.descendants((node) => { if ('ref' in node.attrs) foreign ||= !readable(store, node.attrs.ref as Reference, node.type.name, known) })
  if (!foreign) return slice
  const json = slice.toJSON() as { content: AstNode[] }
  return Slice.fromJSON(store.pmSchema, { ...json, content: localize(store, json.content, known) })
}

/** Pasted HTML whose references this workspace cannot read are the words they were shown with. */
export function localizeHtml(store: WorkspaceStore, html: string, known?: (id: string) => boolean): string {
  if (!html.includes('data-ref')) return html
  const doc = new DOMParser().parseFromString(html, 'text/html')
  localizeDom(store, doc, known)
  return doc.body.innerHTML
}

function localizeDom(store: WorkspaceStore, doc: Document, known?: (id: string) => boolean) {
  for (const el of doc.querySelectorAll('[data-ref]')) {
    let ref: Partial<Reference> | null = null
    try { ref = JSON.parse(el.getAttribute('data-ref') ?? '') as Partial<Reference> } catch { /* damaged: its words */ }
    const type = el.classList.contains('aiws-embed') ? 'object_embed' : el.classList.contains('aiws-picture') ? 'image' : 'object_link'
    const embed = type !== 'object_link'
    if (readable(store, ref, type, known)) continue
    const words = (el.textContent ?? '').trim()
    const plain = doc.createElement(embed ? 'p' : 'span')
    plain.textContent = words && words !== ref?.entity_id ? words : aiwsT('aiworkspace.richtext.unavailableObject')
    // the first element of an editor's copy says how the slice was cut
    const cut = el.getAttribute('data-pm-slice')
    if (cut !== null) plain.setAttribute('data-pm-slice', cut)
    el.replaceWith(plain)
  }
}

/** The editor's clipboard HTML: an embedded Block with its title, a link with its label, so both can be read elsewhere. */
export function richTextSerializer(store: WorkspaceStore): DOMSerializer {
  const reference = (node: PMNode) => ({ 'data-ref': JSON.stringify(node.attrs.ref) })
  const nodes = DOMSerializer.nodesFromSchema(store.pmSchema)
  const title = (node: PMNode) => objectTitle(store, String((node.attrs.ref as Reference | null)?.entity_id ?? ''))
  return new DOMSerializer({
    ...nodes,
    image: (node) => [...(nodes.image(node) as [string, Record<string, string>]), linkLabel(node.toJSON() as AstNode)],
    object_embed: (node) => ['div', { class: 'aiws-embed', ...reference(node) }, title(node)],
    object_link: (node) => {
      const label = String(node.attrs.label ?? '')
      return ['span', { class: 'aiws-object-link', ...reference(node), 'data-label': label }, label || title(node)]
    },
  }, DOMSerializer.marksFromSchema(store.pmSchema))
}

/** A rich text document as HTML for other places. */
export function richTextHtml(store: WorkspaceStore, content: AstNode): string {
  const host = document.implementation.createHTMLDocument('')
  host.body.append(richTextSerializer(store).serializeFragment(PMNode.fromJSON(store.pmSchema, content).content, { document: host }))
  for (const el of host.querySelectorAll('[data-block-id]')) el.removeAttribute('data-block-id')
  // an empty paragraph has no height in HTML: a line break keeps the blank line
  for (const p of host.querySelectorAll('p:empty')) p.append(host.createElement('br'))
  return host.body.innerHTML
}

/** A rich text document as text: a line per block, links by their label, embedded Blocks by their title. */
export function richTextWords(store: WorkspaceStore, content: AstNode): string {
  const walk = (node: AstNode): string => {
    if (typeof node.text === 'string') return node.text
    if (node.type === 'hard_break') return '\n'
    if (node.type === 'image') return linkLabel(node) ? `${linkLabel(node)}\n` : ''
    if (isReference(node)) {
      const words = linkLabel(node) || objectTitle(store, String((node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ?? ''))
      return isEmbed(node) ? `${words}\n` : words
    }
    const inner = (node.content ?? []).map(walk)
    if (node.type === 'table_row') return `${inner.join('\t')}\n`
    const text = inner.join('')
    return node.type === 'paragraph' || node.type === 'heading' || node.type === 'code_block' ? `${text}\n` : text
  }
  return walk(content).replace(/\n+$/, '')
}

const PLAIN = new Set(['doc', 'paragraph', 'text', 'hard_break'])
const blank = (node: AstNode) => (node.content ?? []).every((child) => child.type === 'hard_break' || (child.text !== undefined && !child.text.trim()))

/**
 * HTML as a rich text document: headings, emphasis, lists, quotes, code, tables and links as the schema has them;
 * scripts, styles, pictures and links of other schemes are left out, the marked links of Zone files too (they are
 * inserted as files). `formatted`: it holds more than plain paragraphs. Null when there are no words in it, or more
 * than one document takes.
 */
export function htmlDocument(store: WorkspaceStore, html: string): { doc: AstNode; formatted: boolean } | null {
  const page = new DOMParser().parseFromString(html, 'text/html')
  for (const link of page.querySelectorAll('[data-buckyos-ref]')) {
    const parent = link.parentElement
    link.remove()
    if (parent && parent !== page.body && !parent.textContent?.trim() && !parent.children.length) parent.remove()
  }
  localizeDom(store, page)
  const { nodes: defs, limits } = store.schemaDef
  let blocks = 0
  let units = 0
  let depth = 0
  let formatted = false
  const linked = (node: AstNode): AstNode[] => {
    const text = node.text ?? ''
    units += text.length
    if (node.marks?.some((mark) => mark.type === 'link' || mark.type === 'code')) return [node]
    const out: AstNode[] = []
    let at = 0
    for (const { start, end } of webAddresses(text)) {
      if (start > at) out.push({ ...node, text: text.slice(at, start) })
      out.push({ ...node, text: text.slice(start, end), marks: [...(node.marks ?? []), { type: 'link', attrs: { href: text.slice(start, end) } }] })
      at = end
    }
    if (at < text.length) out.push({ ...node, text: text.slice(at) })
    return out
  }
  const tidy = (node: AstNode, level: number): AstNode => {
    if (!PLAIN.has(node.type)) formatted = true
    depth = Math.max(depth, level)
    if (defs[node.type]?.block_id) blocks++
    const content = node.content?.flatMap((child) => {
      if (child.text === undefined) return [tidy(child, level + 1)]
      if (child.marks?.length) formatted = true
      if (node.type !== 'code_block') return linked(child)
      units += child.text.length
      return [child]
    })
    return { ...node, ...(defs[node.type]?.block_id ? { attrs: { ...node.attrs, block_id: newBlockId() } } : {}), ...(content ? { content } : {}) }
  }
  const parsed = SchemaParser.fromSchema(store.pmSchema).parse(page.body).toJSON() as AstNode
  // blank lines stay (a paragraph holding only a break); paragraphs that show nothing, and those around the text, go
  const kept = (parsed.content ?? []).filter((node) => node.type !== 'paragraph' || (node.content?.length ?? 0) > 0)
  while (kept.length && kept[0].type === 'paragraph' && blank(kept[0])) kept.shift()
  while (kept.length && kept[kept.length - 1].type === 'paragraph' && blank(kept[kept.length - 1])) kept.pop()
  if (!kept.length) return null
  const doc = tidy({ ...parsed, content: kept.map((node) => (node.type === 'paragraph' && blank(node) ? { type: 'paragraph' } : node)) }, 0)
  return blocks > limits.max_blocks || units > limits.max_text_utf16 || depth > limits.max_depth ? null : { doc, formatted }
}
