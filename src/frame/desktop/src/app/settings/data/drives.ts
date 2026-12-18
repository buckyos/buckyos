import type { ZoneDevice } from '../../../api/settings'
import type { useI18n } from '../../../i18n/provider'
import { formatBytes } from '../components/shared/format'

export function storageStatus(percent: number): 'pass' | 'warn' | 'fail' {
  return percent >= 90 ? 'fail' : percent >= 80 ? 'warn' : 'pass'
}

export function dataDrives(device: ZoneDevice, t: ReturnType<typeof useI18n>['t']) {
  if (!device.online || device.os !== 'windows') return []
  const drives = device.storage?.volumes?.filter(volume => volume.roles.length) ?? []
  return drives.map(({ mount_point, roles, available_bytes, total_bytes }) => {
    const data = roles.includes('data')
    const label = data ? t('settings.storage.dataDrive', 'Data drive')
      : roles.includes('storage') ? t('settings.storage.systemDrive', 'System storage') : 'WSLC'
    const shared = roles.includes('wslc') && roles.length > 1
    return {
      data,
      mount: mount_point,
      name: `${label} ${mount_point}${shared ? ' · WSLC' : ''}`,
      status: storageStatus(100 * (total_bytes - available_bytes) / total_bytes),
      space: t('settings.storage.available', '{{available}} available / {{total}} total', {
        available: formatBytes(available_bytes, undefined, 'iec'),
        total: formatBytes(total_bytes, undefined, 'iec'),
      }),
    }
  }).sort((a, b) => Number(b.data) - Number(a.data))
}
