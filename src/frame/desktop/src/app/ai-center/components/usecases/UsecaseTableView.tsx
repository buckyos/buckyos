import { useState } from 'react'
import { Check } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { isRevisionConflict } from '../../../../api/aicc_routing'
import { useInvalidateUsecases, useRoutingApi, useUsecaseTable } from '../../hooks/use-routing-api'
import { usePickableModels, useUsecaseRequirements } from '../../hooks/use-aicc-store'
import { FALLBACK_LLM, modelServesUsecase, needsAttention, type RoutingUsecasesResponse, type UsecaseRow } from '../../datamodel/usecases'
import { ExactModelLabel, Segmented, StatusDot } from '../policy/PolicyWidgets'
import { errorText } from '../policy/policy-labels'
import { Switch } from '../shared/Switch'
import { UsecaseCards } from './UsecaseCards'
import { UsecaseEditPanel } from './UsecaseEditPanel'
import { useSourceLabel } from './usecase-labels'

const muted = { color: 'var(--cp-muted)' }

function FallbackLlmCard({ row, table, isAdmin, groupNames, onOpen, onChanged }: {
  row: UsecaseRow
  table: RoutingUsecasesResponse
  isAdmin: boolean
  groupNames: Record<string, string>
  onOpen: () => void
  onChanged: () => void
}) {
  const { t } = useI18n()
  const api = useRoutingApi()
  const sourceLabel = useSourceLabel(groupNames)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const enabled = row.enabled === true
  const canToggle = isAdmin && (table.view === 'zone' || table.view === 'self')
  const toggle = async (next: boolean) => {
    setBusy(true)
    setError(null)
    try {
      await api.setUsecase({ target: 'zone', usecase: FALLBACK_LLM, enabled: next, revision: table.settings_revision })
    } catch (reason) {
      setError(isRevisionConflict(reason)
        ? t('aiCenter.usecases.conflict', 'This table was changed elsewhere and has been reloaded. Check your choice and save again.')
        : errorText(reason))
    } finally {
      setBusy(false)
      onChanged()
    }
  }
  return (
    <section data-testid="fallback-llm" data-enabled={enabled} className="aic-card flex flex-col gap-3 p-5">
      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <h3 className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
            {t('aiCenter.usecases.name.llm.fallback', 'Fallback LLM')} <span className="aic-id text-xs font-normal" style={muted}>{FALLBACK_LLM}</span>
          </h3>
          <span className="text-xs" style={muted}>{t('aiCenter.manage.optional', 'Optional')}</span>
          <p className="mt-1 text-xs leading-5" style={muted}>
            {t('aiCenter.usecases.fallback.hint', 'Turning it on means at least one LLM can keep the system running: LLM usecases without a model of their own use it, and sessions using it show a warning. A Provider failure never switches to it.')}
          </p>
        </div>
        {canToggle
          ? <Switch checked={enabled} disabled={busy} onChange={(next) => void toggle(next)} label={t('aiCenter.usecases.name.llm.fallback', 'Fallback LLM')} testId="fallback-llm-switch" />
          : <StatusDot tone={enabled ? 'ok' : 'muted'} label={enabled ? t('aiCenter.usecases.fallback.on', 'On') : t('aiCenter.usecases.fallback.off', 'Off')} />}
      </div>
      <div className="flex flex-wrap items-center justify-between gap-2 text-xs" style={{ color: 'var(--cp-text)' }}>
        <span className="min-w-0" data-testid="fallback-llm-model">
          {row.model
            ? <><ExactModelLabel exactModel={row.model} /> <span style={muted}>· {sourceLabel(row.model_source)}</span></>
            : <span style={muted}>{t('aiCenter.usecases.noModel', 'No model')}</span>}
        </span>
        <button type="button" onClick={onOpen} className="aic-btn min-h-10">{t('aiCenter.usecases.chooseModel', 'Choose model')}</button>
      </div>
      {!isAdmin && <p className="text-xs" style={muted}>{t('aiCenter.usecases.fallback.adminOnly', 'Only an administrator can turn it on or off.')}</p>}
      {error && <p role="alert" className="break-words text-xs" style={{ color: 'var(--aic-ink-error)' }}>{error}</p>}
    </section>
  )
}

/** Choosing the usecases of one model (from a local model's "Choose usecases"). */
export interface UsecasePick {
  model: string
  onDone: () => void
}

/** The usecase table of one view with its filter, the fallback LLM and the edit panel. With `pick`, only the usecases
 * that model can serve, each opening with it filled in. */
export function UsecaseTableView({ view, groupNames, isAdmin, onChanged, pick }: {
  view: string
  groupNames: Record<string, string>
  isAdmin: boolean
  /** A layer of the view changed (a group's version moves on). */
  onChanged?: () => void
  pick?: UsecasePick
}) {
  const { t } = useI18n()
  const api = useRoutingApi()
  const { data, error, mutate } = useUsecaseTable(view)
  const invalidate = useInvalidateUsecases()
  const models = usePickableModels()
  const requirements = useUsecaseRequirements()
  const table = data?.view === view ? data : undefined
  const [filter, setFilter] = useState<'essential' | 'all' | 'attention'>(pick ? 'all' : 'essential')
  const [open, setOpen] = useState<string | null>(null)
  const [notice, setNotice] = useState<{ usecase: string; kind: 'saved' | 'conflict' } | null>(null)
  const changed = () => {
    void invalidate()
    onChanged?.()
  }

  if (!table) {
    return error ? (
      <div role="alert" className="aic-notice flex-wrap justify-between" data-tone="error">
        <span className="min-w-0 break-words">{t('aiCenter.usecases.loadFailed', 'Could not load the usecase table: {{error}}', { error: errorText(error) })}</span>
        <button type="button" className="min-h-10 px-3 underline" onClick={() => void mutate()}>{t('common.retry', 'Retry')}</button>
      </div>
    ) : (
      <div role="status" className="flex items-center justify-center gap-2 py-12 text-sm" style={muted}>
        <LoadingOrb size={18} decorative />{t('aiCenter.usecases.loading', 'Loading usecases…')}
      </div>
    )
  }

  const serves = (row: UsecaseRow) => !pick || (!row.removed && modelServesUsecase(models, pick.model, row, requirements))
  const rows = table.rows.filter((row) => row.usecase !== FALLBACK_LLM && serves(row))
    .sort((a, b) => Number(b.essential === true) - Number(a.essential === true))
  const fallbackRow = table.rows.find((row) => row.usecase === FALLBACK_LLM && serves(row))
  const known = !pick || models.some((model) => model.exact_model === pick.model)
  const essential = rows.filter((row) => row.essential === true)
  const attention = rows.filter(needsAttention)
  const visible = filter === 'essential' ? essential : filter === 'attention' ? attention : rows
  const openRow = table.rows.find((row) => row.usecase === open)
  const openEditor = (row: UsecaseRow) => {
    setNotice(null)
    setOpen(row.usecase)
  }

  const done = () => {
    setFilter('essential')
    pick?.onDone()
  }

  return (
    <div className="flex min-w-0 flex-col gap-3" data-testid="usecase-view" data-view={view} data-can-edit={table.can_edit}>
      {pick && <div role="status" className="aic-notice flex-wrap justify-between gap-3" data-testid="usecase-pick">
        <div className="min-w-0 flex-1">
          <p className="break-words text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.local.pick.title', undefined, { model: pick.model })}</p>
          <p className="mt-0.5 text-xs leading-5" style={muted}>
            {!known ? t('aiCenter.local.pick.unknown', undefined, { model: pick.model })
              : rows.length || fallbackRow ? t('aiCenter.local.pick.hint') : t('aiCenter.local.pick.none', undefined, { model: pick.model })}
          </p>
        </div>
        <button type="button" className="aic-btn min-h-10 shrink-0" onClick={done}><Check size={14} strokeWidth={1.5} />{t('aiCenter.local.pick.done')}</button>
      </div>}
      <div className="sm:w-[30rem]">
        <Segmented
          label={t('aiCenter.usecases.filter', 'Show')}
          value={filter}
          onChange={setFilter}
          testId="usecase-filter"
          options={[
            { value: 'essential', label: t('aiCenter.usecases.filterEssential', 'Essential ({{count}})', { count: essential.length }) },
            { value: 'all', label: t('aiCenter.usecases.filterAll', 'All ({{count}})', { count: rows.length }) },
            { value: 'attention', label: t('aiCenter.usecases.filterAttention', 'Needs attention ({{count}})', { count: attention.length }) },
          ]}
        />
      </div>
      {visible.length > 0
        ? <UsecaseCards rows={visible} groupNames={groupNames} defaultTree={table.default_tree} onOpen={openEditor} />
        : <p className="aic-card p-6 text-center text-sm" style={muted}>{t('aiCenter.usecases.nothingNeedsAttention', 'Nothing needs attention.')}</p>}
      {fallbackRow && <FallbackLlmCard row={fallbackRow} table={table} isAdmin={isAdmin} groupNames={groupNames} onOpen={() => openEditor(fallbackRow)} onChanged={changed} />}
      {openRow && (
        <UsecaseEditPanel
          key={`${openRow.usecase}:${table.revision}:${table.settings_revision}`}
          api={api}
          row={openRow}
          table={table}
          view={view}
          groupNames={groupNames}
          preselect={pick?.model}
          notice={notice?.usecase === openRow.usecase ? notice.kind : null}
          onSaved={(kind) => {
            setNotice({ usecase: openRow.usecase, kind })
            changed()
          }}
          onClose={() => setOpen(null)}
        />
      )}
    </div>
  )
}
