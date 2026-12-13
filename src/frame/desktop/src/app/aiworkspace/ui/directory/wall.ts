import type { CellPayload, Json, KeyedContent } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { aiwsT } from '../../i18n'
import { changedProps, setPropsOp } from '../blocks/ops'
import { submitDirectory } from './ops'
import { keep, targetOf, type PhotoConfig } from './photos'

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
    return { ...c, picks: keep(c.picks ?? [], { object_id: objectId, group: wall.group, manual: true },targetOf(c)) }
  })
}
