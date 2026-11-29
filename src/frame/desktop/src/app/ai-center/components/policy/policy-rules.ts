import {
  normalizeBody, withModel, withProvider,
  type ModelPolicy, type PolicyBody, type PolicyLimit, type ProviderPolicy, type ProviderVisibility,
} from '../../datamodel/policy'

export interface EditorProvider { name: string; enabled: boolean; models: string[] }

export interface RuleTarget { scope: 'all' | 'provider' | 'model'; name: string }
export type RuleValue =
  | { kind: 'limit'; limit: PolicyLimit }
  | { kind: 'coefficient'; coefficient: number }
  | { kind: 'visibility'; visibility: ProviderVisibility | boolean }
  | { kind: 'access'; allowed: boolean }
export type PolicyRule = RuleTarget & RuleValue

export function ruleKey(rule: PolicyRule): string {
  return JSON.stringify([rule.scope, rule.name, rule.kind, ...(rule.kind === 'limit' ? [rule.limit.period, rule.limit.unit] : [])])
}

export function policyRules(body: PolicyBody): PolicyRule[] {
  const rules: PolicyRule[] = []
  const add = (scope: RuleTarget['scope'], name: string, entry: ModelPolicy | ProviderPolicy) => {
    if (entry.visible !== undefined) rules.push({ scope, name, kind: 'visibility', visibility: entry.visible })
    if (entry.price_coefficient !== undefined) rules.push({ scope, name, kind: 'coefficient', coefficient: entry.price_coefficient })
    for (const limit of entry.limits ?? []) rules.push({ scope, name, kind: 'limit', limit })
  }
  add('all', '', body)
  if (body.provider_access !== undefined) rules.push({ scope: 'all', name: '', kind: 'access', allowed: body.provider_access })
  for (const [name, entry] of Object.entries(body.providers ?? {})) add('provider', name, entry)
  for (const [name, entry] of Object.entries(body.models ?? {})) add('model', name, entry)
  return rules
}

/** Change the one setting represented by a row. Other settings for the same model or provider stay in place. */
export function writeRule(body: PolicyBody, rule: PolicyRule, remove = false): PolicyBody {
  const { scope, name } = rule
  if (rule.kind === 'access') return normalizeBody({ ...body, provider_access: remove ? undefined : rule.allowed })
  if (rule.kind === 'visibility') {
    const value = remove ? undefined : rule.visibility
    if (scope === 'provider' && typeof value !== 'boolean') return normalizeBody(withProvider(body, name, { visible: value }))
    if (scope === 'model' && typeof value !== 'string') return normalizeBody(withModel(body, name, { visible: value }))
    return body
  }
  const entry = scope === 'all' ? body : scope === 'provider' ? body.providers?.[name] : body.models?.[name]
  const patch: Pick<ModelPolicy, 'price_coefficient' | 'limits'> = {}
  if (rule.kind === 'coefficient') patch.price_coefficient = remove ? undefined : rule.coefficient
  else {
    const others = (entry?.limits ?? []).filter(({ period, unit }) => period !== rule.limit.period || unit !== rule.limit.unit)
    patch.limits = remove ? others : [...others, rule.limit]
  }
  if (scope === 'provider') return normalizeBody(withProvider(body, name, patch))
  if (scope === 'model') return normalizeBody(withModel(body, name, patch))
  return normalizeBody({ ...body, ...patch })
}
