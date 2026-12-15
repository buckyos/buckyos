import { useCallback } from 'react'
import { useEntity, useLoad, useStore, useVersion, useWriteAccess } from '../../state/hooks'
import type { CellPayload, Json, KeyedContent } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { aiwsT } from '../../i18n'
import { changedProps, setPropsOp } from '../blocks/ops'
import { submitDirectory } from './ops'
import { keep, targetOf, type PhotoConfig, type Picked } from './photos'

export async function changeWall(store: WorkspaceStore, id: string, change: (config: PhotoConfig) => PhotoConfig) {
  const { content } = await store.session.read<KeyedContent<CellPayload>>(id)
  const config = change((content.payload.config ?? {}) as PhotoConfig)
  await submitDirectory(store, 'wall:' + id, aiwsT('aiworkspace.directory.photo.wall'), [
    setPropsOp(id, 'config', changedProps(content.payload.config, config as Record<string,Json>), content.key_revs),
  ])
}

export async function pinUpload(store: WorkspaceStore, wall: {cellId: string; group: string}, directory: string, objectId?: string) {
  if (!objectId) throw new Error(aiwsT('aiworkspace.directory.saveFailed'))
  await changeWall(store,wall.cellId,(c) => {
    if (store.outline.get(c.source?.cell_id ?? wall.cellId)?.source_id !== directory) throw new Error(aiwsT('aiworkspace.directory.photo.bind'))
    return setOnWall(c, objectId, wall.group, true)
  })
}

export function setOnWall(config: PhotoConfig, object_id: string, group: string, add: boolean, patch?: Partial<Picked>) {
  const excluded = new Set(Array.isArray(config.wall_excluded) ? config.wall_excluded : [])
  const picks = Array.isArray(config.picks) ? config.picks : []
  if (add) excluded.delete(object_id)
  else excluded.add(object_id)
  return {
    ...config, ...(config.mobile_album || config.wall_excluded ? { wall_excluded: [...excluded] } : {}),
    picks: add ? keep(picks, { object_id, group, manual: true, ...patch }, config.mobile_album ? Infinity : targetOf(config))
      : picks.filter(p => p.object_id !== object_id),
  }
}

export function useAlbumWall(directory: string, cellId: string | undefined, saved: PhotoConfig) {
  const store = useStore()
  const linked = cellId && saved.mobile_album?.wall?.entity_id
  const id = linked || cellId || ''
  const cell = useEntity(id)
  const valid = !!cell && !cell.deleted && cell.view_type === 'directory' && cell.source_id === directory && cell.capabilities.includes('read')
  const access = useWriteAccess(cell)
  const version = useVersion('e:' + id)
  const load = useCallback(async () => linked && valid ? store.session.read<KeyedContent<CellPayload>>(linked) : null, [store,linked,valid])
  const { data, error } = useLoad(load, version)
  const payload = valid && !error && data?.entity_id === linked ? data?.content.payload : null
  const config = linked ? (payload?.source_ref?.entity_id === directory ? payload.config as PhotoConfig : null) : saved
  return { id, config: config ?? saved, enabled: valid && !!config?.wall, editable: valid && !!config?.wall && access.editable }
}
