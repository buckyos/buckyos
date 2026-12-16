import { ShareError, type ShareRequest, type ShareStatus } from 'buckyos/content'
import { decodeText } from '../fs/codec.ts'
export interface SharedDocument { text: string; name?: string }
/** Each shared text and text file becomes a document of its own. */
export async function sharedDocuments(share: ShareRequest): Promise<SharedDocument[]> {
  const documents: SharedDocument[] = []
  for (const item of share.items) {
    if (item.kind === 'text') documents.push({ text: item.text })
    else if (item.kind === 'link') documents.push({ text: [item.title, item.text, item.url].filter(Boolean).join('\n') })
    else documents.push({ text: decodeText(new Uint8Array(await (await item.read()).arrayBuffer())).text, name: item.name })
  }
  return documents
}
export function shareErrorKey(error: unknown): string {
  if (error instanceof ShareError) return error.code === 'expired' ? 'shareExpired' : 'shareFailed'
  return error instanceof Error ? error.message : String(error)
}
/** A share is finished when each of its documents was saved (`true`) or closed unsaved (`false`). */
export function shareStatus(saved: ReadonlyArray<boolean | undefined>): ShareStatus | undefined {
  if (saved.includes(undefined)) return undefined
  return saved.includes(true) ? 'done' : 'canceled'
}
