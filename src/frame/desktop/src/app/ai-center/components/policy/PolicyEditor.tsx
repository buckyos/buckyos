import { useState } from 'react'
import { Pencil, Plus, Trash2 } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { formatRate, type PolicyBody } from '../../datamodel/policy'
import { ExactModelLabel, LimitAmount, Segmented } from './PolicyWidgets'
import { usePeriodLabel, useUnitLabel } from './policy-labels'
import { policyRules, ruleKey, writeRule, type EditorProvider, type PolicyRule } from './policy-rules'
import { PolicyRuleDialog } from './PolicyRuleDialog'

export type { EditorProvider } from './policy-rules'

function RuleDescription({ rule }: { rule: PolicyRule }) {
  const { t, locale } = useI18n()
  const periodLabel = usePeriodLabel()
  const unitLabel = useUnitLabel()
  switch (rule.kind) {
    case 'limit':
      return <>{t('aiCenter.quota.limit')} · {periodLabel(rule.limit.period)} · <LimitAmount value={rule.limit.amount} unit={rule.limit.unit} /> {unitLabel(rule.limit.unit)}</>
    case 'coefficient':
      return <>{t('aiCenter.quota.coefficient')} · {rule.coefficient === 0 ? t('aiCenter.policy.coefficient.free') : `×${formatRate(rule.coefficient, locale)}`}</>
    case 'access':
      return <>{t('aiCenter.policy.providerAccess')} · {rule.allowed ? t('aiCenter.policy.providerAccess.on') : t('aiCenter.policy.providerAccess.off')}</>
    case 'visibility': {
      const labels = {
        all_models: 'aiCenter.policy.visibility.allModels', selected_models: 'aiCenter.policy.visibility.selected',
        hidden: 'aiCenter.policy.visibility.hidden', true: 'aiCenter.policy.visibility.shown', false: 'aiCenter.policy.visibility.hidden',
      } as const
      return <>{t('aiCenter.quota.visibility')} · {t(labels[`${rule.visibility}`])}</>
    }
  }
}

export function PolicyEditor({ active, personal, body, onChange, providers }: {
  active: boolean
  personal: boolean
  body: PolicyBody
  onChange: (body: PolicyBody) => void
  providers: EditorProvider[]
}) {
  const { t } = useI18n()
  const [editing, setEditing] = useState<PolicyRule | 'new' | null>(null)
  const rules = policyRules(body)
  return (
    <div className="flex min-w-0 flex-col gap-4" data-testid="policy-editor">
      {!personal && <div className="aic-card flex flex-col gap-3 p-4 md:p-5">
        <span className="aic-section-title">{t('aiCenter.quota.defaultVisibility')}</span>
        <div className="max-w-md"><Segmented label={t('aiCenter.quota.defaultVisibility')} testId="policy-all-providers"
          value={body.all_providers ? 'all' : 'inherit'}
          onChange={(value) => onChange({ ...body, all_providers: value === 'all' ? true : undefined })}
          options={[
            { value: 'inherit', label: t('aiCenter.quota.inherit') },
            { value: 'all', label: t('aiCenter.quota.openAll') },
          ]} /></div>
      </div>}
      <section className="aic-card min-w-0 px-4 pt-4 pb-2 md:px-5">
        <header className="mb-3 flex flex-wrap items-center justify-between gap-2">
          <h3 className="aic-section-title">{t('aiCenter.quota.rules')}</h3>
          <button type="button" data-testid="policy-rule-add" onClick={() => setEditing('new')} className="aic-btn aic-q-touch" data-size="sm">
            <Plus size={14} strokeWidth={1.5} />{t('aiCenter.quota.addRule')}
          </button>
        </header>
        {rules.length === 0 && <p className="pb-3 text-sm" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.noRules')}</p>}
        <ul className="m-0 list-none p-0">
          {rules.map((rule) => (
            <li key={ruleKey(rule)} data-testid="policy-rule-row" className="flex min-w-0 items-center gap-2 py-3" style={{ borderTop: '1px solid var(--aic-line)' }}>
              <div className="min-w-0 flex-1">
                <div className="text-sm font-medium [overflow-wrap:anywhere]" style={{ color: 'var(--cp-text)' }}>{rule.scope === 'model' ? <ExactModelLabel exactModel={rule.name} /> : rule.name || t('aiCenter.policy.resource.all')}</div>
                <div className="mt-0.5 text-xs" style={{ color: 'var(--cp-muted)' }}><RuleDescription rule={rule} /></div>
              </div>
              <button type="button" aria-label={t('aiCenter.quota.editRule')} title={t('aiCenter.quota.editRule')} onClick={() => setEditing(rule)} className="aic-icon-btn aic-q-touch" data-variant="ghost"><Pencil size={16} strokeWidth={1.5} /></button>
              <button type="button" data-testid="policy-rule-remove" aria-label={t('aiCenter.quota.removeRule')} title={t('aiCenter.quota.removeRule')} onClick={() => onChange(writeRule(body, rule, true))} className="aic-icon-btn aic-q-touch" data-variant="ghost"><Trash2 size={16} strokeWidth={1.5} /></button>
            </li>
          ))}
        </ul>
      </section>
      {active && editing && <PolicyRuleDialog body={body} providers={providers} personal={personal} initial={editing === 'new' ? undefined : editing} onClose={() => setEditing(null)} onChange={(next) => { onChange(next); setEditing(null) }} />}
    </div>
  )
}
