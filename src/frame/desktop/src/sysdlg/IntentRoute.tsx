import { useEffect, useMemo, useState } from 'react'
import { useLocation } from 'react-router-dom'
import { buildJumpUrl, dialogParams, formatInvokeUrl, invokeToZoneUrl, type DialogAction } from 'buckyos/invoke'
import { fetchSsoConfig, resolveIntent } from '../api/sso'
import { useI18n } from '../i18n/provider'
import { AppInstallerRoute, parseAppInstallerLaunchQuery } from './AppInstaller'
import { SaveAs } from './SaveAs'

type Handler = { app?: string, path?: string }

function handlerPage(handler: Handler, params: Record<string, string>, host: string) {
  if (!handler.app || !handler.path) return null
  const page = new URL(invokeToZoneUrl(formatInvokeUrl('app.open', { app: handler.app, path: handler.path }, host)))
  page.search = new URLSearchParams(params).toString()
  return page.href
}

export default function IntentRoute({ action }: { action: DialogAction }) {
  const location = useLocation()
  const { t } = useI18n()
  const query = useMemo(() => new URLSearchParams(location.search), [location.search])
  const internal = action === 'app.install' && (query.has('options') || query.has('task_id'))
  const params = useMemo(() => {
    try { return dialogParams(action, query) } catch { return null }
  }, [action, query])
  const [resolution, setResolution] = useState<{ key: string, change?: string, failed?: boolean }>()
  const current = resolution?.key === location.key ? resolution : undefined
  useEffect(() => {
    if (!params || internal || window.top !== window) return
    let live = true
    const resolve = async () => {
      const config = await fetchSsoConfig()
      if (!live) return
      let change: string | undefined
      if (config.data) {
        try {
          change = buildJumpUrl(action, { ...params, choose: '1' }, { jumpBase: config.data.jump_base_url || undefined })
        } catch { /* A link can exceed the size limit when adding choose=1. */ }
      }
      if (location.hash !== '#direct') {
        const { data, error } = await resolveIntent(action)
        if (!live) return
        if (error || !data) throw new Error()
        const page = handlerPage(data, params, window.location.hostname)
        if (page) { window.location.replace(page); return }
      }
      setResolution({ key: location.key, change })
    }
    void resolve().catch(() => { if (live) setResolution({ key: location.key, failed: true }) })
    return () => { live = false }
  }, [action, params, internal, location.hash, location.key])
  if (window.top !== window) return null
  if (internal || (!params && action === 'app.install' && !parseAppInstallerLaunchQuery(location.search).ok)) return <AppInstallerRoute />
  if (!params || current?.failed) return <div role="alert" className="mx-auto mt-16 max-w-lg rounded-xl bg-[var(--cp-surface)] p-6">{t(current?.failed ? 'invoke.resolveError' : 'invoke.invalid')}</div>
  if (!current) return null
  const { change } = current
  const switchZone = change && <a href={change} rel="noreferrer" className="text-sm font-medium text-[var(--cp-accent)]">{t('invoke.change')}</a>
  return action === 'app.install'
    ? <AppInstallerRoute switchZone={switchZone} />
    : <SaveAs key={location.search} params={params} switchZone={switchZone} />
}
