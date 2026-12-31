import { Button, IconButton } from '@mui/material'
import { Check, ExternalLink, Network, RefreshCw, RotateCcw, Server, Sparkles, Wallet } from 'lucide-react'
import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { enableSnProvider, MANAGED_SN_PROVIDER, MANAGED_SN_PROVIDER_NAME, SnValidationError } from '../../api/aicc_mgr'
import { onZoneRecovered } from '../../api/zone_link'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { useDesktopUIStore, useFormFactor } from '../../models/DesktopUIDataModel'
import { zoneAiccBaseUrl } from '../ai-center/components/providers/wizard/zoneAicc'
import { standaloneFrame } from '../standalone/frame'
import type { AppContentLoaderProps } from '../types'
import { openSnAccount, readSnAccount, type SnAccountStatus } from './account'

function useAccount(windowId?: string) {
  const store = useDesktopUIStore()
  const active = useSyncExternalStore(store.subscribe, () => store.getWindowLayerModel().topWindow?.id === windowId)
  const [account, setAccount] = useState<SnAccountStatus | null>(null)
  const [failed, setFailed] = useState(false)
  const [operation, setOperation] = useState<'refresh' | 'enable' | null>('refresh')
  const [enableError, setEnableError] = useState<{ reason?: string } | null>(null)
  const pending = useRef(false)
  const load = useCallback(async (restore?: SnAccountStatus) => {
    if (pending.current) return
    pending.current = true
    setOperation(restore ? 'enable' : 'refresh')
    setEnableError(null)
    try {
      if (restore?.provider) {
        try {
          await enableSnProvider(restore.provider, zoneAiccBaseUrl(restore.sn))
        } catch (error) {
          if (error instanceof SnValidationError) {
            setEnableError({ reason: error.message })
            return
          }
          setEnableError({})
        }
      }
      const next = await readSnAccount()
      setAccount(next)
      setFailed(false)
      if (restore) {
        const stillInactive = next.provider?.state === 'missing' || next.provider?.state === 'disabled'
        setEnableError(stillInactive ? {} : null)
      }
    } catch {
      setFailed(true)
    } finally {
      pending.current = false
      setOperation(null)
    }
  }, [])
  const refresh = useCallback(() => load(), [load])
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
  return {
    account, failed, busy: operation !== null, refresh, enabling: operation === 'enable', enableError,
    enable: () => { if (account?.provider && !failed) void load(account) },
  }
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
  const { account, failed, busy, refresh, enabling, enableError, enable } = useAccount(windowId)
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

  const { upstream, provider } = account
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
          <img className="size-11 shrink-0" src="/my-sn-account/icon.svg" alt="" />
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
          <div className="flex flex-wrap items-center justify-between gap-2 py-3" data-testid="sn-provider">
            <dt>
              <span className="font-semibold">{MANAGED_SN_PROVIDER_NAME}</span>
              <bdi className="block text-xs text-[color:var(--cp-muted)]">{MANAGED_SN_PROVIDER}</bdi>
            </dt>
            <dd aria-live="polite">
              {provider?.state === 'enabled' ? (
                <span className="flex items-center gap-1 font-medium text-[color:color-mix(in_srgb,var(--cp-success)_55%,var(--cp-text))]">
                  <Check size={16} />{t('snAccount.providerEnabled')}
                </span>
              ) : provider?.state === 'missing' || provider?.state === 'disabled' ? (
                <Button variant="outlined" disabled={busy || failed} onClick={enable}
                  startIcon={provider.state === 'missing' ? <RotateCcw size={16} /> : undefined}>
                  {t(enabling ? 'snAccount.providerBusy' : provider.state === 'missing' ? 'snAccount.restoreProvider' : 'snAccount.enableProvider')}
                </Button>
              ) : (
                <span className="text-[color:var(--cp-muted)]">
                  {t(provider?.state === 'conflict' ? 'snAccount.providerConflict' : 'snAccount.providerUnknown')}
                </span>
              )}
            </dd>
            {enableError && <dd role="alert" className="w-full text-[color:var(--cp-danger)]">
              {enableError.reason ? t('aiCenter.wizard.snRouterAddFailed', undefined, { reason: enableError.reason }) : t('snAccount.enableFailed')}
            </dd>}
          </div>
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
