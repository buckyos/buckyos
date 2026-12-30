import { writeDesktopItem } from '../../../api/desktop_items'
import { translateNow } from '../../../i18n/translate'
import { desktopUIStore } from '../../../models/DesktopUIDataModel'
import { fileNameStem, parseDesktopEntry, resolveShortcutApp, SHORTCUT_EXTENSION, shortcutText, uniqueFileName } from '../../../models/desktopFolder'
import { openDesktopFolder } from '../../../models/openDesktopFolder'
import { workspaceAppId } from '@buckyos/desktop-shared/workspaceApps'
import type { Transport } from '../api/transport'
import { onWorkspaceHost, WORKSPACE_ROUTE } from '../links'

type DesktopAccess = 'desktop' | ReadonlySet<string>

async function readFolder() {
  const folder = await openDesktopFolder()
  const entries = folder.items.map(parseDesktopEntry)
  return {
    apps: new Set(entries.flatMap((entry) => entry.kind === 'app' ? [entry.app] : [])),
    names: new Set(entries.map((entry) => entry.name)),
  }
}

export async function shortcutAccess(transport: Transport): Promise<DesktopAccess | null> {
  if (onWorkspaceHost() || await transport.isGuest()) return null
  if (!desktopUIStore.isStandalone()) return 'desktop'
  if (window.location.pathname.replace(/\/$/, '') !== WORKSPACE_ROUTE) return null
  return (await readFolder()).apps
}

export function workspaceShortcut(workspaceId: string, zoneHost?: string, access: DesktopAccess | null = 'desktop') {
  const appId = workspaceAppId(workspaceId, zoneHost)
  if (!appId || !access || onWorkspaceHost()) return null
  const standalone = access !== 'desktop'
  if (standalone !== desktopUIStore.isStandalone() || (!standalone && !desktopUIStore.canEditDesktop())) return null
  const added = () => standalone ? access.has(appId) : desktopUIStore.isAppOnDesktop(appId)
  const available = () => resolveShortcutApp(appId, desktopUIStore.getSnapshot().apps) === appId
  const add = async (title: string) => {
    if (!await desktopUIStore.ensureWorkspaceApp(appId) || standalone !== desktopUIStore.isStandalone()) return false
    if (!standalone) return desktopUIStore.canEditDesktop() && (added() || desktopUIStore.addAppToDesktop(appId, title) !== null)
    const { apps, names } = await readFolder()
    if (!available() || !desktopUIStore.isStandalone()) return false
    if (apps.has(appId)) return true
    const name = uniqueFileName(fileNameStem(title, appId), SHORTCUT_EXTENSION, names)
    try {
      await writeDesktopItem(name, shortcutText(appId), { create: true })
      return true
    } catch {
      return (await readFolder()).apps.has(appId)
    }
  }
  return {
    label: translateNow('shell.addToDesktop'),
    reason: () => added() ? translateNow('desktop.add.added') : null,
    run: (title: string, notify: (kind: 'info' | 'error', text: string) => void) => {
      void add(title).catch(() => false).then((ok) => {
        if (!ok) notify('error', translateNow('desktop.folder.saveFailed'))
        else if (standalone) notify('info', translateNow('desktop.add.added'))
      })
    },
  }
}
