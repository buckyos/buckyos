import { useEffect, useMemo, useState } from 'react'
import { RefreshCw } from 'lucide-react'
import { useMediaQuery } from '@mui/material'
import { useI18n } from '../../i18n/provider'
import { fetchUserGroups } from '../../api/user_mgr'
import { useViewerIsAdmin } from '../settings/hooks/use-viewer-is-admin'
import { usePolicyApi } from './hooks/use-policy-api'
import { creditTokenId, isNegativeCredit, isPositiveCredit, type CreditAccount } from './datamodel/policy'
import { AdjustDialog, LedgerList, LedgerPanel, RechargeDialog } from './components/credit/CreditDialogs'
import { CreditAmount } from './components/policy/PolicyWidgets'
import { errorText, formatLocal } from './components/policy/policy-labels'

type Action = { kind: 'recharge' | 'adjust' | 'ledger'; account: CreditAccount }

/** AI Credit balances: an administrator sees and recharges every user's; a user sees their own and its ledger. */
export function CreditPage() {
  const { t, locale } = useI18n()
  const api = usePolicyApi()
  const isAdmin = useViewerIsAdmin()
  const isMobile = useMediaQuery('(max-width: 767px)')
  const [accounts, setAccounts] = useState<CreditAccount[] | null>(null)
  const [own, setOwn] = useState<CreditAccount | null>(null)
  const [groups, setGroups] = useState<{ id: string; name: string }[]>([])
  const [group, setGroup] = useState('')
  const [query, setQuery] = useState('')
  const [error, setError] = useState<string | null>(null)
  const [generation, setGeneration] = useState(0)
  const [action, setAction] = useState<Action | null>(null)
  const [ledgerFor, setLedgerFor] = useState<CreditAccount | null>(null)

  useEffect(() => {
    if (!isAdmin) return
    void fetchUserGroups().then(({ data }) => setGroups((data?.groups ?? []).map((item) => ({ id: item.group_id, name: item.name })))).catch(() => undefined)
  }, [isAdmin])
  useEffect(() => {
    if (isAdmin === null) return
    let live = true
    const load = isAdmin ? api.listAccounts(group || undefined).then((list) => { if (live) setAccounts(list) }) : api.getAccount().then((account) => { if (live) setOwn(account) })
    load.then(() => { if (live) setError(null) }).catch((reason: unknown) => { if (live) setError(errorText(reason)) })
    return () => { live = false }
  }, [api, isAdmin, group, generation])

  const shown = useMemo(() => {
    const needle = query.trim().toLowerCase()
    return (accounts ?? []).filter((account) => !needle || account.user_id.toLowerCase().includes(needle) || (account.label ?? '').toLowerCase().includes(needle))
  }, [accounts, query])
  const changed = (account: CreditAccount) => {
    setAccounts((list) => list?.map((item) => item.user_id === account.user_id ? account : item) ?? list)
    setLedgerFor((current) => current && current.user_id === account.user_id ? account : current)
    setGeneration((value) => value + 1)
  }
  const negative = (accounts ?? []).filter((account) => isNegativeCredit(account.balance)).length

  return (
    <div className="flex flex-col gap-6" data-testid="credit-page">
      <header className="flex items-start justify-between gap-4">
        <div className="min-w-0">
          <h1 className="aic-page-title">{t('aiCenter.credit.title', 'AI Credit')}</h1>
          <p className="aic-page-desc">
            {isAdmin
              ? t('aiCenter.credit.subtitle', 'AI Credit is the Zone’s unit for AI use. Calls to priced models deduct it after they run, so a large call can take a balance below zero; then priced models are refused until a recharge. It is not the Provider account balance or SN Credit.')
              : t('aiCenter.credit.subtitleUser', 'Your AI Credit pays for priced models; free models do not use it. An administrator recharges it. It is not a Provider account balance.')}
          </p>
        </div>
        <button type="button" onClick={() => setGeneration((value) => value + 1)} aria-label={t('aiCenter.policy.refresh', 'Refresh')} title={t('aiCenter.policy.refresh', 'Refresh')} className="aic-icon-btn aic-q-touch"><RefreshCw size={16} strokeWidth={1.5} /></button>
      </header>
      {error && <p className="aic-ink-error text-sm">{error}</p>}

      {isAdmin === false && own && (
        <>
          <section className="aic-card flex flex-col gap-1 p-4 md:p-5" data-testid="credit-own">
            <span className="aic-label">{t('aiCenter.credit.myBalance', 'My AI Credit balance')}</span>
            <span className="text-2xl font-medium leading-8"><CreditAmount value={own.balance} testId="credit-own-balance" /></span>
            {!isPositiveCredit(own.balance)
              ? <p className="mt-1 flex items-center gap-2 text-[13px]" style={{ color: 'var(--cp-muted)' }}><span className="aic-dot" data-tone="warning" />{t('aiCenter.credit.emptyHint', 'Priced models are refused until an administrator recharges your AI Credit. Free models still work.')}</p>
              : null}
          </section>
          <section className="aic-card flex flex-col gap-2 px-4 pt-4 pb-3 md:px-5">
            <h2 className="aic-section-title">{t('aiCenter.credit.ledger', 'Ledger')}</h2>
            <LedgerList api={api} generation={generation} />
          </section>
        </>
      )}

      {isAdmin && (
        <>
          {negative > 0 && (
            <div className="aic-notice" data-tone="warning" data-testid="credit-negative">
              {t('aiCenter.credit.negativeNotice', 'Users below zero: {{count}}. Their priced calls are refused until a recharge.', { count: negative })}
            </div>
          )}
          <div className="flex flex-col gap-2 md:flex-row md:items-center">
            <input value={query} onChange={(event) => setQuery(event.target.value)} placeholder={t('aiCenter.credit.search', 'Search user')} aria-label={t('aiCenter.credit.search', 'Search user')} className="aic-field aic-q-touch flex-1" />
            <select data-testid="credit-group" aria-label={t('aiCenter.credit.group', 'User group')} value={group} onChange={(event) => setGroup(event.target.value)} className="aic-field aic-q-touch md:w-56">
              <option value="">{t('aiCenter.credit.allUsers', 'All users')}</option>
              {groups.map((item) => <option key={item.id} value={item.id}>{item.name || item.id}</option>)}
            </select>
          </div>
          {!accounts && !error && <div role="status" className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('common.loading', 'Loading...')}</div>}
          {accounts && (
            isMobile ? (
              shown.length === 0
                ? <p className="aic-q-empty">{t('aiCenter.credit.noAccounts', 'No user matches.')}</p>
                : (
                  <div className="aic-card divide-y divide-[color:var(--aic-line)] overflow-hidden">
                    {shown.map((account) => (
                      <div key={account.user_id} data-testid="credit-account" data-user-id={account.user_id} className="flex flex-col gap-2 px-4 py-3">
                        <button type="button" onClick={() => setLedgerFor(account)} className="flex min-h-10 items-center justify-between gap-3 text-left">
                          <span className="min-w-0">
                            <span className="block truncate text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{account.label ?? account.user_id}</span>
                            {creditTokenId(account.user_id) && <span className="block text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.independentToken', 'Independent token')}</span>}
                          </span>
                          <span className="shrink-0 text-base"><CreditAmount value={account.balance} strong testId="credit-balance" /></span>
                        </button>
                        <div className="flex gap-2">
                          <button type="button" data-testid="credit-adjust-open" onClick={() => setAction({ kind: 'adjust', account })} className="aic-btn aic-q-touch !flex-1" data-size="sm">{t('aiCenter.credit.adjust', 'Adjust')}</button>
                          <button type="button" data-testid="credit-recharge-open" onClick={() => setAction({ kind: 'recharge', account })} className="aic-btn aic-q-touch !flex-1" data-size="sm">{t('aiCenter.credit.recharge', 'Recharge')}</button>
                        </div>
                      </div>
                    ))}
                  </div>
                )
            ) : (
              <div className="aic-card overflow-x-auto px-2 py-1">
                <table className="aic-table">
                  <thead>
                    <tr>
                      <th>{t('aiCenter.credit.user', 'User')}</th>
                      <th data-align="end">{t('aiCenter.credit.balance', 'AI Credit balance')}</th>
                      <th>{t('aiCenter.credit.updated', 'Last change')}</th>
                      <th><span className="sr-only">{t('aiCenter.credit.actions', 'Actions')}</span></th>
                    </tr>
                  </thead>
                  <tbody>
                    {shown.map((account) => (
                      <tr key={account.user_id} data-testid="credit-account" data-user-id={account.user_id} className="[&>td]:!align-middle">
                        <td className="!py-1.5">
                          <button type="button" onClick={() => setLedgerFor(account)} title={account.user_id} className="block min-h-8 max-w-[20rem] truncate text-left text-sm font-medium underline-offset-2 hover:underline" style={{ color: 'var(--cp-text)' }}>{account.label ?? account.user_id}</button>
                          {creditTokenId(account.user_id) && <span className="block text-xs" data-testid="credit-token-tag" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.quota.independentToken', 'Independent token')}</span>}
                        </td>
                        <td data-align="end" className="text-sm"><CreditAmount value={account.balance} strong testId="credit-balance" /></td>
                        <td className="aic-num whitespace-nowrap" style={{ color: 'var(--cp-muted)' }}>{account.updated_at_ms ? formatLocal(account.updated_at_ms, locale) : t('aiCenter.credit.never', 'Never')}</td>
                        <td className="!py-1.5">
                          <div className="flex justify-end gap-2">
                            <button type="button" data-testid="credit-adjust-open" onClick={() => setAction({ kind: 'adjust', account })} className="aic-btn" data-size="sm">{t('aiCenter.credit.adjust', 'Adjust')}</button>
                            <button type="button" data-testid="credit-recharge-open" onClick={() => setAction({ kind: 'recharge', account })} className="aic-btn" data-size="sm">{t('aiCenter.credit.recharge', 'Recharge')}</button>
                          </div>
                        </td>
                      </tr>
                    ))}
                    {shown.length === 0 && <tr><td colSpan={4} className="!py-8 text-center" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.credit.noAccounts', 'No user matches.')}</td></tr>}
                  </tbody>
                </table>
              </div>
            )
          )}
          <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.credit.gatewayHint', 'A payment gateway recharges through the same API with the order id as recharge id; it needs the obj://aicc/credit/recharge grant in the RBAC policy.')}</p>
        </>
      )}

      {ledgerFor && (
        <LedgerPanel
          api={api}
          account={ledgerFor}
          generation={generation}
          onClose={() => setLedgerFor(null)}
          onRecharge={() => setAction({ kind: 'recharge', account: ledgerFor })}
          onAdjust={() => setAction({ kind: 'adjust', account: ledgerFor })}
        />
      )}
      {action?.kind === 'recharge' && <RechargeDialog api={api} account={action.account} onClose={() => setAction(null)} onDone={changed} />}
      {action?.kind === 'adjust' && <AdjustDialog api={api} account={action.account} onClose={() => setAction(null)} onDone={changed} />}
    </div>
  )
}
