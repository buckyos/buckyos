import { useCallback, useEffect } from 'react'
import type { KeyedContent, PresentationProps, ViewportPayload } from '../api/types'
import { useLoad, useVersion } from '../state/hooks'
import type { WorkspaceStore } from '../state/store'
import type { ResolvedStep } from './model'

export interface StepTarget { notes: string | null; caption: string | null; background: string | null }

const known = new WeakMap<WorkspaceStore, Map<string, StepTarget>>()

export async function readTarget(store: WorkspaceStore, step: ResolvedStep): Promise<StepTarget> {
  const payload = (await store.readBatched<KeyedContent<Record<string, unknown>>>(step.targetId)).content.payload
  const from = (step.kind === 'viewport' ? payload as unknown as ViewportPayload : payload.presentation ?? {}) as PresentationProps
  const target = { notes: from.notes ?? null, caption: from.caption ?? null, background: step.kind === 'frame' ? from.background ?? null : null }
  let targets = known.get(store)
  if (!targets) { targets = new Map(); known.set(store, targets) }
  targets.set(step.targetId, target)
  return target
}

/** Notes, caption and page background of a step's target, read from the store the stage shows. */
export function useTarget(store: WorkspaceStore, step: ResolvedStep | null): StepTarget | null {
  const id = step?.targetId ?? ''
  const version = useVersion(`e:${id}`)
  const load = useCallback(async () => (step ? { id, target: await readTarget(store, step) } : null),
    // eslint-disable-next-line react-hooks/exhaustive-deps -- the kind follows the id
    [store, id])
  const { data, error } = useLoad(load, `${id}:${version}`)
  useEffect(() => { if (error) known.get(store)?.delete(id) }, [error, store, id])
  if (!id || error) return null
  return data?.id === id ? data.target : known.get(store)?.get(id) ?? null
}
