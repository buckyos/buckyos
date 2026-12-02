/* The management side of App Service (TODO U0): which implementation runs, and the hooks the pages use. A task started
 * here (lifecycle, uninstall, rollback) is followed by this module, not by a page: it keeps going when the page is left,
 * and what happens after it (refreshing the App list, revoking a garden's grant) still happens. */

import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import { isMockRuntime } from '../../../runtime'
import { isPrivilegedUserType } from '../../../api/user_type'
import { useCurrentUser } from '../../../presentation/currentUser'
import { getSharedAppServiceStore, useAppServiceStore } from '../hooks/use-app-service-store'
import { mockManagement } from './mock'
import { realManagement } from './real'
import type { AppManagementOps, AppManagementState, AppTaskState, AppTaskView } from './types'

export * from './types'

export function getAppManagement(): AppManagementOps {
  return isMockRuntime() ? mockManagement : realManagement
}

export const errorText = (error: unknown): string =>
  error instanceof Error ? error.message : typeof error === 'string' ? error : String(error ?? '')

/** Whether the signed-in account is a Zone administrator: the prototype's simulated role, else the account type. */
export function useManagementAccess(): { isAdmin: boolean; known: boolean } {
  const store = useAppServiceStore()
  const user = useCurrentUser()
  if (isMockRuntime()) return { isAdmin: store.scope.role === 'admin', known: true }
  return { isAdmin: isPrivilegedUserType(user?.userType), known: user !== null }
}

/** The management state of one App, read again when `revision` changes and on `reload`. */
export function useAppManagementState(appInstanceId: string | null, revision: unknown) {
  const [state, setState] = useState<AppManagementState | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [nonce, setNonce] = useState(0)
  useEffect(() => {
    if (!appInstanceId) return
    let active = true
    getAppManagement().state(appInstanceId).then(
      (next) => {
        if (!active) return
        setState(next)
        setError(null)
      },
      (failure) => { if (active) setError(errorText(failure)) },
    )
    return () => { active = false }
  }, [appInstanceId, revision, nonce])
  const reload = useCallback(() => setNonce((value) => value + 1), [])
  return { state, error, reload }
}

// ── Followed operations ──

export type FollowedKind = 'start' | 'stop' | 'restart' | 'uninstall' | 'rollback'

export interface FollowedOperation {
  appInstanceId: string
  kind: FollowedKind
  taskId: string | null
  state: AppTaskState
  error: string | null
}

const followed = new Map<string, FollowedOperation>()
const listeners = new Set<() => void>()
let revision = 0
const emit = () => {
  revision += 1
  listeners.forEach((listener) => listener())
}
const subscribe = (listener: () => void) => {
  listeners.add(listener)
  return () => { listeners.delete(listener) }
}

const POLL_MS = 1500
const FOLLOW_LIMIT_MS = 10 * 60_000

function put(operation: FollowedOperation) {
  followed.set(operation.appInstanceId, operation)
  emit()
}

/** Follows the task of an operation on an App until it ends; `onDone` runs once with how it ended. */
export function followTask(appInstanceId: string, kind: FollowedKind, taskId: string, onDone?: (state: AppTaskState) => void | Promise<void>) {
  put({ appInstanceId, kind, taskId, state: 'running', error: null })
  const started = Date.now()
  const tick = async () => {
    if (followed.get(appInstanceId)?.taskId !== taskId) return
    let state: AppTaskState = 'running'
    try {
      state = await getAppManagement().taskState(taskId)
    } catch {
      state = 'running'
    }
    if (state === 'running' || state === 'waiting' || state === 'unknown') {
      if (Date.now() - started < FOLLOW_LIMIT_MS) {
        window.setTimeout(() => { void tick() }, POLL_MS)
        return
      }
      state = 'unknown'
    }
    put({ appInstanceId, kind, taskId, state, error: null })
    if (!isMockRuntime()) void getSharedAppServiceStore().refreshRealApps()
    try {
      await onDone?.(state)
    } catch (error) {
      console.warn('app-service: after-task step failed', error)
    }
  }
  window.setTimeout(() => { void tick() }, POLL_MS)
}

/** An operation that ended before it had a task: the call itself was refused. */
export function failOperation(appInstanceId: string, kind: FollowedKind, error: unknown) {
  put({ appInstanceId, kind, taskId: null, state: 'failed', error: errorText(error) })
}

/** An operation that completes without a task (the prototype's start and stop). */
export function clearOperation(appInstanceId: string) {
  if (followed.delete(appInstanceId)) emit()
}

export function useFollowedOperation(appInstanceId: string | null): FollowedOperation | null {
  useSyncExternalStore(subscribe, () => revision, () => revision)
  return appInstanceId ? followed.get(appInstanceId) ?? null : null
}

// ── The task bar of the home page ──

const TASK_POLL_ACTIVE_MS = 4000
const TASK_POLL_IDLE_MS = 15_000

/** App tasks for the home page: the prototype's follow its store; on a Zone they are polled while the page is shown. */
export function useAppTasks(): AppTaskView[] {
  const store = useAppServiceStore()
  const [tasks, setTasks] = useState<AppTaskView[]>([])
  const opsRevision = useSyncExternalStore(subscribe, () => revision, () => revision)
  const storeRevision = store.getRevision()
  useEffect(() => {
    let active = true
    let timer = 0
    const load = async () => {
      let next: AppTaskView[] = []
      try {
        next = await getAppManagement().tasks()
      } catch (error) {
        console.warn('app-service: task list failed', error)
      }
      if (!active) return
      setTasks(next)
      const busy = next.some((task) => task.state === 'running' || task.state === 'waiting')
      timer = window.setTimeout(() => { void load() }, busy ? TASK_POLL_ACTIVE_MS : TASK_POLL_IDLE_MS)
    }
    void load()
    return () => {
      active = false
      window.clearTimeout(timer)
    }
  }, [storeRevision, opsRevision])
  return tasks
}
