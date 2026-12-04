import { useId, useState } from 'react'
import { Download, ExternalLink, Loader2 } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import { formatBytes } from '../../../settings/components/shared/format'
import {
  BACKEND_LABELS, displayState, engineViews, initialEngine, installTaskFor, siblingOf, STATE_TONE, variantsFor, variantsOnEngine,
  type EngineChoiceView, type LmCatalogEntry, type LmDeployOption, type ModelCatalogRef,
} from '../../datamodel/local-models'
import { useDeployOptions, type LocalModelsView } from '../../hooks/use-local-models'
import { FitLines } from './local-format'

const muted = { color: 'var(--cp-muted)' }
const message = (error: unknown) => (error instanceof Error ? error.message : String(error))

/** Why an engine can't be used here, in the reader's language. */
function unavailableText(view: Pick<EngineChoiceView, 'unavailable' | 'requires' | 'detail'>, t: ReturnType<typeof useI18n>['t']): string {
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
    default: return t('aiCenter.local.engine.unavailable.not_detected')
  }
}

/**
 * "Local deployment" in a model's detail (§4.9 of the phase-2 TODO): the engines that can run this model here, the
 * recommended one chosen, unusable ones greyed with the reason; then the quantizations the chosen engine reads. Deploy
 * remembers the engine (`deploy.prepare`) and opens the system installer on the App's DID. One quantization per model:
 * with one installed, every other one, on any engine, says to uninstall it first.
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
  const groupName = useId()
  const [chosen, setChosen] = useState<string | null>(null)
  const [preparing, setPreparing] = useState<string | null>(null)
  const [prepareError, setPrepareError] = useState<{ appDid: string; message: string } | null>(null)
  const query = useDeployOptions(catalog, lm.isAdmin === true && !lm.unavailable)
  const items = lm.catalog?.items ?? []
  const mine = items.filter((entry) => entry.catalog.driver === catalog.driver && entry.catalog.id === catalog.id)
  // `catalog.list` carries the same options per App; they show until `deploy.options` answers.
  const options: LmDeployOption[] = query.data?.options ?? mine.flatMap((entry) => entry.options ?? [])
  const engines = engineViews(options)
  const installed = lm.models?.models.filter((model) => model.catalog.driver === catalog.driver && model.catalog.id === catalog.id) ?? []
  const engine = chosen && engines.some((view) => view.engine === chosen) ? chosen : initialEngine(engines, installed[0]?.settings.engine)
  const selected = engines.find((view) => view.engine === engine) ?? null
  const variants = engine
    ? variantsOnEngine(items, catalog, options, engine)
    : variantsFor(items, catalog).map((entry) => ({ entry, option: null as LmDeployOption | null }))
  const blocked = lm.unavailable ? t('aiCenter.local.deploy.unavailable') : lm.isAdmin === false ? t('aiCenter.local.deploy.adminOnly') : null

  if (!mine.length && !installed.length && !(aiccDeployable && blocked)) return null

  const deploy = async (entry: LmCatalogEntry) => {
    setPrepareError(null)
    if (!engine) {
      onDeploy(entry)
      return
    }
    setPreparing(entry.app_did)
    try {
      await lm.api.deployPrepare({ app_did: entry.app_did, engine })
      onDeploy(entry)
    } catch (failed) {
      setPrepareError({ appDid: entry.app_did, message: message(failed) })
    } finally {
      setPreparing(null)
    }
  }

  return <section className="aic-inset mt-5 p-4" aria-labelledby="local-deployment-title" data-testid="local-deployment">
    <h3 id="local-deployment-title" className="text-sm font-medium">{t('aiCenter.models.localDeployment')}</h3>
    {blocked && <p role="status" className="aic-notice mt-3 text-xs" data-tone={lm.unavailable ? 'warning' : undefined} data-testid="local-deploy-blocked">{blocked}</p>}
    {!blocked && !mine.length && installed.length === 0 && lm.catalog && <p className="mt-2 text-xs" style={muted}>{t('aiCenter.local.deploy.none')}</p>}
    {engines.length > 0 && <fieldset className="mt-3 min-w-0" data-testid="local-engines">
      <legend className="text-xs font-medium" style={muted}>{t('aiCenter.local.engine.title')}</legend>
      <div className="mt-2 grid gap-2 sm:grid-cols-2">
        {engines.map((view) => <EngineChoice key={view.engine} view={view} name={groupName} checked={view.engine === engine}
          onChoose={() => { setChosen(view.engine); setPrepareError(null) }} />)}
      </div>
    </fieldset>}
    {variants.length > 0 && <>
      <p className="mt-4 text-xs leading-5" style={muted} data-testid="local-variants-heading">
        {selected ? t('aiCenter.local.engine.variants', undefined, { engine: selected.engine_name }) : null}
        {selected ? ' ' : null}{t('aiCenter.local.deploy.hint')}
      </p>
      <ul className="mt-3 flex flex-col divide-y" style={{ borderColor: 'var(--aic-line)' }}>
        {variants.map(({ entry, option }) => {
          const model = installed.find((item) => item.app_id === entry.app_id)
          const task = installTaskFor(lm.tasks, entry.app_did)
          const sibling = siblingOf(items, entry)
          const usable = option ? option.available : true
          const failed = prepareError?.appDid === entry.app_did ? prepareError.message : null
          return <li key={entry.app_id} className="flex flex-col gap-2 py-3 first:pt-0 last:pb-0 sm:flex-row sm:items-start sm:justify-between" style={{ borderColor: 'var(--aic-line)' }}
            data-testid="local-variant" data-variant={entry.variant} data-app-did={entry.app_did}>
            <div className="min-w-0 flex-1">
              <p className="flex flex-wrap items-baseline gap-x-2 text-sm">
                <span className="aic-id font-medium">{entry.variant}</span>
                <span className="text-xs" style={muted}>{entry.format} · {t('aiCenter.local.deploy.size')} {formatBytes(entry.size_bytes, locale)}</span>
              </p>
              <div className="mt-1.5"><FitLines fits={entry.fits} backend={option?.backend} /></div>
              {option && option.available && option.engine_download_bytes > 0 && <p className="mt-1.5 text-xs" style={muted} data-testid="local-variant-engine-download">
                {t('aiCenter.local.deploy.engineDownload', undefined, { size: formatBytes(option.engine_download_bytes, locale) })}
              </p>}
              <p className="mt-1.5 text-xs" style={muted}>
                {t('aiCenter.local.deploy.license')}{' '}
                {entry.license.url
                  ? <a className="aic-link inline-flex items-center gap-1" href={entry.license.url} target="_blank" rel="noopener noreferrer">{entry.license.name}<ExternalLink size={12} strokeWidth={1.5} /></a>
                  : <span>{entry.license.name}</span>}
              </p>
              {failed && <p role="alert" className="aic-ink-error mt-1.5 break-words text-xs" data-testid="local-variant-prepare-error">
                {t('aiCenter.local.deploy.prepareFailed', undefined, { reason: failed })}
              </p>}
            </div>
            <div className="flex shrink-0 flex-col items-start gap-1 sm:items-end">
              {model ? <span className="flex min-h-10 items-center gap-2 text-sm" data-testid="local-variant-installed">
                <span className="aic-dot" data-tone={STATE_TONE[displayState(model.state)]} />{t('aiCenter.local.deploy.installed')} · {t(`aiCenter.local.state.${displayState(model.state)}`)}
              </span>
                : task ? <button type="button" className="aic-btn aic-q-touch" onClick={() => onViewTask(task.task_id)} data-testid="local-variant-downloading">
                  <Loader2 size={14} strokeWidth={1.5} className="animate-spin" />
                  {task.percent === null ? t('aiCenter.local.state.downloading') : t('aiCenter.local.download.percent', undefined, { percent: Math.round(task.percent) })}
                </button>
                : sibling || entry.sibling_installed ? <p className="max-w-60 text-xs leading-5 sm:text-right" style={muted} data-testid="local-variant-sibling">
                  {t('aiCenter.local.deploy.uninstallFirst', undefined, { variant: sibling?.variant ?? entry.sibling_installed ?? '' })}
                </p>
                : <button type="button" className="aic-btn aic-btn-primary aic-q-touch" disabled={!!blocked || !usable || preparing !== null} data-identifier={entry.app_did}
                  data-engine={engine ?? undefined} aria-label={t('aiCenter.local.deploy.buttonLabel', undefined, { variant: entry.variant })} onClick={() => void deploy(entry)}>
                  {preparing === entry.app_did ? <Loader2 size={16} strokeWidth={1.5} className="animate-spin" /> : <Download size={16} strokeWidth={1.5} />}{t('aiCenter.local.deploy.button')}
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

/** One engine of the row: a radio card; an unusable engine is greyed and says why. */
function EngineChoice({ view, name, checked, onChoose }: { view: EngineChoiceView; name: string; checked: boolean; onChoose: () => void }) {
  const { t } = useI18n()
  const id = useId()
  const backend = view.backend ? BACKEND_LABELS[view.backend] ?? view.backend : null
  return <label className="aic-choice" aria-disabled={!view.available} data-testid="local-engine" data-engine={view.engine}
    data-available={view.available} data-recommended={view.recommended} data-selected={checked}>
    <input type="radio" name={name} value={view.engine} checked={checked} disabled={!view.available} onChange={onChoose}
      aria-labelledby={`${id}-name`} aria-describedby={`${id}-detail`} />
    <span className="min-w-0 flex-1">
      <span className="flex flex-wrap items-center gap-2">
        <span id={`${id}-name`} className="aic-choice-title text-sm font-medium">{view.engine_name}</span>
        {view.recommended && <span className="aic-tag" data-tone="accent" data-testid="local-engine-recommended">{t('aiCenter.local.engine.recommended')}</span>}
      </span>
      <span id={`${id}-detail`} className="mt-0.5 block text-xs leading-5" style={muted}>
        {view.available
          ? <>
            {backend && <span className="block">{t('aiCenter.local.engine.backend', undefined, { backend })}</span>}
            {view.recommended && view.reason && <span className="block" style={{ color: 'var(--cp-text)' }} data-testid="local-engine-reason">{t(`aiCenter.local.engine.reason.${view.reason}`)}</span>}
          </>
          : <span className="block" data-testid="local-engine-unavailable">{unavailableText(view, t)}</span>}
      </span>
    </span>
  </label>
}
