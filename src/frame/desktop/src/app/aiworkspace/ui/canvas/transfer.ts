/* The canvas selection as a transfer (剪贴板规范 §2, §2.3, §3.4): what a copy, a cut or the Shell's delivery puts down
 * and what a paste looks for.
 *
 *   private     the objects themselves with the data they show (`application/vnd.buckyos-aiws.clip+json`) stay in a
 *               desktop transfer record; the system clipboard carries only its handle
 *   standard    a selection of files: their Zone reference list, so Files and chat take the files; files among other
 *               things are links in the HTML
 *   for people  `text/plain`: the selected Blocks' text or titles; `text/html` the same with their format and the files
 *               as links (it also carries the handle where custom formats do not travel)
 *
 * Nothing internal (ids, JSON, markers) goes into `text/plain`. */

import { isDataControl } from '@controls/contract'
import { plainText as plainInline } from '@controls/inline'
import type { ZoneContent } from 'buckyos/content'
import { buckyosAddressUri, CONTENT_REFS_FORMAT, contentRefsHtml, contentRefsValue, type TransferRepresentations } from 'buckyos/transfer'
import type { AssetPayload } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { plainTable, type ShownTable, type TableCopy } from '../import/copyTable'
import { blockRegistry } from '../blocks/registry'
import { controlRegistry } from '../controls/registry'
import { recordTitle, titleFieldOf } from '../table/model'
import { formatValue, type ValueDef } from '../values'
import { randomId } from '../../api/ids'
import { objectTitle, richTextHtml, richTextWords } from '../../richtext/html'
import { webAddresses } from '../../richtext/inputRules'
import type { ClipDatum } from './clipData'

/** The AI Workspace's object clip (registered in 剪贴板规范 §2.1). */
export const CLIP_FORMAT = 'application/vnd.buckyos-aiws.clip+json'
/** The App name transfer records carry. */
export const AIWS_APP = 'aiworkspace'

/** Cut records of this document that were moved or cancelled: a paste still carrying their handle is told so instead
 * of falling to the clipboard's text. */
const spent = new Set<string>()
export const spendCut = (offerId: string) => { spent.add(offerId); if (spent.size > 64) spent.delete(spent.values().next().value as string) }
export const isSpentCut = (offerId: string) => spent.has(offerId)

const escapeHtml = (s: string) => s.replace(/[&<>"']/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;', "'": '&#39;' })[c]!)

/** One selected Block as people read it (`html`: with its format), and its file when it is a resource Block. */
export interface SelectionItem { text: string; html: string; ref?: ZoneContent }

/** What is known of the selected Blocks when they are written down: their data, and the rows a table Block shows. */
export interface SelectionFacts { datum: (id: string) => ClipDatum | undefined; table?: (cellId: string) => ShownTable | undefined }

/** A resource Block's FileObject as a Zone reference (its name, type and size as hints). */
export function assetRef(asset: AssetPayload, name?: string): ZoneContent {
  const fileName = asset.file_name ?? name
  return {
    origin: 'zone', kind: 'file', source: { kind: 'object-id', objectId: asset.object_id }, objId: asset.object_id,
    hints: { ...(fileName && !/[/\\\0]/.test(fileName) ? { name: fileName } : {}), ...(asset.media_type ? { mime: asset.media_type } : {}), ...(typeof asset.size === 'number' ? { size: asset.size } : {}) },
  }
}

/** A file as one item: its name, linked where HTML is read. */
export function fileItem(asset: AssetPayload, name?: string): SelectionItem {
  const ref = assetRef(asset, name)
  return { text: asset.file_name ?? name ?? '', html: `<p>${contentRefsHtml([ref]).replace(/^<meta charset="utf-8">/, '')}</p>`, ref }
}

const paragraph = (text: string) => (text ? `<p>${escapeHtml(text).replace(/\n/g, '<br>')}</p>` : '')
const lines = (...texts: (string | undefined)[]) => texts.filter(Boolean).join('\n')

/**
 * The selected Blocks (top level, in order) as people read them, from their data: a rich text with its format, a note's
 * words, a shape's or node's label, a file by its name (with its reference, where it may leave the workspace), a table
 * by its title and the rows it shows, a record's and a directory's contents, a to-do list, calendar or map by what is on
 * it, a group with everything inside; else the Block's title or its type. Never from the page: what is off the screen or
 * drawn too small to read has no words there. `missing`: what is not known yet, by the data it waits for and by name.
 * Without `facts.table` (a cut, the text alone) tables and what is on a control are their titles, files their names.
 */
export function selectionItems(store: WorkspaceStore, ids: string[], facts: SelectionFacts): { items: SelectionItem[]; missing: { id: string; label: string }[] } {
  const missing: { id: string; label: string }[] = []
  const describe = (id: string, depth: number): SelectionItem => {
    const entity = store.outline.get(id)
    if (!entity) return { text: '', html: '' }
    const title = entity.title ? plainInline(entity.title) : ''
    const plain = (text: string): SelectionItem => ({ text, html: paragraph(text) })
    const waits = (dataId: string) => { if (store.outline.get(dataId)) missing.push({ id: dataId, label: title || objectTitle(store, dataId) }) }
    if (entity.type_id === 'buckyos.container') {
      const name = title || controlRegistry.get(entity.kind)?.title || ''
      if (isDataControl(entity.kind)) {
        const tables = facts.table ? Object.values(entity.bindings ?? {}).flat().filter((source) => store.outline.get(source)?.type_id === 'buckyos.table-source') : []
        return plain(lines(name, ...tables.flatMap((source) => {
          const datum = facts.datum(source)
          if (datum?.type !== 'table') { waits(source); return [] }
          const field = titleFieldOf(datum.fields, datum.payload.title_field_id)
          return datum.rows.map((row) => recordTitle(field, row, ''))
        })))
      }
      const inner = depth < 8 ? store.outline.childrenOf(id).map((child) => describe(child.entity_id, depth + 1)).filter((item) => item.text) : []
      return inner.length ? { text: lines(title, ...inner.map((item) => item.text)), html: paragraph(title) + inner.map((item) => item.html).join('') } : plain(name)
    }
    const source = entity.source_id ? store.outline.get(entity.source_id) : undefined
    const view = entity.view_type ?? ''
    const name = title || (source?.title ? plainInline(source.title) : '') || source?.name || (view === 'connector' ? '' : blockRegistry.get(view)?.title ?? '')
    if (view === 'table') {
      const table = facts.table?.(id)
      if (!table) { if (facts.table && source) waits(source.entity_id); return plain(name) }
      const { text, html } = plainTable(table)
      return { text: lines(name, text.replace(/\n$/, '')), html: paragraph(name) + html }
    }
    if (!source || !['richtext', 'note', 'asset', 'record', 'directory'].includes(view)) return plain(name)
    const datum = facts.datum(source.entity_id)
    if (!datum) { waits(source.entity_id); return plain(name) }
    switch (datum.type) {
      case 'richtext': {
        const words = richTextWords(store, datum.content)
        return words ? { text: words, html: richTextHtml(store, datum.content) } : plain(title)
      }
      case 'note': return plain(lines(String(datum.payload.body ?? ''), ...((datum.payload.checklist ?? []) as { text: string }[]).map((item) => item.text)) || title)
      case 'asset': {
        const file = fileItem(datum.payload, source.name ?? title)
        return datum.exportable && facts.table ? file : plain(file.text)
      }
      case 'record': return plain(lines(title, ...datum.schema.properties.map((def) => { const value = formatValue(def as ValueDef, datum.props[def.key]); return value && datum.props[def.key] !== null ? `${def.name}: ${value}` : '' })) || name)
      case 'dir': return plain(lines(name, ...Object.keys(datum.payload.members ?? {})))
      default: return plain(name)
    }
  }
  const items = ids.map((id) => describe(id, 0))
  // nothing to read (lines without labels): their types, so the clipboard still holds something for people
  if (items.every((item) => !item.text)) for (const [i, item] of items.entries()) { item.text = blockRegistry.get(store.outline.get(ids[i])?.view_type ?? '')?.title ?? ''; item.html = paragraph(item.text) }
  return { items, missing }
}

/** Are these Blocks files and nothing else? Only then does a copy write the reference list (剪贴板规范 §2.2). */
export function onlyFiles(store: WorkspaceStore, ids: string[]): boolean {
  return ids.every((id) => { const entity = store.outline.get(id); return entity?.view_type === 'asset' && !!store.outline.get(entity.source_id ?? '')?.capabilities.includes('export') })
}

/** Everything one write of the selection puts down besides the private clip: the text, the HTML (files as marked
 * links), and, when every item is a file, their reference list and addresses. `table`: the selection is this table
 * alone, called `title`. */
export function selectionRepresentations(items: SelectionItem[], table?: { copy: TableCopy; title: string }): TransferRepresentations {
  if (table) return {
    'text/plain': table.copy.text,
    'text/html': table.copy.html.replace('<table ', () => `<table title="${escapeHtml(table.title)}" `),
  }
  const refs = items.flatMap((item) => (item.ref ? [item.ref] : []))
  const out: TransferRepresentations = { 'text/plain': items.map((item) => item.text).filter(Boolean).join('\n\n'), 'text/html': `<meta charset="utf-8">${items.map((item) => item.html).join('')}` }
  if (refs.length && refs.length === items.length) {
    out[CONTENT_REFS_FORMAT] = contentRefsValue(refs)
    out['text/uri-list'] = refs.map((ref) => buckyosAddressUri(ref.source)).join('\r\n')
  }
  return out
}

/** The richtext schema's limits (`richtext.basic.v1.json`): a longer text is not made into one text Block. */
const MAX_PARAGRAPHS = 5000
const MAX_TEXT = 500_000

/** Pasted text as a rich text document: a paragraph per line, web addresses as links; null when it is too long. */
export function textDocument(text: string): Record<string, unknown> | null {
  const lines = text.replace(/\r\n?/g, '\n').replace(/\n+$/, '').split('\n')
  if (lines.length > MAX_PARAGRAPHS || text.length > MAX_TEXT) return null
  const inline = (line: string) => {
    const out: Record<string, unknown>[] = []
    let at = 0
    for (const { start, end } of webAddresses(line)) {
      if (start > at) out.push({ type: 'text', text: line.slice(at, start) })
      out.push({ type: 'text', text: line.slice(start, end), marks: [{ type: 'link', attrs: { href: line.slice(start, end) } }] })
      at = end
    }
    if (at < line.length) out.push({ type: 'text', text: line.slice(at) })
    return out
  }
  return { type: 'doc', content: lines.map((line) => ({ type: 'paragraph', attrs: { block_id: randomId('b') }, content: inline(line) })) }
}

let pendingCopy: AbortController | undefined
export function cancelDeferredCopy() { pendingCopy?.abort() }

/**
 * A toolbar or menu copy whose representations are still being made (a table's rows being fetched): the clipboard
 * item is written at once, inside the user's click (Safari asks for that), with the data to follow. The Web standard
 * formats always; the others where the browser writes Web custom formats.
 */
export async function copyDeferredWithCommand(formats: string[], representations: Promise<TransferRepresentations>): Promise<{ ok: boolean; formats: string[]; cancelled?: boolean }> {
  cancelDeferredCopy()
  const controller = new AbortController()
  pendingCopy = controller
  const { signal } = controller
  document.addEventListener('copy', cancelDeferredCopy, { signal, capture: true })
  document.addEventListener('cut', cancelDeferredCopy, { signal, capture: true })
  try {
    const written = await writeDeferred(formats, representations.then((data) => { signal.throwIfAborted(); return data }), signal)
    return { ok: written.length > 0, formats: written, cancelled: signal.aborted }
  } finally {
    controller.abort()
    if (pendingCopy === controller) pendingCopy = undefined
  }
}

async function writeDeferred(formats: string[], representations: Promise<TransferRepresentations>, signal: AbortSignal): Promise<string[]> {
  const clipboard = globalThis.navigator?.clipboard
  const Item = (globalThis as { ClipboardItem?: (new (items: Record<string, Promise<Blob>>) => ClipboardItem) & { supports?: (type: string) => boolean } }).ClipboardItem
  if (!clipboard?.write || !Item) {
    try {
      const data = await representations
      if (!clipboard?.writeText) return []
      await clipboard.writeText(data['text/plain'] ?? '')
      return ['text/plain']
    } catch { return [] }
  }
  const supports = (type: string) => { try { return Item.supports?.(type) ?? false } catch { return false } }
  const blob = (format: string) => representations.then((r) => new Blob([r[format] ?? ''], { type: format }))
  const standard: string[] = formats.filter((format) => format === 'text/plain' || format === 'text/html')
  const custom = formats.filter((format) => !standard.includes(format) && supports(`web ${format}`))
  const item = (withCustom: boolean) => new Item(Object.fromEntries([...standard.map((f) => [f, blob(f)]), ...(withCustom ? custom.map((f) => [`web ${f}`, blob(f)]) : [])]))
  try {
    await clipboard.write([item(custom.length > 0)])
    return [...standard, ...custom]
  } catch {
    if (!custom.length || signal.aborted) return []
    try { await clipboard.write([item(false)]); return standard } catch { return [] }
  }
}
