import { useCallback, useEffect, useRef, useState } from 'react'
import { ServiceFailure } from '../../api/client'
import { describeError } from '../../api/session'
import type { Json, PreparedCommandRun } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import { prepareRun, type CommandRunRequest } from './commandRuns'

export interface PreparationFailure { text: string; code?: string }
export interface Preparation {
  prepared: PreparedCommandRun | null
  params: Record<string, Json>
  runtime: string | null
  preparing: boolean
  failure: PreparationFailure | null
  fail: (failure: PreparationFailure | null) => void
  again: () => Promise<void>
  setParam: (name: string, value: Json) => void
  setRuntime: (runtime: string) => void
}

/** What a run needs before it starts, asked of the service again after each choice: the parameters with what they may be,
 * the machine, and what is still missing. */
export function usePreparation(store: WorkspaceStore, request: Pick<CommandRunRequest, 'wishId' | 'options' | 'trial'>, start: { params: Record<string, Json>; runtime?: string | null; prepared?: PreparedCommandRun | null }): Preparation {
  const [prepared, setPrepared] = useState(start.prepared ?? null)
  const [params, setParams] = useState(start.params)
  const [runtime, setRuntime] = useState(start.runtime ?? null)
  const [preparing, setPreparing] = useState(!start.prepared)
  const [failure, fail] = useState<PreparationFailure | null>(null)
  const asked = useRef(0)
  const ask = useCallback(async (nextParams: Record<string, Json>, nextRuntime: string | null) => {
    const turn = ++asked.current
    try {
      const next = await prepareRun(store, request, nextParams, nextRuntime)
      if (asked.current === turn) setPrepared(next)
    } catch (e) {
      if (asked.current === turn) {
        fail({ text: describeError(e), code: e instanceof ServiceFailure ? e.subCode : undefined })
        setPrepared((old) => (old ? { ...old, confirm_token: undefined } : null))
      }
    } finally {
      if (asked.current === turn) setPreparing(false)
    }
  }, [store, request])
  const prepare = (nextParams: Record<string, Json>, nextRuntime: string | null) => {
    setPreparing(true)
    fail(null)
    return ask(nextParams, nextRuntime)
  }
  const first = useRef(!start.prepared)
  useEffect(() => {
    if (!first.current) return
    first.current = false
    queueMicrotask(() => void ask(params, runtime))
  })
  return {
    prepared, params, runtime, preparing, failure, fail,
    again: () => prepare(params, runtime),
    setParam: (name, value) => {
      const next = { ...params }
      if (value === '' || value === null) delete next[name]
      else next[name] = value
      setParams(next)
      void prepare(next, runtime)
    },
    setRuntime: (next) => {
      setRuntime(next || null)
      void prepare(params, next || null)
    },
  }
}
