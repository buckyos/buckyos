import { useCallback } from 'react'
import { unwrap } from '../../../api/client'
import type { WorkspaceSession } from '../../../api/session'
import type { AclGroup, FilterNode, Json, Result, TableSourceContent } from '../../../api/types'
import { useLoad, useStore, useVersion } from '../../../state/hooks'
import { useAclRev } from '../../permissions/aclData'
import { useRecords } from '../data/records'

type Rule = {
  field: string
  operator?: 'eq' | 'has_any'
  empty?: string
  group?: boolean
  option?: boolean
  groups_of?: string
  include?: { field: string; value: string; otherwise?: string }
  lookup_tokens?: string
  param?: string
  saved_only?: boolean
}
type Source = {
  identities?: { source: { entity_id: string }; principal: string; did: string }
  source: { entity_id: string }
  table: { entity_id: string }
  param: string
  field: string
  rules: Record<string, Rule>
}
type Values = Record<string, Json>
export async function visibleGroups(session: WorkspaceSession) {
  const result = unwrap(await session.call<Result<{ groups: AclGroup[]; complete: boolean }>>('acl.groups', { workspace_id: session.workspaceId }))
  return { complete: result.complete, groups: result.groups.map(({ group_id, title, member, members }) =>
    ({ group_id, title, member, members: members?.map(m => m.member) ?? null })) }
}
type Groups = Awaited<ReturnType<typeof visibleGroups>>['groups']
const cmp = (field_id: string, operator: string, value?: Json): FilterNode => ({ op: 'cmp', field_id, operator, ...(value !== undefined ? { value } : {}) })

export function presetConditions(config: Source, personal: Values, saved: Json, groups: Groups, me: string[], choices: Map<string, Set<string>>, identities: Map<string, string>) {
  const args: FilterNode[] = []
  const params: Values = {}
  if (!saved || typeof saved !== 'object' || Array.isArray(saved) || Object.keys(saved).some(k => !Object.hasOwn(config.rules, k))) return null
  for (const [key, rule] of Object.entries(config.rules)) {
    if (!rule || typeof rule.field !== 'string' || !['eq', 'has_any'].includes(rule.operator ?? 'eq')) return null
    for (const stored of [true, false]) {
      if (!stored && (rule.saved_only || rule.lookup_tokens)) continue
      const value = (stored ? saved : personal)[key]
      if (value === undefined || (!stored && (value === '' || value === null))) continue
      if (typeof value !== 'string' || !value) return null
      if ((rule.group || rule.option) && !choices.get(rule.field)?.has(value)) return null
      if (rule.group && !groups.some(g => g.group_id === value)) return null
      if (rule.lookup_tokens && rule.param) {
        params[rule.param] = value
        args.push(cmp(rule.field, 'in', { $param: rule.param, lookup_tokens: rule.lookup_tokens }))
        continue
      }
      const any = rule.operator === 'has_any'
      let node = rule.empty === value ? cmp(rule.field, 'is_empty') : cmp(rule.field, any ? 'has_any' : 'eq', any ? [value] : value)
      if (rule.groups_of) {
        const aliases = new Set([value])
        if (me.includes(value)) me.forEach(id => aliases.add(id))
        else if (identities.has(value)) aliases.add(identities.get(value)!)
        if (aliases.size > 1) node = cmp(rule.field, 'in', [...aliases])
        const options = choices.get(rule.groups_of)
        const ids = groups.filter(g => options?.has(g.group_id) && (g.members?.some(id => aliases.has(id)) || (me.includes(value) && g.member))).map(g => g.group_id)
        if (ids.length) node = { op: 'or', args: [node, cmp(rule.groups_of, 'has_any', ids)] }
      }
      if (rule.include?.otherwise) args.push(cmp(rule.include.field, 'in', [rule.include.value, rule.include.otherwise]))
      if (rule.include) node = { op: 'or', args: [cmp(rule.include.field, 'eq', rule.include.value), ...(node.op === 'or' ? node.args : [node])] }
      if (!args.some(a => JSON.stringify(a) === JSON.stringify(node))) args.push(node)
    }
  }
  return { params, filter: args.length ? { op: 'and' as const, args } : null }
}

export function usePresetFilter(raw: unknown, personal: Values) {
  const config = raw as Source | undefined
  const id = config && personal[config.param]
  const store = useStore()
  const { session } = store
  const rev = useAclRev()
  const source = typeof config?.source?.entity_id === 'string' ? config.source.entity_id : undefined
  const { snapshot } = useRecords(id ? source : undefined)
  const saved = id && config ? snapshot.rows.find(row => row.record_id === id)?.values[config.field] : {}
  const rules = Object.values(config?.rules ?? {})
  const used = Object.entries(config?.rules ?? {}).filter(([key]) =>
    personal[key] || (saved && typeof saved === 'object' && !Array.isArray(saved) && saved[key]))
  const needsGroups = used.some(([, rule]) => rule?.group || rule?.groups_of)
  const lookup = used.some(([, rule]) => rule?.groups_of) ? config?.identities : undefined
  const directory = useRecords(lookup?.source?.entity_id).snapshot
  const load = useCallback(async () => ({ rev, ...await visibleGroups(session) }), [session, rev])
  const acl = useLoad(useCallback(async () => needsGroups ? load() : null, [needsGroups, load]))
  const table = needsGroups || used.some(([, rule]) => rule?.option) ? config?.table?.entity_id : undefined
  const version = useVersion('e:' + table)
  const schema = useLoad(useCallback(async () => table ? { table, version, fields: (await store.readBatched<TableSourceContent>(table)).content.fields } : null, [store, table, version]))
  if (!config) return { loading: false, filter: null, params: {} }
  const choices = new Map(schema.data?.fields.map(f => [f.field_id, new Set(f.options?.map(o => o.option_id))]))
  const pairs = new Map<string, Set<string>>()
  if (lookup && !directory.error) for (const { values } of directory.rows) {
    const user = values[lookup.principal], did = values[lookup.did]
    if (typeof user !== 'string' || !user || user.startsWith('did:') || typeof did !== 'string' || !did.startsWith('did:')) continue
    for (const [a, b] of [[user, did], [did, user]]) {
      if (!pairs.has(a)) pairs.set(a, new Set())
      pairs.get(a)!.add(b)
    }
  }
  const identities = new Map<string, string>()
  for (const [a, ids] of pairs) for (const b of ids) if (ids.size === 1 && pairs.get(b)?.size === 1) identities.set(a, b)
  const loading = directory.loading || snapshot.loading || (!!table && !schema.error && (schema.data?.table !== table || schema.data.version !== version)) || (needsGroups && !acl.error && acl.data?.rev !== rev)
  const me = [session.principal, session.info().did].filter((v): v is string => !!v)
  const result = config.rules && !schema.error && !snapshot.error && (!needsGroups || !acl.error) && saved !== undefined
    ? presetConditions(config, personal, saved, acl.data?.groups ?? [], me, choices, identities) : null
  const field = rules.find(r => r?.field)?.field ?? ''
  const empty: FilterNode = { op: 'and', args: [cmp(field, 'is_empty'), cmp(field, 'is_not_empty')] }
  return { loading, ...(result ?? { filter: empty, params: {} }) }
}
