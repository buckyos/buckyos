/* What a paste or drop brings into the composer (P6, 剪贴板规范 §2.1): files of this device (screenshots included),
 * Zone references, or one URL that may become a link card. */

import type { ZoneContent } from 'buckyos/content'
import { mayCarryContentRefs, transferTypes } from 'buckyos/transfer'
import { extensionOf, mediaTypeFromExtension } from '../../../components/preview/mediaTypes'
import { picturesTable, readTransferEvent } from '../../../transfer'

export interface ComposerTransfer {
  files: File[]
  zone: ZoneContent[]
  /** The words to type in; beside Zone references, only those copied with the files (never the files' names). */
  text: string | undefined
  /** The text is one http(s) address and nothing else. */
  url: string | null
}

const SINGLE_URL = /^https?:\/\/[^\s/]+\.[^\s]+$/i

/** References as posts take them: one that came as a link (`obj://…` in HTML) has its object ID in the address and its
 * type in the name only. */
export const postableItems = (items: ZoneContent[]): ZoneContent[] => items.map((item) => {
  const objId = item.objId ?? (item.source.kind === 'object-id' && !item.source.innerPath ? item.source.objectId : undefined)
  const mime = item.hints.mime ?? mediaTypeFromExtension(extensionOf(item.hints.name))
  return { ...item, ...(objId ? { objId } : {}), hints: { ...item.hints, ...(mime ? { mime } : {}) } }
})

export function readComposerTransfer(data: DataTransfer | null | undefined): ComposerTransfer {
  const reader = readTransferEvent(data)
  const refs = reader.contentRefs()
  const text = reader.text?.trim()
  return {
    // the picture a spreadsheet adds to its cells is not a file of its own
    files: picturesTable(reader) ? [] : reader.files, zone: postableItems(refs?.items ?? []), text: refs ? refs.text : reader.text,
    url: text && SINGLE_URL.test(text) ? text : null,
  }
}

/** A drag the composer takes: files or Zone references (dragover only sees the types). */
export function acceptsDrag(data: DataTransfer | null | undefined): boolean {
  const types = transferTypes(data)
  return types.includes('files') || mayCarryContentRefs(types)
}
