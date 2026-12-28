/* "My published packages" (TODO U12, L2): the packages the user put on this Zone's Repo, with publishing a `.pikg` from
 * the Zone (system picker, staged and checked by the Zone, never read by the browser) and unpublishing. Publishing and
 * unpublishing are for administrators, with sudo (§3.7). Publishing also publishes the App DID when its name belongs to
 * this Zone (notepads/shelf-publish-app-did-todo.md §2.6): the list marks the version the DID names. */

import { useCallback, useEffect, useState, type ReactNode } from 'react'
import { AlertTriangle, ArrowLeft, Link2, PackageOpen, Upload } from 'lucide-react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { useMobileHeader, useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { SELECT_DIALOG_PATH, useSystemDialog } from '../../../sysdlg'
import { formatBytes } from '../../settings/components/shared/format'
import type { AppServiceNav } from '../components/layout/navigation'
import { errorText, getAppManagement, useManagementAccess, type DidPublication, type ShelfItem, type StagedPackage, type ZoneFile } from '../data'
import { useManagementSudo } from '../data/sudo'
import { ShelfLinks } from './ShelfLinks'

type Translate = ReturnType<typeof useI18n>['t']

const typeLabel = (t: Translate, type: string | null) => (type ? t(`appServiceManage.type.${type}`, type) : '—')

function Row({ label, value }: { label: string; value: string }) {
  return (
    <div className="flex items-baseline justify-between gap-4 py-1.5 text-sm">
      <dt style={{ color: 'var(--cp-muted)' }}>{label}</dt>
      <dd className="min-w-0 break-all text-right" style={{ color: 'var(--cp-text)' }}>{value}</dd>
    </div>
  )
}

/** The confirmation of a staged package: what it is, as the Zone read it. */
function PublishConfirm({ staged, onDone }: { staged: StagedPackage; onDone: (publish: boolean) => void }) {
  const { t, locale } = useI18n()
  return (
    <div className="space-y-4" data-testid="app-service-shelf-confirm">
      <div>
        <p className="text-base font-semibold" style={{ color: 'var(--cp-text)' }}>{staged.name}</p>
        {staged.version && <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.shelf.version', undefined, { version: staged.version })}</p>}
      </div>
      <dl className="rounded-xl border px-3 py-1.5" style={{ borderColor: 'var(--cp-border)' }}>
        <Row label={t('appServiceManage.shelf.type')} value={typeLabel(t, staged.appType)} />
        <Row label={t('appServiceManage.shelf.signature')} value={staged.securityLevel ? t(`appServiceManage.level.${staged.securityLevel}`, staged.securityLevel) : '—'} />
        <Row label={t('appServiceManage.shelf.size')} value={formatBytes(staged.size, locale)} />
        <Row label={t('appServiceManage.shelf.file')} value={staged.fileName} />
      </dl>
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.shelf.subtitle')}</p>
      {staged.publishesDid && <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="app-service-shelf-did-note">{t('appServiceManage.shelf.didNote')}</p>}
      <div className="flex flex-wrap justify-end gap-2">
        <button type="button" onClick={() => onDone(false)} className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}>
          {t('common.cancel')}
        </button>
        <button type="button" onClick={() => onDone(true)} data-testid="app-service-shelf-confirm-publish" className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}>
          {t('appServiceManage.shelf.confirm')}
        </button>
      </div>
    </div>
  )
}

function ShelfRow({ item, canChange, onShare, onUnpublish, children }: {
  item: ShelfItem
  canChange: boolean
  onShare: () => void
  onUnpublish: () => void
  children: ReactNode
}) {
  const { t, locale } = useI18n()
  const published = item.publishedAt ? new Date(item.publishedAt).toLocaleDateString(locale, { year: 'numeric', month: 'short', day: 'numeric' }) : null
  return (
    <li className="flex flex-wrap items-center gap-x-4 gap-y-2 px-4 py-3" data-testid="app-service-shelf-item" data-content-id={item.contentId}>
      <div className="min-w-0 flex-[1_1_18rem]">
        <p className="flex min-w-0 flex-wrap items-center gap-2 text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>
          <span className="break-all">{item.name}</span>
          {item.didCurrent && (
            <span className="rounded-full px-2 py-0.5 text-xs font-medium" style={{ color: 'var(--cp-accent)', border: '1px solid var(--cp-border)' }} data-testid="app-service-shelf-did-current">
              {t('appServiceManage.shelf.didCurrent')}
            </span>
          )}
        </p>
        <p className="mt-0.5 text-xs leading-5 tabular-nums" style={{ color: 'var(--cp-muted)' }}>
          {[
            typeLabel(t, item.appType),
            item.version && t('appServiceManage.shelf.version', undefined, { version: item.version }),
            item.size !== null && formatBytes(item.size, locale),
            published && t('appServiceManage.shelf.publishedAt', undefined, { time: published }),
          ].filter(Boolean).join(' · ')}
        </p>
      </div>
      <button
        type="button"
        data-testid="app-service-shelf-share"
        aria-expanded={!!children}
        disabled={!canChange}
        onClick={onShare}
        title={canChange ? undefined : t('appServiceManage.adminOnly')}
        className="inline-flex min-h-11 items-center gap-2 rounded-xl border border-[var(--cp-border)] px-3.5 text-sm font-semibold text-[var(--cp-accent)] aria-expanded:bg-[var(--cp-surface-2)] disabled:opacity-40"
      >
        <Link2 size={16} aria-hidden="true" />
        {t('appServiceManage.shelf.share')}
      </button>
      <button
        type="button"
        disabled={!canChange}
        onClick={onUnpublish}
        title={canChange ? undefined : t('appServiceManage.adminOnly')}
        className="min-h-11 shrink-0 rounded-xl px-3.5 text-sm font-semibold disabled:opacity-40"
        style={{ color: 'var(--cp-danger)', border: '1px solid var(--cp-border)' }}
      >
        {t('appServiceManage.shelf.unpublish')}
      </button>
      {children}
    </li>
  )
}

/** The completion notice: whether other Zones can now check the publisher, and why not when they cannot. A name outside
 * this Zone is the ordinary case of a package published here for local use, so it gets the plain notice. */
function publishedText(t: Translate, names: { name: string; version: string }, did: DidPublication | null): string {
  if (!did || did.reason === 'not_in_zone') return t('appServiceManage.shelf.published', undefined, names)
  if (did.published) return t('appServiceManage.shelf.publishedWithDid', undefined, names)
  const reason = did.reason ?? 'write_failed'
  return t('appServiceManage.shelf.publishedNoDid', undefined, { ...names, reason: t(`appServiceManage.shelf.didReason.${reason}`, reason) })
}

export function ShelfPage({ onNavigate }: { onNavigate: (nav: AppServiceNav) => void }) {
  const { t } = useI18n()
  const isMobile = useFormFactor() === 'mobile'
  const windowDialog = useWindowDialog()
  const systemDialog = useSystemDialog()
  const sudo = useManagementSudo()
  const { isAdmin, known } = useManagementAccess()
  const [items, setItems] = useState<ShelfItem[] | null>(null)
  const [sharing, setSharing] = useState<string | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [busy, setBusy] = useState<string | null>(null)
  const [notice, setNotice] = useState<{ tone: 'ok' | 'error'; text: string } | null>(null)

  const [nonce, setNonce] = useState(0)
  useEffect(() => {
    let active = true
    getAppManagement().shelf.list().then(
      (next) => {
        if (!active) return
        setItems(next)
        setLoadError(null)
      },
      (error) => { if (active) setLoadError(errorText(error)) },
    )
    return () => { active = false }
  }, [nonce])
  const load = useCallback(() => setNonce((value) => value + 1), [])

  const publish = useCallback(async () => {
    if (!isAdmin || busy) return
    const picked = await systemDialog.open(SELECT_DIALOG_PATH, {
      mode: 'open',
      title: t('appServiceManage.shelf.pickTitle'),
      accept: [{ ext: ['pikg'] }],
    }, { id: 'app-service-shelf' })
    if (picked.action !== 'selected') return
    const item = picked.items[0]
    if (item?.origin !== 'zone' || item.source.kind !== 'cyfs-path') return
    const path = item.source.path.startsWith('cyfs://') ? item.source.path.slice('cyfs://'.length) : item.source.path
    const file: ZoneFile = { path, objId: item.objId, name: item.hints.name ?? path.split('/').pop() ?? path, size: item.hints.size ?? null }
    setNotice(null)
    setBusy(t('appServiceManage.shelf.checking', undefined, { name: file.name }))
    const shelf = getAppManagement().shelf
    let staged: StagedPackage
    try {
      staged = await shelf.stage(file)
    } catch (error) {
      setBusy(null)
      setNotice({ tone: 'error', text: t('appServiceManage.shelf.stageFailed', undefined, { detail: errorText(error) }) })
      return
    }
    setBusy(null)
    const confirmed = await windowDialog.open<boolean>({
      title: t('appServiceManage.shelf.confirmTitle'),
      size: 'sm',
      presentation: isMobile ? 'sheet' : 'modal',
      dismissible: true,
      renderBody: ({ close }) => <PublishConfirm staged={staged} onDone={close} />,
    })
    const auth = confirmed ? await sudo(t('appServiceManage.shelf.publishReason', undefined, { name: staged.name, version: staged.version }), t('appServiceManage.shelf.confirm')) : null
    if (!auth) {
      void shelf.release(staged.handle).catch(() => undefined)
      return
    }
    setBusy(t('appServiceManage.shelf.confirm'))
    try {
      const { did } = await shelf.publish(staged.handle, auth)
      setNotice({ tone: 'ok', text: publishedText(t, { name: staged.name, version: staged.version }, did) })
      load()
    } catch (error) {
      void shelf.release(staged.handle).catch(() => undefined)
      setNotice({ tone: 'error', text: t('appServiceManage.shelf.publishFailed', undefined, { detail: errorText(error) }) })
    } finally {
      setBusy(null)
    }
  }, [busy, isAdmin, isMobile, load, sudo, systemDialog, t, windowDialog])

  const unpublish = useCallback(async (item: ShelfItem) => {
    if (!isAdmin || busy) return
    const names = { name: item.name, version: item.version }
    const confirmed = await windowDialog.open<boolean>({
      title: t('appServiceManage.shelf.unpublishTitle', undefined, names),
      description: t('appServiceManage.shelf.unpublishBody'),
      size: 'sm',
      presentation: isMobile ? 'sheet' : 'modal',
      dismissible: true,
      renderBody: () => null,
      renderActions: ({ close, dismiss }) => (
        <>
          <button type="button" onClick={() => dismiss()} className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('common.cancel')}</button>
          <button type="button" onClick={() => close(true)} data-testid="app-service-shelf-confirm-unpublish" className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ background: 'var(--cp-danger)', color: 'var(--cp-surface)' }}>{t('appServiceManage.shelf.unpublish')}</button>
        </>
      ),
    })
    if (!confirmed) return
    const auth = await sudo(t('appServiceManage.shelf.unpublishReason', undefined, names), t('appServiceManage.shelf.unpublish'))
    if (!auth) return
    setNotice(null)
    setBusy(t('appServiceManage.shelf.unpublish'))
    setSharing((current) => current === item.contentId ? null : current)
    try {
      await getAppManagement().shelf.unpublish(item, auth)
      load()
    } catch (error) {
      setNotice({ tone: 'error', text: t('appServiceManage.shelf.unpublishFailed', undefined, { detail: errorText(error) }) })
    } finally {
      setBusy(null)
    }
  }, [busy, isAdmin, isMobile, load, sudo, t, windowDialog])

  useMobileHeader(isMobile ? { title: t('appServiceManage.shelf.title') } : null)
  useWindowMenu(isMobile && isAdmin ? [{ id: 'publish', icon: 'upload', label: t('appServiceManage.shelf.publish') }] : [], () => { void publish() })

  return (
    <div className="space-y-6" data-testid="app-service-shelf">
      {!isMobile && (
        <>
          <button type="button" onClick={() => onNavigate({ page: 'home' })} className="inline-flex min-h-11 items-center gap-2 rounded-lg pr-3 text-sm font-semibold" style={{ color: 'var(--cp-muted)' }}>
            <ArrowLeft size={16} aria-hidden="true" />
            {t('appService.detail.back', 'Back to applications')}
          </button>
          <header className="flex flex-wrap items-start justify-between gap-4">
            <div className="min-w-0">
              <h1 className="font-display text-2xl font-semibold" style={{ color: 'var(--cp-text)' }}>{t('appServiceManage.shelf.title')}</h1>
              <p className="mt-1 max-w-xl text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.shelf.subtitle')}</p>
            </div>
          </header>
        </>
      )}
      {isMobile && <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.shelf.subtitle')}</p>}

      <div className="flex flex-wrap items-center gap-3">
        <button
          type="button"
          onClick={() => void publish()}
          disabled={!isAdmin || !!busy}
          data-testid="app-service-shelf-publish"
          className="inline-flex min-h-11 items-center gap-2 rounded-xl px-4 text-sm font-semibold disabled:opacity-40"
          style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
        >
          <Upload size={16} aria-hidden="true" />
          {t('appServiceManage.shelf.publish')}
        </button>
        {known && !isAdmin && <span className="text-xs" style={{ color: 'var(--cp-muted)' }} data-testid="app-service-shelf-admin-only">{t('appServiceManage.adminOnly')}</span>}
        {busy && (
          <span className="inline-flex items-center gap-2 text-xs" style={{ color: 'var(--cp-muted)' }} role="status">
            <LoadingOrb size={14} decorative />
            {busy}
          </span>
        )}
      </div>

      {notice && (
        <p role={notice.tone === 'error' ? 'alert' : 'status'} className="text-sm" style={{ color: notice.tone === 'error' ? 'var(--cp-danger)' : 'var(--cp-text)' }} data-testid="app-service-shelf-notice">
          {notice.text}
        </p>
      )}

      {loadError ? (
        <div className="flex flex-col items-start gap-3 rounded-[18px] border p-4" style={{ borderColor: 'var(--cp-border)', background: 'var(--cp-surface)' }}>
          <span className="inline-flex items-center gap-2 text-sm" style={{ color: 'var(--cp-danger)' }}>
            <AlertTriangle size={15} aria-hidden="true" />
            {t('appServiceManage.shelf.loadFailed')}
          </span>
          <button type="button" onClick={() => { setLoadError(null); load() }} className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ border: '1px solid var(--cp-border)', color: 'var(--cp-text)' }}>{t('common.retry', 'Retry')}</button>
        </div>
      ) : items === null ? (
        <div className="h-24 animate-pulse rounded-[18px]" style={{ background: 'var(--cp-surface)' }} />
      ) : items.length === 0 ? (
        <div className="flex flex-col items-start gap-3 rounded-[18px] px-5 py-8" style={{ background: 'var(--cp-surface)', border: '1px dashed var(--cp-border)' }} data-testid="app-service-shelf-empty">
          <PackageOpen size={22} style={{ color: 'var(--cp-muted)' }} aria-hidden="true" />
          <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.shelf.empty')}</p>
        </div>
      ) : (
        <ul className="divide-y overflow-hidden rounded-[18px]" style={{ background: 'var(--cp-surface)', border: '1px solid var(--cp-border)', borderColor: 'var(--cp-border)' }}>
          {items.map((item) => (
            <ShelfRow
              key={item.contentId}
              item={item}
              canChange={isAdmin && !busy}
              onShare={() => setSharing(sharing === item.contentId ? null : item.contentId)}
              onUnpublish={() => void unpublish(item)}
            >
              {isAdmin && sharing === item.contentId && <ShelfLinks item={item} busy={!!busy} setBusy={setBusy} sudo={sudo} />}
            </ShelfRow>
          ))}
        </ul>
      )}
    </div>
  )
}
