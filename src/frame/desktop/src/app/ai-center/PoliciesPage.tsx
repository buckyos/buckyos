import { useEffect, useMemo, useState } from 'react'
import { RefreshCw } from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import { fetchCurrentAccount } from '../../api/account'
import { fetchAgentList, fetchUserGroups, fetchUserList } from '../../api/user_mgr'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { useAICCStore, useProviders, useUsageSummary } from './hooks/use-aicc-store'
import { useMyEffective, usePolicyApi } from './hooks/use-policy-api'
import { type ApiTokenView, type PolicyCatalog } from './datamodel/policy'
import type { EditorProvider } from './components/policy/PolicyEditor'
import { PolicyDefinitions } from './components/policy/PolicyDefinitions'
import { PolicyAssignments } from './components/policy/PolicyAssignments'
import { EffectivePreview } from './components/policy/EffectivePreview'
import { buttonStyle, errorText, useSubjectLabel } from './components/policy/policy-labels'

/** Entry points from an API Token or from a usage breakdown. */
export interface PolicyIntent { userId?: string; appId?: string; provider?: string; model?: string; subject?: string; policyId?: string }
type Tab = 'definitions' | 'entities' | 'preview'
const tabs: Tab[] = ['definitions', 'entities', 'preview']

export function PoliciesPage({ intent, onIntentConsumed }: { intent?: PolicyIntent | null; onIntentConsumed?: () => void }) {
  const { t } = useI18n()
  const api = usePolicyApi()
  const store = useAICCStore()
  const isAdmin = useViewerIsAdmin()
  const storeProviders = useProviders()
  const usage = useUsageSummary()
  const mine = useMyEffective()
  const [viewerId, setViewerId] = useState('')
  const [users, setUsers] = useState<string[]>([])
  const [groups, setGroups] = useState<Record<string, string>>({})
  const [agentIds, setAgentIds] = useState<string[]>([])
  const [tokens, setTokens] = useState<ApiTokenView[]>([])
  const [catalog, setCatalog] = useState<PolicyCatalog | null>(null)
  const [error, setError] = useState('')
  const [generation, setGeneration] = useState(0)
  const [entry, setEntry] = useState(intent)
  const [tab, setTab] = useState<Tab>(intent ? 'entities' : 'definitions')
  const refresh = () => setGeneration((version) => version + 1)
  const policySaved = () => {
    store.notifyPolicyChanged()
    refresh()
  }
  const switchTab = (next: Tab) => { setTab(next); setEntry(null) }
  useEffect(() => { if (intent) onIntentConsumed?.() }, [intent, onIntentConsumed])

  useEffect(() => {
    let live = true
    void fetchCurrentAccount().then((account) => { if (live) setViewerId(account?.user_id ?? '') }).catch(() => undefined)
    void fetchUserGroups().then(({ data }) => {
      if (live) setGroups(Object.fromEntries((data?.groups ?? []).map((item) => [item.group_id, item.name])))
    }).catch(() => undefined)
    void fetchAgentList().then(({ data }) => { if (live) setAgentIds((data?.agents ?? []).map((agent) => agent.agent_id)) }).catch(() => undefined)
    if (isAdmin) void fetchUserList().then(({ data }) => {
      if (live) setUsers((data?.users ?? []).filter((user) => user.user_type !== 'root' && user.state !== 'deleted').map((user) => user.user_id))
    }).catch(() => undefined)
    return () => { live = false }
  }, [isAdmin])

  useEffect(() => {
    if (isAdmin === null) return
    let live = true
    api.listCatalog(isAdmin ? 'manage' : 'mine').then((result) => { if (live) { setCatalog(result); setError('') } })
      .catch((reason: unknown) => { if (live) setError(errorText(reason)) })
    api.listApiTokens({ include_revoked: true }).then((result) => { if (live) setTokens(result) }).catch(() => undefined)
    return () => { live = false }
  }, [api, isAdmin, generation])

  const tokenNames = useMemo(() => Object.fromEntries(tokens.map((token) => [token.token_id, token.name])), [tokens])
  const subjectLabel = useSubjectLabel(groups, tokenNames)
  const apps = useMemo(() => [...new Set(['aiworkspace', ...agentIds, ...Object.keys(usage.by_app ?? {})])]
    .filter((app) => app && !app.startsWith('system:')).sort(), [usage.by_app, agentIds])
  const providers: EditorProvider[] = useMemo(() => {
    if (isAdmin) return storeProviders.map((item) => ({ name: item.config.provider_instance_name, enabled: item.config.enabled, models: item.inventory.models.map((model) => model.exact_model) }))
    const byProvider = new Map<string, string[]>()
    for (const model of mine?.models ?? []) byProvider.set(model.provider_instance_name, [...(byProvider.get(model.provider_instance_name) ?? []), model.exact_model])
    return [...byProvider].map(([name, models]) => ({ name, enabled: true, models }))
  }, [isAdmin, mine, storeProviders])

  const viewer = viewerId || mine?.user_id || ''
  const user = entry?.userId || viewer
  const subject = entry?.subject ?? (entry?.appId ? `user_app:${user}/${entry.appId}` : entry && isAdmin ? `user:${user}` : entry ? '' : undefined)
  const effectiveLabel = (subject: string) => {
    const assigned = catalog?.assignments.filter((item) => item.subject === subject)
    const name = assigned?.length === 1 && catalog?.definitions.find((item) => item.policy_id === assigned[0].policy_id)?.name
    return name ? `${subjectLabel(subject)} · ${name}` : subjectLabel(subject)
  }
  const tabLabels = {
    definitions: t('aiCenter.quota.tabPolicies', 'Policy list'),
    entities: t('aiCenter.quota.tabEntities', 'Entity list'),
    preview: t('aiCenter.quota.tabPreview', 'Preview effects'),
  }
  return (
    <div className="flex min-w-0 flex-col gap-5" data-testid="policies-page">
      <header className="flex items-start justify-between gap-4">
        <div>
          <h1 className="text-xl font-semibold" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.policy.title', 'Quota policies')}</h1>
          <p className="mt-1 text-sm" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.intro', 'Define reusable quota policies and apply them to the entities that need them.')}</p>
        </div>
        <button type="button" onClick={refresh} aria-label={t('aiCenter.policy.refresh', 'Refresh')} title={t('aiCenter.policy.refresh', 'Refresh')} className="min-h-10 rounded-lg px-3" style={buttonStyle.secondary}><RefreshCw size={16} /></button>
      </header>
      <div role="tablist" aria-label={t('aiCenter.policy.title', 'Quota policies')} className="flex min-w-0 gap-1 border-b" style={{ borderColor: 'var(--cp-border)' }}>
        {tabs.map((id, index) => (
          <button type="button" key={id} role="tab" id={`quota-tab-${id}`} aria-controls="quota-tab-content" aria-selected={tab === id} tabIndex={tab === id ? 0 : -1}
            onClick={() => switchTab(id)}
            onKeyDown={(event) => {
              const target = event.key === 'ArrowRight' ? tabs[(index + 1) % tabs.length] : event.key === 'ArrowLeft' ? tabs[(index + tabs.length - 1) % tabs.length] : event.key === 'Home' ? tabs[0] : event.key === 'End' ? tabs[tabs.length - 1] : null
              if (target) { event.preventDefault(); switchTab(target); event.currentTarget.parentElement?.querySelector<HTMLButtonElement>(`#quota-tab-${target}`)?.focus() }
            }}
            className="min-h-11 px-2.5 text-sm font-medium sm:px-4"
            style={{ borderBottom: `2px solid ${tab === id ? 'var(--cp-accent)' : 'transparent'}`, color: tab === id ? 'var(--cp-accent)' : 'var(--cp-muted)' }}>
            {tabLabels[id]}
          </button>
        ))}
      </div>
      {error && <p role="alert" className="text-sm" style={{ color: 'var(--cp-danger)' }}>{error}</p>}
      <div role="tabpanel" id="quota-tab-content" aria-labelledby={`quota-tab-${tab}`}>
        {isAdmin === null || !catalog || (entry && !entry.subject && !user) ? (
          !error && <p role="status" className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</p>
        ) : (
          <>
            <div hidden={tab !== 'definitions'}>
              <PolicyDefinitions active={tab === 'definitions'} api={api} catalog={catalog} isAdmin={isAdmin} providers={providers} subjectLabel={subjectLabel} onSaved={policySaved} />
            </div>
            {tab === 'entities' && <PolicyAssignments api={api} catalog={catalog} isAdmin={isAdmin} viewerId={viewer} users={users} groups={Object.keys(groups)} apps={apps} tokens={tokens} subjectLabel={subjectLabel} initialSubject={subject} initialPolicyId={entry?.policyId} onSaved={policySaved} onOpenDefinitions={() => switchTab('definitions')} />}
            {tab === 'preview' && <EffectivePreview api={api} users={isAdmin ? [...new Set([viewer, ...users].filter(Boolean))] : undefined} apps={apps} initialUser={viewer} subjectLabel={effectiveLabel} generation={generation} />}
          </>
        )}
      </div>
    </div>
  )
}
