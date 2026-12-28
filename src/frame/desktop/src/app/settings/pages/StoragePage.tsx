import { Button } from '@mui/material'
import { RefreshCw, Trash2 } from 'lucide-react'
import { useCallback, useEffect, useMemo, useState } from 'react'
import type { bucket } from 'buckyos'
import { collectStorageGarbage, fetchStorageGcStatus, fetchZoneStorage, type GcRecord, type GcStatus } from '../../../api/settings'
import { useSudoByPassword } from '../../../components/sudo'
import { useI18n } from '../../../i18n/provider'
import { isMockRuntime } from '../../../runtime'
import { useSettingsResource, useSettingsStore } from '../hooks/use-settings-store'
import { useViewerIsAdmin } from '../hooks/use-viewer-is-admin'
import { DiskUsage } from '../components/DiskUsage'
import { ListCard, Section, SectionNote, StatusBadge } from '../components/shared/Section'
import { formatBytes, formatDateTime, formatRelative } from '../components/shared/format'

type Translate = ReturnType<typeof useI18n>['t']

const POLICY_LABELS: Record<bucket.DataPolicy, [string, string]> = {
  documents: ['settings.storage.policy.documents', 'Documents'],
  app_data: ['settings.storage.policy.appData', 'App data'],
  collected: ['settings.storage.policy.collected', 'Collected'],
  ambient: ['settings.storage.policy.ambient', 'Related content'],
  temp: ['settings.storage.policy.temp', 'Temporary'],
  cache: ['settings.storage.policy.cache', 'Cache'],
}

function policyLabel(t: Translate, policy: bucket.DataPolicy) {
  const [key, fallback] = POLICY_LABELS[policy] ?? [policy, policy]
  return t(key, fallback)
}

/** Documents and collections are the user's: deleting them takes a sudo confirmation. */
const userOwned = (policy: bucket.DataPolicy) => policy === 'documents' || policy === 'collected'

interface AppStorage {
  appid: string
  buckets: bucket.BucketInfo[]
  bytes: number
  /** Every bucket is an orphan: the app is no longer installed for this user. */
  uninstalled: boolean
}

/** Buckets are created when first used; an empty one of an installed app says nothing. */
function byApp(buckets: readonly bucket.BucketInfo[]): AppStorage[] {
  const apps = new Map<string, bucket.BucketInfo[]>()
  for (const item of buckets) {
    if (item.key_count === 0 && item.orphaned_at == null) continue
    apps.set(item.appid, [...(apps.get(item.appid) ?? []), item])
  }
  return [...apps.entries()]
    .map(([appid, items]) => ({
      appid,
      buckets: [...items].sort((a, b) => b.unique_bytes - a.unique_bytes || a.name.localeCompare(b.name)),
      bytes: items.reduce((sum, item) => sum + item.unique_bytes, 0),
      uninstalled: items.every((item) => item.orphaned_at != null),
    }))
    .sort((a, b) => b.bytes - a.bytes || a.appid.localeCompare(b.appid))
}

/** What each app keeps for the signed-in user (bucket `unique_bytes`), with the leftovers of uninstalled apps. */
export function StoragePage() {
  const { t } = useI18n()
  const storage = useSettingsResource('storage')
  const devices = useSettingsResource('devices')
  const store = useSettingsStore()
  const requestSudo = useSudoByPassword()
  const isAdmin = useViewerIsAdmin()
  const [confirming, setConfirming] = useState<string | null>(null)
  const [deleting, setDeleting] = useState<string | null>(null)
  const [failure, setFailure] = useState<string | null>(null)
  const apps = useMemo(() => byApp(storage.data?.buckets ?? []), [storage.data])
  const total = apps.reduce((sum, app) => sum + app.bytes, 0)

  const remove = async (item: bucket.BucketInfo) => {
    setFailure(null)
    let sudoToken: string | null = null
    if (userOwned(item.data_policy) && !isMockRuntime()) {
      const grant = await requestSudo({
        aud: 'nfs-server',
        title: t('settings.storage.sudoTitle', 'Delete documents for good'),
        description: t('settings.storage.sudoDescription', 'Confirm your password to delete {{name}} of {{app}}. This cannot be undone.', { name: item.name, app: item.appid }),
        reason: t('settings.storage.sudoReason', 'Delete the documents an uninstalled app left behind.'),
        confirmLabel: t('settings.storage.delete', 'Delete'),
      }).catch(() => null)
      if (!grant) return
      sudoToken = grant.sessionToken
    }
    setDeleting(item.bucket_id)
    try {
      await store.deleteBucket(item.bucket_id, sudoToken)
      setConfirming(null)
    } catch (error) {
      setFailure(error instanceof Error && error.message ? error.message : t('settings.storage.deleteFailed', 'The data could not be deleted.'))
    } finally {
      setDeleting(null)
    }
  }

  return (
    <div className="space-y-4" data-testid="settings-storage-page">
      {devices.data?.devices.some(device => device.os === 'windows') && (
        <Section
          title={t('settings.storage.drives', 'BuckyOS drives')}
          actions={<Button size="small" startIcon={<RefreshCw size={14} />} onClick={() => void store.load('devices', true)}>{t('settings.storage.refresh', 'Refresh')}</Button>}
        >
          {devices.status === 'error' && <SectionNote tone="warning">{t('settings.storage.stale', 'Could not refresh. Showing the last report.')}</SectionNote>}
          <DiskUsage nodes={devices.data.devices} />
        </Section>
      )}
      <Section
        title={t('settings.storage.title', 'Storage by app')}
        description={t('settings.storage.description', 'What each app keeps for you. When an app is uninstalled, your documents and collections stay here until you delete them.')}
        actions={<Button size="small" startIcon={<RefreshCw size={14} />} onClick={() => void store.load('storage', true)}>{t('settings.storage.refresh', 'Refresh')}</Button>}
        testId="settings-storage"
      >
        {storage.status === 'error' && !storage.data && <SectionNote tone="danger">{t('settings.storage.unavailable', 'Storage usage could not be loaded.')}</SectionNote>}
        {!storage.data && storage.status !== 'error' && <SectionNote>{t('settings.common.loading', 'Loading…')}</SectionNote>}
        {storage.data && apps.length === 0 && <SectionNote>{t('settings.storage.empty', 'No app keeps data for you yet.')}</SectionNote>}
        {apps.length > 0 && (
          <p className="mb-3 text-sm" style={{ color: 'var(--cp-muted)' }} data-testid="settings-storage-total">
            {t('settings.storage.total', '{{size}} kept by {{count}} apps', { size: formatBytes(total), count: String(apps.length) })}
          </p>
        )}
        {failure && <SectionNote tone="danger">{failure}</SectionNote>}
        <div className="space-y-2">
          {apps.map((app) => (
            <ListCard key={app.appid} testId={`settings-storage-app-${app.appid}`}>
              <div className="flex flex-wrap items-center justify-between gap-2">
                <div className="flex min-w-0 flex-wrap items-center gap-2">
                  <span className="break-all font-mono text-sm" style={{ color: 'var(--cp-text)' }}>{app.appid}</span>
                  {app.uninstalled && <StatusBadge status="warn" label={t('settings.storage.uninstalled', 'Uninstalled')} />}
                </div>
                <span className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{formatBytes(app.bytes)}</span>
              </div>
              <div className="mt-2 space-y-1.5">
                {app.buckets.map((item) => (
                  <div key={item.bucket_id} className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid={`settings-storage-bucket-${item.bucket_id}`}>
                    <BucketLabel item={item} undeclared={item.orphaned_at != null && !app.uninstalled} />
                    <div className="flex shrink-0 items-center gap-1">
                      <span style={{ color: 'var(--cp-muted)' }}>{formatBytes(item.unique_bytes)}</span>
                      {item.orphaned_at != null && confirming !== item.bucket_id && (
                        <Button size="small" color="error" onClick={() => setConfirming(item.bucket_id)} data-testid={`settings-storage-delete-${item.bucket_id}`}>
                          {t('settings.storage.delete', 'Delete')}
                        </Button>
                      )}
                    </div>
                    {confirming === item.bucket_id && (
                      <div className="flex w-full flex-wrap items-center justify-end gap-1" role="group">
                        <span className="mr-auto text-xs" style={{ color: 'var(--cp-danger)' }}>
                          {t('settings.storage.confirm', 'Delete everything in {{name}}? This cannot be undone.', { name: item.name })}
                        </span>
                        <Button size="small" onClick={() => setConfirming(null)} disabled={deleting === item.bucket_id}>
                          {t('common.cancel', 'Cancel')}
                        </Button>
                        <Button size="small" color="error" variant="contained" disabled={deleting === item.bucket_id} onClick={() => void remove(item)} data-testid={`settings-storage-confirm-${item.bucket_id}`}>
                          {t('settings.storage.deleteForGood', 'Delete for good')}
                        </Button>
                      </div>
                    )}
                  </div>
                ))}
              </div>
            </ListCard>
          ))}
        </div>
      </Section>
      {isAdmin && <ZoneStorageSection />}
      {isAdmin && <GarbageSection onCollected={() => void store.load('storage', true)} />}
    </div>
  )
}

/** A bucket's name, data policy and item count; `undeclared` when its app no longer declares it. */
function BucketLabel({ item, undeclared }: { item: bucket.BucketInfo; undeclared: boolean }) {
  const { t, locale } = useI18n()
  return (
    <div className="flex min-w-0 flex-wrap items-center gap-1.5">
      <span style={{ color: 'var(--cp-text)' }}>{item.name}</span>
      <StatusBadge status={userOwned(item.data_policy) ? 'info' : 'neutral'} label={policyLabel(t, item.data_policy)} />
      {undeclared && <StatusBadge status="warn" label={t('settings.storage.undeclared', 'No longer used by the app')} />}
      <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>
        {t('settings.storage.items', '{{count}} items', { count: String(item.key_count) })}
        {item.orphaned_at != null && ` · ${t('settings.storage.orphanedAt', 'left {{when}}', { when: formatDateTime(Math.floor(item.orphaned_at / 1000), locale) })}`}
      </span>
    </div>
  )
}

/**
 * What the Zone's services keep for everyone (zone-scope buckets), such as msg-center's messages and
 * attachments: it belongs to no user, so the section above never shows it. Read-only: a bucket lives as
 * long as its service declares it.
 */
function ZoneStorageSection() {
  const { t } = useI18n()
  const [buckets, setBuckets] = useState<bucket.BucketInfo[] | null>(null)
  const [failed, setFailed] = useState(false)
  const [round, setRound] = useState(0)
  useEffect(() => {
    let live = true
    void fetchZoneStorage().then(({ data }) => {
      if (!live) return
      setFailed(!data)
      if (data) setBuckets(data)
    })
    return () => { live = false }
  }, [round])
  const services = useMemo(() => byApp(buckets ?? []), [buckets])
  const total = services.reduce((sum, service) => sum + service.bytes, 0)

  return (
    <Section
      title={t('settings.storage.zone.title', 'Shared by the Zone')}
      description={t('settings.storage.zone.description', 'What the Zone’s services keep for everyone, such as chat messages and their attachments. It belongs to no single user, so it is not counted above. Only administrators see this.')}
      actions={<Button size="small" startIcon={<RefreshCw size={14} />} onClick={() => setRound((n) => n + 1)}>{t('settings.storage.refresh', 'Refresh')}</Button>}
      testId="settings-storage-zone"
    >
      {failed && !buckets && <SectionNote tone="danger">{t('settings.storage.zone.unavailable', 'Zone storage usage could not be loaded.')}</SectionNote>}
      {!buckets && !failed && <SectionNote>{t('settings.common.loading', 'Loading…')}</SectionNote>}
      {buckets && services.length === 0 && <SectionNote>{t('settings.storage.zone.empty', 'No service keeps data for the Zone yet.')}</SectionNote>}
      {services.length > 0 && (
        <p className="mb-3 text-sm" style={{ color: 'var(--cp-muted)' }} data-testid="settings-storage-zone-total">
          {t('settings.storage.zone.total', '{{size}} kept by {{count}} services', { size: formatBytes(total), count: String(services.length) })}
        </p>
      )}
      <div className="space-y-2">
        {services.map((service) => (
          <ListCard key={service.appid} testId={`settings-storage-zone-service-${service.appid}`}>
            <div className="flex flex-wrap items-center justify-between gap-2">
              <span className="break-all font-mono text-sm" style={{ color: 'var(--cp-text)' }}>{service.appid}</span>
              <span className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{formatBytes(service.bytes)}</span>
            </div>
            <div className="mt-2 space-y-1.5">
              {service.buckets.map((item) => (
                <div key={item.bucket_id} className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid={`settings-storage-bucket-${item.bucket_id}`}>
                  <BucketLabel item={item} undeclared={item.orphaned_at != null} />
                  <span className="shrink-0" style={{ color: 'var(--cp-muted)' }}>{formatBytes(item.unique_bytes)}</span>
                </div>
              ))}
            </div>
          </ListCard>
        ))}
      </div>
    </Section>
  )
}

function gcOutcome(t: Translate, record: GcRecord) {
  const count = record.evicted_objects + record.evicted_chunks
  if (count > 0) return t('settings.storage.gc.freed', 'Freed {{size}} ({{count}} items)', { size: formatBytes(record.freed_bytes), count: String(count) })
  if (record.pins_expired > 0) return t('settings.storage.gc.expired', '{{count}} expired holds released', { count: String(record.pins_expired) })
  return t('settings.storage.gc.nothing', 'Nothing to clean up')
}

/** The Zone's content store frees unreferenced data in the background, a batch at a time: what it did lately, and a button that runs it to the end now. */
function GarbageSection({ onCollected }: { onCollected: () => void }) {
  const { t, locale } = useI18n()
  const [running, setRunning] = useState(false)
  const [status, setStatus] = useState<GcStatus | null>(null)
  const [incomplete, setIncomplete] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)

  const reload = useCallback(() => fetchStorageGcStatus().then(({ data }) => { if (data) setStatus(data) }), [])
  // The background round runs every 30 seconds: keep "last ran" honest while the page is open.
  useEffect(() => {
    let live = true
    const load = () => void fetchStorageGcStatus().then(({ data }) => { if (live && data) setStatus(data) })
    load()
    const timer = window.setInterval(load, 30_000)
    return () => {
      live = false
      window.clearInterval(timer)
    }
  }, [])

  const collect = async () => {
    setRunning(true)
    setFailure(null)
    const { data, error } = await collectStorageGarbage()
    setRunning(false)
    if (!data) {
      setFailure(error instanceof Error && error.message ? error.message : t('settings.storage.gc.failed', 'The cleanup could not run.'))
      return
    }
    setIncomplete(!data.complete)
    await reload()
    onCollected()
  }

  return (
    <Section
      title={t('settings.storage.gc.title', 'Free up space')}
      description={t('settings.storage.gc.description', 'Deleted data is removed from the Zone’s content store in the background, a little at a time. Run the cleanup now to free it all at once. Data that is still in use is never touched, and content stored less than 24 hours ago is kept.')}
      actions={
        <Button size="small" variant="outlined" startIcon={<Trash2 size={14} />} disabled={running} onClick={() => void collect()} data-testid="settings-storage-gc-run">
          {running ? t('settings.storage.gc.running', 'Cleaning up…') : t('settings.storage.gc.run', 'Clean up now')}
        </Button>
      }
      testId="settings-storage-gc"
    >
      {failure && <SectionNote tone="danger">{failure}</SectionNote>}
      {incomplete && <SectionNote tone="warning">{t('settings.storage.gc.more', 'There is more to clean up: run it again.')}</SectionNote>}
      {status && (
        <div data-testid="settings-storage-gc-status">
          {status.last_error && <SectionNote tone="danger">{t('settings.storage.gc.backgroundFailed', 'The last background check failed: {{error}}', { error: status.last_error })}</SectionNote>}
          {!status.evict_enabled && <SectionNote tone="warning">{t('settings.storage.gc.evictOff', 'Background cleanup is turned off on this Zone; only a manual cleanup frees space.')}</SectionNote>}
          <SectionNote>
            {status.last_round_at == null
              ? t('settings.storage.gc.notYet', 'The background check runs every 30 minutes; it has not run since the service started.')
              : t('settings.storage.gc.lastRound', 'The background check runs every 30 minutes; last run {{when}}.', { when: formatRelative(Math.floor(status.last_round_at / 1000), locale) })}
          </SectionNote>
          <p className="mt-3 text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('settings.storage.gc.recent', 'Recent cleanups')}</p>
          {status.recent.length === 0 && <SectionNote>{t('settings.storage.gc.noRecords', 'Nothing has been cleaned up since the service started.')}</SectionNote>}
          <div className="mt-1 space-y-1">
            {status.recent.map((record, index) => (
              <div key={`${record.at}-${index}`} className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid="settings-storage-gc-record">
                <div className="flex min-w-0 flex-wrap items-center gap-1.5">
                  <span style={{ color: 'var(--cp-text)' }}>{formatDateTime(Math.floor(record.at / 1000), locale)}</span>
                  <StatusBadge
                    status={record.trigger === 'manual' ? 'info' : 'neutral'}
                    label={record.trigger === 'manual' ? t('settings.storage.gc.manual', 'Manual') : t('settings.storage.gc.background', 'Background')}
                  />
                </div>
                <span style={{ color: 'var(--cp-muted)' }}>{gcOutcome(t, record)}</span>
              </div>
            ))}
          </div>
        </div>
      )}
    </Section>
  )
}
