/* Who can use an App, as its owner chooses it (App availability policy, buckyos-api `app_availability.rs`): three
 * presets over the policy's rules. "Only me" has no allow rule; "specific people or groups" allows the users and
 * system user groups the owner added; "everyone, including visitors" allows the anonymous `guest` group and every
 * account type. Deny rules are kept as they are. */

import type { AppAvailabilityPolicy, AvailabilityGroupRule, AvailabilityUserRule } from '../../api/app_mgr'

export type AvailabilityPreset = 'owner' | 'selected' | 'public'

/** The groups "everyone, including visitors" allows: the anonymous visitor and every account type. */
const EVERYONE = ['guest', 'admins', 'users', 'limited'] as const

/** Someone the policy lets in besides the owner: a user, a system user group, or an account type. */
export type AvailabilityEntry =
  | { kind: 'user'; id: string }
  | { kind: 'group'; id: AvailabilityGroupRule['group_id'] }

export interface AvailabilityRules {
  group_rules: AvailabilityGroupRule[]
  user_rules: AvailabilityUserRule[]
}

export function availabilityPreset(policy: AvailabilityRules): AvailabilityPreset {
  if (policy.group_rules.some((rule) => rule.group_id === 'guest' && rule.effect === 'allow')) return 'public'
  return policy.group_rules.some((rule) => rule.effect === 'allow') || policy.user_rules.some((rule) => rule.effect === 'allow') ? 'selected' : 'owner'
}

/** Who "specific people or groups" lets in: the allowed users, then the allowed groups. */
export function availabilityEntries(policy: AvailabilityRules): AvailabilityEntry[] {
  return [
    ...policy.user_rules.filter((rule) => rule.effect === 'allow').map((rule): AvailabilityEntry => ({ kind: 'user', id: rule.user_id })),
    ...policy.group_rules.filter((rule) => rule.effect === 'allow' && rule.group_id !== 'guest').map((rule): AvailabilityEntry => ({ kind: 'group', id: rule.group_id })),
  ]
}

const denies = <T extends { effect: string }>(rules: T[]) => rules.filter((rule) => rule.effect === 'deny')

/** The rules of a preset, from the rules there are now. */
export function withPreset(policy: AvailabilityRules, preset: AvailabilityPreset): AvailabilityRules {
  const others = (rule: AvailabilityGroupRule) => !(EVERYONE as readonly string[]).includes(rule.group_id)
  switch (preset) {
    case 'owner':
      return { group_rules: denies(policy.group_rules), user_rules: denies(policy.user_rules) }
    case 'selected':
      return { group_rules: policy.group_rules.filter(others), user_rules: policy.user_rules }
    case 'public':
      return { group_rules: [...policy.group_rules.filter(others), ...EVERYONE.map((group_id): AvailabilityGroupRule => ({ group_id, effect: 'allow' }))], user_rules: policy.user_rules }
  }
}

/** The rules with someone let in (`group` ids are `group:<id>` or an account type). */
export function withEntry(policy: AvailabilityRules, entry: AvailabilityEntry): AvailabilityRules {
  return entry.kind === 'user'
    ? { ...policy, user_rules: [...policy.user_rules.filter((rule) => rule.user_id !== entry.id), { user_id: entry.id, effect: 'allow' }] }
    : { ...policy, group_rules: [...policy.group_rules.filter((rule) => rule.group_id !== entry.id), { group_id: entry.id, effect: 'allow' }] }
}

export function withoutEntry(policy: AvailabilityRules, entry: AvailabilityEntry): AvailabilityRules {
  return entry.kind === 'user'
    ? { ...policy, user_rules: policy.user_rules.filter((rule) => rule.user_id !== entry.id) }
    : { ...policy, group_rules: policy.group_rules.filter((rule) => rule.group_id !== entry.id) }
}

/** What a preset of a policy read for the App's owner amounts to: the preset and how many it lets in. */
export function availabilitySummary(policy: AppAvailabilityPolicy): { preset: AvailabilityPreset; entries: number } {
  return { preset: availabilityPreset(policy), entries: availabilityEntries(policy).length }
}
