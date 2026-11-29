import { AlertTriangle, ChevronRight, Lock } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { agentRequiredUsecase, skippedLayers, type DefaultTreeSource, type UsecaseRow } from '../../datamodel/usecases'
import { defaultTreeLabel } from '../home/config-feed-labels'
import { ExactModelLabel, StatusDot } from '../policy/PolicyWidgets'
import { panelStyle } from '../policy/policy-labels'
import { useCoverageStatus, useFallbackText, useModelStateLabel, useSourceLabel, useUsecaseName } from './usecase-labels'

const muted = { color: 'var(--cp-muted)' }

function LockMark() {
  const { t } = useI18n()
  const label = t('aiCenter.usecases.locked', 'Locked by the administrator')
  return <span role="img" aria-label={label} title={label} data-testid="usecase-lock" className="inline-flex shrink-0" style={muted}><Lock size={12} aria-hidden /></span>
}

function ModelCell({ row, groupNames }: { row: UsecaseRow; groupNames: Record<string, string> }) {
  const { t } = useI18n()
  const sourceLabel = useSourceLabel(groupNames)
  const stateLabel = useModelStateLabel()
  const status = useCoverageStatus()(row)
  return (
    <div className="flex min-w-0 flex-col gap-0.5">
      <span className="inline-flex min-w-0 items-center gap-1" data-testid="usecase-model">
        {row.model ? <ExactModelLabel exactModel={row.model} /> : <span className="leading-5" data-testid="usecase-reason" style={muted}>{(!row.removed && status.detail) || '—'}</span>}
        {row.model_locked && <LockMark />}
      </span>
      {row.removed && (row.layers ?? []).filter((layer) => layer.model).map((layer) => (
        <span key={layer.layer} data-testid="usecase-kept" className="break-words text-xs" style={muted}>
          {t('aiCenter.usecases.removedKept', '{{layer}} selected {{model}} (kept, not used)', { layer: sourceLabel(layer.layer), model: layer.model ?? '' })}
        </span>
      ))}
      {!row.removed && skippedLayers(row).map((layer) => (
        <span key={layer.layer} data-testid="usecase-skipped" data-state={layer.model_state} className="flex items-start gap-1 text-xs" style={{ color: 'var(--cp-warning)' }}>
          <AlertTriangle size={12} className="mt-0.5 shrink-0" />
          <span className="min-w-0 break-words">
            {t('aiCenter.usecases.skipped', '{{layer}} selected {{model}} ({{state}}). This choice is currently skipped.', {
              layer: sourceLabel(layer.layer),
              model: layer.model ?? '',
              state: stateLabel(layer.model_state ?? 'missing'),
            })}
          </span>
        </span>
      ))}
    </div>
  )
}

function PolicyCell({ row }: { row: UsecaseRow }) {
  const text = useFallbackText()(row)
  if (!row.model && row.on_unavailable === 'none') return <span data-testid="usecase-policy" data-policy="none" style={muted}>—</span>
  return (
    <div className="flex min-w-0 flex-col gap-0.5" data-testid="usecase-policy" data-policy={row.on_unavailable}>
      <span className="inline-flex items-center gap-1">{text.policy}{row.on_unavailable_locked && <LockMark />}</span>
      {text.outcome && <span className="break-words text-xs" style={{ color: text.warning ? 'var(--cp-warning)' : 'var(--cp-muted)' }}>{text.outcome}</span>}
    </div>
  )
}

function StatusCell({ row }: { row: UsecaseRow }) {
  const status = useCoverageStatus()(row)
  return (
    <span title={status.detail} className="inline-flex">
      <StatusDot testId="usecase-status" status={row.enabled !== undefined ? (row.enabled ? 'on' : 'off') : row.coverage} tone={status.tone} label={status.label} />
    </span>
  )
}

export function UsecaseCards({ rows, groupNames, defaultTree, onOpen }: {
  rows: UsecaseRow[]
  groupNames: Record<string, string>
  /** Where the default layer came from (`routing.usecases.default_tree`). */
  defaultTree?: DefaultTreeSource
  onOpen: (row: UsecaseRow) => void
}) {
  const { t } = useI18n()
  const name = useUsecaseName()
  const sourceLabel = useSourceLabel(groupNames)
  return (
    <div className="grid gap-3" style={{ gridTemplateColumns: 'repeat(auto-fit, minmax(min(100%, 17rem), 1fr))' }} data-testid="usecase-table">
      {rows.map((row) => {
        const required = agentRequiredUsecase(row.usecase)
        return (
          <article
            key={row.usecase}
            data-testid="usecase-row"
            data-usecase={row.usecase}
            data-coverage={row.coverage}
            data-required={required}
            data-removed={row.removed === true}
            className="group relative flex min-w-0 flex-col gap-3 rounded-xl p-4 text-sm hover:shadow-sm"
            style={panelStyle}
          >
            <div className="flex min-w-0 items-start justify-between gap-3">
              <div className="min-w-0">
                <h3 className="text-base font-semibold" style={{ color: 'var(--cp-text)' }}>
                  <button type="button" onClick={() => onOpen(row)} className="text-left outline-none after:absolute after:inset-0 after:rounded-xl focus-visible:after:ring-2 focus-visible:after:ring-[var(--cp-accent)]">
                    {name(row.usecase)}
                  </button>
                </h3>
                <span className="break-all font-mono text-xs" style={muted}>{row.usecase}</span>
              </div>
              <ChevronRight size={16} aria-hidden className="mt-1 shrink-0" style={muted} />
            </div>
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              {!row.removed && <span className="rounded-md px-2 py-1 text-xs font-medium" style={required
                ? { color: 'var(--cp-accent)', background: 'color-mix(in srgb, var(--cp-accent) 10%, var(--cp-surface))' }
                : { ...muted, background: 'var(--cp-surface-2)' }}>
                {required ? t('aiCenter.manage.required', 'Required by the built-in Agent') : t('aiCenter.manage.optional', 'Optional')}
              </span>}
              <StatusCell row={row} />
            </div>
            <p data-testid="usecase-description" className="grow text-sm leading-5" style={{ color: 'var(--cp-text)' }}>
              {row.removed
                ? t('aiCenter.usecases.status.removedHint', 'A logical tree update removed this usecase. The settings saved for it are kept but no longer used.')
                : t(`aiCenter.usecases.description.${row.usecase}`, t('aiCenter.manage.customUsecase', 'Routes {{type}} requests for this usecase.', { type: row.api_type }))}
            </p>
            <dl className="grid grid-cols-[auto_minmax(0,1fr)] gap-x-3 gap-y-1.5 border-t pt-3 text-xs" style={{ color: 'var(--cp-text)', borderColor: 'var(--cp-border)' }}>
              <dt style={muted}>{t('aiCenter.usecases.col.model', 'Model')}</dt>
              <dd className="min-w-0"><ModelCell row={row} groupNames={groupNames} /></dd>
              <dt style={muted}>{t('aiCenter.usecases.col.source', 'Source')}</dt>
              <dd className="min-w-0 break-words">
                <span data-testid="usecase-source">{row.model ? sourceLabel(row.model_source) : '—'}</span>
                {row.model && (!row.model_source || row.model_source === 'default') && defaultTree && (
                  <span className="block" style={muted} data-testid="usecase-default-tree" data-kind={defaultTree.kind}>{defaultTreeLabel(t, defaultTree)}</span>
                )}
              </dd>
              <dt style={muted}>{t('aiCenter.usecases.col.unavailable', 'When unavailable')}</dt>
              <dd className="min-w-0"><PolicyCell row={row} /></dd>
            </dl>
          </article>
        )
      })}
    </div>
  )
}
