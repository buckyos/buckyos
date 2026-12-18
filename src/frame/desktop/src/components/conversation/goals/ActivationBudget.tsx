import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { formatTokens } from '../worksessions/model'
import { ACTIVATION_BUDGET_CHOICES } from './model'

interface ActivationBudgetSelectProps {
  label: string
  /** What is set here; undefined: `fallback` applies. */
  value: number | undefined
  /** What applies when nothing is set here, and the label of that choice. */
  fallback: number | undefined
  fallbackLabel: (tokens: string) => string
  hint?: string
  /** `null`: nothing set here any more. */
  onSave: (tokens: number | null) => Promise<void>
  testId: string
  /** `section`: a heading like the other parts of a panel, the choice under it. */
  layout?: 'row' | 'section'
}

/** What one wake-up of a Goal may spend: a default and a few sizes, saved as soon as one is picked. */
export function ActivationBudgetSelect({ label, value, fallback, fallbackLabel, hint, onSave, testId, layout = 'row' }: ActivationBudgetSelectProps) {
  const { t } = useI18n()
  const [saving, setSaving] = useState(false)
  const [failed, setFailed] = useState(false)
  const choices = [...new Set<number>([...ACTIVATION_BUDGET_CHOICES, ...(value ? [value] : [])])].sort((a, b) => a - b)
  const pick = async (raw: string) => {
    setSaving(true)
    setFailed(false)
    try {
      await onSave(raw === '' ? null : Number(raw))
    } catch {
      setFailed(true)
    } finally {
      setSaving(false)
    }
  }
  return (
    <div className="space-y-1" data-testid={testId} data-value={value ?? ''}>
      <label className={layout === 'section' ? 'flex min-w-0 flex-col items-start gap-1' : 'flex min-w-0 flex-wrap items-center justify-between gap-x-3 gap-y-1'}>
        <span className={layout === 'section' ? 'text-[12px] font-medium text-[color:var(--cp-muted)]' : 'min-w-0 text-[13px] text-[color:var(--cp-text)]'}>{label}</span>
        <select
          className="min-h-11 max-w-full shrink-0 rounded-lg border border-[color:var(--cp-border)] bg-[color:var(--cp-surface)] px-2 text-sm text-[color:var(--cp-text)] disabled:opacity-40 md:min-h-9"
          value={value ?? ''}
          disabled={saving}
          onChange={event => void pick(event.target.value)}
          data-testid={`${testId}-select`}
        >
          <option value="">{fallbackLabel(fallback ? formatTokens(fallback) : '—')}</option>
          {choices.map(tokens => <option key={tokens} value={tokens}>{t('messagehub.goals.budget.tokens', undefined, { tokens: formatTokens(tokens) })}</option>)}
        </select>
      </label>
      {hint ? <p className="text-xs leading-5 text-[color:var(--cp-muted)]">{hint}</p> : null}
      {failed ? <p role="alert" className="text-xs text-[color:var(--cp-danger)]" data-testid={`${testId}-failed`}>{t('messagehub.goals.budget.failed')}</p> : null}
    </div>
  )
}
