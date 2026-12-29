import { CheckCircle2, CircleAlert, CircleDashed, Cloud, HardDrive, Network, RefreshCw, Server } from 'lucide-react'
import { LoadingOrb } from '../../../../../components/LoadingOrb'
import { useI18n } from '../../../../../i18n/provider'
import { LEGACY_SN_PROVIDER_PROFILE, LOCAL_MODELS_PROVIDER_PROFILE, MANAGED_SN_PROVIDER_NAME, type KnownProviderProfile, type ProviderSetupCatalog, type ProviderType, type ProviderView } from '../../../../../api/aicc_mgr'

interface StepChooseTypeProps {
  selected: ProviderType | null
  onSelect: (type: ProviderType) => void | Promise<void>
  providers: ProviderView[]
  catalog: ProviderSetupCatalog | null
  loading: boolean
  error: string | null
  onRetry: () => void
  /** `https://<sn>/kapi/aicc` while the Zone has an SN and no `sn-aicc-provider`: it is added in one step. */
  snBaseUrl: string | null
  addingSn: boolean
  snError: string | null
  onAddSn: () => void
}

type ProviderCardState = 'pending_add' | 'pending_enable' | 'working'

interface ProviderProfileCounts {
  enabled: number
  disabled: number
}

interface ProviderChoice {
  id: string
  name: string
  profiles: KnownProviderProfile[]
}

function groupedChoices(profiles: KnownProviderProfile[]): ProviderChoice[] {
  const groups = new Map<string, ProviderChoice>()
  for (const profile of profiles) {
    const id = profile.setup_group?.id ?? profile.provider_profile_id
    const existing = groups.get(id)
    if (existing) existing.profiles.push(profile)
    else groups.set(id, { id, name: profile.setup_group?.display_name ?? profile.display_name, profiles: [profile] })
  }
  return [...groups.values()]
}

function defaultProfile(choice: ProviderChoice): KnownProviderProfile {
  return choice.profiles.find((profile) => profile.setup_group?.default) ?? choice.profiles[0]
}

function providerCounts(providers: ProviderView[], types: ProviderType[]): ProviderProfileCounts {
  const profileIds = new Set(types)
  return providers
    .filter((provider) => profileIds.has(provider.config.provider_profile_id))
    .reduce<ProviderProfileCounts>((counts, provider) => {
      if (provider.config.enabled) counts.enabled += 1
      else counts.disabled += 1
      return counts
    }, { enabled: 0, disabled: 0 })
}

function providerCardState(counts: ProviderProfileCounts): ProviderCardState {
  if (counts.enabled + counts.disabled === 0) return 'pending_add'
  if (counts.disabled > 0) return 'pending_enable'
  return 'working'
}

export function StepChooseType({ selected, onSelect, providers, catalog, loading, error, onRetry, snBaseUrl, addingSn, snError, onAddSn }: StepChooseTypeProps) {
  const { t } = useI18n()
  if (loading) return <div className="flex min-h-48 items-center justify-center gap-2 text-sm" style={{ color: 'var(--cp-muted)' }}><LoadingOrb size={18} decorative />{t('aiCenter.wizard.loadingCatalog', 'Loading provider catalog...')}</div>
  if (error) return <div className="flex min-h-48 flex-col items-center justify-center gap-3 text-sm" style={{ color: 'var(--aic-ink-error)' }}><span>{t('aiCenter.wizard.catalogFailed', 'Could not load provider catalog.')}</span><button type="button" onClick={onRetry} className="inline-flex min-h-11 items-center gap-2 rounded-lg px-4" style={{ border: '1px solid var(--aic-line)', color: 'var(--cp-text)' }}><RefreshCw size={16} />{t('common.retry', 'Retry')}</button></div>
  // `local-models` registers the Zone's local Provider itself, and the SN's own protocol is no longer added.
  const profiles = (catalog?.providers ?? []).filter((profile) => profile.provider_profile_id !== LOCAL_MODELS_PROVIDER_PROFILE && profile.provider_profile_id !== LEGACY_SN_PROVIDER_PROFILE)
  if (profiles.length === 0) return <div className="flex min-h-48 items-center justify-center text-sm" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.wizard.emptyCatalog', 'No provider profiles are available.')}</div>
  const choices = groupedChoices(profiles)
  const gateway = (choice: ProviderChoice) => defaultProfile(choice).category === 'gateway'
  const sections: Array<[string, string, ProviderChoice[]]> = [
    ['cloud', t('aiCenter.wizard.groupCloud', 'Cloud providers'), choices.filter((choice) => !gateway(choice))],
    ['gateway', t('aiCenter.wizard.groupGateway', 'Self-hosted and gateways'), choices.filter(gateway)],
  ]
  const customActive = selected === 'custom'
  const customCounts = providerCounts(providers, ['custom'])
  return <div className="flex flex-col gap-6">
    {snBaseUrl && <section className="flex flex-col gap-3" data-testid="provider-group-sn">
      <h3 className="text-xs font-medium uppercase tracking-wide" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.wizard.groupSn', 'From your SN account')}</h3>
      <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
        <div className="flex min-h-32 flex-col gap-3 rounded-xl p-4" style={{ background: 'var(--cp-surface)', border: '1px solid var(--aic-line)' }}>
          <span className="flex min-w-0 items-center gap-2"><Network size={16} strokeWidth={1.5} className="shrink-0" style={{ color: 'var(--cp-muted)' }} /><span className="min-w-0 truncate text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{MANAGED_SN_PROVIDER_NAME}</span><span className="aic-tag shrink-0">{t('aiCenter.wizard.noKey', 'No key')}</span></span>
          <span className="aic-id text-xs" style={{ color: 'var(--cp-muted)' }}>{snBaseUrl}</span>
          <span className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.wizard.snRouterDesc', 'The AI that comes with your SN account. There is nothing to fill in: this Zone signs in as itself.')}</span>
          {snError && <span className="text-xs leading-5" data-testid="provider-add-sn-error" style={{ color: 'var(--aic-ink-error)' }}>{snError}</span>}
          <button type="button" data-testid="provider-add-sn" disabled={addingSn} onClick={onAddSn} className="aic-btn aic-btn-primary mt-auto self-start" data-size="sm">{addingSn && <LoadingOrb size={14} decorative />}{t('aiCenter.wizard.snRouterAdd', 'Add SN Router')}</button>
        </div>
      </div>
    </section>}
    {sections.filter(([, , items]) => items.length > 0).map(([id, title, items]) => <section key={id} className="flex flex-col gap-3" data-testid={`provider-group-${id}`}>
      <h3 className="text-xs font-medium uppercase tracking-wide" style={{ color: 'var(--cp-muted)' }}>{title}</h3>
      <ProviderChoiceGrid choices={items} selected={selected} onSelect={onSelect} providers={providers} />
    </section>)}
    <section className="flex flex-col gap-3" data-testid="provider-group-other">
      <h3 className="text-xs font-medium uppercase tracking-wide" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.wizard.groupOther', 'Other compatible endpoints')}</h3>
      <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
        <button type="button" data-testid="provider-choice-custom" onClick={() => { void onSelect('custom') }} className="flex min-h-32 flex-col gap-3 rounded-xl p-4 text-left transition-colors" style={{ background: customActive ? 'var(--aic-selected)' : 'var(--cp-surface)', border: '1px solid var(--aic-line)', boxShadow: customActive ? 'inset 0 0 0 1px var(--cp-accent)' : undefined, borderColor: customActive ? 'var(--cp-accent)' : 'var(--aic-line)' }}>
          <span className="flex min-w-0 items-center gap-2"><Server size={16} strokeWidth={1.5} className="shrink-0" style={{ color: customActive ? 'var(--cp-text)' : 'var(--cp-muted)' }} /><span className="min-w-0 truncate text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.wizard.customProvider', 'Custom Provider')}</span></span>
          <span className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.wizard.customProviderHint', 'Enter the address and key; the endpoint’s interfaces are probed.')}</span>
          <span className="aic-num mt-auto flex items-center gap-4 text-xs" style={{ color: 'var(--cp-muted)' }}><span className="inline-flex items-center gap-1.5"><span className="aic-dot" data-tone={customCounts.enabled > 0 ? 'ok' : 'muted'} />{customCounts.enabled}</span><span className="inline-flex items-center gap-1.5"><span className="aic-dot" data-tone={customCounts.disabled > 0 ? 'warning' : 'muted'} />{customCounts.disabled}</span></span>
        </button>
      </div>
    </section>
  </div>
}

function ProviderChoiceGrid({ choices, selected, onSelect, providers }: Pick<StepChooseTypeProps, 'selected' | 'onSelect' | 'providers'> & { choices: ProviderChoice[] }) {
  const { t } = useI18n()
  return <div className="grid grid-cols-1 gap-3 md:grid-cols-2 lg:grid-cols-3">
    {choices.map((choice) => {
      const selectedProfile = choice.profiles.find((profile) => profile.provider_profile_id === selected) ?? defaultProfile(choice)
      const active = choice.profiles.some((profile) => profile.provider_profile_id === selected)
      const counts = providerCounts(providers, choice.profiles.map((profile) => profile.provider_profile_id))
      const state = providerCardState(counts)
      const StateIcon = state === 'working' ? CheckCircle2 : state === 'pending_enable' ? CircleAlert : CircleDashed
      const stateColor = state === 'working' ? 'var(--aic-ink-ok)' : state === 'pending_enable' ? 'var(--aic-ink-warn)' : 'var(--cp-muted)'
      const stateLabel = state === 'working'
        ? t('aiCenter.wizard.providerWorking', 'Working')
        : state === 'pending_enable'
          ? t('aiCenter.wizard.providerPendingEnable', 'Pending enable')
          : t('aiCenter.wizard.providerPendingAdd', 'Not added')
      return <div key={choice.id} className="flex min-h-32 flex-col gap-3 rounded-xl p-4 text-left transition-colors" style={{ background: active ? 'var(--aic-selected)' : 'var(--cp-surface)', border: '1px solid var(--aic-line)', boxShadow: active ? 'inset 0 0 0 1px var(--cp-accent)' : undefined, borderColor: active ? 'var(--cp-accent)' : 'var(--aic-line)' }}>
        <button type="button" onClick={() => { void onSelect(selectedProfile.provider_profile_id) }} className="flex items-start justify-between gap-3 text-left">
          <div className="flex min-w-0 items-center gap-2">{selectedProfile.category === 'gateway'
            ? <HardDrive size={16} strokeWidth={1.5} className="shrink-0" style={{ color: active ? 'var(--cp-text)' : 'var(--cp-muted)' }} />
            : <Cloud size={16} strokeWidth={1.5} className="shrink-0" style={{ color: active ? 'var(--cp-text)' : 'var(--cp-muted)' }} />}<span className="min-w-0 truncate text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{choice.name}</span></div>
          <StateIcon size={16} strokeWidth={1.5} className="shrink-0" aria-label={stateLabel} style={{ color: stateColor }} />
        </button>
        {choice.profiles.length > 1 && <label className="flex items-center gap-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
          <span className="shrink-0">{t('aiCenter.wizard.accountType', 'Account type')}</span>
          <select value={selectedProfile.provider_profile_id} onChange={(event) => { void onSelect(event.target.value) }} className="aic-field min-w-0 flex-1 text-[13px]">
            {choice.profiles.map((profile) => <option key={profile.provider_profile_id} value={profile.provider_profile_id}>{profile.setup_group?.account_type_label ?? profile.display_name}</option>)}
          </select>
        </label>}
        <span className="aic-id text-xs" style={{ color: 'var(--cp-muted)' }}>{selectedProfile.base_url}</span>
        {selectedProfile.description && <span className="line-clamp-2 text-xs leading-5" title={selectedProfile.description} style={{ color: 'var(--cp-muted)' }}>{selectedProfile.description}</span>}
        <div className="aic-num mt-auto flex items-center gap-4 text-xs" style={{ color: 'var(--cp-muted)' }}><span className="inline-flex items-center gap-1.5" aria-label={t('aiCenter.wizard.providerEnabledCount', 'Enabled: {{count}}', { count: counts.enabled })} title={t('aiCenter.wizard.providerEnabledCount', 'Enabled: {{count}}', { count: counts.enabled })}><span className="aic-dot" data-tone={counts.enabled > 0 ? 'ok' : 'muted'} />{counts.enabled}</span><span className="inline-flex items-center gap-1.5" aria-label={t('aiCenter.wizard.providerDisabledCount', 'Disabled: {{count}}', { count: counts.disabled })} title={t('aiCenter.wizard.providerDisabledCount', 'Disabled: {{count}}', { count: counts.disabled })}><span className="aic-dot" data-tone={counts.disabled > 0 ? 'warning' : 'muted'} />{counts.disabled}</span></div>
      </div>
    })}
  </div>
}
