/* Where App Service opens the system installer dialog for an installed App: following a task, an upgrade (the dialog
 * confirms it, new permissions included, M2), reconfiguring (M3) and going back to the kept version (I9). The one
 * place that knows the dialog's launch shapes. */

import { useMemo } from 'react'
import { isMockRuntime } from '../../../runtime'
import { useOpenPikgInstaller, type AppInstallerDialogResult } from '../../../sysdlg/app_installer/open'
import type { UpgradeLaunch } from './types'

export interface AppInstallerLauncher {
  openTask(taskId: string): Promise<AppInstallerDialogResult>
  openUpgrade(launch: UpgradeLaunch): Promise<AppInstallerDialogResult>
  /** The dialog in reconfigure mode: same AppDoc, new install parameters, plan first then confirm. */
  openReconfigure(appInstanceId: string): Promise<AppInstallerDialogResult>
  /** Whether the dialog can reconfigure an installed App (not in the prototype). */
  canReconfigure: boolean
  /** The dialog going back to the kept previous version: its own confirmation, sudo and task. */
  openRollback(appInstanceId: string): Promise<AppInstallerDialogResult>
  /** Whether the dialog does the rollback; in the prototype the page confirms and starts it itself. */
  handlesRollback: boolean
}

export function useAppInstallerLauncher(): AppInstallerLauncher {
  const open = useOpenPikgInstaller()
  return useMemo(() => {
    const real = !isMockRuntime()
    return {
      openTask: (taskId: string) => open({ taskId }),
      openUpgrade: (launch: UpgradeLaunch) => open(launch),
      openReconfigure: (appInstanceId: string) => open({ reconfigure: appInstanceId }),
      canReconfigure: real,
      openRollback: (appInstanceId: string) => open({ rollback: appInstanceId }),
      handlesRollback: real,
    }
  }, [open])
}
