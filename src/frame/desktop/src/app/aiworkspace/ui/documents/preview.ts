/* What a document (a rich text) is called and starts with, without an editor: its card on a canvas, its label where the
 * canvas is too small to read, the row over an opened one. Made from one read of the text, kept per version. */

import type { AstNode, EntityEnvelope } from '../../api/types'
import { aiwsT } from '../../i18n'
import { perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import type { RenderContext } from '../blocks/registry'

export interface DocumentPreview {
  /** The first heading with words in it, else the first line. */
  title: string
  /** The first lines, the title's included. */
  lines: string[]
  /** The assets shown in the text, in its order. */
  pictures: string[]
}

const TITLE_LENGTH = 80
const SUMMARY_LENGTH = 400
const MAX_PICTURES = 12
const LINES = new Set(['paragraph', 'heading', 'code_block'])

const cut = (text: string) => [...text].slice(0, TITLE_LENGTH).join('')
const plain = (text: string) => text.replace(/\s+/g, ' ').trim()
/** A line as a title. */
export const titleIn = (text: string) => cut(plain(text))

/** `called` names what a link without words of its own leads to. */
export function previewOf(content: AstNode, called: (id: string) => string): DocumentPreview {
  const lines: string[] = []
  const pictures: string[] = []
  let heading = ''
  let length = 0
  const words = (node: AstNode): string => node.text ?? (node.type === 'object_link' ? String(node.attrs?.label || called(String((node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id ?? ''))) : (node.content ?? []).map(words).join(node.type === 'hard_break' ? ' ' : ''))
  const walk = (node: AstNode) => {
    if (LINES.has(node.type)) {
      if (heading && length >= SUMMARY_LENGTH) return
      const line = plain(words(node))
      if (!line) return
      if (node.type === 'heading') heading ||= cut(line)
      if (length < SUMMARY_LENGTH) { lines.push(line.slice(0, SUMMARY_LENGTH)); length += line.length }
      return
    }
    const id = node.type === 'image' ? (node.attrs?.ref as { entity_id?: string } | undefined)?.entity_id : undefined
    if (id && pictures.length < MAX_PICTURES && !pictures.includes(id)) pictures.push(id)
    node.content?.forEach(walk)
  }
  walk(content)
  return { title: heading || cut(lines[0] ?? ''), lines, pictures }
}

/** The lines below `title`, which is not said twice. */
export function summaryOf(preview: DocumentPreview, title: string): string {
  const at = preview.lines.findIndex((line) => line === title || cut(line) === title)
  const rest = at < 0 ? '' : preview.lines[at].slice(title.length)
  return plain([...preview.lines.slice(0, Math.max(at, 0)), rest, ...preview.lines.slice(at + 1)].join(' ')).slice(0, SUMMARY_LENGTH)
}

export const previews = perWorkspace(() => new Map<string, { version: number; preview: DocumentPreview }>())

export const readableSource = (source: EntityEnvelope | undefined): source is EntityEnvelope => Boolean(source && !source.deleted && !source.path_only && source.capabilities.includes('read'))

/** What is known of a document without reading it. */
export function knownPreview(store: WorkspaceStore, id: string): DocumentPreview | null {
  if (readableSource(store.outline.get(id))) return previews(store).get(id)?.preview ?? null
  previews(store).delete(id)
  return null
}

/** The names the core gives what has no title, copies of them numbered. */
const COUNTED = /^(doc|richtext)-[1-9]\d*( \d+)*$/
/** The name someone gave a document. */
export const chosenName = (source: EntityEnvelope | undefined) => (source?.name && !COUNTED.test(source.name) ? source.name : '')

/** The title given to a document: where it is shown, else its own. */
export function givenTitle(cell: EntityEnvelope | null | undefined, source: EntityEnvelope | undefined): string {
  return cell?.title?.trim() || source?.title?.trim() || chosenName(source)
}

/** What a document is called, as far as it is known without reading it. */
export function documentTitle(store: WorkspaceStore, cell: EntityEnvelope | null | undefined, source: EntityEnvelope | undefined): string {
  return givenTitle(cell, source) || (source && knownPreview(store, source.entity_id)?.title) || aiwsT('aiworkspace.documents.untitled')
}

/** This Block shows its document as a card. */
export const isCard = (context: Pick<RenderContext, 'payload'>) => context.payload.config?.display === 'card'
