import type { PolicyApi } from '../../../../../api/aicc_policy'
import { isAppSide, isZeroPricing, normalizeBody, policyOf, withProvider, type AiccPolicyView, type PriceGetResponse } from '../../../datamodel/policy'

/** Who may use a new Provider and whether it is free, written as policies once it exists. */
export interface ProviderAccess { openTo: string[]; free: boolean }

/** The user types a new Provider is opened to unless the administrator says otherwise: everyone but Limited. */
export const DEFAULT_OPEN_TO = ['type:admin', 'type:user'] as const

/** The layer's policy already sees every Provider, present and future. */
export function followsAllProviders(policies: AiccPolicyView[], subject: string): boolean {
  return policyOf(policies, subject, 'admin')?.policy.body.all_providers === true
}

const charges = (coefficient: number | undefined) => coefficient !== undefined && coefficient !== 0

/** The coefficient a layer applies to the Provider; undefined means 1.0. */
const coefficientFor = (body: AiccPolicyView['policy']['body'], provider: string) =>
  body.providers?.[provider]?.price_coefficient ?? body.price_coefficient

/** The Zone has started charging AI Credit: a Credit rate, a price other than 0 (local-models writes 0 prices), or
 * a user side coefficient other than 0. A Zone that has not would leave every model of a paid Provider unpriced. */
export function zoneCharges(policies: AiccPolicyView[], prices: PriceGetResponse | null): boolean {
  if (Object.values(prices?.credit_rates ?? {}).some((rate) => rate > 0)) return true
  if (prices?.entries.some((entry) => !isZeroPricing(entry.pricing))) return true
  return policies.some(({ policy }) => policy.source === 'admin' && !isAppSide(policy.subject) && (
    charges(policy.body.price_coefficient)
    || Object.values(policy.body.providers ?? {}).some((entry) => charges(entry.price_coefficient))
    || Object.values(policy.body.models ?? {}).some((entry) => charges(entry.price_coefficient))))
}

/** What adding a Provider does when the administrator changes nothing: every user type but Limited can use all
 * of its models. While the Zone charges nothing it is free too, since a model without a price is not usable by
 * anyone who pays; once the Zone charges, the layers pay for it like for any other Provider. */
export function defaultProviderAccess(policies: AiccPolicyView[], prices: PriceGetResponse | null): ProviderAccess {
  return {
    openTo: DEFAULT_OPEN_TO.filter((subject) => !followsAllProviders(policies, subject)),
    free: !zoneCharges(policies, prices),
  }
}

/** Open the Provider (all models, following its list) to the chosen user side layers and, for a free Provider,
 * set its coefficient to 0 on every layer that sees it or sets a coefficient and is not free already — so no layer charges for it.
 * `access` null means the defaults, worked out from the policies and prices at this moment. Returns what it applied. */
export async function applyProviderAccess(api: PolicyApi, provider: string, access: ProviderAccess | null): Promise<ProviderAccess> {
  const policies = await api.listPolicies('manage')
  const chosen = access ?? defaultProviderAccess(policies, await api.getPrices().catch(() => null))
  if (chosen.openTo.length === 0 && !chosen.free) return chosen
  const subjects = new Set(chosen.openTo)
  if (chosen.free) {
    for (const view of policies) {
      const body = view.policy.body
      if (view.policy.source === 'admin' && !isAppSide(view.policy.subject) && (body.all_providers || body.price_coefficient !== undefined || body.providers?.[provider])
        && coefficientFor(body, provider) !== 0) {
        subjects.add(view.policy.subject)
      }
    }
  }
  for (const subject of subjects) {
    const view = policyOf(policies, subject, 'admin')
    let body = view?.policy.body ?? {}
    if (chosen.openTo.includes(subject) && !body.all_providers) body = withProvider(body, provider, { visible: 'all_models' })
    // A layer already free for it (such as the default policies) keeps following its own coefficient.
    if (chosen.free && coefficientFor(body, provider) !== 0) body = withProvider(body, provider, { price_coefficient: 0 })
    await api.upsertPolicy({ source: 'admin', subject, enabled: view?.policy.enabled ?? true, body: normalizeBody(body) }, view?.policy.version)
  }
  return chosen
}
