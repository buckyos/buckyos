import { useCallback, useSyncExternalStore } from 'react'
import type { DelegatedMacro } from '../../api/types'
import { useLoad, useVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { commandDialogsOf } from './commandRuns'

export function useDelegatedMacro(store: WorkspaceStore, wishId: string, wanted: boolean) {
  const dialogs = commandDialogsOf(store)
  const changes = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.changes)
  const version = useVersion(`e:${wishId}`)
  const load = useCallback(async (): Promise<DelegatedMacro | null> => (wanted ? store.session.delegatedMacro('macro.get', { wish_id: wishId }) : null), [store, wishId, wanted])
  return useLoad(load, `${version}:${changes}`)
}
