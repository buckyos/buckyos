import { Network, Zap, Cpu, Globe, Cloud, Server } from 'lucide-react'
import { StatusBadge } from '../shared/StatusBadge'
import { LongField } from '../shared/LongField'
import { isLocalModelsProvider, isManagedSnProvider, type AuthStatus, type ProviderView } from '../../../../api/aicc_mgr'
import { useI18n } from '../../../../i18n/provider'

const providerIcons: Record<string, typeof Network> = {
  sn: Network,
  openai: Zap,
  claude: Cpu,
  gemini: Globe,
  openrouter: Cloud,
  custom: Server,
}

function authStatusToVariant(s: AuthStatus): 'ok' | 'warning' | 'error' | 'unknown' {
  switch (s) {
    case 'ok': return 'ok'
    case 'expired': return 'warning'
    case 'invalid': return 'error'
    default: return 'unknown'
  }
}

interface ProviderCardProps {
  provider: ProviderView
  selected: boolean
  onClick: () => void
}

export function ProviderCard({ provider, selected, onClick }: ProviderCardProps) {
  const { t } = useI18n()
  const managedSn = isManagedSnProvider(provider)
  const Icon = managedSn ? Network : providerIcons[provider.config.provider_type] ?? Server
  const modelCount = provider.status.discovered_models.length
  const degradedCount = provider.status.discovered_models.filter((m) => m.health.status !== 'available').length
  const managed = managedSn || isLocalModelsProvider(provider)
  const statusVariant = !provider.config.enabled
    ? 'unknown'
    : provider.config.marked_faulty
    ? 'error'
    : provider.status.model_sync_status === 'failed'
    ? 'warning'
    : authStatusToVariant(provider.status.auth_status)

  return (
    <button
      type="button"
      onClick={onClick}
      aria-current={selected ? 'true' : undefined}
      className="flex w-full items-start gap-3 rounded-lg px-3 py-2.5 text-left transition-colors hover:bg-[color:var(--aic-hover)]"
      style={{
        background: selected ? 'var(--aic-press)' : undefined,
      }}
    >
      <Icon size={16} strokeWidth={1.5} className="mt-0.5 shrink-0" style={{ color: selected ? 'var(--cp-text)' : 'var(--cp-muted)' }} />
      <div className="flex min-w-0 flex-1 flex-col gap-0.5">
        <LongField value={provider.config.name} className={`text-sm ${selected ? 'font-medium' : ''}`} copyable={false} />
        <LongField
          value={`${provider.config.provider_instance_name}/${provider.config.provider_profile_id}`}
          className="text-xs"
          tone="muted"
          mono
          copyable={false}
        />
        {managed && (
          <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
            {t('aiCenter.providers.systemManaged', 'System managed')}
          </span>
        )}
      </div>
      <div className="flex shrink-0 flex-col items-end gap-1 pt-0.5">
        <StatusBadge
          status={statusVariant}
          label={!provider.config.enabled
            ? t('aiCenter.providers.disabled', 'Disabled')
            : provider.config.marked_faulty
            ? t('aiCenter.providers.markedFaulty', 'Marked faulty')
            : provider.status.model_sync_status === 'failed'
            ? t('aiCenter.providers.syncFailedShort', 'Sync failed')
            : undefined}
        />
        <span className="aic-num text-xs" style={{ color: 'var(--cp-muted)' }}>
          {modelCount}{degradedCount > 0 ? `/${degradedCount}` : ''}
        </span>
      </div>
    </button>
  )
}
