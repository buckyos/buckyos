import { Button, IconButton } from '@mui/material'
import { CircleUserRound, ExternalLink, Network, RefreshCw, Server, Sparkles, Wallet } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { onZoneRecovered } from '../../api/zone_link'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { useDesktopUIStore, useFormFactor } from '../../models/DesktopUIDataModel'
import { standaloneFrame } from '../standalone/frame'
import type { AppContentLoaderProps } from '../types'
import { openSnAccount, readSnAccount, type SnAccountStatus } from './account'

function useAccount(windowId?: string) {
  const store = useDesktopUIStore()
  const active = useSyncExternalStore(store.subscribe, () => store.getWindowLayerModel().topWindow?.id === windowId)
  const [account, setAccount] = useState<SnAccountStatus | null>(null)
  const [failed, setFailed] = useState(false)
  const [busy, setBusy] = useState(true)
  const pending = useRef(false)
  const refresh = useCallback(async () => {
    if (pending.current) return
    pending.current = true
    setBusy(true)
    try {
      setAccount(await readSnAccount())
      setFailed(false)
    } catch {
      setFailed(true)
    } finally {
      pending.current = false
      setBusy(false)
    }
  }, [])
  useEffect(() => {
    if (!active) return
    let frame = 0
    const resume = () => {
      cancelAnimationFrame(frame)
      if (!document.hidden) frame = requestAnimationFrame(refresh)
    }
    resume()
    const off = standaloneFrame.onFocus(resume)
    const stopRecovery = onZoneRecovered(resume)
    window.addEventListener('focus', resume)
    document.addEventListener('visibilitychange', resume)
    return () => {
      off()
      stopRecovery()
      cancelAnimationFrame(frame)
      window.removeEventListener('focus', resume)
      document.removeEventListener('visibilitychange', resume)
    }
  }, [active, refresh])
  return { account, failed, busy, refresh }
}

function Balance({ account }: { account: SnAccountStatus }) {
  const { locale, t } = useI18n()
  const amount = account.balance?.balance
  const usd = account.balance?.unit === 'cent'
  if (!amount || !(usd ? /^-?\d+$/ : /^-?\d+(\.\d{1,6})?$/).test(amount)) {
    return <p className="mt-2 text-sm">{t(account.balance_error === 'not_ready' ? 'snAccount.notReady' : 'snAccount.noBalance')}</p>
  }
  const cents = amount.replace(/^-/, '').padStart(3, '0')
  const value = usd ? `${amount.startsWith('-') ? '-' : ''}${cents.slice(0, -2)}.${cents.slice(-2)}` : amount
  const formatted = new Intl.NumberFormat(locale, usd
    ? { style: 'currency', currency: 'USD' }
    : { maximumFractionDigits: 6 }).format(value as `${number}`)
  return (
    <p className="mt-1 break-words font-display text-3xl font-semibold tabular-nums" data-testid="sn-account-balance">
      {usd ? formatted : t('aiCenter.home.creditAmount', undefined, { amount: formatted })}
    </p>
  )
}

export function MySnAccountAppPanel({ windowId }: AppContentLoaderProps) {
  const { t } = useI18n()
  const mobile = useFormFactor() === 'mobile'
  const { account, failed, busy, refresh } = useAccount(windowId)
  const [opening, setOpening] = useState(false)
  const open = async (target: 'recharge' | 'manage') => {
    setOpening(true)
    await openSnAccount(target)
    setOpening(false)
  }
  if (!account) return (
    <div className="flex h-full flex-col items-center justify-center gap-3 px-6 text-center text-sm">
      {busy ? <LoadingOrb size={42} label={t('states.loading')} /> : <>
        <p role="alert">{t('snAccount.loadFailed')}</p>
        <Button onClick={refresh}>{t('common.retry')}</Button>
      </>}
    </div>
  )

  const { upstream } = account
  const hasBalance = account.balance_error !== 'unsupported'
  const unavailable = t('systemInfo.unavailable')
  const server = upstream?.base_url && URL.canParse(upstream.base_url) ? new URL(upstream.base_url).host : null
  const known = upstream && ['ready', 'switching', 'pending', 'blocked', 'ineligible'].includes(upstream.state)
  const state = !upstream ? unavailable : known ? t(`snAccount.state.${upstream.state}`) : upstream.message || upstream.state
  const details = [
    { icon: Sparkles, label: t('snAccount.status'), text: state },
    { icon: Server, label: t('aiCenter.providers.upstream.server'), text: server || unavailable },
    { icon: Network, label: t('snAccount.relay'), text: account.relay || unavailable },
  ]
  return (
    <div className="desktop-scrollbar h-full overflow-y-auto bg-[color:var(--cp-bg)] text-[color:var(--cp-text)]" data-testid="my-sn-account">
      <div className={`mx-auto flex max-w-2xl flex-col gap-5 [overflow-wrap:anywhere] ${mobile ? 'p-4' : 'p-6'}`}>
        <div className="flex items-center gap-3">
          <CircleUserRound className="shrink-0 text-[color:var(--cp-muted)]" strokeWidth={1.5} size={40} />
          <div className="min-w-0 flex-1">
            <h2 className="font-display text-xl font-semibold"><bdi>{account.account_name}</bdi></h2>
            <p className="text-sm text-[color:var(--cp-muted)]"><bdi>{account.sn}</bdi></p>
          </div>
          <IconButton aria-label={t('snAccount.refresh')} onClick={refresh} disabled={busy}>
            <RefreshCw size={18} className={busy ? 'motion-safe:animate-spin' : undefined} />
          </IconButton>
        </div>
        {failed && <p role="alert" className="text-sm text-[color:var(--cp-danger)]">{t('snAccount.loadFailed')}</p>}
        {(hasBalance || account.can_recharge || account.can_manage) && (
          <section className="shell-subtle-panel flex flex-col gap-4 p-5">
            {hasBalance && <div aria-live="polite">
              <h3 className="flex items-center gap-2 text-sm font-medium text-[color:var(--cp-muted)]">
                <Wallet size={16} />{t('snAccount.balance')}
              </h3>
              <Balance account={account} />
            </div>}
            {(account.can_recharge || account.can_manage) && (
              <div className={`flex flex-wrap gap-3 ${mobile ? '[&>button]:grow' : ''}`}>
                {account.can_recharge && <Button variant="contained" disabled={opening} onClick={() => open('recharge')} endIcon={<ExternalLink size={15} />}>{t('aiCenter.sn.topUp')}</Button>}
                {account.can_manage && <Button variant="outlined" disabled={opening} onClick={() => open('manage')} endIcon={<ExternalLink size={15} />}>{t('snAccount.manage')}</Button>}
              </div>
            )}
          </section>
        )}
        <dl className="divide-y divide-[color:var(--cp-border)] text-sm">
          {details.map(({ icon: Icon, label, text }) => (
            <div className={`flex py-3 ${mobile ? 'flex-col gap-1' : 'items-baseline justify-between gap-5'}`} key={label}>
              <dt className="flex shrink-0 items-center gap-2 text-[color:var(--cp-muted)]"><Icon size={16} />{label}</dt>
              <dd className={mobile ? 'ps-6 font-medium' : 'text-end font-medium'}><bdi>{text}</bdi></dd>
            </div>
          ))}
        </dl>
      </div>
    </div>
  )
}
