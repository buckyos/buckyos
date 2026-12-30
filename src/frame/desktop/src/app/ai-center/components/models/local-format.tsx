/* eslint-disable react-refresh/only-export-components */
import { useI18n } from '../../../../i18n/provider'
import { formatBytes } from '../../../settings/components/shared/format'
import { POOL_MEM, unifiedGpu, type FitClass, type LmHardwareResult, type LmModelEntry, type LmNodeFit, type LmUnavailable, type PoolReservation } from '../../datamodel/local-models'

export const mbBytes = (mb: number) => mb * 1024 * 1024

const FIT_TONE: Record<FitClass, 'ok' | 'warning' | 'error'> = { gpu: 'ok', unified: 'ok', partial: 'warning', cpu: 'warning', no_fit: 'error' }

/** The fit of a model App on each node (§4.6 wording); "not checked" when no node has reported its hardware. */
export function FitLines({ fits, testId }: { fits: readonly LmNodeFit[]; testId?: string }) {
  const { t, locale } = useI18n()
  if (!fits.length) {
    return <p className="flex items-start gap-2 text-xs leading-5" style={{ color: 'var(--cp-muted)' }} data-testid={testId} data-fit="unknown">
      <span className="aic-dot mt-1.5 shrink-0" data-tone="muted" />{t('aiCenter.local.fit.unknown')}
    </p>
  }
  const named = fits.length > 1
  return <ul className="flex flex-col gap-1" data-testid={testId}>
    {fits.map((fit) => <li key={fit.node_id} className="flex items-start gap-2 text-xs leading-5" data-fit={fit.fit}>
      <span className="aic-dot mt-1.5 shrink-0" data-tone={FIT_TONE[fit.fit]} />
      <span className="min-w-0">
        {named && <span className="aic-id mr-1.5" style={{ color: 'var(--cp-muted)' }}>{fit.node_id}</span>}
        <span className={fit.fit === 'no_fit' ? 'aic-ink-error' : ''}>{t(`aiCenter.local.fit.${fit.fit}`)}</span>
        <span style={{ color: 'var(--cp-muted)' }}> · {t('aiCenter.local.fit.need', undefined, { size: formatBytes(mbBytes(fit.need_mb), locale) })}</span>
      </span>
    </li>)}
  </ul>
}

/** "RTX 3060 + CPU (system memory)" for the pools a model holds; a unified GPU by its name. */
export function devicesText(entry: Pick<LmModelEntry, 'reservations' | 'backend' | 'node_id' | 'settings'>, hardware: LmHardwareResult | null | undefined, t: ReturnType<typeof useI18n>['t']): string {
  const node = hardware?.nodes.find((item) => item.node_id === entry.node_id)
  const onGpu = entry.backend !== undefined && entry.backend !== 'cpu' && entry.settings.device !== POOL_MEM
  const shared = onGpu ? unifiedGpu(node?.status?.devices ?? []) : undefined
  if (shared && entry.reservations.every((item) => item.pool === POOL_MEM)) return shared.name
  return entry.reservations.map((item) => {
    if (item.pool === POOL_MEM) return t('aiCenter.local.device.cpu')
    const deviceId = node?.status?.pools.find((pool) => pool.name === item.pool)?.device ?? item.pool
    return node?.status?.devices.find((device) => device.id === deviceId)?.name ?? item.pool
  }).join(' + ')
}

/** Reserved memory: one size, or "x GPU + y system memory" when split. */
export function reservedText(reservations: readonly PoolReservation[], t: ReturnType<typeof useI18n>['t'], locale: ReturnType<typeof useI18n>['locale']): string {
  if (!reservations.length) return t('aiCenter.local.reserved.none')
  if (reservations.length === 1) return formatBytes(mbBytes(reservations[0].mb), locale)
  const mem = reservations.filter((item) => item.pool === POOL_MEM).reduce((sum, item) => sum + item.mb, 0)
  const gpu = reservations.filter((item) => item.pool !== POOL_MEM).reduce((sum, item) => sum + item.mb, 0)
  return t('aiCenter.local.reserved.split', undefined, { gpu: formatBytes(mbBytes(gpu), locale), mem: formatBytes(mbBytes(mem), locale) })
}

/** Why an engine (or one of its builds) can't be used here, in the reader's language. */
export function unavailableText(view: { unavailable?: LmUnavailable; requires?: string; detail?: string }, t: ReturnType<typeof useI18n>['t']): string {
  switch (view.unavailable) {
    case 'platform':
      return (view.requires ?? '').split(',').every((platform) => platform.trim() === 'darwin-arm64')
        ? t('aiCenter.local.engine.unavailable.appleSilicon')
        : t('aiCenter.local.engine.unavailable.platform', undefined, { platforms: (view.requires ?? '').split(',').join(', ') })
    case 'os_version': return t('aiCenter.local.engine.unavailable.os_version', undefined, { version: view.requires ?? '' })
    case 'node_disabled': return t('aiCenter.local.engine.unavailable.node_disabled')
    case 'engine_unusable': return view.detail
      ? t('aiCenter.local.engine.unavailable.engine_unusable', undefined, { detail: view.detail })
      : t('aiCenter.local.engine.unavailable.engine_unusable_plain')
    case 'engine_outdated': return view.requires
      ? t('aiCenter.local.engine.unavailable.engine_outdated', undefined, { version: view.requires })
      : t('aiCenter.local.engine.unavailable.engine_outdated_plain')
    case 'not_in_package': return t('aiCenter.local.engine.unavailable.not_in_package')
    default: return t('aiCenter.local.engine.unavailable.not_detected')
  }
}
