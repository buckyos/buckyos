import { useEffect, useState } from 'react'
import { AICCStoreContext } from './hooks/use-aicc-store'
import { createAICCMgr, SN_PROVIDER_CHANGED } from '../../api/aicc_mgr'
import { AICenterShell } from './components/layout/AICenterShell'
import type { AICenterPage } from './components/layout/Sidebar'
import { HomePage } from './HomePage'
import { UsagePage } from './UsagePage'
import { ProvidersPage } from './ProvidersPage'
import { AddProviderPage } from './AddProviderPage'
import { ModelsPage } from './ModelsPage'
import { RoutingManagementPage } from './RoutingManagementPage'
import { RoutingAssignmentsPage } from './RoutingAssignmentsPage'
import { PlaygroundPage } from './PlaygroundPage'
import { PoliciesPage, type PolicyIntent } from './PoliciesPage'
import { PricesPage } from './PricesPage'
import { CreditPage } from './CreditPage'
import { ApiTokensPage } from './ApiTokensPage'
import { aiCenterLaunchSchema } from './launch'
import type { AppContentLoaderProps } from '../types'

interface PolicyIntentState {
  intent: PolicyIntent | null
  setIntent: (intent: PolicyIntent | null) => void
}

interface UsageIntentState {
  fallbackOnly: boolean
  setFallbackOnly: (value: boolean) => void
}

/** A local model on its way from the Models page to Routing management, to choose its usecases. */
interface RoutingIntentState {
  model: string | null
  setModel: (model: string | null) => void
}

function PageRouter({ page, navigate, policy, usage, routing }: {
  page: AICenterPage
  navigate: (p: AICenterPage) => void
  policy: PolicyIntentState
  usage: UsageIntentState
  routing: RoutingIntentState
}) {
  const setPolicy = (intent: PolicyIntent) => {
    policy.setIntent(intent)
    navigate('policies')
  }
  const openSwitches = () => {
    usage.setFallbackOnly(true)
    navigate('usage')
  }
  const useModel = (model: string) => {
    routing.setModel(model)
    navigate('routing')
  }
  switch (page) {
    case 'home':
      return <HomePage navigate={navigate} onSetPolicy={setPolicy} onOpenSwitches={openSwitches} />
    case 'usage':
      return <UsagePage onSetPolicy={setPolicy} fallbackOnly={usage.fallbackOnly} onIntentConsumed={() => usage.setFallbackOnly(false)} />
    case 'policies':
      return <PoliciesPage intent={policy.intent} onIntentConsumed={() => policy.setIntent(null)} />
    case 'prices':
      return <PricesPage />
    case 'credit':
      return <CreditPage />
    case 'api-tokens':
      return <ApiTokensPage onOpenPolicies={() => navigate('policies')} onSetPolicy={setPolicy} onOpenCredit={() => navigate('credit')} />
    case 'providers':
      return <ProvidersPage navigate={navigate} />
    case 'providers/add':
      return <AddProviderPage navigate={navigate} />
    case 'models':
      return <ModelsPage navigate={navigate} onUseModel={useModel} />
    case 'playground':
      return null
    case 'routing':
      return <RoutingManagementPage pickModel={routing.model} onPickConsumed={() => routing.setModel(null)} />
    case 'routing-assignments':
      return <RoutingAssignmentsPage onManageRoutes={() => navigate('routing')} />
    default:
      return <HomePage navigate={navigate} onSetPolicy={setPolicy} onOpenSwitches={openSwitches} />
  }
}

export function AICenterAppPanel({ launch }: AppContentLoaderProps) {
  const parsed = aiCenterLaunchSchema.safeParse(launch?.payload)
  const [store] = useState(() => createAICCMgr())
  const [policyIntent, setPolicyIntent] = useState<PolicyIntent | null>(null)
  const [fallbackOnly, setFallbackOnly] = useState(false)
  const [routingModel, setRoutingModel] = useState<string | null>(null)

  useEffect(() => {
    const refresh = () => void store.refresh().catch(error => console.warn('AICC inventory refresh failed', error))
    refresh()
    window.addEventListener(SN_PROVIDER_CHANGED, refresh)
    return () => window.removeEventListener(SN_PROVIDER_CHANGED, refresh)
  }, [store])

  return (
    <AICCStoreContext.Provider value={store}>
      <AICenterShell key={launch?.requestId ?? 'default'} initialPage={parsed.success ? parsed.data.page : undefined}>
        {(page, navigate) => <>
          <PageRouter page={page} navigate={navigate} policy={{ intent: policyIntent, setIntent: setPolicyIntent }} usage={{ fallbackOnly, setFallbackOnly }} routing={{ model: routingModel, setModel: setRoutingModel }} />
          <div hidden={page !== 'playground'}><PlaygroundPage active={page === 'playground'} /></div>
        </>}
      </AICenterShell>
    </AICCStoreContext.Provider>
  )
}
