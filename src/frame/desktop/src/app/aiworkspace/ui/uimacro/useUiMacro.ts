/* A front-end macro as a button sees it: its contract, and what its Blocks hold when the button is pressed. */

import { useCallback } from 'react'
import type { UiBinding, UiContract, WishPayloadRead } from '../../api/types'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { uiOf } from './contract'
import { snapshotInstances, type InstanceSnapshot } from './instances'

export interface UiMacroRead { contract: UiContract | null }

export function useUiMacro(wishId: string | null): { data: UiMacroRead | undefined; error: string | null } {
  const store = useStore()
  const version = useVersion(`e:${wishId ?? ''}`)
  return useLoad<UiMacroRead>(useCallback(async () => {
    if (!wishId) return { contract: null }
    return { contract: uiOf((await store.session.read<WishPayloadRead>(wishId)).content.payload.program) }
  }, [store, wishId]), version)
}

export function snapshotOf(store: WorkspaceStore, contract: UiContract, binding: UiBinding): InstanceSnapshot {
  return snapshotInstances(store, Object.entries(contract.blocks ?? {}).flatMap(([name, spec]) => {
    const cellId = binding.blocks?.[name]?.cell_id
    return cellId ? [{ cellId, output: spec.kind === 'output' ? spec.output : undefined }] : []
  }))
}
