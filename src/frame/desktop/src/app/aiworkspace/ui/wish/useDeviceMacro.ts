import { useCallback, useSyncExternalStore } from 'react'
import type { DeviceMacro } from '../../api/types'
import { useLoad, useVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { deviceDialogsOf } from './deviceRuns'

export function useDeviceMacro(store: WorkspaceStore, wishId: string, wanted: boolean) {
  const dialogs = deviceDialogsOf(store)
  const changes = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.changes)
  const version = useVersion(`e:${wishId}`)
  const load = useCallback(async (): Promise<DeviceMacro | null> => (wanted ? store.session.deviceMacro('macro.get', { wish_id: wishId }) : null), [store, wishId, wanted])
  return useLoad(load, `${version}:${changes}`)
}
