import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { Pencil, Plus, RefreshCw, Tags, Trash2 } from 'lucide-react'
import useSWR from 'swr'
import { useI18n } from '../../i18n/provider'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { useAICCStore, useProviders } from './hooks/use-aicc-store'
import { usePolicyApi } from './hooks/use-policy-api'
import {
  exactPriceKey,
  formatRate,
  isZeroPricing,
  modelPriceKey,
  parsePriceKey,
  type ModelCreditPrice,
  type PriceEntry,
  type PriceGetResponse,
} from './datamodel/policy'
import { vendorNames } from './datamodel/model-catalog'
import { PriceEntryDialog } from './components/prices/PriceEntryDialog'
import { ExactModelLabel, Modal } from './components/policy/PolicyWidgets'
import { errorText, usePriceText } from './components/policy/policy-labels'
import { EmptyState } from './components/shared/EmptyState'

type PriceFilter = 'in_use' | 'unpriced' | 'all'

/** A stored entry as the price a person pays at coefficient 1. */
function asPrice(entry: PriceEntry): ModelCreditPrice {
  return { state: isZeroPricing(entry.pricing) ? 'free' : 'priced', source: entry.entry_key.startsWith('exact:') ? 'exact' : 'model', entry_key: entry.entry_key, pricing: entry.pricing, provider_coefficient: 1, model_coefficient: 1 }
}

/** The price as plain figures; a dot only marks the exceptions: free, or no price. */
function PriceCell({ entry, onEdit, testId }: { entry?: PriceEntry; onEdit: () => void; testId?: string }) {
  const { t } = useI18n()
  const text = usePriceText()
  const price = entry ? asPrice(entry) : null
  const state = price?.state ?? 'none'
  return (
    <div className="flex min-w-0 items-center gap-2">
      <span data-testid="price-value" data-status={state} className="inline-flex min-w-0 flex-1 items-center gap-2 text-[13px] leading-5" style={{ color: state === 'none' ? 'var(--cp-muted)' : 'var(--cp-text)' }}>
        {state !== 'priced' && <span className="aic-dot" data-tone={state === 'free' ? 'ok' : 'muted'} />}
        <span className="aic-num min-w-0">{price ? text(price) : t('aiCenter.prices.noPrice', 'No price')}</span>
      </span>
      <button type="button" data-testid={testId} onClick={onEdit} aria-label={t('aiCenter.prices.edit', 'Set price')} title={t('aiCenter.prices.edit', 'Set price')} className="aic-icon-btn aic-q-touch" data-variant="ghost">
        <Pencil size={16} strokeWidth={1.5} />
      </button>
    </div>
  )
}

function RatesDialog({ rates, revision, onClose, onSave }: { rates: Record<string, number>; revision: number; onClose: () => void; onSave: (rates: Record<string, number>, revision: number) => Promise<void> }) {
  const { t } = useI18n()
  const [rows, setRows] = useState(() => Object.entries(rates).map(([currency, rate]) => ({ currency, rate: String(rate) })))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  // `credit:<host>` is the AI Credit of another Zone, the cost currency of a BuckyOS AICC Provider.
  const valid = rows.every((row) => /^([A-Za-z]{3,8}|credit:[A-Za-z0-9.-]+(:\d{1,5})?)$/i.test(row.currency.trim()) && /^\d+(\.\d+)?$/.test(row.rate.trim())) &&
    new Set(rows.map((row) => row.currency.trim().toUpperCase())).size === rows.length
  const save = async () => {
    setBusy(true)
    setError(null)
    try {
      await onSave(Object.fromEntries(rows.map((row) => [row.currency.trim().toUpperCase(), Number(row.rate)])), revision)
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setBusy(false)
    }
  }
  return (
    <Modal title={t('aiCenter.prices.ratesTitle', 'AI Credit rates')} onClose={onClose} busy={busy} testId="price-rates-dialog">
      <p className="mb-4 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.ratesHint', 'For models without a price list entry: the Provider’s own cost in a currency × this rate. Only the currencies listed here; nothing is converted automatically.')} {t('aiCenter.prices.ratesZoneHint', 'A BuckyOS AICC Provider reports its cost in the other Zone’s AI Credit, credit:<host>.')}</p>
      <div className="flex flex-col gap-2">
        {rows.map((row, index) => (
          <div key={index} className="flex items-center gap-2" data-testid="price-rate-row">
            <span className="text-sm" style={{ color: 'var(--cp-muted)' }}>1</span>
            <input aria-label={t('aiCenter.prices.currency', 'Currency')} data-testid="price-rate-currency" value={row.currency} placeholder="USD" onChange={(event) => setRows(rows.map((item, position) => position === index ? { ...item, currency: event.target.value } : item))} className="aic-field aic-q-touch w-24 flex-1 uppercase" />
            <span className="text-sm" style={{ color: 'var(--cp-muted)' }}>=</span>
            <input aria-label={t('aiCenter.prices.rate', 'AI Credit')} data-testid="price-rate-value" value={row.rate} inputMode="decimal" placeholder="100" onChange={(event) => setRows(rows.map((item, position) => position === index ? { ...item, rate: event.target.value } : item))} className="aic-field aic-q-touch aic-num w-28 flex-1" />
            <span className="whitespace-nowrap text-sm" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.policy.unit.credit', 'AI Credit')}</span>
            <button type="button" onClick={() => setRows(rows.filter((_, position) => position !== index))} aria-label={t('aiCenter.prices.removeRate', 'Remove rate')} className="aic-icon-btn aic-q-touch" data-variant="ghost"><Trash2 size={16} strokeWidth={1.5} /></button>
          </div>
        ))}
        <button type="button" data-testid="price-rate-add" onClick={() => setRows([...rows, { currency: '', rate: '' }])} className="aic-btn aic-q-touch self-start" data-size="sm">
          <Plus size={14} strokeWidth={1.5} />{t('aiCenter.prices.addRate', 'Add a currency')}
        </button>
      </div>
      {error && <p className="aic-ink-error mt-3 text-xs">{error}</p>}
      <div className="mt-6 flex flex-col-reverse gap-2 md:flex-row md:justify-end">
        <button type="button" onClick={onClose} disabled={busy} className="aic-btn aic-btn-ghost aic-q-touch">{t('common.cancel', 'Cancel')}</button>
        <button type="button" data-testid="price-rates-save" disabled={busy || !valid} onClick={() => void save()} className="aic-btn aic-btn-primary aic-q-touch">{t('aiCenter.prices.saveRates', 'Save rates')}</button>
      </div>
    </Modal>
  )
}

/** The Zone's AI Credit price list (administrators): prices by Model Driver model identity, so they hold for
 * every Provider mapped to the model, exact model exceptions and Credit rates of Provider costs. */
export function PricesPage() {
  const { t, locale } = useI18n()
  const api = usePolicyApi()
  const store = useAICCStore()
  const version = useSyncExternalStore(store.subscribe, store.getSnapshotVersion)
  const isAdmin = useViewerIsAdmin()
  const providers = useProviders()
  const { data: catalog } = useSWR(isAdmin ? ['aicc-price-catalog', store, version] : null, () => store.fetchModelCatalog(), { revalidateOnFocus: false })
  const [prices, setPrices] = useState<PriceGetResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [generation, setGeneration] = useState(0)
  const [filter, setFilter] = useState<PriceFilter>('in_use')
  const [query, setQuery] = useState('')
  const [editing, setEditing] = useState<{ key: string; label: string } | null>(null)
  const [pickingException, setPickingException] = useState(false)
  const [ratesOpen, setRatesOpen] = useState(false)

  useEffect(() => {
    if (!isAdmin) return
    let live = true
    api.getPrices().then((value) => { if (live) { setPrices(value); setError(null) } }).catch((reason: unknown) => { if (live) setError(errorText(reason)) })
    return () => { live = false }
  }, [api, isAdmin, generation, version])

  const entries = useMemo(() => new Map((prices?.entries ?? []).map((entry) => [entry.entry_key, entry])), [prices])
  const unpriced = useMemo(() => new Set(prices?.unpriced_models ?? []), [prices])
  const inventory = useMemo(() => providers.flatMap((provider) => provider.inventory.models.map((model) => ({ exact: model.exact_model, provider: provider.config.provider_instance_name }))), [providers])
  const mapped = useMemo(() => new Set((catalog?.vendors ?? []).flatMap((vendor) => vendor.models.flatMap((model) => model.providers.flatMap((provider) => provider.exact_models)))), [catalog])
  const needle = query.trim().toLowerCase()

  const identities = useMemo(() => (catalog?.vendors ?? []).map((vendor) => ({
    vendor: vendor.id,
    models: vendor.models.map((model) => {
      const exact = model.providers.flatMap((provider) => provider.exact_models)
      return { id: model.id, key: modelPriceKey(vendor.id, model.id), exact, unpriced: exact.filter((item) => unpriced.has(item)) }
    }).filter((model) => {
      const priced = entries.has(model.key)
      if (filter === 'in_use' && model.exact.length === 0 && !priced) return false
      if (filter === 'unpriced' && model.unpriced.length === 0) return false
      return !needle || `${vendor.id} ${vendorNames[vendor.id] ?? ''} ${model.id}`.toLowerCase().includes(needle)
    }),
  })).filter((vendor) => vendor.models.length > 0), [catalog, entries, unpriced, filter, needle])

  const exceptions = (prices?.entries ?? []).filter((entry) => parsePriceKey(entry.entry_key)?.kind === 'exact')
    .filter((entry) => !needle || entry.entry_key.toLowerCase().includes(needle))
  const unmapped = inventory.filter((model) => !mapped.has(model.exact) && unpriced.has(model.exact))
    .filter((model) => !needle || model.exact.toLowerCase().includes(needle))
  const rates = prices?.credit_rates ?? {}

  if (isAdmin === false) {
    return <EmptyState icon={<Tags size={40} />} title={t('aiCenter.prices.adminOnly', 'Only administrators manage the price list')} description={t('aiCenter.prices.adminOnlyHint', 'Your prices are shown on Models.')} />
  }

  return (
    <div className="flex flex-col gap-6" data-testid="prices-page">
      <header className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <h1 className="aic-page-title">{t('aiCenter.prices.title', 'Price list')}</h1>
          <p className="aic-page-desc">
            {t('aiCenter.prices.subtitle', 'What models cost in AI Credit, the Zone’s unit for AI use. Price a model once by its identity and every Provider that carries it is priced, also ones added later. Policies multiply these prices by their coefficients; 0 is free. This is separate from what Providers charge the Zone.')}
          </p>
        </div>
        <button type="button" onClick={() => setGeneration((value) => value + 1)} aria-label={t('aiCenter.policy.refresh', 'Refresh')} title={t('aiCenter.policy.refresh', 'Refresh')} className="aic-icon-btn aic-q-touch"><RefreshCw size={16} strokeWidth={1.5} /></button>
      </header>
      {error && <p className="aic-ink-error text-sm">{error}</p>}

      {unpriced.size > 0 && (
        <div data-testid="prices-unpriced" className="aic-notice flex-col max-md:!items-start md:flex-row" data-tone="warning">
          <span className="min-w-0">{t('aiCenter.prices.unpricedNotice', 'Models without a price: {{count}}. Users who pay (coefficient not 0) cannot use them.', { count: unpriced.size })}</span>
          <button type="button" data-testid="prices-show-unpriced" onClick={() => setFilter('unpriced')} className="aic-btn aic-q-touch md:ml-auto" data-size="sm">{t('aiCenter.prices.showUnpriced', 'Show them')}</button>
        </div>
      )}

      <div className="flex flex-col gap-2 md:flex-row md:items-center">
        <input value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t('aiCenter.prices.search', 'Search model or Provider')} aria-label={t('aiCenter.prices.search', 'Search model or Provider')} className="aic-field aic-q-touch flex-1" />
        <select data-testid="prices-filter" aria-label={t('aiCenter.prices.filter', 'Show')} value={filter} onChange={(event) => setFilter(event.target.value as PriceFilter)} className="aic-field aic-q-touch">
          <option value="in_use">{t('aiCenter.prices.filter.inUse', 'Models in use or priced')}</option>
          <option value="unpriced">{t('aiCenter.prices.filter.unpriced', 'Models without a price')}</option>
          <option value="all">{t('aiCenter.prices.filter.all', 'The whole Model Driver catalog')}</option>
        </select>
      </div>

      <section className="flex flex-col gap-3" data-testid="prices-models">
        <div>
          <h2 className="aic-section-title">{t('aiCenter.prices.byModel', 'Prices by model')}</h2>
          <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.byModelHint', 'From the Model Driver catalog, so a model can be priced before any Provider carries it.')}</p>
        </div>
        {!catalog && <div role="status" className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</div>}
        {catalog && identities.length === 0 && <p className="aic-q-empty">{t('aiCenter.prices.noModels', 'No model matches.')}</p>}
        {identities.map((vendor) => (
          <div key={vendor.vendor} className="aic-card overflow-hidden">
            <div className="aic-label px-4 pt-3 md:px-5">{vendorNames[vendor.vendor] ?? vendor.vendor}</div>
            <div className="divide-y divide-[color:var(--aic-line)]">
            {vendor.models.map((model) => (
              <div key={model.key} data-testid="price-model" data-key={model.key} className="grid grid-cols-1 gap-x-6 gap-y-1 py-2 pl-4 pr-2 md:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)] md:items-center md:pl-5">
                <div className="min-w-0 py-1">
                  <div className="text-sm" style={{ color: 'var(--cp-text)' }}><span className="aic-id">{model.id}</span></div>
                  <div className="mt-0.5 flex items-center gap-1.5 text-xs" style={{ color: 'var(--cp-muted)' }}>
                    {model.unpriced.length > 0 && <span className="aic-dot" data-tone="warning" />}
                    <span className="min-w-0">
                      {model.exact.length === 0
                        ? t('aiCenter.prices.noProvider', 'No Provider carries it yet')
                        : t('aiCenter.prices.carriedBy', 'Exact models: {{count}}', { count: model.exact.length })}
                      {model.unpriced.length > 0 ? ` · ${t('aiCenter.prices.unpricedCount', 'Unpriced: {{count}}', { count: model.unpriced.length })}` : ''}
                    </span>
                  </div>
                </div>
                <PriceCell testId="price-edit" entry={entries.get(model.key)} onEdit={() => setEditing({ key: model.key, label: `${vendorNames[vendor.vendor] ?? vendor.vendor} · ${model.id}` })} />
              </div>
            ))}
            </div>
          </div>
        ))}
      </section>

      <section className="flex flex-col gap-3" data-testid="prices-exceptions">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <h2 className="aic-section-title">{t('aiCenter.prices.exceptions', 'Exact model exceptions')}</h2>
            <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.exceptionsHint', 'A different price for one Provider’s model; it overrides the model price.')}</p>
          </div>
          <button type="button" data-testid="price-exception-add" onClick={() => setPickingException(true)} className="aic-btn aic-q-touch" data-size="sm">
            <Plus size={14} strokeWidth={1.5} />{t('aiCenter.prices.addException', 'Add an exception')}
          </button>
        </div>
        {exceptions.length === 0 && <p className="aic-q-empty">{t('aiCenter.prices.noExceptions', 'No exceptions yet.')}</p>}
        {exceptions.length > 0 && (
          <div className="aic-card divide-y divide-[color:var(--aic-line)] overflow-hidden">
            {exceptions.map((entry) => {
              const exact = entry.entry_key.slice('exact:'.length)
              return (
                <div key={entry.entry_key} data-testid="price-exception" className="grid grid-cols-1 gap-x-6 gap-y-1 py-2 pl-4 pr-2 md:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)] md:items-center md:pl-5">
                  <span className="min-w-0 py-1 text-sm" style={{ color: 'var(--cp-text)' }}><ExactModelLabel exactModel={exact} />{entry.note ? <span className="mt-0.5 block text-xs" style={{ color: 'var(--cp-muted)' }}>{entry.note}</span> : null}</span>
                  <PriceCell entry={entry} onEdit={() => setEditing({ key: entry.entry_key, label: exact })} />
                </div>
              )
            })}
          </div>
        )}
      </section>

      {unmapped.length > 0 && (
        <section className="flex flex-col gap-3" data-testid="prices-unmapped">
          <div>
            <h2 className="aic-section-title">{t('aiCenter.prices.unmapped', 'Models without a Model Driver identity')}</h2>
            <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.unmappedHint', 'These can only be priced one by one.')}</p>
          </div>
          <div className="aic-card divide-y divide-[color:var(--aic-line)] overflow-hidden">
            {unmapped.map((model) => (
              <div key={model.exact} data-testid="price-unmapped" className="grid grid-cols-1 gap-x-6 gap-y-1 py-2 pl-4 pr-2 md:grid-cols-[minmax(0,1fr)_minmax(0,1.4fr)] md:items-center md:pl-5">
                <span className="min-w-0 py-1 text-sm" style={{ color: 'var(--cp-text)' }}><ExactModelLabel exactModel={model.exact} /></span>
                <PriceCell onEdit={() => setEditing({ key: exactPriceKey(model.exact), label: model.exact })} />
              </div>
            ))}
          </div>
        </section>
      )}

      <section className="aic-card flex flex-col gap-3 p-4 md:p-5" data-testid="prices-rates">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <div className="min-w-0">
            <h2 className="aic-section-title">{t('aiCenter.prices.ratesTitle', 'AI Credit rates')}</h2>
            <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.ratesShort', 'Price models without an entry from what their Provider reports it costs.')}</p>
          </div>
          <button type="button" data-testid="price-rates-edit" onClick={() => setRatesOpen(true)} className="aic-btn aic-q-touch" data-size="sm">
            {t('aiCenter.prices.editRates', 'Edit rates')}
          </button>
        </div>
        {Object.keys(rates).length === 0
          ? <p className="text-[13px]" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.prices.noRates', 'No rates yet. Provider costs are not turned into AI Credit.')}</p>
          : (
            <div className="aic-num flex flex-wrap gap-x-6 gap-y-1 text-sm" style={{ color: 'var(--cp-text)' }}>
              {Object.entries(rates).map(([currency, rate]) => <span key={currency} data-testid="price-rate">1 {currency} = {formatRate(rate, locale)} {t('aiCenter.policy.unit.credit', 'AI Credit')}</span>)}
            </div>
          )}
      </section>

      {editing && prices && (
        <PriceEntryDialog
          api={api}
          entryKey={editing.key}
          label={editing.label}
          revision={prices.revision}
          entry={entries.get(editing.key)}
          onClose={() => setEditing(null)}
          onSaved={(next) => { setPrices(next); setEditing(null) }}
        />
      )}
      {pickingException && (
        <Modal title={t('aiCenter.prices.addException', 'Add an exception')} onClose={() => setPickingException(false)} testId="price-exception-pick">
          <ExceptionPicker
            models={inventory.map((model) => model.exact).filter((exact) => !entries.has(exactPriceKey(exact)))}
            onPick={(exact) => { setPickingException(false); setEditing({ key: exactPriceKey(exact), label: exact }) }}
            onCancel={() => setPickingException(false)}
          />
        </Modal>
      )}
      {ratesOpen && prices && (
        <RatesDialog
          rates={rates}
          revision={prices.revision}
          onClose={() => setRatesOpen(false)}
          onSave={async (next, revision) => { setPrices(await api.updatePrices({ expected_revision: revision, credit_rates: next })); setRatesOpen(false) }}
        />
      )}
    </div>
  )
}

function ExceptionPicker({ models, onPick, onCancel }: { models: string[]; onPick: (exact: string) => void; onCancel: () => void }) {
  const { t } = useI18n()
  const [value, setValue] = useState(models[0] ?? '')
  return (
    <>
      <label className="flex flex-col gap-1.5">
        <span className="aic-q-label">{t('aiCenter.prices.exactModel', 'Exact model')}</span>
        <select data-testid="price-exception-model" value={value} onChange={(event) => setValue(event.target.value)} className="aic-field aic-q-touch w-full">
          {models.map((model) => <option key={model} value={model}>{model}</option>)}
        </select>
      </label>
      <div className="mt-6 flex flex-col-reverse gap-2 md:flex-row md:justify-end">
        <button type="button" onClick={onCancel} className="aic-btn aic-btn-ghost aic-q-touch">{t('common.cancel', 'Cancel')}</button>
        <button type="button" data-testid="price-exception-continue" disabled={!value} onClick={() => onPick(value)} className="aic-btn aic-btn-primary aic-q-touch">{t('aiCenter.policy.continue', 'Continue')}</button>
      </div>
    </>
  )
}
