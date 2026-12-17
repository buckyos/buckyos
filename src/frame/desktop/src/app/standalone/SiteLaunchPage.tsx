import { useEffect } from 'react'
import { useSearchParams } from 'react-router-dom'
import { useI18n } from '../../i18n/provider'
import { AppLaunchStatus } from '../web-frame/AppLaunchStatus'
import { useAppLaunch } from '../web-frame/launch'
import { appPath, systemAppAddress } from './address'
import { siteLaunchTarget } from './host'

export default function SiteLaunchPage() {
  const { t } = useI18n()
  const [params] = useSearchParams()
  const target = siteLaunchTarget(params)
  const { outcome, retry } = useAppLaunch(target?.app, target?.url)
  useEffect(() => {
    if (outcome?.kind === 'ready') window.location.replace(outcome.url)
  }, [outcome])

  return (
    <main className="flex h-dvh flex-col items-center justify-center bg-[color:var(--cp-bg)]">
      <div className="w-full max-w-sm [overflow-wrap:anywhere]">
        <AppLaunchStatus
          outcome={target ? outcome : { kind: 'invalid_target' }}
          title={target?.host ?? t('appService.detail.appStatus')}
          app={target?.app ?? ''}
          onRetry={retry}
          onDiagnostics={() => window.location.assign(systemAppAddress('app-service', appPath('', { service: target?.app })))}
        />
      </div>
      <a href="/" className="p-3 text-sm underline" style={{ color: 'var(--cp-muted)' }}>{t('shell.home')}</a>
    </main>
  )
}
