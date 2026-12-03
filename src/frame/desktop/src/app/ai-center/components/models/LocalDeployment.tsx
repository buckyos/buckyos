import { Download, ExternalLink, Loader2 } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { formatBytes } from '../../../settings/components/shared/format'
import { displayState, installTaskFor, siblingOf, STATE_TONE, variantsFor, type LmCatalogEntry, type ModelCatalogRef } from '../../datamodel/local-models'
import type { LocalModelsView } from '../../hooks/use-local-models'
import { FitLines } from './local-format'

/**
 * "Local deployment" in a model's detail (§4.12): every quantization published as a model App, those that run here
 * largest first; Deploy opens the system installer on the App's DID. One quantization per model: with one installed,
 * the others say to uninstall it first.
 */
export function LocalDeployment({ catalog, lm, aiccDeployable, onDeploy, onViewTask }: {
  catalog: ModelCatalogRef
  lm: LocalModelsView
  /** AICC says a local provider could serve it: shown with the reason while the catalog can't be read. */
  aiccDeployable: boolean
  onDeploy: (entry: LmCatalogEntry) => void
  onViewTask: (taskId: string) => void
}) {
  const { t, locale } = useI18n()
  const items = lm.catalog?.items ?? []
  const variants = variantsFor(items, catalog)
  const installed = lm.models?.models.filter((model) => model.catalog.driver === catalog.driver && model.catalog.id === catalog.id) ?? []
  const blocked = lm.unavailable ? t('aiCenter.local.deploy.unavailable') : lm.isAdmin === false ? t('aiCenter.local.deploy.adminOnly') : null

  if (!variants.length && !installed.length && !(aiccDeployable && blocked)) return null

  return <section className="aic-inset mt-5 p-4" aria-labelledby="local-deployment-title" data-testid="local-deployment">
    <h3 id="local-deployment-title" className="text-sm font-medium">{t('aiCenter.models.localDeployment')}</h3>
    {blocked && <p role="status" className="aic-notice mt-3 text-xs" data-tone={lm.unavailable ? 'warning' : undefined} data-testid="local-deploy-blocked">{blocked}</p>}
    {!blocked && !variants.length && installed.length === 0 && lm.catalog && <p className="mt-2 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.local.deploy.none')}</p>}
    {variants.length > 0 && <>
      <p className="mt-1 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('aiCenter.local.deploy.hint')}</p>
      <ul className="mt-3 flex flex-col divide-y" style={{ borderColor: 'var(--aic-line)' }}>
        {variants.map((entry) => {
          const model = installed.find((item) => item.app_id === entry.app_id)
          const task = installTaskFor(lm.tasks, entry.app_did)
          const sibling = siblingOf(items, entry)
          return <li key={entry.app_id} className="flex flex-col gap-2 py-3 first:pt-0 last:pb-0 sm:flex-row sm:items-start sm:justify-between" style={{ borderColor: 'var(--aic-line)' }}
            data-testid="local-variant" data-variant={entry.variant} data-app-did={entry.app_did}>
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-baseline gap-x-2 text-sm">
                <span className="aic-id font-medium">{entry.variant}</span>
                <span className="text-xs" style={{ color: 'var(--cp-muted)' }}>{entry.format} · {t('aiCenter.local.deploy.size')} {formatBytes(entry.size_bytes, locale)}</span>
              </p>
              <div className="mt-1.5"><FitLines fits={entry.fits} /></div>
              <p className="mt-1.5 text-xs" style={{ color: 'var(--cp-muted)' }}>
                {t('aiCenter.local.deploy.license')}{' '}
                {entry.license.url
                  ? <a className="aic-link inline-flex items-center gap-1" href={entry.license.url} target="_blank" rel="noopener noreferrer">{entry.license.name}<ExternalLink size={12} strokeWidth={1.5} /></a>
                  : <span>{entry.license.name}</span>}
              </p>
            </div>
            <div className="flex shrink-0 flex-col items-start gap-1 sm:items-end">
              {model ? <span className="flex min-h-10 items-center gap-2 text-sm" data-testid="local-variant-installed">
                <span className="aic-dot" data-tone={STATE_TONE[displayState(model.state)]} />{t('aiCenter.local.deploy.installed')} · {t(`aiCenter.local.state.${displayState(model.state)}`)}
              </span>
                : task ? <button type="button" className="aic-btn aic-q-touch" onClick={() => onViewTask(task.task_id)} data-testid="local-variant-downloading">
                  <Loader2 size={14} strokeWidth={1.5} className="animate-spin" />
                  {task.percent === null ? t('aiCenter.local.state.downloading') : t('aiCenter.local.download.percent', undefined, { percent: Math.round(task.percent) })}
                </button>
                : sibling || entry.sibling_installed ? <p className="max-w-60 text-xs leading-5 sm:text-right" style={{ color: 'var(--cp-muted)' }} data-testid="local-variant-sibling">
                  {t('aiCenter.local.deploy.uninstallFirst', undefined, { variant: sibling?.variant ?? entry.sibling_installed ?? '' })}
                </p>
                : <button type="button" className="aic-btn aic-btn-primary aic-q-touch" disabled={!!blocked} data-identifier={entry.app_did}
                  aria-label={t('aiCenter.local.deploy.buttonLabel', undefined, { variant: entry.variant })} onClick={() => onDeploy(entry)}>
                  <Download size={16} strokeWidth={1.5} />{t('aiCenter.local.deploy.button')}
                </button>}
            </div>
          </li>
        })}
      </ul>
    </>}
    {aiccDeployable && blocked && !variants.length && <button type="button" disabled className="aic-btn mt-3" data-testid="local-deploy-disabled">
      <Download size={16} strokeWidth={1.5} />{t('aiCenter.local.deploy.button')}
    </button>}
  </section>
}
