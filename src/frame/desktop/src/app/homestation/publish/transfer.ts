/* What a paste or drop brings into the composer (P6, 剪贴板规范 §2.1): files of this device (screenshots included),
 * Zone references, or one URL that may become a link card. */

import type { ZoneContent } from 'buckyos/content'
import { mayCarryContentRefs, transferTypes } from 'buckyos/transfer'
import { readTransferEvent } from '../../../transfer'

export interface ComposerTransfer {
  files: File[]
  zone: ZoneContent[]
  text: string | undefined
  /** The text is one http(s) address and nothing else. */
  url: string | null
}

const SINGLE_URL = /^https?:\/\/[^\s/]+\.[^\s]+$/i

export function readComposerTransfer(data: DataTransfer | null | undefined): ComposerTransfer {
  const reader = readTransferEvent(data)
  const refs = reader.contentRefs()
  const text = reader.text?.trim()
  return { files: reader.files, zone: refs?.items ?? [], text: reader.text, url: text && SINGLE_URL.test(text) ? text : null }
}

/** A drag the composer takes: files or Zone references (dragover only sees the types). */
export function acceptsDrag(data: DataTransfer | null | undefined): boolean {
  const types = transferTypes(data)
  return types.includes('files') || mayCarryContentRefs(types)
}
