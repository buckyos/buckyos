import { useEffect, useSyncExternalStore } from 'react'
import { buckyos } from 'buckyos'
import { SelectEmbedHost, originInZone, type SelectEmbedInit } from 'buckyos/app-frame'
import type { SelectDialogResult } from 'buckyos/content'
import { I18nProvider, useI18n } from '../../i18n/provider'
import { PrototypeThemeProvider } from '../../theme/provider'
import { matchSupportedLocale } from '../../models/ui'
import { isMockRuntime } from '../../runtime'
import { AppInstaller } from '../AppInstaller'
import { appInstallerEmbedResult, readAppInstallerEmbedParams } from './embed'
import type { PikgInstallerLaunch } from './launch'

/** The path a standalone App tab frames (websdk `openAppInstallerEmbed`). */
export const APP_INSTALLER_EMBED_PATH = '/embed/sysdlg/app_installer'

function acceptEmbedder(origin: string): boolean {
  if (isMockRuntime()) return /^https?:\/\/([a-z0-9-]+\.)*(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin)
  const zone = buckyos.getZoneHostName()
  return !!zone && originInZone(origin, zone)
}

// The protocol is the file picker's (`buckyos.sysdlg-embed`): one request per document, the result crosses back once.
let view: { init: SelectEmbedInit; launch: PikgInstallerLaunch } | null = null
const listeners = new Set<() => void>()
const host = new SelectEmbedHost({
  accept: acceptEmbedder,
  onInit: init => {
    const launch = readAppInstallerEmbedParams(init.params)
    if (!launch) { host.error('invalid_params'); return }
    view = { init, launch }
    listeners.forEach(fn => fn())
  },
})
const subscribe = (fn: () => void) => { listeners.add(fn); return () => { listeners.delete(fn) } }
const answer = (result: Parameters<typeof appInstallerEmbedResult>[0]) =>
  host.result(appInstallerEmbedResult(result) as unknown as SelectDialogResult)

function EmbedOnlyNotice() {
  const { t } = useI18n()
  return <p role="alert" className="p-6 text-sm">{t('sysdlg.select.embedOnly')}</p>
}

/**
 * The installer dialog alone, for a standalone App tab to frame over itself: no Desktop shell, this origin's own
 * session. The App gets back only whether something was installed, and what.
 */
export function AppInstallerEmbedApp() {
  const current = useSyncExternalStore(subscribe, () => view)
  useEffect(() => { document.documentElement.style.background = 'transparent'; document.body.style.background = 'transparent' }, [])
  if (!host.parentOrigin) return <I18nProvider><EmbedOnlyNotice /></I18nProvider>
  if (!current) return null
  return (
    <PrototypeThemeProvider mode={current.init.theme}>
      <I18nProvider locale={matchSupportedLocale(current.init.locale) ?? 'en'}>
        <div className="flex h-[100dvh] w-full items-center justify-center p-0 sm:p-4" data-testid="app-installer-embed">
          <div className="max-h-full w-full max-w-3xl overflow-y-auto bg-[var(--cp-surface-opaque,var(--cp-surface))] sm:rounded-[16px]">
            <AppInstaller
              launchParams={current.launch}
              shell={false}
              onBackground={() => answer({ action: 'background' })}
              onChangeSource={() => answer({ action: 'close' })}
              onClose={() => answer({ action: 'close' })}
              onViewApp={() => answer({ action: 'close' })}
              onInstalled={result => answer(result)}
            />
          </div>
        </div>
      </I18nProvider>
    </PrototypeThemeProvider>
  )
}
