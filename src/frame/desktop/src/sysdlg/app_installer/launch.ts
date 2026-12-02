import type { PikgLandingKind, PikgSourceRef } from './wire'

/** The MIME type of a `.pikg` (TODO §3.2); whether a file is a package is still decided by its content. */
export const PIKG_MIME = 'application/vnd.buckyos.pikg+zip'

export function isPikgFile(name: string | undefined, mime?: string | null): boolean {
  return (!!name && /\.pikg$/i.test(name)) || (mime ?? '').toLowerCase().split(';')[0].trim() === PIKG_MIME
}

/** Shared by every way of opening a package: the dialog warns when it is of another kind, and preselects the Agent. */
interface PackageLaunchOptions {
  source?: PikgSourceRef
  expectKind?: PikgLandingKind
  agentId?: string
}

/**
 * What the installer dialog is opened with. Desktop code opens it through `useOpenPikgInstaller`; Web Apps through
 * `sysdlg.open('sysdlg/app_installer', { zone_path?, expect_kind?, agent_id? })` (`AppFrameClient.openAppInstaller`).
 */
export type PikgInstallerLaunch =
  /** A file of the Zone, by its DFS path (`/home/alice/x.pikg`); the server reads it. */
  | ({ zonePath: string } & PackageLaunchOptions)
  /** A file of this device. */
  | ({ file: File } & PackageLaunchOptions)
  /** An object of the named store, e.g. a message attachment (`context`: the path it is read with). */
  | ({ object: { objId: string; name: string; size?: number; context?: string } } & PackageLaunchOptions)
  /** Start with the system picker (Zone first, this device as the picker's local source). */
  | ({ pick: true } & Omit<PackageLaunchOptions, 'source'>)
  /** Follow an existing installation task (also an upgrade waiting for approval of new permissions). */
  | { taskId: string }
  /** An application identifier (`/sysdlg/app_installer?identifier=…`). */
  | { identifier: string; ref?: string }
  /** M3: change the options an installed App was installed with. */
  | { reconfigure: string }
  /** I9: back to the version kept from before the last upgrade. */
  | { rollback: string }

export type PikgInstalledResult = {
  action: 'installed'
  kind: PikgLandingKind
  app_id: string
  version: string
  /** App: its AppInstanceId; Agent template: its template id; skills: the Agent; aiws: the library package id. */
  detail?: string
}

/** What the installer dialog resolves with. No password, token, staging handle or file content is ever in it. */
export type AppInstallerDialogResult =
  | { action: 'background' }
  | { action: 'change-source' }
  | { action: 'close' }
  | { action: 'view-app'; serviceId: string }
  | PikgInstalledResult
