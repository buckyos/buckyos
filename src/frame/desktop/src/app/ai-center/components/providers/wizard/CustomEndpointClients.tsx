import { useState } from 'react'
import { ArrowDown, ArrowUp, Plus, Radar, Trash2 } from 'lucide-react'
import { LoadingOrb } from '../../../../../components/LoadingOrb'
import { useI18n } from '../../../../../i18n/provider'
import { useAICCStore } from '../../../hooks/use-aicc-store'
import type {
  ProviderProbeClient,
  ProviderProbeStatus,
  ProviderProtocolAdapter,
  ProviderSetupCatalog,
  ProviderType,
  WizardDraft,
} from '../../../../../api/aicc_mgr'
import { Segmented } from '../../policy/PolicyWidgets'

interface CustomEndpointClientsProps {
  draft: WizardDraft
  catalog: ProviderSetupCatalog | null
  onUpdate: (partial: Partial<WizardDraft>) => void
  onSwitchProfile: (type: ProviderType) => void
}

const STATUS_TONE: Record<ProviderProbeStatus, string> = {
  present: 'ok',
  unauthorized: 'warning',
  absent: 'muted',
  unknown: 'warning',
}

function clientLabel(catalog: ProviderSetupCatalog | null, id: string): string {
  return catalog?.protocol_clients.find((option) => option.protocol_adapter_id === id)?.display_name ?? id
}

function adapterOf(client: ProviderProbeClient): ProviderProtocolAdapter {
  return {
    id: client.protocol_adapter_id,
    ...(client.base_url ? { base_url: client.base_url } : {}),
    ...(client.credential ? { credential: client.credential } : {}),
  }
}

/** A custom endpoint's protocol clients: from a probe (the default), or listed by hand. */
export function CustomEndpointClients({ draft, catalog, onUpdate, onSwitchProfile }: CustomEndpointClientsProps) {
  const { t } = useI18n()
  const mode = draft.custom_mode ?? 'probe'
  return (
    <div className="flex flex-col gap-3" data-testid="custom-endpoint-clients">
      <label className="text-xs font-medium" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.wizard.custom.clients', 'Protocol clients')}
        <span style={{ color: 'var(--aic-ink-error)' }}> *</span>
      </label>
      <Segmented
        testId="custom-mode"
        label={t('aiCenter.wizard.custom.clients', 'Protocol clients')}
        value={mode}
        onChange={(next) => onUpdate(next === 'probe'
          ? { custom_mode: next, protocol_adapters: draft.probe?.protocol_adapters ?? [], probe_confirmed: false }
          : { custom_mode: next })}
        options={[
          { value: 'probe', label: t('aiCenter.wizard.custom.modeProbe', 'Probe the endpoint') },
          { value: 'advanced', label: t('aiCenter.wizard.custom.modeAdvanced', 'Advanced: list them') },
        ]}
      />
      {mode === 'probe'
        ? <ProbePanel draft={draft} catalog={catalog} onUpdate={onUpdate} onSwitchProfile={onSwitchProfile} />
        : <AdvancedClients draft={draft} catalog={catalog} onUpdate={onUpdate} />}
    </div>
  )
}

function ProbePanel({ draft, catalog, onUpdate, onSwitchProfile }: CustomEndpointClientsProps) {
  const { t } = useI18n()
  const store = useAICCStore()
  const [running, setRunning] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const probe = draft.probe
  const statusLabel = (status: ProviderProbeStatus) => ({
    present: t('aiCenter.wizard.custom.statusPresent', 'Available'),
    unauthorized: t('aiCenter.wizard.custom.statusUnauthorized', 'Key refused'),
    absent: t('aiCenter.wizard.custom.statusAbsent', 'Not found'),
    unknown: t('aiCenter.wizard.custom.statusUnknown', 'No answer'),
  })[status]

  const run = async () => {
    setRunning(true)
    setError(null)
    try {
      const result = await store.probeProvider(draft.base_url, draft.api_key)
      onUpdate({
        probe: result,
        base_url: result.base_url || draft.base_url,
        protocol_adapters: result.protocol_adapters,
        probe_confirmed: false,
      })
    } catch (failure) {
      setError(failure instanceof Error ? failure.message : String(failure))
      onUpdate({ probe: undefined, protocol_adapters: [], probe_confirmed: false })
    } finally {
      setRunning(false)
    }
  }

  const toggle = (client: ProviderProbeClient, on: boolean) => {
    if (!probe) return
    const chosen = new Set(draft.protocol_adapters.map((adapter) => adapter.id))
    if (on) chosen.add(client.protocol_adapter_id)
    else chosen.delete(client.protocol_adapter_id)
    onUpdate({
      protocol_adapters: probe.clients.filter((item) => chosen.has(item.protocol_adapter_id)).map(adapterOf),
    })
  }

  return (
    <div className="flex flex-col gap-3" data-testid="custom-probe">
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.wizard.custom.probeHelp', 'The probe lists models and sends an empty request to each interface. It never runs a model, so it costs nothing.')}
      </p>
      <button
        type="button"
        data-testid="custom-probe-run"
        onClick={() => { void run() }}
        disabled={running || !draft.base_url.trim()}
        className="aic-btn aic-btn-ghost inline-flex min-h-10 items-center justify-center gap-2"
      >
        {running ? <LoadingOrb size={15} decorative /> : <Radar size={15} />}
        {running ? t('aiCenter.wizard.custom.probing', 'Probing...') : t('aiCenter.wizard.custom.probe', 'Probe endpoint')}
      </button>

      {error && (
        <div className="aic-notice flex flex-col gap-2" data-tone="error" data-testid="custom-probe-error">
          <span>{t('aiCenter.wizard.custom.probeFailed', 'The probe failed: {{error}}', { error })}</span>
          <button type="button" className="self-start text-xs" style={{ color: 'var(--cp-accent)' }} onClick={() => onUpdate({ custom_mode: 'advanced' })}>
            {t('aiCenter.wizard.custom.useAdvanced', 'List the clients in advanced mode')}
          </button>
        </div>
      )}

      {probe && probe.recognized.map((software) => {
        const known = catalog?.providers.some((profile) => profile.provider_profile_id === software.provider_profile_id)
        return (
          <div key={software.provider_profile_id} className="aic-notice flex flex-col gap-2" data-tone="info" data-testid={`custom-probe-recognized-${software.provider_profile_id}`}>
            <span>{t('aiCenter.wizard.custom.recognized', 'This endpoint looks like {{name}}. Its profile recognizes more models and prices.', { name: software.display_name })}</span>
            {known && (
              <button type="button" className="self-start text-xs font-medium" style={{ color: 'var(--cp-accent)' }} onClick={() => onSwitchProfile(software.provider_profile_id)}>
                {t('aiCenter.wizard.custom.switchProfile', 'Use {{name}}', { name: software.display_name })}
              </button>
            )}
          </div>
        )
      })}

      {probe && (
        <>
          <ul className="flex flex-col gap-1 text-xs" data-testid="custom-probe-families" style={{ color: 'var(--cp-muted)' }}>
            {probe.families.filter((family) => family.status !== 'absent').map((family) => (
              <li key={family.protocol_family_id}>
                {t('aiCenter.wizard.custom.familyList', '{{family}} model list: {{status}}', { family: family.protocol_family_id, status: statusLabel(family.status) })}
                {family.models.length > 0 && ` · ${t('aiCenter.wizard.custom.modelCount', '{{count}} models', { count: family.models.length })}`}
              </li>
            ))}
          </ul>
          <div className="flex flex-col divide-y rounded-lg" style={{ border: '1px solid var(--aic-line)', borderColor: 'var(--aic-line)' }}>
            {probe.clients.map((client) => {
              const checked = draft.protocol_adapters.some((adapter) => adapter.id === client.protocol_adapter_id)
              const evidence = client.evidence.http_status
                ? `${client.evidence.method} ${client.evidence.url} → ${client.evidence.http_status}`
                : `${client.evidence.method} ${client.evidence.url} · ${client.evidence.error ?? ''}`
              return (
                <label
                  key={client.protocol_adapter_id}
                  data-testid={`probe-client-${client.protocol_adapter_id}`}
                  data-status={client.status}
                  className="flex min-h-11 items-start gap-3 px-3 py-2"
                  style={{ borderColor: 'var(--aic-line)', opacity: client.status === 'absent' ? 0.55 : 1 }}
                >
                  <input
                    type="checkbox"
                    className="mt-1"
                    checked={checked}
                    disabled={client.status === 'absent'}
                    onChange={(event) => toggle(client, event.target.checked)}
                  />
                  <span className="flex min-w-0 flex-1 flex-col gap-0.5">
                    <span className="flex flex-wrap items-center gap-2 text-sm" style={{ color: 'var(--cp-text)' }}>
                      {clientLabel(catalog, client.protocol_adapter_id)}
                      <span className="inline-flex items-center gap-1 text-xs" style={{ color: 'var(--cp-muted)' }}>
                        <span className="aic-dot" data-tone={STATUS_TONE[client.status]} />{statusLabel(client.status)}
                      </span>
                      {client.needs_confirmation && <span className="aic-tag">{t('aiCenter.wizard.custom.needsConfirmation', 'Needs confirmation')}</span>}
                    </span>
                    <span className="aic-id truncate text-xs" title={evidence} style={{ color: 'var(--cp-muted)' }}>{evidence}</span>
                  </span>
                </label>
              )
            })}
          </div>
          {probe.protocol_adapters.length === 0 && !probe.needs_confirmation && (
            <div className="aic-notice" data-tone="warning">
              {t('aiCenter.wizard.custom.nothingFound', 'No protocol client answered. Check the address, or list the clients in advanced mode.')}
            </div>
          )}
          {probe.needs_confirmation && (
            <label className="flex items-start gap-2 text-xs leading-5" style={{ color: 'var(--cp-text)' }}>
              <input
                type="checkbox"
                data-testid="custom-probe-confirm"
                checked={draft.probe_confirmed === true}
                onChange={(event) => onUpdate({ probe_confirmed: event.target.checked })}
              />
              {t('aiCenter.wizard.custom.confirm', 'I have reviewed the clients marked “Needs confirmation”.')}
            </label>
          )}
        </>
      )}
    </div>
  )
}

function AdvancedClients({ draft, catalog, onUpdate }: Omit<CustomEndpointClientsProps, 'onSwitchProfile'>) {
  const { t } = useI18n()
  const options = catalog?.protocol_clients ?? []
  const items = draft.protocol_adapters
  const [models, setModels] = useState(() => (draft.manual_models ?? []).join('\n'))
  const set = (next: ProviderProtocolAdapter[]) => onUpdate({ protocol_adapters: next })
  const update = (index: number, patch: Partial<ProviderProtocolAdapter>) =>
    set(items.map((item, position) => (position === index ? { ...item, ...patch } : item)))
  const move = (index: number, offset: number) => {
    const next = [...items]
    const [item] = next.splice(index, 1)
    next.splice(index + offset, 0, item)
    set(next)
  }
  const unused = options.filter((option) => !items.some((item) => item.id === option.protocol_adapter_id))
  const fieldStyle = { background: 'var(--cp-bg)', border: '1px solid var(--aic-line)', color: 'var(--cp-text)' }

  return (
    <div className="flex flex-col gap-3" data-testid="custom-advanced">
      {items.map((item, index) => {
        const option = options.find((candidate) => candidate.protocol_adapter_id === item.id)
        const credential = item.credential?.kind ?? 'default'
        return (
          <div key={`${item.id}-${index}`} data-testid={`custom-client-${index}`} className="flex flex-col gap-2 rounded-lg p-3" style={{ border: '1px solid var(--aic-line)' }}>
            <div className="flex items-center gap-2">
              <select
                aria-label={t('aiCenter.wizard.custom.client', 'Client')}
                value={item.id}
                onChange={(event) => update(index, { id: event.target.value })}
                className="h-10 min-w-0 flex-1 rounded-lg px-2 text-sm"
                style={fieldStyle}
              >
                {options.map((candidate) => (
                  <option
                    key={candidate.protocol_adapter_id}
                    value={candidate.protocol_adapter_id}
                    disabled={items.some((other, position) => position !== index && other.id === candidate.protocol_adapter_id)}
                  >
                    {candidate.display_name}
                  </option>
                ))}
              </select>
              {index === 0 && <span className="aic-tag shrink-0">{t('aiCenter.rules.default', 'default')}</span>}
              <button type="button" aria-label={t('aiCenter.wizard.custom.moveUp', 'Move up')} disabled={index === 0} onClick={() => move(index, -1)} className="p-1 disabled:opacity-30" style={{ color: 'var(--cp-muted)' }}><ArrowUp size={15} /></button>
              <button type="button" aria-label={t('aiCenter.wizard.custom.moveDown', 'Move down')} disabled={index === items.length - 1} onClick={() => move(index, 1)} className="p-1 disabled:opacity-30" style={{ color: 'var(--cp-muted)' }}><ArrowDown size={15} /></button>
              <button type="button" aria-label={t('aiCenter.wizard.custom.remove', 'Remove')} onClick={() => set(items.filter((_, position) => position !== index))} className="p-1" style={{ color: 'var(--cp-muted)' }}><Trash2 size={15} /></button>
            </div>
            <input
              aria-label={t('aiCenter.wizard.custom.baseTemplate', 'Base URL template')}
              value={item.base_url ?? ''}
              placeholder={option?.default_base_url ?? '{base}'}
              onChange={(event) => update(index, { base_url: event.target.value || undefined })}
              className="h-10 rounded-lg px-3 text-sm outline-none"
              style={fieldStyle}
            />
            <div className="flex gap-2">
              <select
                aria-label={t('aiCenter.wizard.custom.credential', 'Key sent as')}
                value={credential}
                onChange={(event) => {
                  const kind = event.target.value
                  update(index, {
                    credential: kind === 'bearer'
                      ? { kind: 'bearer' }
                      : kind === 'named_header'
                        ? { kind: 'named_header', header_name: item.credential?.header_name ?? '' }
                        : undefined,
                  })
                }}
                className="h-10 min-w-0 flex-1 rounded-lg px-2 text-sm"
                style={fieldStyle}
              >
                <option value="default">{t('aiCenter.wizard.custom.credentialDefault', 'As the client expects')}</option>
                <option value="bearer">{t('aiCenter.wizard.custom.credentialBearer', 'Authorization: Bearer')}</option>
                <option value="named_header">{t('aiCenter.wizard.custom.credentialHeader', 'Another header')}</option>
              </select>
              {item.credential?.kind === 'named_header' && (
                <input
                  aria-label={t('aiCenter.wizard.custom.headerName', 'Header name')}
                  value={item.credential.header_name ?? ''}
                  placeholder="x-api-key"
                  onChange={(event) => update(index, { credential: { kind: 'named_header', header_name: event.target.value } })}
                  className="h-10 min-w-0 flex-1 rounded-lg px-3 text-sm outline-none"
                  style={fieldStyle}
                />
              )}
            </div>
          </div>
        )
      })}
      <button
        type="button"
        data-testid="custom-client-add"
        disabled={unused.length === 0}
        onClick={() => set([...items, { id: unused[0].protocol_adapter_id }])}
        className="aic-btn aic-btn-ghost inline-flex min-h-10 items-center justify-center gap-2"
      >
        <Plus size={15} />{t('aiCenter.wizard.custom.addClient', 'Add client')}
      </button>
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.wizard.custom.templateHelp', 'The first client is the default. In a base URL template, {base} is the Base URL above and {origin} its scheme and host.')}
      </p>
      <label className="flex flex-col gap-1.5 text-xs font-medium" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.wizard.custom.manualModels', 'Model names, one per line')}
        <textarea
          data-testid="custom-manual-models"
          value={models}
          rows={3}
          onChange={(event) => {
            setModels(event.target.value)
            onUpdate({ manual_models: event.target.value.split('\n').map((line) => line.trim()).filter(Boolean) })
          }}
          className="rounded-lg px-3 py-2 text-sm font-normal outline-none"
          style={fieldStyle}
        />
      </label>
      <p className="-mt-2 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.wizard.custom.manualModelsHelp', 'Only for an endpoint without a model list. The names must match models in the catalog.')}
      </p>
    </div>
  )
}
