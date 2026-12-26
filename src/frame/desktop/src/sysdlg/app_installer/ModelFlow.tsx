import { useEffect, useRef, useState } from 'react'
import { ExternalLink } from 'lucide-react'
import useSWR from 'swr'
import { useI18n } from '../../i18n/provider'
import { useMobileBackHandler } from '../../desktop/windows/MobileNavContext'
import { FitLines, unavailableText } from '../../app/ai-center/components/models/local-format'
import { LocalContext } from '../../app/ai-center/components/models/LocalContext'
import { modelCard } from '../../app/ai-center/datamodel/model-catalog'
import { BACKEND_LABELS } from '../../app/ai-center/datamodel/local-models'
import { submit, toInstallerError, type InstallerCallError } from './rpc'
import { isSatisfied, modelDiskShort, modelNoFit, modelOnAnotherNode, modelOwnIssue, newIdempotencyKey, packageBlockers, type InspectedPackage } from './session'
import { Button, CallError, Footer, formatBytes, Notice, Row } from './ui'
import { useApproval } from './useApproval'
import type { WireSubmitResult } from './wire'

const READY_INSTALLS = new Set(['OFFLINE_READY', 'CONTENT_DOWNLOAD_REQUIRED'])

/**
 * A model App (§4.12): what still downloads, free disk, the inference engine (chosen in the model page, else the
 * recommended one), how it fits each node and its license. Nothing to configure: a model exposes nothing and mounts
 * nothing. A model that fits no node can still be installed after a second confirmation (P4: warn, don't block); too
 * little disk for what still downloads (the backend's `(disk_full)`), no engine for it on any node (`(no_engine)`) and
 * another quantization of it installed (`(model_variant_installed)`) block, each said in words.
 */
export function ModelFlow({ pkg, mayInstall, onSubmitted, onOpenModels }: {
  pkg: InspectedPackage
  mayInstall: boolean
  onSubmitted: (result: WireSubmitResult) => void
  /** Already installed: AI Center's Models page, where it is managed. */
  onOpenModels?: () => void
}) {
  const { t, locale } = useI18n()
  const approve = useApproval()
  const { inspection } = pkg
  const plan = inspection.plan
  const model = inspection.status.model
  const [confirmNoFit, setConfirmNoFit] = useState(false)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const session = useRef(newIdempotencyKey('desktop'))
  const alive = useRef(true)
  useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  useMobileBackHandler(confirmNoFit && !busy ? () => setConfirmNoFit(false) : null)

  const satisfied = isSatisfied(inspection)
  const size = model?.download_bytes ?? inspection.status.estimated_download_bytes
  const total = model?.size_bytes
  const engine = model?.engine
  const { data: card, isLoading: checkingContext, error: catalogError } = useSWR(model?.defaults && !satisfied ? ['installer-model-context', model.catalog.driver, model.catalog.id] : null,
    async ([, driver, id]) => {
      const { createAICCMgr } = await import('../../api/aicc_mgr')
      const catalog = await createAICCMgr().fetchModelCatalog()
      const match = catalog.vendors.find((vendor) => vendor.id === driver)?.models.find((item) => item.id === id)
      return match ? modelCard(match, driver, undefined, catalog.usecaseRequirements) : null
    }, { shouldRetryOnError: false, revalidateOnFocus: false })
  const diskShort = modelDiskShort(inspection)
  const noEngine = model?.no_engine?.length ? model.no_engine : null
  const variantInstalled = model?.variant_installed ?? null
  const otherNode = modelOnAnotherNode(inspection)
  const issues = [...inspection.status.target_issues ?? [], ...(inspection.status.config_issues ?? [])].filter(issue => !modelOwnIssue(inspection, issue))
  const blocked = diskShort || otherNode || noEngine !== null || variantInstalled !== null || issues.length > 0
    || !READY_INSTALLS.has(inspection.status.readiness.install) || packageBlockers(inspection).length > 0
  const noFit = modelNoFit(inspection)

  const install = async () => {
    if (busy) return
    setBusy(true)
    setError(null)
    try {
      const token = await approve('apps.submit', plan.app.show_name)
      if (!token || !alive.current) return
      const result = await submit(pkg.source, plan, {}, `${session.current}:${plan.plan_fingerprint}`, token)
      if (alive.current) onSubmitted(result)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('apps.submit', cause))
    } finally {
      if (alive.current) setBusy(false)
    }
  }

  if (confirmNoFit) {
    return (
      <div className="space-y-5" data-testid="app-installer-model-confirm-no-fit">
        <Notice tone="warn" title={t('appInstaller.model.confirmNoFit')}>
          {t('appInstaller.model.confirmNoFitBody', undefined, { name: plan.app.show_name, size: model ? formatBytes(model.need_mb * 1024 * 1024, locale) : '—' })}
        </Notice>
        <CallError error={error} />
        <Footer>
          <Button disabled={busy} onClick={() => setConfirmNoFit(false)}>{t('common.back')}</Button>
          <Button primary testId="app-installer-model-install-anyway" disabled={busy} onClick={() => void install()}>
            {busy ? t('app22.submitting') : t('appInstaller.model.installAnyway')}
          </Button>
        </Footer>
      </div>
    )
  }

  return (
    <div className="space-y-5" data-testid="app-installer-model">
      {satisfied ? <Notice tone="ok" testId="app-installer-satisfied" title={t('app22.satisfied')}>{t('app22.satisfiedBody')}</Notice> : null}
      <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4">
        <Row label={t('appInstaller.model.download')} testId="app-installer-model-size">
          {total !== undefined && size !== undefined && size < total
            ? t('appInstaller.model.downloadOf', undefined, { size: formatBytes(size, locale), total: formatBytes(total, locale) })
            : formatBytes(size ?? null, locale)}
        </Row>
        <Row label={t('appInstaller.model.diskFree')} testId="app-installer-model-disk">
          <span className={diskShort ? 'text-[var(--cp-danger)]' : ''}>{model?.disk_free_bytes !== undefined ? formatBytes(model.disk_free_bytes, locale) : t('appInstaller.model.diskUnknown')}</span>
        </Row>
        {engine ? <Row label={t('appInstaller.model.engine')} testId="app-installer-model-engine">
          <span data-engine={engine.engine} data-chosen={engine.chosen}>
            {engine.display_name}{engine.backend ? ` · ${BACKEND_LABELS[engine.backend] ?? engine.backend}` : ''}
            {engine.chosen ? null : <span className="ml-2 text-xs text-[var(--cp-muted)]">{t('appInstaller.model.engineRecommended')}</span>}
          </span>
        </Row> : null}
        {model ? <Row label={t('appInstaller.model.memory')}>{formatBytes(model.need_mb * 1024 * 1024, locale)}</Row> : null}
        <Row label={t('appInstaller.model.fit')} testId="app-installer-model-fit"><FitLines fits={model?.fits ?? []} backend={engine?.backend} /></Row>
        {model ? <Row label={t('appInstaller.model.license')} testId="app-installer-model-license">
          {model.license.url
            ? <a className="inline-flex items-center gap-1 underline" href={model.license.url} target="_blank" rel="noopener noreferrer"
              aria-label={`${model.license.name} · ${t('appInstaller.model.licenseLink')}`}>{model.license.name}<ExternalLink size={12} aria-hidden /></a>
            : model.license.name}
        </Row> : null}
      </dl>
      {model?.defaults && !satisfied && !checkingContext && <LocalContext card={catalogError ? undefined : card ?? undefined} variant={{ ...model, mode: 'chat' }}
        option={{ need_mb: model.need_mb, unsupported_features: engine?.unsupported_features }} />}
      {diskShort ? (
        <Notice tone="danger" testId="app-installer-model-disk-short">
          {t('appInstaller.model.diskShort', undefined, { size: formatBytes(size ?? null, locale), free: formatBytes(model?.disk_free_bytes ?? inspection.size?.limit_bytes ?? null, locale) })}
        </Notice>
      ) : null}
      {noEngine ? (
        <Notice tone="danger" testId="app-installer-model-no-engine" title={t('appInstaller.model.noEngine')}>
          <ul className="list-disc space-y-1 ps-4">
            {noEngine.map((option, index) => <li key={index}>{t('appInstaller.model.noEngineOn', undefined, {
              engine: option.engine_name || option.engine,
              node: option.node_id,
              reason: unavailableText(option, t),
            })}</li>)}
          </ul>
        </Notice>
      ) : null}
      {otherNode ? (
        <Notice tone="danger" testId="app-installer-model-other-node">{t('appInstaller.model.otherNode')}</Notice>
      ) : null}
      {variantInstalled ? (
        <Notice tone="danger" testId="app-installer-model-variant-installed">{t('appInstaller.model.variantInstalled', undefined, { model: variantInstalled.catalog_id, variant: variantInstalled.variant })}</Notice>
      ) : null}
      {issues.length ? (
        <div data-testid="app-installer-blocking-reason" className="space-y-2">
          {issues.map((issue, index) => <Notice key={index} tone="danger">{issue}</Notice>)}
        </div>
      ) : null}
      {noFit && !satisfied ? (
        <Notice tone="warn" testId="app-installer-model-no-fit" title={t('appInstaller.model.noFitTitle')}>{t('appInstaller.model.noFitBody')}</Notice>
      ) : null}
      {!satisfied ? <p className="text-xs leading-5 text-[var(--cp-muted)]">{t('appInstaller.model.after')}</p> : null}
      <CallError error={error} />
      <Footer>
        {satisfied ? (
          onOpenModels ? <Button primary onClick={onOpenModels}>{t('appInstaller.model.openModels')}</Button> : null
        ) : (
          <Button primary testId="app-installer-model-install" disabled={!mayInstall || blocked || busy}
            onClick={() => (noFit ? setConfirmNoFit(true) : void install())}>
            {busy ? t('app22.submitting') : t(noFit ? 'appInstaller.model.installAnyway' : 'appInstaller.model.install')}
          </Button>
        )}
      </Footer>
    </div>
  )
}
