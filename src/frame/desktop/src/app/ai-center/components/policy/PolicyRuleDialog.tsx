import { useState, type ReactNode } from 'react'
import { useI18n } from '../../../../i18n/provider'
import {
  LIMIT_PERIODS, LIMIT_UNITS, parseLimitAmount, splitExactModel,
  type LimitPeriod, type LimitUnit, type PolicyBody, type ProviderVisibility,
} from '../../datamodel/policy'
import { Modal } from './PolicyWidgets'
import { buttonStyle, fieldStyle, usePeriodLabel, useUnitLabel } from './policy-labels'
import { policyRules, ruleKey, writeRule, type EditorProvider, type PolicyRule, type RuleValue, type RuleTarget } from './policy-rules'

const inputClass = 'min-h-10 w-full min-w-0 rounded-lg px-3 text-sm'

function FormField({ label, children }: { label: string; children: ReactNode }) {
  return <label className="flex min-w-0 flex-col gap-1.5 text-sm font-medium">{label}{children}</label>
}

export function PolicyRuleDialog({ body, providers, personal, initial, onClose, onChange }: {
  body: PolicyBody
  providers: EditorProvider[]
  personal: boolean
  initial?: PolicyRule
  onClose: () => void
  onChange: (body: PolicyBody) => void
}) {
  const { t } = useI18n()
  const periodLabel = usePeriodLabel()
  const unitLabel = useUnitLabel()
  const [scope, setScope] = useState<RuleTarget['scope']>(initial?.scope ?? 'all')
  const [provider, setProvider] = useState(initial?.scope === 'provider' ? initial.name : initial?.scope === 'model' ? splitExactModel(initial.name).provider : '')
  const [model, setModel] = useState(initial?.scope === 'model' ? initial.name : '')
  const [kind, setKind] = useState<RuleValue['kind']>(initial?.kind ?? 'limit')
  const [period, setPeriod] = useState<LimitPeriod>(initial?.kind === 'limit' ? initial.limit.period : '24h')
  const [unit, setUnit] = useState<LimitUnit>(initial?.kind === 'limit' ? initial.limit.unit : 'credit')
  const [amount, setAmount] = useState(initial?.kind === 'limit' ? initial.limit.amount : '')
  const [coefficient, setCoefficient] = useState(initial?.kind === 'coefficient' ? String(initial.coefficient) : '1')
  const [allowed, setAllowed] = useState(initial?.kind === 'access' ? initial.allowed : true)
  const [visibility, setVisibility] = useState<string>(initial?.kind === 'visibility' ? String(initial.visibility) : 'hidden')
  const title = initial ? t('aiCenter.quota.editRule') : t('aiCenter.quota.addRule')
  // Stored names can be edited even if their provider has since gone offline.
  const names = new Set(providers.map((item) => item.name))
  if (initial?.scope === 'provider') names.add(initial.name)
  if (initial?.scope === 'model') names.add(splitExactModel(initial.name).provider)
  const models = new Set(providers.find((item) => item.name === provider)?.models ?? [])
  if (initial?.scope === 'model' && splitExactModel(initial.name).provider === provider) models.add(initial.name)
  const target = { scope, name: scope === 'all' ? '' : scope === 'provider' ? provider : model }
  const options: [string, string][] = []
  if (scope === 'provider') {
    if (!personal) options.push(['all_models', t('aiCenter.policy.visibility.allModels')])
    options.push(['selected_models', t('aiCenter.policy.visibility.selected')], ['hidden', t('aiCenter.policy.visibility.hidden')])
  } else {
    if (!personal || body.providers?.[provider]?.visible === 'selected_models') options.push(['true', t('aiCenter.policy.visibility.shown')])
    options.push(['false', t('aiCenter.policy.visibility.hidden')])
  }
  const chosenVisibility = options.some(([value]) => value === visibility) ? visibility : options[options.length - 1][0]
  const normalizedAmount = parseLimitAmount(unit, amount)
  const multiplier = Number(coefficient)
  let rule: PolicyRule | null = null
  switch (kind) {
    case 'limit':
      if (normalizedAmount !== null) rule = { ...target, kind, limit: { period, unit, amount: normalizedAmount } }
      break
    case 'coefficient':
      if (coefficient.trim() && Number.isFinite(multiplier) && multiplier >= 0) rule = { ...target, kind, coefficient: multiplier }
      break
    case 'visibility':
      rule = { ...target, kind, visibility: scope === 'provider' ? chosenVisibility as ProviderVisibility : chosenVisibility === 'true' }
      break
    case 'access':
      rule = { ...target, kind, allowed }
      break
  }
  const otherBody = initial ? writeRule(body, initial, true) : body
  const duplicate = rule && policyRules(otherBody).some((other) => ruleKey(other) === ruleKey(rule))
  const validTarget = scope === 'all' || (scope === 'provider' ? names.has(provider) : models.has(model))
  return (
    <Modal title={title} testId="policy-rule-dialog" onClose={onClose}>
      <form className="flex flex-col gap-4" style={{ color: 'var(--cp-text)' }} onSubmit={(event) => {
        event.preventDefault()
        if (rule && validTarget && !duplicate) onChange(writeRule(otherBody, rule))
      }}>
        <FormField label={t('aiCenter.quota.scope')}>
          <select data-testid="policy-rule-scope" autoFocus value={scope} className={inputClass} style={fieldStyle} onChange={(event) => {
            const next = event.target.value as RuleTarget['scope']
            setScope(next)
            if ((next === 'all' && kind === 'visibility') || (next !== 'all' && kind === 'access')) setKind('limit')
          }}>
            <option value="all">{t('aiCenter.policy.resource.all')}</option>
            <option value="provider">{t('aiCenter.quota.oneProvider')}</option>
            <option value="model">{t('aiCenter.quota.oneModel')}</option>
          </select>
        </FormField>
        {scope !== 'all' && <FormField label={t('aiCenter.quota.provider')}>
          <select data-testid="policy-rule-provider" value={provider} className={inputClass} style={fieldStyle} onChange={(event) => { setProvider(event.target.value); setModel('') }}>
            <option value="" disabled>{t('aiCenter.quota.pickProvider')}</option>
            {[...names].map((name) => <option key={name}>{name}</option>)}
          </select>
        </FormField>}
        {scope === 'model' && <FormField label={t('aiCenter.quota.model')}>
          <select data-testid="policy-rule-model" value={model} disabled={!provider} className={inputClass} style={fieldStyle} onChange={(event) => setModel(event.target.value)}>
            <option value="" disabled>{t('aiCenter.quota.pickModel')}</option>
            {[...models].map((name) => <option key={name}>{name}</option>)}
          </select>
        </FormField>}
        <FormField label={t('aiCenter.quota.ruleKind')}>
          <select data-testid="policy-rule-kind" value={kind} className={inputClass} style={fieldStyle} onChange={(event) => setKind(event.target.value as RuleValue['kind'])}>
            <option value="limit">{t('aiCenter.quota.limit')}</option>
            {scope !== 'all' && <option value="visibility">{t('aiCenter.quota.visibility')}</option>}
            {!personal && <option value="coefficient">{t('aiCenter.quota.coefficient')}</option>}
            {!personal && scope === 'all' && <option value="access">{t('aiCenter.policy.providerAccess')}</option>}
          </select>
        </FormField>
        {kind === 'limit' && <div className="grid grid-cols-2 gap-3">
          <FormField label={t('aiCenter.policy.limit.period')}>
            <select data-testid="limit-period" value={period} className={inputClass} style={fieldStyle} onChange={(event) => setPeriod(event.target.value as LimitPeriod)}>
              {LIMIT_PERIODS.map((item) => <option key={item} value={item}>{periodLabel(item)}</option>)}
            </select>
          </FormField>
          <FormField label={t('aiCenter.policy.limit.unit')}>
            <select data-testid="limit-unit" value={unit} className={inputClass} style={fieldStyle} onChange={(event) => setUnit(event.target.value as LimitUnit)}>
              {LIMIT_UNITS.map((item) => <option key={item} value={item}>{unitLabel(item)}</option>)}
            </select>
          </FormField>
          <div className="col-span-2"><FormField label={t('aiCenter.policy.limit.amount')}>
            <input data-testid="limit-amount" value={amount} inputMode="decimal" placeholder={unit === 'token' ? '200K' : '10'} className={inputClass} style={fieldStyle} onChange={(event) => setAmount(event.target.value)} />
          </FormField></div>
        </div>}
        {kind === 'coefficient' && <FormField label={t('aiCenter.policy.coefficient.value')}>
          <input data-testid="policy-rule-coefficient" value={coefficient} type="number" min="0" step="any" className={inputClass} style={fieldStyle} onChange={(event) => setCoefficient(event.target.value)} />
        </FormField>}
        {kind === 'visibility' && <FormField label={t('aiCenter.quota.visibility')}>
          <select data-testid="policy-rule-visibility" value={chosenVisibility} className={inputClass} style={fieldStyle} onChange={(event) => setVisibility(event.target.value)}>
            {options.map(([value, label]) => <option key={value} value={value}>{label}</option>)}
          </select>
        </FormField>}
        {kind === 'access' && <FormField label={t('aiCenter.policy.providerAccess')}>
          <select data-testid="policy-rule-access" value={String(allowed)} className={inputClass} style={fieldStyle} onChange={(event) => setAllowed(event.target.value === 'true')}>
            <option value="true">{t('aiCenter.policy.providerAccess.on')}</option>
            <option value="false">{t('aiCenter.policy.providerAccess.off')}</option>
          </select>
        </FormField>}
        {duplicate && <p role="alert" className="text-xs" style={{ color: 'var(--cp-danger)' }}>{t('aiCenter.quota.duplicateRule')}</p>}
        <div className="mt-1 flex flex-wrap justify-end gap-2">
          <button type="button" onClick={onClose} className="min-h-10 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('common.cancel')}</button>
          <button data-testid="policy-rule-confirm" disabled={!rule || !validTarget || !!duplicate} className="min-h-10 rounded-lg px-4 text-sm font-medium disabled:opacity-50" style={buttonStyle.primary}>
            {initial ? t('common.save') : t('aiCenter.quota.addRule')}
          </button>
        </div>
      </form>
    </Modal>
  )
}
