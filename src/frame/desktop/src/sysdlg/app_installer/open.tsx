/* eslint-disable react-refresh/only-export-components */
import { useCallback, type ComponentType } from 'react'
import { useOptionalWindowDialog, type WindowDialogApi } from '../../desktop/windows/dialogs'
import { useI18n } from '../../i18n/provider'
import { desktopUIStore } from '../../models/DesktopUIDataModel'
import { openAppRequest } from '../../app/openApp'
import type { AppInstallerDialogParams, AppInstallerProps } from '../AppInstaller'
import type { AppInstallerDialogResult, PikgInstallerLaunch } from './launch'

export type { AppInstallerDialogResult, PikgInstalledResult, PikgInstallerLaunch } from './launch'
export { isPikgFile, PIKG_MIME } from './launch'

type Translate = ReturnType<typeof useI18n>['t']

function showInstaller(
  windowDialog: WindowDialogApi,
  t: Translate,
  params: AppInstallerDialogParams,
  Installer: ComponentType<AppInstallerProps>,
): Promise<AppInstallerDialogResult | undefined> {
  const page = windowDialog.surface === 'mobile' && windowDialog.canPresent('fullscreen')
  return windowDialog.open<AppInstallerDialogResult>({
    ariaLabel: t('appService.install.systemInstaller', 'System App Installer'),
    title: page ? t('appInstaller.title', 'Install a package') : undefined,
    presentation: page ? 'fullscreen' : 'modal',
    size: 'lg',
    dismissible: page,
    closeOnBackdrop: false,
    renderBody: ({ close }) => (
      <Installer
        launchParams={params}
        presentation={page ? 'page' : 'card'}
        onBackground={() => close({ action: 'background' })}
        onChangeSource={() => close({ action: 'change-source' })}
        onClose={() => close({ action: 'close' })}
        onViewApp={(serviceId) => close({ action: 'view-app', serviceId })}
        onInstalled={(result) => close(result)}
      />
    ),
  })
}

const PACKAGE_KEYS = ['zonePath', 'file', 'object', 'pick'] as const
const isPackageLaunch = (params: AppInstallerDialogParams): params is Extract<PikgInstallerLaunch, { expectKind?: unknown }> =>
  PACKAGE_KEYS.some(key => key in params)

/**
 * Shows the installer dialog in a window's dialog layer. On a phone it is a page of the window (its title row's Back
 * closes it, a step of the dialog first goes back a step); elsewhere a modal that only its own buttons close.
 *
 * The system picker of a `{ pick: true }` launch, and of "choose another package", is a dialog of the same window
 * layer shown before the installer, not one inside it: a dialog inside the installer only gets the installer's own
 * box, which is a line high before a package is chosen.
 */
export async function openAppInstallerDialog(
  windowDialog: WindowDialogApi,
  t: Translate,
  params: AppInstallerDialogParams,
  Installer: ComponentType<AppInstallerProps>,
): Promise<AppInstallerDialogResult | undefined> {
  let launch = params
  for (;;) {
    if ('pick' in launch) {
      const { pickPackage } = await import('./pick')
      const picked = await pickPackage(windowDialog, t('appInstaller.pick.title', 'Choose an application package'))
      if (!picked) return { action: 'close' }
      const options = { ...(launch.expectKind ? { expectKind: launch.expectKind } : {}), ...(launch.agentId ? { agentId: launch.agentId } : {}) }
      launch = picked.kind === 'file' ? { file: picked.file, source: { kind: 'upload' }, ...options }
        : picked.kind === 'zone' ? { zonePath: picked.path, source: { kind: 'zone_file' }, ...options }
        : { object: { objId: picked.objId, name: picked.name, ...(picked.size !== undefined ? { size: picked.size } : {}) }, source: { kind: 'zone_file' }, ...options }
    }
    const result = await showInstaller(windowDialog, t, launch, Installer)
    // A package launch picks again; other callers (App Service's own source page) decide themselves.
    if (result?.action !== 'change-source' || !isPackageLaunch(params)) return result
    launch = { pick: true, ...(params.expectKind ? { expectKind: params.expectKind } : {}), ...('agentId' in params && params.agentId ? { agentId: params.agentId } : {}) }
  }
}

/** "Open app" outside App Service: the App's own window, once the Desktop knows the new App. */
async function openInstalledApp(appInstanceId: string): Promise<void> {
  await desktopUIStore.refreshApps().catch(() => {})
  if (!openAppRequest({ app: appInstanceId }).ok) desktopUIStore.openAppWindow('app-service', { launch: { requestId: crypto.randomUUID(), payload: { page: 'detail', serviceId: appInstanceId } } })
}

/**
 * Opens the system installer dialog for a package wherever it was found: a Zone file, a file of this device, a message
 * attachment, the system picker, an existing task, an installed App to reconfigure or roll back (TODO §3.6). The only
 * way the Desktop installs a `.pikg`; resolves with what happened, `{ action: 'installed', … }` when something was.
 *
 * Needs the dialog layer of a Desktop window (every App window has one). Without it only what a link can carry
 * opens, on the installer's own page.
 */
export function useOpenPikgInstaller(): (launch: PikgInstallerLaunch) => Promise<AppInstallerDialogResult> {
  const windowDialog = useOptionalWindowDialog()
  const { t } = useI18n()
  return useCallback(async (launch: PikgInstallerLaunch) => {
    if (!windowDialog) {
      const query = new URLSearchParams()
      if ('taskId' in launch) query.set('task_id', launch.taskId)
      else if ('identifier' in launch) {
        query.set('identifier', launch.identifier)
        if (launch.ref) query.set('ref', launch.ref)
      } else throw new Error('The installer dialog needs a Desktop window')
      window.open(`/sysdlg/app_installer?${query}`, '_blank', 'noopener')
      return { action: 'background' }
    }
    const { AppInstaller } = await import('../AppInstaller')
    const result = await openAppInstallerDialog(windowDialog, t, launch, AppInstaller) ?? { action: 'close' }
    if (result.action === 'view-app') void openInstalledApp(result.serviceId)
    return result
  }, [windowDialog, t])
}
