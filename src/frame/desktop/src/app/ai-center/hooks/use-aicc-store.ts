import useSWR from 'swr'
import {
  createContext,
  useCallback,
  useContext,
  useMemo,
  useSyncExternalStore,
} from 'react'
import type {
  AICCMgr,
  AIStatus,
  LocalModel,
  ProviderView,
  RouteTrace,
  GlobalRoutingView,
  UsageEvent,
  UsageSummary,
  UsageTrendPoint,
} from '../../../api/aicc_mgr'
import type { ModelMetadata } from '../mock/types'

export const AICCStoreContext = createContext<AICCMgr>(null!)

export function useAICCStore(): AICCMgr {
  return useContext(AICCStoreContext)
}

function useStoreSnapshot() {
  const store = useAICCStore()
  return useSyncExternalStore(store.subscribe, store.getSnapshot)
}

export function useAIStatus(): AIStatus {
  return useStoreSnapshot().aiStatus
}

export function useProviders(): ProviderView[] {
  return useStoreSnapshot().providers
}

export function useProvider(id: string): ProviderView | undefined {
  const snapshot = useStoreSnapshot()
  return snapshot.providers.find((p) => p.config.id === id)
}

export function useUsageSummary(): UsageSummary {
  const store = useAICCStore()
  const subscribe = store.subscribe
  const getSummary = useCallback(() => store.getUsageSummary(), [store])
  return useSyncExternalStore(subscribe, getSummary)
}

export function useUsageTrend(granularity = 'day'): UsageTrendPoint[] {
  const store = useAICCStore()
  const subscribe = store.subscribe
  const getTrend = useCallback(() => store.getUsageTrend(granularity), [store, granularity])
  return useSyncExternalStore(subscribe, getTrend)
}

export function useUsageEvents(): UsageEvent[] {
  return useStoreSnapshot().usageEvents
}

export function useLocalModels(): LocalModel[] {
  return useStoreSnapshot().localModels
}

/** The models a usecase can be routed to: those of the enabled Providers and the local ones. */
export function usePickableModels(): ModelMetadata[] {
  const providers = useProviders()
  const local = useLocalModels()
  return useMemo(() => [...providers.filter((provider) => provider.config.enabled).flatMap((provider) => provider.inventory.models), ...local], [providers, local])
}

export function useGlobalRoutingView(): GlobalRoutingView {
  return useStoreSnapshot().routingView
}

/** Hard requirements of each usecase, for the model picker. */
export function useUsecaseRequirements() {
  return useStoreSnapshot().usecaseRequirements
}

export function useRouteTraces(): RouteTrace[] {
  return useStoreSnapshot().routeTraces
}

export function useRoutingState() {
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  return useSWR(['aicc-routing-state', store, version], () => store.getRoutingState(), { keepPreviousData: true })
}
