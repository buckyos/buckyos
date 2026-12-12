/**
 * NFSP rating source: nfs-server `rating.get` / `rating.set` by DFS path.
 * The server anchors a rating on the file's content, so the same photo
 * rated in an AI workspace shows the same rating here.
 */

import { registerRatingSource } from '../ratings'
import type { Rating } from '../ratings'
import { ensureSession, nfspClient } from './client'

export function registerNfspRatingSource() {
  return registerRatingSource({
    async get(paths) {
      await ensureSession()
      const { items } = await nfspClient().raw.ratingGet({ ats: paths })
      const out = new Map<string, Rating | null>()
      items.forEach((item, index) => {
        if ('anchor' in item) out.set(paths[index], item.mine)
      })
      return out
    },
    async set(path, value) {
      await ensureSession()
      return (await nfspClient().raw.ratingSet(path, value)).mine
    },
  })
}
