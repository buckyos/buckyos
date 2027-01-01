import { useCallback, useState, useSyncExternalStore } from 'react'
import type { DelegatedMacro } from '../../api/types'
import { useLoad, useVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { commandDialogsOf, publishMacros } from './commandRuns'

export function useDelegatedMacro(store: WorkspaceStore, wishId: string, wanted: boolean) {
  const dialogs = commandDialogsOf(store)
  const changes = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.changes)
  const version = useVersion(`e:${wishId}`)
  const load = useCallback(async (): Promise<DelegatedMacro | null> => (wanted ? store.session.delegatedMacro('macro.get', { wish_id: wishId }) : null), [store, wishId, wanted])
  return useLoad(load, `${version}:${changes}`)
}

export interface MacroPublish { busy: boolean; error: string | null; publish: () => void }

/** Publish the macro as it is now: its commands are already allowed. */
export function useMacroPublish(store: WorkspaceStore, macro: DelegatedMacro | null | undefined): MacroPublish {
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const publish = () => {
    if (!macro || busy) return
    setBusy(true)
    setError(null)
    void publishMacros(store, [macro]).then((failures) => setError(failures[macro.wish_id] ?? null)).finally(() => setBusy(false))
  }
  return { busy, error, publish }
}
