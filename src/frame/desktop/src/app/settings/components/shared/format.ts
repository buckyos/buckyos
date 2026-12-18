import { currentTextLocale } from '../../../../i18n/language'

const UNITS = ['B', 'KB', 'MB', 'GB', 'TB', 'PB']
const IEC_UNITS = ['B', 'KiB', 'MiB', 'GiB', 'TiB', 'PiB']

export function formatBytes(bytes: number | null | undefined, locale = currentTextLocale(), notation?: 'iec'): string {
  if (bytes == null || !Number.isFinite(bytes) || bytes < 0) return '—'
  const units = notation === 'iec' ? IEC_UNITS : UNITS
  let value = bytes
  let unit = 0
  while (value >= 1024 && unit < units.length - 1) {
    value /= 1024
    unit += 1
  }
  const maximumFractionDigits = unit === 0 || (notation !== 'iec' && value >= 100) ? 0 : 1
  return `${value.toLocaleString(locale, { maximumFractionDigits })} ${units[unit]}`
}

/** `used / total` when both are known, otherwise whichever is. */
export function formatUsage(used: number | null | undefined, total: number | null | undefined, locale = currentTextLocale(), notation?: 'iec'): string {
  if (used != null && total != null && total > 0) {
    return `${formatBytes(used, locale, notation)} / ${formatBytes(total, locale, notation)} (${(used / total).toLocaleString(locale, { style: 'percent', maximumFractionDigits: 0 })})`
  }
  return formatBytes(total ?? used, locale, notation)
}

export function formatDateTime(value: string | number | null | undefined, locale: string): string {
  if (value == null || value === '') return '—'
  const date = typeof value === 'number' ? new Date(value * 1000) : new Date(value)
  return Number.isNaN(date.getTime()) ? '—' : date.toLocaleString(locale)
}

export function formatDate(value: string | null | undefined, locale: string): string {
  if (!value) return '—'
  const date = new Date(value)
  return Number.isNaN(date.getTime()) ? '—' : date.toLocaleDateString(locale)
}

/** "3 minutes ago" style text for a Unix-seconds timestamp. */
export function formatRelative(unixSeconds: number | null | undefined, locale: string): string {
  if (unixSeconds == null || unixSeconds <= 0) return '—'
  const seconds = Math.round(unixSeconds - Date.now() / 1000)
  const format = new Intl.RelativeTimeFormat(locale, { numeric: 'auto' })
  const abs = Math.abs(seconds)
  if (abs < 60) return format.format(seconds, 'second')
  if (abs < 3600) return format.format(Math.round(seconds / 60), 'minute')
  if (abs < 86_400) return format.format(Math.round(seconds / 3600), 'hour')
  return format.format(Math.round(seconds / 86_400), 'day')
}

export async function copyText(text: string): Promise<boolean> {
  try {
    await navigator.clipboard.writeText(text)
    return true
  } catch {
    return false
  }
}

export function downloadText(filename: string, text: string, type = 'application/json') {
  const url = URL.createObjectURL(new Blob([text], { type }))
  downloadUrl(url, filename)
  window.setTimeout(() => URL.revokeObjectURL(url), 10_000)
}

export function downloadUrl(url: string, filename: string) {
  const anchor = document.createElement('a')
  anchor.href = url
  anchor.download = filename
  anchor.rel = 'noopener'
  document.body.appendChild(anchor)
  anchor.click()
  anchor.remove()
}
