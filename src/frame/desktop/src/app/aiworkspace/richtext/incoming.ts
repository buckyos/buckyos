/* What a paste or a drop brings into a rich text besides words: picture files, pictures inside the copied HTML, files of
 * the Zone, picture Blocks of a canvas. Words and pictures keep their order; a picture that comes as a file and as HTML
 * is taken once; an address on the web is never fetched — the user is told to save the picture first. */

import type { TransferReader } from 'buckyos/transfer'
import { Fragment, Slice, type Node as PMNode } from 'prosemirror-model'
import { NodeSelection, type Transaction } from 'prosemirror-state'
import type { EditorView } from 'prosemirror-view'
import { desktopTransfers, picturesTable, readTransferEvent } from '../../../transfer'
import { randomId } from '../api/ids'
import { describeError } from '../api/session'
import type { Json } from '../api/types'
import { aiwsT } from '../i18n'
import type { WorkspaceStore } from '../state/store'
import type { Clip, ClipItem } from '../ui/canvas/clipboard'
import { AIWS_APP, CLIP_FORMAT } from '../ui/canvas/transfer'
import { readZoneItems, zoneItemName } from '../ui/import/zoneItems'
import { assetMediaType } from '../ui/media/kinds'
import { newBlockId } from './blockId'
import type { RichTextCollab } from './collab'
import { moveBlock } from './commands'
import { caretPlace, flowPlace, isPicture, newPictureReason, putBlock, type NewPicture } from './pictures'
import { STEP_META } from './sync'

/** Pictures found in pasted HTML, until the slice made of it goes in: a node with this reference stands for each. */
const waiting = new Map<string, { file: File; alt: string }>()
const WAITING = 'pending-picture:'
export const isWaiting = (id: string): boolean => id.startsWith(WAITING)

let remote = 0

function fileOf(address: string, name: string): File | null {
  const match = /^data:(image\/[a-z0-9.+-]+);base64,(.*)$/is.exec(address)
  if (!match) return null
  try {
    const type = match[1].toLowerCase()
    const extension = type.slice(6).replace('jpeg', 'jpg').replace(/\+.*$/, '')
    return new File([Uint8Array.from(atob(match[2].replace(/\s/g, '')), (c) => c.charCodeAt(0))], `${name}.${extension}`, { type })
  } catch { return null }
}

const words = (page: Document) => (page.body.textContent ?? '').trim()

/** The pictures HTML carries itself, marked where they stand; the ones it only names are left out and counted. */
export function markPictures(html: string): string {
  waiting.clear()
  remote = 0
  if (!/<img[\s>]/i.test(html) || html.includes('data-pm-slice')) return html
  const page = new DOMParser().parseFromString(html, 'text/html')
  for (const img of page.querySelectorAll('img')) {
    const alt = (img.getAttribute('alt') ?? '').trim()
    const file = fileOf(img.getAttribute('src') ?? '', alt.slice(0, 60).replace(/[\\/:*?"<>|]/g, ' ').trim() || aiwsT('aiworkspace.richtext.picture.pastedName'))
    if (!file) {
      // a counting pixel is no picture
      if (!['0', '1'].includes(img.getAttribute('width') ?? '')) remote += 1
      img.remove()
      continue
    }
    const id = `${WAITING}${randomId()}`
    waiting.set(id, { file, alt })
    const figure = page.createElement('figure')
    figure.className = 'aiws-picture'
    figure.setAttribute('data-ref', JSON.stringify({ entity_id: id }))
    figure.setAttribute('data-alt', alt)
    img.replaceWith(figure)
    // a paragraph cannot hold it: it stands between the two halves
    const around = figure.closest('p, h1, h2, h3, h4, h5, h6')
    if (!around) continue
    const rest = around.cloneNode(false) as Element
    const range = page.createRange()
    range.setStartAfter(figure)
    range.setEnd(around, around.childNodes.length)
    rest.append(range.extractContents())
    around.after(figure, rest)
    for (const half of [around, rest]) if (!half.textContent?.trim() && !half.querySelector('img, figure')) half.remove()
  }
  return page.body.innerHTML
}

const waitingId = (node: PMNode) => { const id = String((node.attrs.ref as { entity_id?: string } | null)?.entity_id ?? ''); return node.type.name === 'image' && isWaiting(id) ? id : null }

/** The marked pictures of `tr`'s document leave it: their files, and where each one goes. */
function takeWaiting(tr: Transaction): NewPicture[] {
  const found: { id: string; pos: number }[] = []
  tr.doc.descendants((node, pos) => { const id = waitingId(node); if (id) found.push({ id, pos }); return !node.isTextblock })
  const before = tr.steps.length
  for (const { pos } of [...found].reverse()) {
    if (tr.doc.childCount === 1) tr.replaceWith(0, tr.doc.content.size, tr.doc.type.schema.nodes.paragraph.create({ block_id: newBlockId() }))
    else tr.delete(pos, pos + 1)
  }
  return found.flatMap(({ id, pos }) => {
    const picture = waiting.get(id)
    return picture ? [{ ...picture, ...flowPlace(tr.doc, tr.mapping.slice(before).map(pos, -1)) }] : []
  })
}

/** Without the marked pictures, where nothing takes them. */
function withoutWaiting(fragment: Fragment): Fragment {
  const nodes: PMNode[] = []
  fragment.forEach((node) => { if (!waitingId(node)) nodes.push(node.isLeaf ? node : node.copy(withoutWaiting(node.content))) })
  return Fragment.fromArray(nodes)
}

/** The picture data of the file Blocks a canvas copied, and what the other files are called. */
async function copiedPictures(store: WorkspaceStore, offerId: string): Promise<{ ids: string[]; others: string[] }> {
  const clip = await desktopTransfers.read(offerId, CLIP_FORMAT).catch(() => null) as Partial<Clip> | null
  const items = (clip?.items ?? []).map((item: ClipItem) => ({ id: String((item.payload.source_ref as { entity_id?: Json } | undefined)?.entity_id ?? ''), label: item.label ?? '' }))
  return { ids: items.filter(({ id }) => isPictureAsset(store, id)).map(({ id }) => id), others: items.filter(({ id }) => !isPictureAsset(store, id)).map(({ label }) => label) }
}

export function isPictureAsset(store: WorkspaceStore, id: string): boolean {
  const entity = store.outline.get(id)
  return Boolean(entity && !entity.deleted && entity.type_id === 'buckyos.asset-ref' && entity.capabilities.includes('read')
    && assetMediaType(entity.media_type ?? undefined, entity.name ?? undefined).startsWith('image/'))
}

function tellOthers(store: WorkspaceStore, names: string[]) {
  if (names.length > 0) store.notify('info', aiwsT('aiworkspace.richtext.picture.onlyPictures', { names: names.slice(0, 3).join(', ') }))
}

/** New pictures at `at` (the caret by default), one below the other. Told instead when their files have nowhere to go. */
export function addPictures(view: EditorView, collab: RichTextCollab, files: File[], { gap, replaces }: { gap?: number; replaces?: string } = {}) {
  const pictures = files.filter(isPicture)
  tellOthers(collab.store, files.filter((file) => !isPicture(file)).map((file) => file.name))
  if (pictures.length === 0) return
  const reason = newPictureReason(collab.store, collab.entityId)
  if (reason) { collab.store.notify('info', reason); return }
  const { tr } = view.state
  const at = gap === undefined ? caretPlace(tr) : { pos: gap, below: false }
  collab.pictures.add(view, (replaces ? pictures.slice(0, 1) : pictures).map((file) => ({ file, ...at, replaces })), tr)
}

/** Pictures the workspace has, at `at` (the caret by default): the same picture, not a copy of it. */
export function placeAssets(view: EditorView, ids: readonly string[], gap?: number) {
  const { state } = view
  const { tr } = state
  const start = gap ?? caretPlace(tr).pos
  const before = tr.steps.length
  for (const id of ids) {
    const pos = flowPlace(tr.doc, tr.mapping.slice(before).map(start, 1)).pos
    putBlock(tr, pos, state.schema.nodes.image.create({ ref: { entity_id: id }, block_id: newBlockId() }), tr.selection.empty ? tr.selection.head : null)
  }
  view.dispatch(tr.setMeta(STEP_META, true).scrollIntoView())
}

function takePictures(view: EditorView, collab: RichTextCollab, reader: TransferReader, gap?: number): boolean {
  const { store } = collab
  const handle = reader.handle()
  const record = handle ? desktopTransfers.get(handle.offerId) : undefined
  if (record?.source.app === AIWS_APP && CLIP_FORMAT in record.formats && record.scope?.workspaceId === store.session.workspaceId) {
    // Blocks of a canvas here: pictures as themselves; what the others say in words goes in as any text
    if (!record.items?.length || !record.items.every((item) => item.kind === 'zone-file')) return false
    void copiedPictures(store, record.offerId).then(({ ids, others }) => {
      tellOthers(store, others)
      if (ids.length > 0 && !view.isDestroyed) placeAssets(view, ids, gap)
    })
    return true
  }
  const refs = reader.contentRefs()
  if (refs) {
    const pictures = refs.items.filter((item) => item.kind === 'file' && isPicture({ type: item.hints.mime ?? '', name: zoneItemName(item) }))
    if (pictures.length === 0) return false
    const reading = store.notify('info', aiwsT('aiworkspace.canvas.transfer.reading', { name: pictures.map(zoneItemName).join(', ') }))
    readZoneItems(pictures).then(
      (files) => { if (!view.isDestroyed) addPictures(view, collab, files, { gap }) },
      (error: unknown) => store.notify('error', aiwsT('aiworkspace.canvas.transfer.readFailed', { reason: describeError(error) })),
    ).finally(() => store.dismissNotice(reading))
    return true
  }
  if (reader.files.length === 0) return false
  // a copied table or text comes with a picture of itself: the words are what was copied
  const said = reader.html ? words(new DOMParser().parseFromString(reader.html, 'text/html')) : (reader.text ?? '').trim()
  if (said || picturesTable(reader)) return false
  if (!reader.files.some(isPicture)) return false
  addPictures(view, collab, [...reader.files], { gap })
  return true
}

/** The slice of a paste with pictures in it; false: there are none, it goes in as any other. */
function placeSlice(view: EditorView, collab: RichTextCollab, slice: Slice, insert: (tr: Transaction, slice: Slice) => void): boolean {
  const { store } = collab
  if (remote > 0) store.notify('info', aiwsT('aiworkspace.richtext.picture.remote', { count: remote }))
  remote = 0
  if (waiting.size === 0) return false
  let marked = false
  slice.content.descendants((node) => { marked ||= waitingId(node) !== null; return !marked })
  if (!marked) { waiting.clear(); return false }
  const reason = newPictureReason(store, collab.entityId)
  const { tr } = view.state
  if (reason) {
    store.notify('info', reason)
    insert(tr, new Slice(withoutWaiting(slice.content), 0, 0))
    view.dispatch(tr.setMeta(STEP_META, true).scrollIntoView())
  } else {
    insert(tr, slice)
    const pictures = takeWaiting(tr)
    collab.pictures.add(view, pictures, tr.scrollIntoView())
  }
  waiting.clear()
  return true
}

export function pastePictures(view: EditorView, collab: RichTextCollab, event: ClipboardEvent, slice: Slice): boolean {
  if (!event.clipboardData || event.clipboardData.getData('text/html').includes('data-pm-slice')) return false
  const reader = readTransferEvent(event.clipboardData)
  if (takePictures(view, collab, reader)) { waiting.clear(); remote = 0; return true }
  if (reader.files.length > 0 && !reader.html && !reader.text) { tellOthers(collab.store, reader.files.map((file) => file.name)); return true }
  return placeSlice(view, collab, slice, (tr, content) => tr.replaceSelection(content))
}

/** The gap between two blocks of the text nearest to the pointer. */
export function gapAt(view: EditorView, event: { clientX: number; clientY: number }): number {
  const { doc } = view.state
  const box = view.dom.getBoundingClientRect()
  const x = Math.min(Math.max(event.clientX, box.left + 1), box.right - 1)
  const at = view.posAtCoords({ left: x, top: event.clientY })
  if (!at) return event.clientY < box.top + box.height / 2 ? 0 : doc.content.size
  const $pos = doc.resolve(at.inside >= 0 ? Math.max(at.pos, at.inside) : at.pos)
  const start = $pos.depth > 0 ? $pos.before(1) : $pos.nodeAfter ? $pos.pos : $pos.nodeBefore ? $pos.pos - $pos.nodeBefore.nodeSize : 0
  const node = doc.nodeAt(start)
  if (!node) return doc.content.size
  const dom = view.nodeDOM(start)
  const around = dom instanceof HTMLElement ? dom.getBoundingClientRect() : null
  return around && event.clientY < around.top + around.height / 2 ? start : start + node.nodeSize
}

/** Does a drag bring something this text may take between two blocks? */
export function dragsPicture(view: EditorView, transfer: DataTransfer | null): boolean {
  if (view.dragging) return ((view.dragging as { node?: NodeSelection }).node ?? view.state.selection) instanceof NodeSelection
  return transfer?.types.includes('Files') ?? false
}

export function dropPictures(view: EditorView, collab: RichTextCollab, event: DragEvent, slice: Slice): boolean {
  if (view.dragging) {
    // a picture or another object of this text: moved as the block it is, its id and the comments on it stay
    const dragged = (view.dragging as { node?: NodeSelection }).node ?? view.state.selection
    if (!(dragged instanceof NodeSelection) || dragged.$from.depth > 0 || view.state.doc.nodeAt(dragged.from) !== dragged.node) return false
    const tr = moveBlock(view.state, dragged.from, gapAt(view, event))
    if (tr) view.dispatch(tr.setMeta(STEP_META, true))
    return true
  }
  const reader = event.dataTransfer ? readTransferEvent(event.dataTransfer) : null
  if (!reader) return false
  const gap = gapAt(view, event)
  if (takePictures(view, collab, reader, gap)) { waiting.clear(); remote = 0; return true }
  return placeSlice(view, collab, slice, (tr, content) => tr.replaceRange(gap, gap, content))
}
