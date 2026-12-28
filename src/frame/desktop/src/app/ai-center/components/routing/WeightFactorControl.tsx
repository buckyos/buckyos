import { useState } from 'react'
import { RotateCcw, SlidersHorizontal } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { useAICCStore, useRoutingState } from '../../hooks/use-aicc-store'
import {
  commandStatus,
  commandValue,
  findCommand,
  upsertCommand,
  withCommandValue,
  type RoutingCommand,
} from '../../datamodel/routing'

type FactorCommand = Exclude<RoutingCommand, { kind: 'item_weight' }>

export function WeightFactorControl({ subject, label, compact = false }: { subject: FactorCommand; label: string; compact?: boolean }) {
  const { t } = useI18n()
  const store = useAICCStore()
  const { data: state, mutate } = useRoutingState()
  const [draft, setDraft] = useState('')
  const [saving, setSaving] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const current = state ? findCommand(state.commands, subject) : undefined
  const status = current ? commandStatus(state, current) : undefined
  const factor = current ? commandValue(current) : 1
  const parsed = Number(draft)
  const valid = draft.trim() !== '' && Number.isFinite(parsed) && parsed >= 0 && parsed !== factor

  const save = async (value: number) => {
    if (!state) return
    setSaving(true)
    setError(null)
    try {
      await store.saveRoutingCommands(upsertCommand(state.commands, withCommandValue(subject, value), value === 1), state.settingsRevision)
      setDraft('')
      await mutate()
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
      await mutate()
    } finally {
      setSaving(false)
    }
  }

  return (
    <div className={compact ? 'flex flex-wrap items-center gap-1.5 text-xs' : 'aic-inset flex flex-col gap-2 p-3 text-xs'} data-testid="weight-factor" data-subject={label}>
      <span className="inline-flex items-center gap-1.5" style={{ color: 'var(--cp-muted)' }} title={t('aiCenter.models.factorHint', 'Routing weight factor. 1.0 is the default; raise it to prefer, lower it to avoid. 0 disables.')}>
        <SlidersHorizontal size={13} strokeWidth={1.5} />
        {compact ? t('aiCenter.models.factorShort', 'Priority') : t('aiCenter.models.factorTitle', 'Routing priority for {{label}}', { label })}
        <strong className="aic-id font-medium" style={{ color: 'var(--cp-text)' }} data-testid="weight-factor-value">× {factor.toFixed(2).replace(/0$/, '')}</strong>
      </span>
      {!compact && (
        <span style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.models.factorHint', 'Routing weight factor. 1.0 is the default; raise it to prefer, lower it to avoid. 0 disables.')}</span>
      )}
      <form
        className="inline-flex items-center gap-1"
        onSubmit={(event) => {
          event.preventDefault()
          if (valid) void save(parsed)
        }}
      >
        <input
          type="number"
          min={0}
          step={0.1}
          value={draft}
          placeholder={factor.toString()}
          onChange={(event) => setDraft(event.target.value)}
          aria-label={t('aiCenter.models.factorInput', 'Weight factor for {{label}}', { label })}
          className="aic-field aic-num !min-h-8 w-16 !px-2 text-xs"
        />
        <button type="submit" disabled={!valid || saving || !state} className="aic-btn" data-size="sm">
          {t('aiCenter.models.factorApply', 'Apply')}
        </button>
        {current && (
          <button
            type="button"
            disabled={saving}
            onClick={() => void save(1)}
            aria-label={t('aiCenter.models.factorReset', 'Reset to 1.0')}
            title={t('aiCenter.models.factorReset', 'Reset to 1.0')}
            className="aic-icon-btn !h-8 !w-8"
          >
            <RotateCcw size={13} strokeWidth={1.5} />
          </button>
        )}
      </form>
      {status?.staleReason && (
        <span className="inline-flex items-center gap-1.5" style={{ color: 'var(--cp-muted)' }}><span className="aic-dot" data-tone="warning" />{status.staleReason}</span>
      )}
      {error && <span role="alert" style={{ color: 'var(--aic-ink-error)' }}>{error}</span>}
    </div>
  )
}
