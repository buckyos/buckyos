import { useCallback, useEffect, useRef, useSyncExternalStore } from 'react'
import useSWR from 'swr'
import { useDesktopUIStore } from '../../../models/DesktopUIDataModel'
import { useWindowScope } from '../../../desktop/windows/MobileNavContext'
import { useViewerIsAdmin } from '../../settings/hooks/use-viewer-is-admin'
import { getLocalModelsApi, LocalModelsError, type LocalModelsApi } from '../api/local-models'
import type { LmCatalogResult, LmDeployOptionsResult, LmEngineListResult, LmHardwareResult, LmModelListResult, LocalInstallFailure, LocalInstallTask, ModelCatalogRef } from '../datamodel/local-models'

export const LM_KEYS = {
  catalog: 'local-models:catalog',
  models: 'local-models:models',
  tasks: 'local-models:install-tasks',
  failures: 'local-models:install-failures',
  task: 'local-models:task',
  hardware: 'local-models:hardware',
  engines: 'local-models:engines',
  deployOptions: 'local-models:deploy-options',
} as const

export interface LocalModelsView {
  api: LocalModelsApi
  isAdmin: boolean | null
  /** `catalog.list` (administrators only); null until read or when it failed. */
  catalog: LmCatalogResult | null
  models: LmModelListResult | null
  tasks: LocalInstallTask[]
  /** Failed installs kept for Retry or Abandon (administrators); empty when the Zone does not report them. */
  failures: LocalInstallFailure[]
  loading: boolean
  error: LocalModelsError | null
  /** The service did not answer: deploying, loading and settings are unavailable. */
  unavailable: boolean
  refresh: () => Promise<void>
}

const subscribeVisibility = (listener: () => void) => {
  document.addEventListener('visibilitychange', listener)
  return () => document.removeEventListener('visibilitychange', listener)
}

/** The page is on screen: the document is not hidden and the window it is in is not minimized. */
function usePageShown(): boolean {
  const store = useDesktopUIStore()
  const windowId = useWindowScope()
  const visible = useSyncExternalStore(subscribeVisibility, () => document.visibilityState !== 'hidden')
  const minimized = useSyncExternalStore(store.subscribe, () => store.getSnapshot().runtime.windows.some((item) => item.id === windowId && item.state === 'minimized'))
  return visible && !minimized
}

/** Reads again at once when the page comes back on screen (polling only resumes after its interval). */
function useRefreshWhenShown(shown: boolean, refresh: () => void) {
  const was = useRef(shown)
  useEffect(() => {
    if (shown && !was.current) refresh()
    was.current = shown
  }, [shown, refresh])
}

const asError = (error: unknown) => (error ? (error instanceof LocalModelsError ? error : new LocalModelsError(String((error as Error)?.message ?? error), undefined, false)) : null)

/**
 * Installed model Apps (`model.list`, every signed-in user), the catalog of model Apps and their install tasks
 * (administrators). Shared SWR keys: the cards, the detail, the list and the panel read the same answers. Nothing is
 * polled while the page is off screen.
 */
export function useLocalModels(): LocalModelsView {
  const api = getLocalModelsApi()
  const isAdmin = useViewerIsAdmin()
  const shown = usePageShown()
  const models = useSWR(LM_KEYS.models, () => api.models(), { refreshInterval: shown ? 5000 : 0, revalidateOnFocus: shown, keepPreviousData: true, shouldRetryOnError: false })
  const catalog = useSWR(isAdmin ? LM_KEYS.catalog : null, () => api.catalog(), { refreshInterval: shown ? 30000 : 0, revalidateOnFocus: shown, keepPreviousData: true, shouldRetryOnError: false })
  const tasks = useSWR(isAdmin ? LM_KEYS.tasks : null, () => api.installTasks(), {
    refreshInterval: (data) => (!shown ? 0 : data?.length ? 2000 : 15000),
    revalidateOnFocus: shown,
    keepPreviousData: true,
    shouldRetryOnError: false,
  })
  const failures = useSWR(isAdmin ? LM_KEYS.failures : null, () => api.installFailures(), {
    refreshInterval: shown ? 15000 : 0,
    revalidateOnFocus: shown,
    keepPreviousData: true,
    shouldRetryOnError: false,
  })
  const { mutate: mutateModels } = models
  const { mutate: mutateCatalog } = catalog
  const { mutate: mutateTasks } = tasks
  const { mutate: mutateFailures } = failures

  // An install that ends puts the model App in the catalog's installed set and in the list, or in the failed ones.
  const taskIds = (tasks.data ?? []).map((task) => task.task_id).join(',')
  const previous = useRef(taskIds)
  useEffect(() => {
    if (previous.current && previous.current !== taskIds) {
      void mutateModels()
      void mutateCatalog()
      void mutateFailures()
    }
    previous.current = taskIds
  }, [taskIds, mutateModels, mutateCatalog, mutateFailures])

  const refresh = useCallback(async () => {
    await Promise.all([mutateModels(), mutateCatalog(), mutateTasks(), mutateFailures()])
  }, [mutateModels, mutateCatalog, mutateTasks, mutateFailures])
  useRefreshWhenShown(shown, useCallback(() => void refresh(), [refresh]))

  const error = asError(models.error) ?? asError(catalog.error)
  return {
    api,
    isAdmin,
    catalog: catalog.error ? null : catalog.data ?? null,
    models: models.error ? null : models.data ?? null,
    tasks: tasks.data ?? [],
    failures: failures.error ? [] : failures.data ?? [],
    loading: (models.isLoading && !models.data) || (isAdmin === true && catalog.isLoading && !catalog.data),
    error,
    unavailable: !!error?.unavailable,
    refresh,
  }
}

/** `hardware.get` and `engine.list`, read only while something shows them and the page is on screen. */
export function useLocalHardware(active: boolean) {
  const api = getLocalModelsApi()
  const shown = usePageShown()
  const options = { refreshInterval: shown ? 5000 : 0, revalidateOnFocus: shown, keepPreviousData: true, shouldRetryOnError: false }
  const hardware = useSWR<LmHardwareResult>(active ? LM_KEYS.hardware : null, () => api.hardware(), options)
  const engines = useSWR<LmEngineListResult>(active ? LM_KEYS.engines : null, () => api.engines(), options)
  const { mutate: mutateHardware } = hardware
  const { mutate: mutateEngines } = engines
  useRefreshWhenShown(shown, useCallback(() => {
    void mutateHardware()
    void mutateEngines()
  }, [mutateHardware, mutateEngines]))
  return { hardware, engines }
}

/** `deploy.options` of one catalog model, read when its detail opens (administrators). */
export function useDeployOptions(catalog: ModelCatalogRef, active: boolean) {
  const api = getLocalModelsApi()
  return useSWR<LmDeployOptionsResult>(active ? [LM_KEYS.deployOptions, catalog.driver, catalog.id] : null, () => api.deployOptions({ catalog }), {
    keepPreviousData: false,
    shouldRetryOnError: false,
    revalidateOnFocus: false,
  })
}
