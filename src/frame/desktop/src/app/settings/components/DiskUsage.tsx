import { ChevronRight } from 'lucide-react'
import type { ZoneDevice } from '../../../api/settings'
import { useI18n } from '../../../i18n/provider'
import { dataDrives } from '../data/drives'
import { InfoRow, StatusBadge } from './shared/Section'
import { formatUsage } from './shared/format'

export function DiskUsage({ nodes }: { nodes: ZoneDevice[] }) {
  const { t, locale } = useI18n()
  const windows = nodes.filter(device => device.os === 'windows')
  let total = 0
  let used = 0
  for (const { storage } of nodes) {
    if (storage?.total_bytes) {
      total += storage.total_bytes
      used += storage.used_bytes ?? 0
    }
  }
  const usage = total ? formatUsage(used, total) : '—'
  if (!windows.length) {
    return <InfoRow label={t('settings.general.storageUsage', 'Storage Usage')} value={usage} />
  }

  return (
    <div data-testid="settings-disk-usage">
      {windows.filter(device => device.online).map(device => {
        const drives = dataDrives(device, t)
        const node = nodes.length > 1 ? `${device.name} · ` : ''
        return (
          <div key={device.name}>
            {!drives.some(drive => drive.data) && (
              <InfoRow
                label={node + t('settings.storage.dataDrive', 'Data drive')}
                value={t('settings.storage.notReported', 'Not reported')}
              />
            )}
            {drives.map(drive => (
              <div key={drive.mount} data-testid="settings-data-volume">
                <InfoRow label={node + drive.name} value={
                  <span className="inline-flex flex-wrap items-center gap-2 tabular-nums sm:justify-end">
                    {drive.space}
                    {drive.status === 'fail' && <StatusBadge status="fail" label={t('settings.storage.critical', 'Almost full')} />}
                    {drive.status === 'warn' && <StatusBadge status="warn" label={t('settings.storage.low', 'Low space')} />}
                  </span>
                } />
              </div>
            ))}
          </div>
        )
      })}
      <details className="group">
        <summary className="flex cursor-pointer list-none flex-wrap items-center justify-between gap-1 py-2 text-sm" style={{ color: 'var(--cp-muted)' }}>
          <span className="inline-flex items-center gap-1">
            <ChevronRight size={14} className="transition-transform group-open:rotate-90" />
            {t('settings.storage.diskOverview', 'Node disk overview')}
          </span>
          <span className="tabular-nums">{t('settings.storage.used', '{{usage}} used', { usage })}</span>
        </summary>
        {nodes.map(device => (
          <dl key={device.name} className="space-y-2 py-2 pl-4 text-sm tabular-nums" style={{ color: 'var(--cp-text)' }}>
            <div className="flex flex-wrap justify-between gap-1 font-medium">
              <dt className="break-all">{device.name}{!device.online && ` · ${t('settings.cluster.offline', 'Offline')}`}</dt>
              <dd>{formatUsage(device.storage?.used_bytes, device.storage?.total_bytes)}</dd>
            </div>
            {device.storage?.volumes?.map(volume => (
              <div key={volume.mount_point} className="flex flex-wrap justify-between gap-1 pl-3" style={{ color: 'var(--cp-muted)' }}>
                <dt className="break-all">{volume.mount_point}</dt>
                <dd>{formatUsage(volume.total_bytes - volume.available_bytes, volume.total_bytes, locale, 'iec')}</dd>
              </div>
            ))}
          </dl>
        ))}
      </details>
    </div>
  )
}
