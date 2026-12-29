import { PackageCheck } from 'lucide-react'
import { useEffect, useRef, useState } from 'react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { NOTIFY_PERMISSION } from '@buckyos/desktop-shared/permissions'
import { cancelTask, confirmTask, retryTask, taskStatus, toInstallerError, type InstallerCallError } from './rpc'
import { newIdempotencyKey } from './session'
import { Button, CallError, detailVariables, Footer, Notice, Row } from './ui'
import { useApproval } from './useApproval'
import { RdbSummary } from './Summary'
import type { WirePermission, WireTaskStatus } from './wire'

const permissionLabel = (item: WirePermission, notify: string) =>
  item.scope_path === NOTIFY_PERMISSION ? notify : `${item.scope_path}${item.actions?.length ? ` (${item.actions.join(', ')})` : ''}`

/**
 * A real installation task: its phase, stage and error, the commit boundary, and the actions the server offers for it
 * (cancel before the commit point, retry, approving a task that waits for approval — an upgrade asking for new
 * permissions, M2). Retrying may give a new task id; the view follows it.
 */
export function TaskView({ taskId, onFollow, onBackground, onOpenApp, onOpenModels }: {
  taskId: string
  onFollow: (taskId: string) => void
  onBackground: () => void
  onOpenApp?: (appInstanceId: string) => void
  /** A model App has no window: "Open in AI Center" in place of "Open app". */
  onOpenModels?: () => void
}) {
  const { t } = useI18n()
  const approve = useApproval()
  const [snapshot, setSnapshot] = useState<WireTaskStatus | null>(null)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const [busy, setBusy] = useState(false)
  const busyRef = useRef(false)
  const [refresh, setRefresh] = useState(0)
  const [cleanupPending, setCleanupPending] = useState(false)
  const alive = useRef(true)
  useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  useEffect(() => {
    let active = true
    let timer: ReturnType<typeof setTimeout> | undefined
    const load = async () => {
      let terminal = false
      try {
        const status = await taskStatus(taskId)
        if (!active) return
        setSnapshot(status)
        setError(null)
        terminal = status.task_phase === 'Terminal'
        if (terminal) window.dispatchEvent(new Event('buckyos-apps-changed'))
      } catch (cause) {
        if (active) setError(toInstallerError('apps.install.status', cause))
      }
      if (active && !terminal) timer = setTimeout(() => void load(), 3000)
    }
    void load()
    return () => { active = false; clearTimeout(timer) }
  }, [taskId, refresh])
  const run = async (method: string, action: () => Promise<void>) => {
    if (busyRef.current) return
    busyRef.current = true
    setBusy(true)
    setError(null)
    try { await action() }
    catch (cause) { if (alive.current) setError(toInstallerError(method, cause)) }
    finally { busyRef.current = false; if (alive.current) setBusy(false) }
  }
  const cancel = (force: boolean) => run('apps.install.cancel', async () => {
    const result = await cancelTask(taskId, force)
    setCleanupPending(result.cleanup_pending)
    setRefresh(value => value + 1)
  })
  const retry = () => run('apps.install.retry', async () => {
    const token = await approve('apps.install.retry', snapshot?.app_name ?? taskId)
    if (!token) return
    const result = await retryTask(taskId, newIdempotencyKey(`retry-${taskId}`), token)
    if (result.task_id !== taskId) onFollow(result.task_id)
    else setRefresh(value => value + 1)
  })
  const confirm = (fingerprint: string) => run('apps.install.confirm', async () => {
    const token = await approve('apps.install.confirm', snapshot?.app_name ?? taskId)
    if (!token) return
    await confirmTask(taskId, fingerprint, token)
    setRefresh(value => value + 1)
  })
  const phase = snapshot?.task_phase
  const outcome = snapshot?.task_outcome
  const actions = snapshot?.available_actions ?? []
  const approval = phase === 'Waiting' || actions.includes('confirm')
    ? snapshot?.approval_request ?? (actions.includes('confirm') && snapshot?.plan && snapshot.plan_status ? { plan_fingerprint: snapshot.plan.plan_fingerprint, inspection: snapshot.plan_status } : null)
    : null
  const committed = !!snapshot?.commit_point && !(snapshot.plan?.service_spec_config?.rdb_upgrade && actions.includes('cancel'))
  const notify = t('permission.notify', 'Send you notifications')
  const added = approval?.inspection.new_permissions ?? []
  return (
    <div className="space-y-5" data-testid="app-installer-live-task">
      <div className="flex items-start gap-3">
        {phase === 'Terminal' ? <PackageCheck size={24} aria-hidden /> : <LoadingOrb size={24} decorative />}
        <div className="min-w-0">
          <h2 className="text-lg font-semibold">
            {t(outcome === 'Canceled' ? 'app22.installCanceled'
              : outcome === 'Succeeded' ? 'app22.installComplete'
              : outcome === 'Failed' ? 'app22.installFailed'
              : approval ? 'appInstaller.task.waitingApproval'
              : phase === 'Waiting' ? 'app22.installWaiting'
              : 'app22.executing', approval ? 'Waiting for your approval' : undefined)}
          </h2>
          {snapshot ? <p className="mt-1 text-sm">{snapshot.app_name} {snapshot.app_version}</p> : null}
        </div>
      </div>
      <p data-testid="app-installer-task-id" className="break-all text-xs text-[var(--cp-muted)]">{taskId}</p>
      {snapshot?.retry_of ? (
        <div className="text-sm">
          {t('app22.previousAttempt')}{' '}
          <button type="button" className="underline" onClick={() => onFollow(snapshot.retry_of!)}>{snapshot.retry_of}</button>
        </div>
      ) : null}
      {snapshot && phase !== 'Terminal' ? (
        <section role="status" className="rounded-xl bg-[var(--cp-surface-2)] p-4 text-sm">
          {snapshot.progress?.message ?? (snapshot.stage ? t(`app22.stage.${snapshot.stage}`, snapshot.stage) : phase)}
          {typeof snapshot.progress?.percent === 'number' ? <progress className="mt-2 block w-full" value={snapshot.progress.percent} max={100} aria-label={t('app22.progress')} /> : null}
        </section>
      ) : null}
      {!snapshot && !error ? <LoadingOrb size={24} label={t('states.loading')} /> : null}
      {committed ? <p data-testid="app-installer-commit-boundary" className="rounded-xl border border-[var(--cp-border)] p-4 text-sm">{t('app22.committed')}</p> : null}
      {approval ? (
        <section data-testid="app-installer-approval" className="space-y-3 rounded-xl border border-[var(--cp-border)] p-4">
          <h3 className="text-sm font-semibold">{t('appInstaller.task.approvalTitle', 'This task waits for an administrator to approve its plan')}</h3>
          {added.length ? (
            <div className="text-sm">
              <p className="font-semibold">{t('appInstaller.task.newPermissions', 'New permissions this version asks for')}</p>
              <ul className="mt-1 list-disc pl-5">{added.map(item => <li key={item.scope_path} className="break-all">{permissionLabel(item, notify)} · {t(item.required ? 'app22.required' : 'app22.optional')}</li>)}</ul>
            </div>
          ) : null}
          {approval.inspection.permission_options?.length ? (
            <div className="text-sm">
              <p className="font-semibold">{t('app22.permissions')}</p>
              <ul className="mt-1 list-disc pl-5">{approval.inspection.permission_options.map(item => <li key={item.scope_path} className="break-all">{permissionLabel(item, notify)} · {t(item.required ? 'app22.required' : 'app22.optional')}</li>)}</ul>
            </div>
          ) : null}
          {[...(approval.inspection.target_issues ?? []), ...(approval.inspection.config_issues ?? [])].map((issue, index) => <Notice key={index} tone="danger">{issue}</Notice>)}
          <RdbSummary plan={snapshot?.plan?.service_spec_config?.rdb_upgrade} />
          {snapshot?.plan ? (
            <dl>
              <Row label={t('app22.target')}>{snapshot.plan.target.node_id ?? '—'} · {snapshot.plan.target.os}/{snapshot.plan.target.arch}</Row>
              <Row label={t('app22.version')}>{approval.inspection.upgrade_from ? `${approval.inspection.upgrade_from.version} → ` : ''}{snapshot.plan.app.version}</Row>
              {approval.inspection.interrupts_service ? <Row label={t('appInstaller.version.upgrade', 'Upgrade')} testId="app-installer-interrupts">{t('appInstaller.version.interrupts', 'The service stops while it is upgraded.')}</Row> : null}
              {snapshot.trust ? <Row label={t('appInstaller.trust.risk', 'Risk level')}>{t(`appInstaller.security.${snapshot.trust.security_level}`, snapshot.trust.security_level)} · {t(`appInstaller.riskLevel.${snapshot.trust.risk_level}`, snapshot.trust.risk_level)}</Row> : null}
            </dl>
          ) : null}
          <details>
            <summary className="min-h-11 cursor-pointer py-3 text-xs">{t('app22.diagnostics')}</summary>
            <code className="block break-all text-xs">{approval.plan_fingerprint}</code>
          </details>
        </section>
      ) : null}
      {snapshot?.error && outcome !== 'Canceled' ? (
        <Notice tone="danger" testId="app-installer-task-error">
          {t(`appInstaller.error.${snapshot.error.code}`, '', detailVariables(snapshot.error.details)) ? (
            <p data-testid="app-installer-task-error-text">{t(`appInstaller.error.${snapshot.error.code}`, '', detailVariables(snapshot.error.details))}</p>
          ) : null}
          <p className="break-all">{snapshot.error.message}</p>
          <code className="mt-1 block text-xs text-[var(--cp-muted)]">{snapshot.error.code}</code>
        </Notice>
      ) : null}
      {cleanupPending ? <p role="status">{t('app22.cleanupPending')}</p> : null}
      <CallError error={error} />
      <Footer>
        {actions.includes('cancel') && phase !== 'Terminal' && !committed ? (
          <>
            <Button disabled={busy} onClick={() => void cancel(false)}>{t('app22.cancelTask')}</Button>
            <Button disabled={busy} onClick={() => void cancel(true)}>{t('app22.forceCancelTask')}</Button>
          </>
        ) : null}
        {actions.includes('retry') ? (
          <Button primary disabled={busy} testId="app-installer-retry" onClick={() => void retry()}>{t('common.retry')}</Button>
        ) : null}
        <Button disabled={busy} onClick={() => setRefresh(value => value + 1)}>{t('app22.recheck')}</Button>
        <a className="inline-flex min-h-11 items-center justify-center rounded-xl border border-[var(--cp-border)] px-4 text-sm" href={`/taskcenter?taskid=${encodeURIComponent(taskId)}`}>{t('app22.taskCenter')}</a>
        <Button onClick={onBackground}>{t(phase === 'Terminal' ? 'common.close' : 'app22.background')}</Button>
        {approval ? (
          <Button primary disabled={busy} testId="app-installer-approve" onClick={() => void confirm(approval.plan_fingerprint)}>{t('appInstaller.task.approve', 'Approve and continue')}</Button>
        ) : null}
        {outcome === 'Succeeded' && snapshot?.plan?.app_doc.app_type === 'model' ? (
          onOpenModels ? <Button primary testId="app-installer-open-models" onClick={onOpenModels}>{t('appInstaller.model.openModels')}</Button> : null
        ) : outcome === 'Succeeded' && snapshot?.app_instance_id && onOpenApp ? (
          <Button primary onClick={() => onOpenApp(snapshot.app_instance_id!)}>{t('appInstaller.done.openApp', 'Open app')}</Button>
        ) : null}
      </Footer>
    </div>
  )
}
