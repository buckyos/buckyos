/* The one address "Copy …" gives for a preview source (TODO #798 §3 F): named by what it is, never "path / object id". */
import { copyPathText } from '../../app/filebrowser/data/urls'
import { extensionRefField, isBlobRef, isBucketObjectRef, isCyfsPathRef, isObjectIdRef, type ContentRef } from './types'

export type SourceAddress = { kind: 'path' | 'object-id' | 'link'; text: string }

/** A Zone path (an archive member's included), an object ID, or a link. None for a file of this device. */
export function sourceAddressOf(ref: ContentRef): SourceAddress | null {
  if (isCyfsPathRef(ref)) return { kind: 'path', text: copyPathText(ref.path.replace(/^(cyfs|dfs):\/\//, '/').replace(/^\/\//, '/')) }
  if (isObjectIdRef(ref)) {
    if (!ref.innerPath) return { kind: 'object-id', text: ref.objectId }
    return { kind: 'path', text: `obj://${ref.objectId}${ref.innerPath.split('/').filter(Boolean).map((s) => `/${encodeURIComponent(s)}`).join('')}` }
  }
  if (isBucketObjectRef(ref)) return { kind: 'link', text: ref.url }
  if (isBlobRef(ref)) return null
  const reference = extensionRefField(ref, 'reference')
  if (!reference) return null
  return { kind: /^[a-z][a-z0-9+.-]*:\/\//i.test(reference) ? 'link' : 'object-id', text: reference }
}


/** "Copy path", "Copy object ID" or "Copy link". */
export function copyAddressLabel(kind: SourceAddress['kind'], t: (key: string, fallback?: string) => string): string {
  return kind === 'path' ? t('delivery.copyPath', 'Copy path') : kind === 'object-id' ? t('delivery.copyObjectId', 'Copy object ID') : t('delivery.copyLink', 'Copy link')
}
