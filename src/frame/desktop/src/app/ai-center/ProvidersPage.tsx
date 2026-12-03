import { useCallback, useEffect, useRef, useState } from 'react'
import { useMediaQuery } from '@mui/material'
import { useFormFactor } from '../../models/DesktopUIDataModel'
import { useI18n } from '../../i18n/provider'
import { useProviders, useGlobalRoutingView } from './hooks/use-aicc-store'
import { ProviderList } from './components/providers/ProviderList'
import { ProviderDetailPanel } from './components/providers/ProviderDetailPanel'
import { ConfigFeedStatusCard } from './components/home/ConfigFeedStatusCard'
import { EmptyState } from './components/shared/EmptyState'
import { Plug } from 'lucide-react'
import type { AICenterPage } from './components/layout/Sidebar'

interface ProvidersPageProps {
  navigate: (page: AICenterPage) => void
}

export function ProvidersPage({ navigate }: ProvidersPageProps) {
  const { t } = useI18n()
  const providers = useProviders()
  const routingView = useGlobalRoutingView()
  const isMobile = useFormFactor() === 'mobile'
  // Only how the desktop split is laid out; phone or desktop is the shell's call.
  const isCompactDesktop = useMediaQuery('(max-width: 1100px)') && !isMobile
  const [selectedId, setSelectedId] = useState<string | null>(
    providers.length > 0 ? providers[0].config.id : null,
  )
  // Mobile: detail view shown when a provider is selected and user tapped it
  const [showMobileDetail, setShowMobileDetail] = useState(false)
  const mobileListRef = useRef<HTMLDivElement | null>(null)
  const mobileListScrollTop = useRef(0)

  const selectedProvider = providers.find((p) => p.config.id === selectedId)
  const closeMobileDetail = useCallback(() => setShowMobileDetail(false), [])

  useEffect(() => {
    if (!isMobile || showMobileDetail) return
    const node = mobileListRef.current
    if (!node) return
    node.scrollTop = mobileListScrollTop.current
  }, [isMobile, showMobileDetail])

  if (providers.length === 0) {
    return (
      <div className="mx-auto max-w-3xl">
        <EmptyState
          icon={<Plug size={48} />}
          title={t('aiCenter.providers.noProviders', 'No providers configured')}
          action={{
            label: t('aiCenter.providers.addProvider', 'Add Provider'),
            onClick: () => navigate('providers/add'),
          }}
        />
        <div data-testid="aicenter-provider-global-settings">
          <ConfigFeedStatusCard />
        </div>
      </div>
    )
  }

  if (isMobile) {
    if (showMobileDetail && selectedProvider) {
      return (
        <div>
          <ProviderDetailPanel
            provider={selectedProvider}
            routingWeight={routingView.provider_weights[selectedProvider.config.provider_instance_name] ?? 1}
            onBack={closeMobileDetail}
            onOpenLocalModels={() => navigate('models')}
            onDeleted={() => {
              setShowMobileDetail(false)
              setSelectedId(providers.length > 1 ? providers[0].config.id : null)
            }}
          />
        </div>
      )
    }

    return (
      <div ref={mobileListRef} className="max-h-full overflow-y-auto pb-[calc(1rem+var(--buckyos-inset-bottom,0px))]">
        <ProviderList
          providers={providers}
          selectedId={selectedId}
          onSelect={(id) => {
            mobileListScrollTop.current = mobileListRef.current?.scrollTop ?? 0
            setSelectedId(id)
            setShowMobileDetail(true)
          }}
          onAdd={() => navigate('providers/add')}
          footer={(
            <div data-testid="aicenter-provider-global-settings">
              <ConfigFeedStatusCard />
            </div>
          )}
        />
      </div>
    )
  }

  // Desktop: split view
  return (
    <div className={`${isCompactDesktop ? 'flex flex-col' : 'flex'} -mx-8 -mb-12 -mt-6 flex-1`}>
      <div
        className={isCompactDesktop ? 'max-h-72 shrink-0 overflow-y-auto px-3 py-4' : 'w-80 shrink-0 overflow-y-auto px-3 py-4'}
        style={isCompactDesktop ? { borderBottom: '1px solid var(--aic-line)' } : { borderRight: '1px solid var(--aic-line)' }}
      >
        <ProviderList
          providers={providers}
          selectedId={selectedId}
          onSelect={setSelectedId}
          onAdd={() => navigate('providers/add')}
          footer={(
            <div data-testid="aicenter-provider-global-settings">
              <ConfigFeedStatusCard />
            </div>
          )}
        />
      </div>
      <div className="min-h-0 min-w-0 flex-1 overflow-y-auto px-8 pb-12 pt-6">
        {selectedProvider ? (
          <ProviderDetailPanel
            provider={selectedProvider}
            routingWeight={routingView.provider_weights[selectedProvider.config.provider_instance_name] ?? 1}
            onOpenLocalModels={() => navigate('models')}
            onDeleted={() => {
              const remaining = providers.filter((p) => p.config.id !== selectedId)
              setSelectedId(remaining.length > 0 ? remaining[0].config.id : null)
            }}
          />
        ) : (
          <div className="flex h-full items-center justify-center text-sm" style={{ color: 'var(--cp-muted)' }}>
            {t('aiCenter.providers.detail', 'Provider details')}
          </div>
        )}
      </div>
    </div>
  )
}
