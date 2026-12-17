import { useEffect, useState } from 'react'
import { Check, Copy, RefreshCw } from 'lucide-react'
import { copyText } from '../../../components/delivery'
import { useI18n } from '../../../i18n/provider'
import { DAY, formatTime, nowSeconds, statusLabel } from '../../../sysdlg/shareFormat'
import { errorText, getAppManagement, type ShelfItem, type ShelfShare } from '../data'
import type { useManagementSudo } from '../data/sudo'

function shareFailure(cause: unknown): string {
  const message = errorText(cause)
  if (/share_host_unavailable|share links are not configured|shelf links require a Zone host/i.test(message)) return 'share.error.share_host_unavailable'
  if (/shelf_package_unavailable|shelf package unavailable/i.test(message)) return 'appServiceManage.shelf.packageUnavailable'
  return 'appServiceManage.shelf.shareFailed'
}

export function ShelfLinks({ item, busy, setBusy, sudo }: {
  item: ShelfItem
  busy: boolean
  setBusy: (label: string | null) => void
  sudo: ReturnType<typeof useManagementSudo>
}) {
  const { t, locale } = useI18n()
  const [days, setDays] = useState(7)
  const [links, setLinks] = useState<ShelfShare[] | null>(null)
  const [reload, setReload] = useState(0)
  const [error, setError] = useState<string | null>(null)
  const [copied, setCopied] = useState<string | null>(null)
  const [confirm, setConfirm] = useState<string | null>(null)
  const [now, setNow] = useState(nowSeconds)
  const shelf = getAppManagement().shelf

  useEffect(() => {
    let active = true
    shelf.listShares(item.contentId).then(
      (items) => { if (active) setLinks(items) },
      (cause) => { if (active) setError(shareFailure(cause)) },
    )
    return () => { active = false }
  }, [shelf, item.contentId, reload])

  useEffect(() => {
    const next = links?.reduce((end, link) => link.status === 'active' && link.expiresAt > now ? Math.min(end, link.expiresAt) : end, Infinity)
    if (!next || !Number.isFinite(next)) return
    const timer = window.setTimeout(() => setNow(nowSeconds()), Math.min(DAY * 1000, next * 1000 - Date.now()))
    return () => window.clearTimeout(timer)
  }, [links, now])

  const refresh = () => {
    setLinks(null)
    setError(null)
    setCopied(null)
    setConfirm(null)
    setReload((value) => value + 1)
  }

  const change = async (shareId?: string) => {
    if (!links || busy) return
    const action = t(shareId ? 'appServiceManage.shelf.revoke' : 'appServiceManage.shelf.createLink')
    const auth = await sudo(`${action} · ${item.name} ${item.version}`, action)
    if (!auth) return
    setBusy(action)
    setError(null)
    setCopied(null)
    setConfirm(null)
    try {
      if (shareId) {
        await shelf.revokeShare(item.contentId, shareId, auth)
        setLinks(links.map((link) => link.shareId === shareId ? { ...link, status: 'stopped', url: null } : link))
      } else {
        const created = await shelf.createShare(item.contentId, days * DAY, auth)
        setLinks([created, ...links])
      }
    } catch (cause) {
      setError(shareFailure(cause))
      setLinks(null)
    } finally {
      setBusy(null)
    }
  }

  const copy = async (link: ShelfShare) => {
    if (!link.url || link.expiresAt <= nowSeconds()) { refresh(); return }
    setError(null)
    setCopied(null)
    try {
      await copyText(link.url)
      setCopied(link.shareId)
    } catch {
      setError('delivery.failure.copyText')
    }
  }

  return (
    <section className="min-w-0 basis-full space-y-3 border-t border-[var(--cp-border)] pt-3 text-sm" data-testid="app-service-shelf-links">
      <p className="text-xs leading-5 text-[var(--cp-muted)]">{t('appServiceManage.shelf.shareHint', undefined, { version: item.version })}</p>
      <div className="flex flex-wrap items-center gap-2">
        <label className="flex flex-wrap items-center gap-2">
          {t('share.dialog.expiry')}
          <select className="min-h-11 rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-2" value={days} onChange={(event) => setDays(Number(event.target.value))} disabled={busy}>
            {[1, 7, 30].map((value) => <option key={value} value={value}>{t(`share.dialog.expiry.${value}d`)}</option>)}
          </select>
        </label>
        <button type="button" disabled={busy || !links} onClick={() => void change()} className="min-h-11 rounded-xl bg-[var(--cp-accent)] px-3.5 font-semibold text-[var(--cp-surface)] disabled:opacity-40">
          {t('appServiceManage.shelf.createLink')}
        </button>
        <button type="button" disabled={busy || (!links && !error)} onClick={refresh} className="inline-flex min-h-11 min-w-11 items-center justify-center rounded-xl text-[var(--cp-muted)] disabled:opacity-40" aria-label={t('myContent.refresh')} title={t('myContent.refresh')}>
          <RefreshCw size={16} aria-hidden="true" />
        </button>
      </div>
      {error && <p role="alert" className="text-[var(--cp-danger)]">{t(error)}</p>}
      {!links && !error && <p role="status" className="text-[var(--cp-muted)]">{t('common.loading')}</p>}
      {links?.length === 0 && <p className="text-xs text-[var(--cp-muted)]">{t('appServiceManage.shelf.noLinks')}</p>}
      {links?.map((link) => {
        const status = link.status === 'active' && link.expiresAt <= now ? 'expired' : link.status
        const copiedThis = copied === link.shareId
        return (
          <div key={link.shareId} data-testid="app-service-shelf-link" data-status={status} className="space-y-2 rounded-xl bg-[var(--cp-surface-2)] p-3">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1 text-xs text-[var(--cp-muted)]">
              <span className="font-semibold text-[var(--cp-text)]">{status === 'stopped' ? t('appServiceManage.revoked.badge') : statusLabel(t, status)}</span>
              <span>{t('myContent.detail.created')} {formatTime(link.createdAt, locale)}</span>
              <span>{t('myContent.detail.expires')} {formatTime(link.expiresAt, locale)}</span>
            </div>
            {status === 'active' && (
              <div className="flex flex-wrap items-center gap-2">
                {link.url ? (
                  <input readOnly dir="ltr" value={link.url} aria-label={t('myContent.detail.link')} onFocus={(event) => event.currentTarget.select()} className="min-h-11 min-w-0 flex-[1_1_12rem] rounded-lg border border-[var(--cp-border)] bg-[var(--cp-surface)] px-2 font-mono text-xs" />
                ) : (
                  <p className="flex-1 text-xs">{t('share.error.share_host_unavailable')}</p>
                )}
                {confirm === link.shareId ? (
                  <div className="flex basis-full flex-wrap items-center gap-2">
                    <p className="flex-[1_1_14rem] text-xs">{t('myContent.detail.stopConfirm')}</p>
                    <button type="button" disabled={busy} onClick={() => setConfirm(null)} className="min-h-11 px-3 font-semibold">{t('common.cancel')}</button>
                    <button type="button" disabled={busy} onClick={() => void change(link.shareId)} data-testid="app-service-shelf-confirm-revoke" className="min-h-11 rounded-xl bg-[var(--cp-danger)] px-3 font-semibold text-[var(--cp-surface)] disabled:opacity-40">{t('appServiceManage.shelf.revoke')}</button>
                  </div>
                ) : (
                  <>
                    <button type="button" disabled={busy || !link.url} onClick={() => void copy(link)} aria-live="polite" className="inline-flex min-h-11 items-center gap-2 px-2 font-semibold text-[var(--cp-accent)] disabled:opacity-40">
                      {copiedThis ? <Check size={15} aria-hidden="true" /> : <Copy size={15} aria-hidden="true" />}
                      {t(copiedThis ? 'share.dialog.copied' : 'share.dialog.copy')}
                    </button>
                    <button type="button" disabled={busy} onClick={() => setConfirm(link.shareId)} className="min-h-11 px-2 font-semibold text-[var(--cp-danger)] disabled:opacity-40">{t('appServiceManage.shelf.revoke')}</button>
                  </>
                )}
              </div>
            )}
          </div>
        )
      })}
    </section>
  )
}
