import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import type { AppLaunchOutcome } from './launch'

/** The App's details in App Service, where its deployment on each node and the errors are shown. */
function openDiagnostics(app: string) {
  desktopUIStore.openAppWindow('app-service', { launch: { requestId: crypto.randomUUID(), payload: { page: 'detail', serviceId: app } } })
}

/** What a web App window shows instead of its iframe until the launch is ready. */
export function AppLaunchStatus({ outcome, title, app, onRetry, onDiagnostics }: {
  outcome: AppLaunchOutcome | undefined
  title: string
  app: string
  onRetry: () => void
  onDiagnostics?: () => void
}) {
  const { t } = useI18n()
  if (!outcome || outcome.kind === 'ready' || outcome.kind === 'signed_out' || outcome.kind === 'starting') {
    const starting = outcome?.kind === 'starting'
    const label = t(starting ? 'appLaunch.starting' : 'appLaunch.opening', undefined, { title })
    return (
      <div aria-busy="true" data-testid="app-launch-pending" data-launch-status={starting ? 'starting' : undefined} className="flex h-full min-h-[160px] w-full flex-col items-center justify-center gap-3 p-6 text-center text-sm" style={{ color: 'var(--cp-muted)' }}>
        <LoadingOrb size={44} label={label} />
        {starting && <p aria-hidden="true">{label}</p>}
      </div>
    )
  }
  const retryable = outcome.kind !== 'access_denied' && outcome.kind !== 'invalid_target'
  const diagnosable = outcome.kind === 'not_running' || outcome.kind === 'timeout'
  const message = outcome.kind === 'not_running'
    ? t(`appLaunch.notRunning.${outcome.state}`, undefined, { title })
    : {
      access_denied: t('appLaunch.accessDenied', undefined, { title }),
      invalid_target: t('appLaunch.invalidTarget', undefined, { title }),
      session_inactive: t('appLaunch.sessionInactive', undefined, { title }),
      failed: t('appLaunch.failed', undefined, { title }),
      timeout: t('appLaunch.timeout', undefined, { title }),
    }[outcome.kind]
  return (
    <div role="alert" data-testid="app-launch-error" data-launch-status={outcome.kind === 'not_running' ? `not_running:${outcome.state}` : outcome.kind} className="flex h-full min-h-[160px] w-full flex-col items-center justify-center gap-2 p-6 text-center text-sm" style={{ color: 'var(--cp-muted)' }}>
      <p>{message}</p>
      {(retryable || diagnosable) && (
        <div className="flex flex-wrap items-center justify-center gap-2">
          {retryable && <button type="button" className="min-h-11 px-3 underline" style={{ color: 'var(--cp-text)' }} onClick={onRetry}>{t('common.retry')}</button>}
          {diagnosable && <button type="button" className="min-h-11 px-3 underline" style={{ color: 'var(--cp-text)' }} onClick={onDiagnostics ?? (() => openDiagnostics(app))}>{t('appLaunch.diagnostics')}</button>}
        </div>
      )}
    </div>
  )
}
