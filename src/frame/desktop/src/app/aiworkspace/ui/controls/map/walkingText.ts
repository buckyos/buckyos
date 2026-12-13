import type { Walk, walkingTotal } from '@controls/map'
import type { AiwsText } from '../../../i18n'

export function walkingText({ t, num }: AiwsText, { metres, seconds }: Pick<Walk, 'metres' | 'seconds'>) {
  const distance = metres < 1000
    ? t('aiworkspace.map.metres', { n: num(Math.round(metres)) })
    : t('aiworkspace.map.kilometres', { n: num(metres / 1000, { maximumFractionDigits: 2 }) })
  const minutes = Math.ceil(seconds / 60)
  const time = minutes < 60 ? t('aiworkspace.map.minutes', { n: minutes })
    : t('aiworkspace.map.hours', { n: Math.floor(minutes / 60) }) + (minutes % 60 ? ' ' + t('aiworkspace.map.minutes', { n: minutes % 60 }) : '')
  return t('aiworkspace.map.walkEstimate', { distance, time })
}

export function walkingSummary(text: AiwsText, stats: ReturnType<typeof walkingTotal>) {
  if (!stats.total) return ''
  const { t } = text
  if (!stats.ready) {
    if (stats.pending) return t('aiworkspace.map.walkPending')
    if (stats.idle) return t('aiworkspace.map.walkIdle')
    return t(stats.failed ? 'aiworkspace.map.walkFailed' : 'aiworkspace.map.routeIncomplete')
  }
  const value = walkingText(text, stats)
  if (stats.total === stats.ready) return value
  if (stats.ready + stats.pending === stats.total) return t('aiworkspace.map.walkProgress', { value, n: stats.pending })
  return t('aiworkspace.map.walkPartial', { value, n: stats.total - stats.ready })
}
