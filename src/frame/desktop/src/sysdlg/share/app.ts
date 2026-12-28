/** What an App may ask the share dialog for (`sysdlg.open('sysdlg/share', …)`, `buckyos.sysdlg-embed`), and what it learns. */

import { z } from 'zod'
import { isTransferableRef, type ShareDialogResult as AppShareResult } from 'buckyos/content'
import { shareParamsOf } from '../../app/content/share'
import type { ShareDialogParams, ShareDialogResult } from '../ShareDialog'

const sourceSchema = z.discriminatedUnion('kind', [
  z.object({ kind: z.literal('cyfs-path'), path: z.string().min(1).max(4096) }).strict().refine(isTransferableRef),
  z.object({ kind: z.literal('object-id'), objectId: z.string().min(1).max(512) }).strict().refine(isTransferableRef),
  z.object({ kind: z.literal('images'), objectIds: z.array(z.string().min(1).max(512).refine((objectId) => isTransferableRef({ kind: 'object-id', objectId }))).min(1).max(9) }).strict(),
  z.object({
    kind: z.literal('bucket'),
    bucketId: z.string().min(1).max(512),
    key: z.string().min(1).max(1024),
    version: z.number().int().min(0).max(Number.MAX_SAFE_INTEGER),
  }).strict(),
])

/** The App is untrusted: these bounds are the whole contract. */
const appShareParamsSchema = z.object({
  source: sourceSchema,
  title: z.string().max(200).optional(),
  caption: z.string().max(5000).optional(),
  preferred: z.enum(['link', 'messagehub', 'homestation']).optional(),
}).strict()

export function readAppShareParams(value: unknown): ShareDialogParams | null {
  const parsed = appShareParamsSchema.safeParse(value)
  if (!parsed.success) return null
  const { source, preferred } = parsed.data
  const title = parsed.data.title?.trim() || undefined
  const rest = { title, caption: parsed.data.caption?.trim() || undefined, preferred }
  switch (source.kind) {
    case 'object-id': return { source: { obj_id: source.objectId }, ...rest }
    case 'images': return { source: { obj_ids: source.objectIds }, ...rest }
    case 'bucket': return { source: { bucket_id: source.bucketId, key: source.key, version: source.version }, ...rest }
    case 'cyfs-path': {
      const params = shareParamsOf(source, '')
      return params && { source: params.source, ...rest }
    }
  }
}

export function appShareResult(result: ShareDialogResult | undefined): AppShareResult {
  if (result?.action === 'created') return { action: 'link', shareId: result.shareId }
  if (result?.action === 'handed_off') return { action: 'handed_off', shareId: result.shareId }
  return { action: 'cancelled' }
}
