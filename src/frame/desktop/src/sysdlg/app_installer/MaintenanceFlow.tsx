import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { AppFlow } from './AppFlow'
import {
  installedAppStatus,
  reconfigureApply,
  reconfigurePlan,
  releaseStaging,
  rollbackApply,
  rollbackPlan,
  toInstallerError,
  type InstalledAppStatus,
  type InstallerCallError,
} from './rpc'
import { newIdempotencyKey, type InspectedPackage } from './session'
import { Busy, Button, CallError, Footer, formatBytes, Notice, Row } from './ui'
import { useApproval } from './useApproval'
import type { WireInspection, WireInstallParams } from './wire'

/**
 * Every plan of a rollback or a reconfiguration stages the package the Zone kept; the one not submitted is released
 * when it is replaced or the dialog closes.
 */
function useKeptStaging() {
  const handle = useRef<string | null>(null)
  const submitted = useRef(false)
  const release = useCallback(() => {
    const current = handle.current
    handle.current = null
    if (current && !submitted.current) void releaseStaging(current).catch(() => {})
  }, [])
  useEffect(() => release, [release])
  return useMemo(() => ({
    keep: (inspection: WireInspection) => { if (handle.current !== inspection.staging_handle) release(); handle.current = inspection.staging_handle ?? null },
    submitted: () => { submitted.current = true },
  }), [release])
}

/**
 * The two installs that start from an installed App instead of a package: changing its options (M3, `apps.reconfigure`:
 * same AppDoc, new parameters) and going back to the version kept from before the last upgrade (I9, `apps.rollback`).
 * Both are plan first, then the administrator's approval.
 */
export function MaintenanceFlow({ kind, appInstanceId, onTask, onClose }: {
  kind: 'reconfigure' | 'rollback'
  appInstanceId: string
  onTask: (taskId: string) => void
  onClose: () => void
}) {
  return kind === 'reconfigure'
    ? <Reconfigure appInstanceId={appInstanceId} onTask={onTask} onClose={onClose} />
    : <Rollback appInstanceId={appInstanceId} onTask={onTask} onClose={onClose} />
}

function Reconfigure({ appInstanceId, onTask, onClose }: { appInstanceId: string; onTask: (taskId: string) => void; onClose: () => void }) {
  const { t } = useI18n()
  const [pkg, setPkg] = useState<InspectedPackage | null>(null)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const staging = useKeptStaging()
  const keep = staging.keep
  useEffect(() => {
    let live = true
    void (async () => {
      // The plan starts from the parameters the App was installed with.
      const status = await installedAppStatus(appInstanceId)
      const current = status.install_record?.install_params
      if (!current) throw new Error(t('appInstaller.reconfigure.notInstalled', 'This App was not installed by the installer; its options cannot be changed here.'))
      const inspection = await reconfigurePlan(appInstanceId, current)
      if (!live) return
      keep(inspection)
      setPkg({ source: { identifier: appInstanceId }, staged: null, inspection, name: inspection.plan.app.show_name, origin: { kind: 'system' } })
    })().catch(cause => { if (live) setError(toInstallerError('apps.reconfigure', cause)) })
    return () => { live = false }
  }, [appInstanceId, keep, t])
  if (error) return <div className="space-y-4"><CallError error={error} /><Footer><Button onClick={onClose}>{t('common.close')}</Button></Footer></div>
  if (!pkg) return <Busy label={t('appInstaller.reconfigure.loading', 'Reading how the App is installed…')} />
  const params = (input: { install_params?: WireInstallParams }) => input.install_params ?? pkg.inspection.plan.install_params
  return (
    <div className="space-y-4" data-testid="app-installer-reconfigure">
      <p className="text-sm">{pkg.inspection.plan.app.show_name} · v{pkg.inspection.plan.app.version}</p>
      <AppFlow
        pkg={pkg}
        reconfigure
        mayInstall={pkg.inspection.caller_is_admin !== false}
        onInspection={inspection => { keep(inspection); setPkg({ ...pkg, inspection }) }}
        onSubmitted={result => { staging.submitted(); if (result.task_id) onTask(result.task_id); else onClose() }}
        onOpenApp={onClose}
        ops={{
          aud: 'apps.reconfigure',
          recompute: (_plan, input) => reconfigurePlan(appInstanceId, params(input)),
          apply: (plan, input, key, token) => reconfigureApply(appInstanceId, plan, params(input), key, token),
        }}
      />
    </div>
  )
}

function Rollback({ appInstanceId, onTask, onClose }: { appInstanceId: string; onTask: (taskId: string) => void; onClose: () => void }) {
  const { t, locale } = useI18n()
  const approve = useApproval()
  const [inspection, setInspection] = useState<WireInspection | null>(null)
  const [previous, setPrevious] = useState<InstalledAppStatus['previous_version']>(null)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const alive = useRef(true)
  const key = useRef(newIdempotencyKey(`rollback-${appInstanceId}`))
  const staging = useKeptStaging()
  const keep = staging.keep
  useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  useEffect(() => {
    let live = true
    // What the App Service card knows (A2): the kept version and whether going back is possible.
    void installedAppStatus(appInstanceId).then(status => { if (live) setPrevious(status.previous_version ?? null) }, () => {})
    void rollbackPlan(appInstanceId).then(
      value => { if (!live) return; keep(value); setInspection(value) },
      cause => { if (live) setError(toInstallerError('apps.rollback', cause)) },
    )
    return () => { live = false }
  }, [appInstanceId, keep])
  const confirm = async () => {
    if (busy || !inspection) return
    setBusy(true)
    setError(null)
    try {
      const plan = inspection.plan
      const token = await approve('apps.rollback', plan.app.show_name)
      if (!token || !alive.current) return
      const result = await rollbackApply(appInstanceId, plan, `${key.current}:${plan.plan_fingerprint}`, token)
      staging.submitted()
      if (!alive.current) return
      if (result.task_id) onTask(result.task_id)
      else onClose()
    } catch (cause) {
      if (alive.current) setError(toInstallerError('apps.rollback', cause))
    } finally {
      if (alive.current) setBusy(false)
    }
  }
  const plan = inspection?.plan
  const versions = inspection?.rollback
  const unavailable = previous?.rollback_available === false
  const issues = [...(inspection?.status.target_issues ?? []), ...(inspection?.status.config_issues ?? [])]
  return (
    <div className="space-y-4" data-testid="app-installer-rollback">
      <h2 className="text-lg font-semibold">{t('appInstaller.version.rollback', 'Back to the previous version')}</h2>
      {!inspection && !error ? <Busy label={t('app22.check.inspecting')} /> : null}
      {plan ? (
        <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4">
          <Row label={t('appInstaller.rollback.app', 'App')}>{plan.app.show_name}</Row>
          <Row label={t('app22.version')} testId="app-installer-rollback-versions">{versions ? `${versions.from_version} → ${versions.to_version}` : plan.app.version}</Row>
          <Row label={t('app22.target')}>{plan.target.node_id ?? '—'} · {plan.target.os}/{plan.target.arch}</Row>
          {inspection?.status.estimated_download_bytes ? <Row label={t('app22.download')}>{formatBytes(inspection.status.estimated_download_bytes, locale)}</Row> : null}
        </dl>
      ) : previous ? (
        <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4"><Row label={t('app22.version')}>{previous.version}</Row></dl>
      ) : null}
      {unavailable ? <Notice tone="danger">{t('appInstaller.rollback.unavailable', 'No previous version is kept for this App.')}</Notice> : null}
      {issues.map((issue, index) => <Notice key={index} tone="danger">{issue}</Notice>)}
      <Notice tone="warn">{t('appInstaller.rollback.data', 'Only the App goes back. Its data stays as it is now: what the newer version changed is not undone.')}</Notice>
      <CallError error={error} />
      <Footer>
        <Button disabled={busy} onClick={onClose}>{t('common.cancel')}</Button>
        <Button primary testId="app-installer-submit" disabled={busy || !inspection || unavailable || issues.length > 0 || inspection.caller_is_admin === false} onClick={() => void confirm()}>{t(busy ? 'app22.submitting' : 'appInstaller.rollback.confirm', 'Go back')}</Button>
      </Footer>
    </div>
  )
}
