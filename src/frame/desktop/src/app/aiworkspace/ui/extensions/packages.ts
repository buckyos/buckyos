/* Packages of the caller's library as the AI Workspace shows them: a .pikg goes through the system installer dialog
 * (PIKG §3.6, U8) — never installed by this app — and a template's category (N2) says what it is for. */

import { useOpenPikgInstaller, type AppInstallerDialogResult } from '../../../../sysdlg/app_installer/open'
import type { TemplateCategory } from '../../api/types'

/** The library package the system installer dialog installed (its `detail` for an `aiws` package), with its version. */
function installedPackage(result: AppInstallerDialogResult): { app_id: string; version: string } | null {
  return result.action === 'installed' ? { app_id: result.detail ?? result.app_id, version: result.version } : null
}

/** Open the system installer dialog for an `aiws` package: picked there (the Zone first) or a file in hand. Answers
 * what it installed, `null` when it was closed without installing. */
export function useInstallPikg() {
  const open = useOpenPikgInstaller()
  return async (launch: { pick: true } | { file: File }) => installedPackage(await open({ ...launch, expectKind: 'aiws' }))
}

/** A template's category (N2): what it is for. */
export function categoryLabel(category: TemplateCategory | null | undefined, t: (key: string) => string): string {
  return category === 'workspace' ? t('aiworkspace.ext.category.workspace') : category === 'canvas' ? t('aiworkspace.ext.category.canvas') : category === 'paper' ? t('aiworkspace.ext.category.paper') : t('aiworkspace.ext.category.none')
}
