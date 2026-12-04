import { useCallback, useEffect, useRef } from 'react'
import useSWR from 'swr'
import { useViewerIsAdmin } from '../../settings/hooks/use-viewer-is-admin'
import { getLocalModelsApi, LocalModelsError, type LocalModelsApi } from '../api/local-models'
import type { LmCatalogResult, LmDeployOptionsResult, LmEngineListResult, LmHardwareResult, LmModelListResult, LocalInstallTask, ModelCatalogRef } from '../datamodel/local-models'

export const LM_KEYS = {
  catalog: 'local-models:catalog',
  models: 'local-models:models',
  tasks: 'local-models:install-tasks',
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
  loading: boolean
  error: LocalModelsError | null
  /** The service did not answer: deploying, loading and settings are unavailable. */
  unavailable: boolean
  refresh: () => Promise<void>
}

const asError = (error: unknown) => (error ? (error instanceof LocalModelsError ? error : new LocalModelsError(String((error as Error)?.message ?? error), undefined, false)) : null)

/**
 * Installed model Apps (`model.list`, every signed-in user), the catalog of model Apps and their install tasks
 * (administrators). Shared SWR keys: the cards, the detail, the list and the panel read the same answers.
 */
export function useLocalModels(): LocalModelsView {
  const api = getLocalModelsApi()
  const isAdmin = useViewerIsAdmin()
  const models = useSWR(LM_KEYS.models, () => api.models(), { refreshInterval: 5000, keepPreviousData: true, shouldRetryOnError: false })
  const catalog = useSWR(isAdmin ? LM_KEYS.catalog : null, () => api.catalog(), { refreshInterval: 30000, keepPreviousData: true, shouldRetryOnError: false })
  const tasks = useSWR(isAdmin ? LM_KEYS.tasks : null, () => api.installTasks(), {
    refreshInterval: (data) => (data?.length ? 2000 : 15000),
    keepPreviousData: true,
    shouldRetryOnError: false,
  })
  const { mutate: mutateModels } = models
  const { mutate: mutateCatalog } = catalog
  const { mutate: mutateTasks } = tasks

  // An install that ends puts the model App in the catalog's installed set and in the list.
  const taskIds = (tasks.data ?? []).map((task) => task.task_id).join(',')
  const previous = useRef(taskIds)
  useEffect(() => {
    if (previous.current && previous.current !== taskIds) {
      void mutateModels()
      void mutateCatalog()
    }
    previous.current = taskIds
  }, [taskIds, mutateModels, mutateCatalog])

  const refresh = useCallback(async () => {
    await Promise.all([mutateModels(), mutateCatalog(), mutateTasks()])
  }, [mutateModels, mutateCatalog, mutateTasks])

  const error = asError(models.error) ?? asError(catalog.error)
  return {
    api,
    isAdmin,
    catalog: catalog.error ? null : catalog.data ?? null,
    models: models.error ? null : models.data ?? null,
    tasks: tasks.data ?? [],
    loading: (models.isLoading && !models.data) || (isAdmin === true && catalog.isLoading && !catalog.data),
    error,
    unavailable: !!error?.unavailable,
    refresh,
  }
}

/** `hardware.get` and `engine.list`, read only while something shows them. */
export function useLocalHardware(active: boolean) {
  const api = getLocalModelsApi()
  const hardware = useSWR<LmHardwareResult>(active ? LM_KEYS.hardware : null, () => api.hardware(), { refreshInterval: 5000, keepPreviousData: true, shouldRetryOnError: false })
  const engines = useSWR<LmEngineListResult>(active ? LM_KEYS.engines : null, () => api.engines(), { refreshInterval: 5000, keepPreviousData: true, shouldRetryOnError: false })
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
