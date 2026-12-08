/* "Import to AI Workspace…" for a message's attachments (TODO aiws-import-quick-entry §3, T4/T5): what someone sent
 * is theirs, not the viewer's — it is read here, through the message that carries it, as "Download to this device"
 * reads it (Q7), once the viewer has chosen where it goes; it becomes the workspace's own resource. A web picture and
 * a message not sent yet are not offered. */

import { AIWS_IMPORT_MAX_BYTES, AiwsImportNotFile, AiwsImportTooLarge, fetchWithin, type AiwsImportItem } from '../../aiwsImport'
import { extensionOf, mediaTypeFromExtension } from '../../preview/mediaTypes'
import { getObjectAccess, isLocalObjectId } from '../history/objectAccess'
import type { MessageObject } from '../model/msgobj'
import { knownReadyObject } from './objectCache'
import { messageAttachments, type MessageAttachment } from './source'

/** The attachments of `message` as files to import; empty when it has none that can be. */
export function attachmentImportItems(message: MessageObject, indexHint: number): AiwsImportItem[] {
  const access = getObjectAccess()
  if (!access) return []
  return messageAttachments(message, indexHint).flatMap((attachment) => importItemOf(attachment) ?? [])
}

function importItemOf(attachment: MessageAttachment): AiwsImportItem | null {
  const { objId, context, label } = attachment
  if (!objId || attachment.uri || isLocalObjectId(objId)) return null
  const known = knownReadyObject(attachment)?.info
  if (known && !known.isFile) return null
  const name = known?.name ?? label
  const mime = known?.mimeType ?? (mediaTypeFromExtension(extensionOf(name)) || undefined)
  return {
    name,
    mime,
    size: known?.size,
    read: async (signal) => {
      const access = getObjectAccess()
      if (!access) throw new Error('unavailable')
      const info = await access.describe(objId, context)
      if (!info.isFile) throw new AiwsImportNotFile()
      if (info.size !== undefined && info.size > AIWS_IMPORT_MAX_BYTES) throw new AiwsImportTooLarge()
      return fetchWithin(await access.contentUrl(objId, context), signal)
    },
  }
}
