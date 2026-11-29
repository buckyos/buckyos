import { useEffect, useState } from 'react'
import { KeyRound, Plus, RefreshCw } from 'lucide-react'
import { useMediaQuery } from '@mui/material'
import { buckyos } from 'buckyos'
import { useI18n } from '../../i18n/provider'
import { isMockRuntime } from '../../runtime'
import type { PolicyApi } from '../../api/aicc_policy'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { useMyEffective, usePolicyApi } from './hooks/use-policy-api'
import { apiTokenBaseUrls, eligibleForAssignment, tokenSubject, type PolicyDefinition, type ApiTokenCreateResponse, type ApiTokenState, type ApiTokenView } from './datamodel/policy'
import { CreditAmount, Modal, StatusDot } from './components/policy/PolicyWidgets'
import { buttonStyle, errorText, fieldStyle, formatLocal, panelStyle } from './components/policy/policy-labels'
import { ConfirmDialog } from './components/shared/ConfirmDialog'
import { CopyValue } from './components/shared/CopyValue'
import type { PolicyIntent } from './PoliciesPage'

interface ApiTokensPageProps {
  onOpenPolicies: () => void
  onSetPolicy: (intent: PolicyIntent) => void
  onOpenCredit: () => void
}

const DAY_MS = 86_400_000

/** The Zone origin other Zones and software reach this AICC at. */
function zoneOrigin(): string {
  const host = (isMockRuntime() ? null : buckyos.getZoneHostName()?.trim()) || window.location.host
  return `https://${host}`
}

function useStateLabel() {
  const { t } = useI18n()
  return (state: ApiTokenState) => {
    switch (state) {
      case 'active': return t('aiCenter.tokens.state.active', 'Active')
      case 'expired': return t('aiCenter.tokens.state.expired', 'Expired')
      case 'revoked': return t('aiCenter.tokens.state.revoked', 'Revoked')
      case 'suspended': return t('aiCenter.tokens.state.suspended', 'Suspended')
    }
  }
}

function TokenState({ token }: { token: ApiTokenView }) {
  const label = useStateLabel()
  const tone = token.state === 'active' ? 'ok' : token.state === 'suspended' ? 'warning' : 'muted'
  return <StatusDot testId="api-token-state" status={token.state} tone={tone} label={label(token.state)} />
}

function BaseUrls() {
  const { t } = useI18n()
  const urls = apiTokenBaseUrls(zoneOrigin())
  return (
    <section className="flex flex-col gap-3 rounded-xl p-4" style={panelStyle} data-testid="api-token-base-urls">
      <CopyValue testId="api-token-url-openai" label={t('aiCenter.tokens.urlOpenai', 'Base URL for OpenAI compatible software')} value={urls.openai} />
      <CopyValue testId="api-token-url-aicc" label={t('aiCenter.tokens.urlAicc', 'Endpoint for another BuckyOS AICC')} value={urls.aicc} />
      <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
        {t('aiCenter.tokens.urlHint', 'Send the key as a Bearer token. Requests name an exact model (model@provider) and are answered in one piece: streaming is not supported.')}
      </p>
    </section>
  )
}

function expiryOf(choice: string, date: string): number | undefined | null {
  if (choice === 'never') return undefined
  if (choice === 'date') {
    const at = date ? new Date(`${date}T23:59:59`).getTime() : NaN
    return Number.isFinite(at) && at > Date.now() ? at : null
  }
  return Date.now() + Number(choice) * DAY_MS
}

function CreateTokenDialog({ api, group, policies, isAdmin, onOpenPolicies, onClose, onCreated }: {
  api: PolicyApi
  /** Independent credit account or a sub-account of the viewer. */
  group: boolean
  policies: PolicyDefinition[]
  isAdmin: boolean
  onOpenPolicies: () => void
  onClose: () => void
  onCreated: (created: ApiTokenCreateResponse) => void
}) {
  const { t } = useI18n()
  const [name, setName] = useState('')
  const [policyId, setPolicyId] = useState('')
  const kind = group ? 'group' : 'sub_account'
  const available = policies.filter((policy) => eligibleForAssignment(policy, 'token:new', isAdmin ? 'admin' : 'user', kind))
  const [expiry, setExpiry] = useState('never')
  const [date, setDate] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const expiresAt = expiryOf(expiry, date)
  const valid = name.trim().length > 0 && expiresAt !== null && available.some((policy) => policy.policy_id === policyId)

  const submit = async () => {
    setBusy(true)
    setError(null)
    try {
      onCreated(await api.createApiToken({
        name: name.trim(),
        ...(expiresAt ? { expires_at_ms: expiresAt } : {}),
        kind,
        policy_id: policyId,
      }))
    } catch (reason) {
      setError(errorText(reason))
    } finally {
      setBusy(false)
    }
  }

  return (
    <Modal title={group ? t('aiCenter.quota.issueToken', 'Issue an API Token') : t('aiCenter.tokens.newOwn', 'New API Token')} onClose={onClose} testId="api-token-create" busy={busy}>
      <div className="flex flex-col gap-3">
        <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
          {group
            ? t('aiCenter.quota.independentHint', 'This token uses the selected quota policy and pays from its own AI Credit balance.')
            : t('aiCenter.quota.ownHint', 'This token uses your AI Credit. Its quota policy applies within your own access permissions.')}
        </p>
        <label className="flex flex-col gap-1 text-sm">
          <span style={{ color: 'var(--cp-text)' }}>{t('aiCenter.tokens.name', 'Name')}</span>
          <input data-testid="api-token-name" value={name} maxLength={64} onChange={(event) => setName(event.target.value)} placeholder={group ? t('aiCenter.tokens.namePlaceholderGroup', 'Who it is for, such as zone-a') : t('aiCenter.tokens.namePlaceholder', 'What it is for, such as my scripts')} className="min-h-10 rounded-lg px-3" style={fieldStyle} />
        </label>
        <label className="flex flex-col gap-1 text-sm">
          <span style={{ color: 'var(--cp-text)' }}>{t('aiCenter.quota.assignedPolicy', 'Quota policy')}</span>
          <select data-testid="api-token-policy-select" value={policyId} onChange={(event) => setPolicyId(event.target.value)} className="min-h-10 rounded-lg px-3" style={fieldStyle}>
            <option value="">{t('aiCenter.quota.choosePolicy', 'Select a policy')}</option>
            {available.map((policy) => <option key={policy.policy_id} value={policy.policy_id}>{policy.name}</option>)}
          </select>
        </label>
        {!available.length && <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
          {t('aiCenter.quota.noTokenPolicies', 'Create an eligible quota policy before issuing this token.')}
          {' '}<button type="button" style={{ color: 'var(--cp-accent)' }} onClick={onOpenPolicies}>{t('aiCenter.quota.tabPolicies', 'Policy list')}</button>
        </p>}
        <label className="flex flex-col gap-1 text-sm">
          <span style={{ color: 'var(--cp-text)' }}>{t('aiCenter.tokens.expires', 'Expires')}</span>
          <select data-testid="api-token-expiry" value={expiry} onChange={(event) => setExpiry(event.target.value)} className="min-h-10 rounded-lg px-3" style={fieldStyle}>
            <option value="never">{t('aiCenter.tokens.expiry.never', 'Never')}</option>
            <option value="30">{t('aiCenter.tokens.expiry.days', 'In {{count}} days', { count: 30 })}</option>
            <option value="90">{t('aiCenter.tokens.expiry.days', 'In {{count}} days', { count: 90 })}</option>
            <option value="365">{t('aiCenter.tokens.expiry.year', 'In one year')}</option>
            <option value="date">{t('aiCenter.tokens.expiry.date', 'On a date')}</option>
          </select>
        </label>
        {expiry === 'date' && (
          <input type="date" data-testid="api-token-expiry-date" aria-label={t('aiCenter.tokens.expiry.date', 'On a date')} value={date} onChange={(event) => setDate(event.target.value)} className="min-h-10 rounded-lg px-3 text-sm" style={fieldStyle} />
        )}
        {error && <p className="text-xs" style={{ color: 'var(--cp-danger)' }}>{error}</p>}
      </div>
      <div className="mt-5 flex flex-col-reverse gap-2 sm:flex-row sm:justify-end">
        <button type="button" disabled={busy} onClick={onClose} className="min-h-11 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('common.cancel', 'Cancel')}</button>
        <button type="button" data-testid="api-token-create-submit" disabled={!valid || busy} onClick={() => void submit()} className="min-h-11 rounded-lg px-4 text-sm font-medium disabled:opacity-50" style={buttonStyle.primary}>
          {busy ? t('aiCenter.tokens.creating', 'Creating…') : t('aiCenter.tokens.create', 'Create token')}
        </button>
      </div>
    </Modal>
  )
}

/** The key of a token just created: shown this once, with where to use it. */
function KeyDialog({ created, onClose, onSetPolicy, onOpenCredit }: {
  created: ApiTokenCreateResponse
  onClose: () => void
  onSetPolicy: () => void
  onOpenCredit: () => void
}) {
  const { t } = useI18n()
  const urls = apiTokenBaseUrls(zoneOrigin())
  const group = created.token.kind === 'group'
  return (
    <Modal title={t('aiCenter.tokens.keyTitle', 'Copy the key of {{name}}', { name: created.token.name })} onClose={onClose} testId="api-token-key-dialog">
      <div className="flex flex-col gap-3">
        <p className="rounded-lg px-3 py-2 text-xs" data-testid="api-token-key-warning" style={{ background: 'color-mix(in srgb, var(--cp-warning) 12%, var(--cp-surface))', color: 'var(--cp-text)' }}>
          {t('aiCenter.tokens.keyOnce', 'This is the only time the key is shown. Copy it now and keep it somewhere safe; if it is lost, revoke the token and create a new one.')}
        </p>
        <CopyValue testId="api-token-key" label={t('aiCenter.tokens.key', 'API key')} value={created.api_key} />
        <CopyValue label={t('aiCenter.tokens.urlOpenai', 'Base URL for OpenAI compatible software')} value={urls.openai} />
        <CopyValue label={t('aiCenter.tokens.urlAicc', 'Endpoint for another BuckyOS AICC')} value={urls.aicc} />
        {group && <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.rechargeHint', 'Recharge this token on the AI Credit page to use priced models.')}</p>}
      </div>
      <div className="mt-5 flex flex-col-reverse gap-2 sm:flex-row sm:flex-wrap sm:justify-end">
        {group && <button type="button" onClick={onOpenCredit} className="min-h-11 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('aiCenter.tokens.openCredit', 'Recharge')}</button>}
        <button type="button" data-testid="api-token-key-policy" onClick={onSetPolicy} className="min-h-11 rounded-lg px-4 text-sm" style={buttonStyle.secondary}>{t('aiCenter.quota.viewAssignment', 'View policy assignment')}</button>
        <button type="button" data-testid="api-token-key-done" onClick={onClose} className="min-h-11 rounded-lg px-4 text-sm font-medium" style={buttonStyle.primary}>{t('aiCenter.tokens.keySaved', 'I have saved the key')}</button>
      </div>
    </Modal>
  )
}

function TokenList({ tokens, policies, showOwner, onPolicy, onRevoke }: {
  tokens: ApiTokenView[]
  policies: PolicyDefinition[]
  /** Administrators: the kind and who each token belongs to. */
  showOwner: boolean
  onPolicy: (token: ApiTokenView) => void
  onRevoke: (token: ApiTokenView) => void
}) {
  const { t, locale } = useI18n()
  const isMobile = useMediaQuery('(max-width: 767px)')
  const when = (ms?: number) => ms ? formatLocal(ms, locale) : t('aiCenter.tokens.never', 'Never')
  const policyName = (token: ApiTokenView) => policies.find((policy) => policy.policy_id === token.policy_id)?.name ?? (token.policy_id || t('aiCenter.policy.noPolicy', 'No policy'))
  const owner = (token: ApiTokenView) => token.kind === 'group'
    ? token.group_id ? t('aiCenter.tokens.ofGroup', 'Group {{group}}', { group: token.group_id }) : t('aiCenter.quota.independentToken', 'Independent token')
    : t('aiCenter.tokens.ofUser', 'User {{user}}', { user: token.owner_user_id ?? '' })
  const balance = (token: ApiTokenView) => token.kind === 'group'
    ? <CreditAmount value={token.balance} testId="api-token-balance" />
    : <span style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.tokens.chargedTo', 'Charged to {{user}}', { user: token.owner_user_id ?? '' })}</span>
  const actions = (token: ApiTokenView) => (
    <div className="flex justify-end gap-2">
      {token.state !== 'revoked' && <button type="button" data-testid="api-token-policy" onClick={() => onPolicy(token)} className="min-h-9 rounded-lg px-3 text-xs" style={buttonStyle.secondary}>{t('aiCenter.tokens.policy', 'Policy')}</button>}
      {token.state !== 'revoked' && <button type="button" data-testid="api-token-revoke" onClick={() => onRevoke(token)} className="min-h-9 rounded-lg px-3 text-xs" style={buttonStyle.danger}>{t('aiCenter.tokens.revoke', 'Revoke')}</button>}
    </div>
  )
  if (tokens.length === 0) return <p className="px-1 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.tokens.empty', 'No token yet.')}</p>
  if (isMobile) {
    return (
      <div className="flex flex-col gap-2">
        {tokens.map((token) => (
          <div key={token.token_id} data-testid="api-token" data-token-id={token.token_id} data-kind={token.kind} className="flex flex-col gap-2 rounded-xl p-4" style={panelStyle}>
            <div className="flex items-start justify-between gap-2">
              <span className="min-w-0 break-all text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{token.name}</span>
              <TokenState token={token} />
            </div>
            <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{showOwner ? owner(token) : token.token_id}</span>
            <span className="break-words text-xs" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.quota.assignedPolicy', 'Quota policy')} · {policyName(token)}</span>
            <span className="text-xs">{token.kind === 'group' ? <>{t('aiCenter.tokens.balance', 'AI Credit')}: </> : null}{balance(token)}</span>
            <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.tokens.lastUsed', 'Last used')}: {when(token.last_used_at_ms)} · {t('aiCenter.tokens.created', 'Created')}: {when(token.created_at_ms)}</span>
            {actions(token)}
          </div>
        ))}
      </div>
    )
  }
  return (
    <div className="overflow-x-auto rounded-xl" style={panelStyle}>
      <table className="w-full text-left text-sm" style={{ color: 'var(--cp-text)' }}>
        <thead className="text-xs" style={{ background: 'var(--cp-bg)', color: 'var(--cp-muted)' }}>
          <tr>
            <th className="px-4 py-2 font-medium">{t('aiCenter.tokens.name', 'Name')}</th>
            <th className="px-4 py-2 font-medium">{t('aiCenter.quota.assignedPolicy', 'Quota policy')}</th>
            {showOwner && <th className="px-4 py-2 font-medium">{t('aiCenter.tokens.belongsTo', 'For')}</th>}
            <th className="px-4 py-2 font-medium">{t('aiCenter.tokens.state', 'State')}</th>
            <th className="px-4 py-2 text-right font-medium">{t('aiCenter.tokens.balance', 'AI Credit')}</th>
            <th className="px-4 py-2 font-medium">{t('aiCenter.tokens.lastUsed', 'Last used')}</th>
            <th className="px-4 py-2 font-medium">{t('aiCenter.tokens.created', 'Created')}</th>
            <th className="px-4 py-2 font-medium"><span className="sr-only">{t('aiCenter.credit.actions', 'Actions')}</span></th>
          </tr>
        </thead>
        <tbody>
          {tokens.map((token) => (
            <tr key={token.token_id} data-testid="api-token" data-token-id={token.token_id} data-kind={token.kind} style={{ borderTop: '1px solid var(--cp-border)' }}>
              <td className="px-4 py-2">
                <span className="block break-all font-medium">{token.name}</span>
                <span className="block text-xs" style={{ color: 'var(--cp-muted)' }}>{token.token_id}{token.expires_at_ms ? ` · ${t('aiCenter.tokens.expiresAt', 'expires {{time}}', { time: when(token.expires_at_ms) })}` : ''}</span>
              </td>
              <td className="break-words px-4 py-2 text-xs">{policyName(token)}</td>
              {showOwner && (
                <td className="px-4 py-2 text-xs">
                  <span className="block">{owner(token)}</span>
                </td>
              )}
              <td className="px-4 py-2"><TokenState token={token} /></td>
              <td className="px-4 py-2 text-right text-xs">{balance(token)}</td>
              <td className="px-4 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>{when(token.last_used_at_ms)}</td>
              <td className="px-4 py-2 text-xs" style={{ color: 'var(--cp-muted)' }}>{when(token.created_at_ms)}</td>
              <td className="px-4 py-2">{actions(token)}</td>
            </tr>
          ))}
        </tbody>
      </table>
    </div>
  )
}

/** API Tokens: administrators issue independent tokens and see every token; a user whose policy allows use from
 * outside creates and revokes their own sub-account tokens. The key is shown once. */
export function ApiTokensPage({ onSetPolicy, onOpenCredit, onOpenPolicies }: ApiTokensPageProps) {
  const { t } = useI18n()
  const api = usePolicyApi()
  const isAdmin = useViewerIsAdmin()
  const effective = useMyEffective()
  const providerAccess = effective?.provider_access === true
  const [tokens, setTokens] = useState<ApiTokenView[] | null>(null)
  const [policies, setPolicies] = useState<PolicyDefinition[]>([])
  const [showRevoked, setShowRevoked] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [generation, setGeneration] = useState(0)
  const [creating, setCreating] = useState<'group' | 'own' | null>(null)
  const [created, setCreated] = useState<ApiTokenCreateResponse | null>(null)
  const [revoking, setRevoking] = useState<ApiTokenView | null>(null)
  const [revokeBusy, setRevokeBusy] = useState(false)
  const [revokeError, setRevokeError] = useState<string | null>(null)

  useEffect(() => {
    if (isAdmin === null) return
    let live = true
    Promise.all([api.listApiTokens({ include_revoked: true }), api.listCatalog(isAdmin ? 'manage' : 'mine')])
      .then(([list, catalog]) => { if (live) { setTokens(list); setPolicies(catalog.definitions); setError(null) } })
      .catch((reason: unknown) => { if (live) setError(errorText(reason)) })
    return () => { live = false }
  }, [api, isAdmin, generation])

  const visible = (tokens ?? []).filter((token) => showRevoked || token.state !== 'revoked')
  const own = visible.filter((token) => token.kind === 'sub_account' && token.owner_user_id === effective?.user_id)
  const openPolicy = (token: ApiTokenView) => onSetPolicy({ subject: tokenSubject(token.token_id), policyId: token.policy_id })

  const revoke = async () => {
    if (!revoking) return
    setRevokeBusy(true)
    setRevokeError(null)
    try {
      await api.revokeApiToken(revoking.token_id)
      setRevoking(null)
      setGeneration((value) => value + 1)
    } catch (reason) {
      setRevokeError(errorText(reason))
    } finally {
      setRevokeBusy(false)
    }
  }

  const list = (items: ApiTokenView[], showOwner: boolean) => (
    <TokenList tokens={items} policies={policies} showOwner={showOwner} onPolicy={openPolicy} onRevoke={(token) => { setRevokeError(null); setRevoking(token) }} />
  )

  return (
    <div className="flex flex-col gap-5" data-testid="api-tokens-page">
      <header className="flex flex-col gap-3 md:flex-row md:items-start md:justify-between">
        <div>
          <h1 className="text-xl font-semibold" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.tokens.title', 'API Tokens')}</h1>
          <p className="mt-1 max-w-3xl text-sm" style={{ color: 'var(--cp-muted)' }}>
            {isAdmin
              ? t('aiCenter.quota.tokensIntro', 'Issue tokens for other Zones or OpenAI-compatible software. Choose a quota policy for each token when you create it.')
              : t('aiCenter.tokens.subtitleUser', 'Let other software use your AI in this Zone. A token can use at most what you may use, and its calls are charged to your AI Credit.')}
          </p>
        </div>
        <button type="button" onClick={() => setGeneration((value) => value + 1)} aria-label={t('aiCenter.policy.refresh', 'Refresh')} title={t('aiCenter.policy.refresh', 'Refresh')} className="min-h-10 self-start rounded-lg px-3" style={buttonStyle.secondary}><RefreshCw size={16} /></button>
      </header>
      {error && <p className="text-sm" style={{ color: 'var(--cp-danger)' }}>{error}</p>}
      <BaseUrls />

      {isAdmin === false && effective && !providerAccess && (
        <p className="text-sm" data-testid="api-token-not-allowed" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.tokens.notAllowed', 'Your policy does not allow use from outside. Ask an administrator to turn on “Allow use from outside” for you.')}</p>
      )}

      {providerAccess && (
        <section className="flex flex-col gap-2" data-testid="api-tokens-mine">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.tokens.mine', 'My API Tokens')}</h2>
            <button type="button" disabled={tokens === null} data-testid="api-token-new-own" onClick={() => setCreating('own')} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-3 text-sm font-medium" style={buttonStyle.primary}><Plus size={16} />{t('aiCenter.tokens.newOwn', 'New API Token')}</button>
          </div>
          {tokens && list(own, false)}
        </section>
      )}

      {isAdmin && (
        <section className="flex flex-col gap-2" data-testid="api-tokens-all">
          <div className="flex flex-wrap items-center justify-between gap-2">
            <h2 className="text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('aiCenter.tokens.all', 'All tokens')}</h2>
            <div className="flex flex-wrap items-center gap-3">
              <label className="flex items-center gap-2 text-xs" style={{ color: 'var(--cp-muted)' }}>
                <input type="checkbox" data-testid="api-token-show-revoked" checked={showRevoked} onChange={(event) => setShowRevoked(event.target.checked)} />
                {t('aiCenter.tokens.showRevoked', 'Show revoked')}
              </label>
              <button type="button" disabled={tokens === null} data-testid="api-token-issue-group" onClick={() => setCreating('group')} className="inline-flex min-h-10 items-center gap-1.5 rounded-lg px-3 text-sm font-medium" style={buttonStyle.primary}><KeyRound size={16} />{t('aiCenter.quota.issueToken', 'Issue an API Token')}</button>
            </div>
          </div>
          {!tokens && !error && <div role="status" className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</div>}
          {tokens && list(visible, true)}
        </section>
      )}

      {creating && (
        <CreateTokenDialog
          api={api}
          group={creating === 'group'}
          policies={policies}
          isAdmin={isAdmin === true}
          onOpenPolicies={onOpenPolicies}
          onClose={() => setCreating(null)}
          onCreated={(result) => { setCreating(null); setCreated(result); setGeneration((value) => value + 1) }}
        />
      )}
      {created && (
        <KeyDialog
          created={created}
          onClose={() => setCreated(null)}
          onSetPolicy={() => { const token = created.token; setCreated(null); openPolicy(token) }}
          onOpenCredit={() => { setCreated(null); onOpenCredit() }}
        />
      )}
      <ConfirmDialog
        open={!!revoking}
        title={t('aiCenter.tokens.revokeTitle', 'Revoke {{name}}?', { name: revoking?.name ?? '' })}
        message={t('aiCenter.tokens.revokeMessage', 'Calls with this key stop working at once, including another Zone that added it as a Provider. This cannot be undone; usage history stays.')}
        confirmLabel={t('aiCenter.tokens.revoke', 'Revoke')}
        confirmingLabel={t('aiCenter.tokens.revoking', 'Revoking…')}
        confirming={revokeBusy}
        error={revokeError}
        onConfirm={() => void revoke()}
        onCancel={() => setRevoking(null)}
      />
    </div>
  )
}
