import { useEffect, useMemo, useState } from 'react'
import type { AssetContent } from '../../api/types'
import { useEntity, useStore } from '../../state/hooks'

export function usePicture(id?: string) {
  const store = useStore()
  const [image, setImage] = useState<{ key: object; url: string }>()
  const entity = useEntity(id ?? '')
  const revision = entity?.type_id === 'buckyos.asset-ref' && !entity.deleted && entity.capabilities.includes('read')
    ? id + ':' + entity.content_rev : undefined
  const key = useMemo(() => revision ? { revision } : undefined, [revision])
  useEffect(() => {
    if (!key || !id || typeof id !== 'string') return
    let active = true
    let src = ''
    void store.readBatched<AssetContent>(id).then(async (read) => {
      const file = read.content.payload
      if (read.type_id !== 'buckyos.asset-ref' || !['image/svg+xml', 'image/webp', 'image/png', 'image/jpeg', 'image/gif'].includes(file.media_type ?? '') || (file.size ?? Infinity) > 524288) return
      if (!active) return
      let url
      if (store.session.sessionId === 'print') {
        url = await store.session.assetStreamUrl(file.object_id)
      } else {
        const blob = await store.session.fetchAsset(file.object_id)
        if (!active || blob.size > 524288) return
        url = src = URL.createObjectURL(blob.slice(0, blob.size, file.media_type))
      }
      if (!active || !url) return
      const picture = new Image()
      picture.src = url
      await picture.decode()
      if (active) setImage({ key, url })
    }).catch(() => undefined)
    return () => { active = false; if (src) URL.revokeObjectURL(src) }
  }, [id, store, key])
  return key && image?.key === key ? `url("${image.url}")` : undefined
}
