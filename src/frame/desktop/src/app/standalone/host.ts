/* ── Where a page that shows one app alone sends what the desktop's windows do ── */

import { buckyos } from 'buckyos'
import { appWindowId, isAppPath, readAppOpenRequest, resolveOpenApp, systemAppUrl, systemOpenAppUrl, type OpenAppWindow } from 'buckyos/open-app'
import { fetchAppList } from '../../api/app_mgr'
import { loadDesktopMock } from '../../desktopMock'
import { desktopUIStore, type OpenWindowRequest } from '../../models/DesktopUIDataModel'
import { translateNow } from '../../i18n/translate'
import { appTitleNow } from '../../presentation/appText'
import { currentZoneHost } from '../../presentation/zone'
import { presentationStore } from '../../presentation/store'
import { isMockRuntime } from '../../runtime'
import { createBackendAppDefinitionMapper, desktopCatalogIdForLogicalApp } from '../backend-apps'
import { pathOfLaunch } from '../launchPath'
import { canOpenSiteTab, requiresSiteTab, windowDeclarationOf } from '../windowDeclaration'
import { agentGuide } from '../agent-setup/guide'
import { AGENT_GUIDE_APP_ID } from '../agent-setup/model'
import type { DesktopAppItem } from '../types'
import { systemAppAddress } from './address'
import { standaloneFrame } from './frame'

export function appEntryAddress(app: DesktopAppItem) {
  return systemAppUrl(window.location.origin, { app: app.appInstanceId ?? app.id })
}

/** The address an installed web App has of its own. */
function webAppAddress(host: string | undefined, path = '/'): string | null {
  if (!host) return null
  const zone = isMockRuntime() ? 'localhost' : buckyos.getZoneHostName()
  const origin = `${window.location.protocol}//${host}.${zone}${window.location.port ? `:${window.location.port}` : ''}`
  return URL.canParse(path, origin) ? new URL(path, origin).href : null
}

async function installedApps(): Promise<DesktopAppItem[]> {
  if (isMockRuntime()) {
    const { fetchDesktopPayload } = await loadDesktopMock()
    return (await fetchDesktopPayload({ formFactor: 'desktop', scenario: 'normal' })).apps
  }
  return (await fetchAppList()).data?.apps.map(createBackendAppDefinitionMapper([])) ?? []
}

/** The installed App an id names (its AppId or AppInstanceId), as the desktop lists it. */
async function installedApp(appId: string): Promise<DesktopAppItem | undefined> {
  return (await installedApps()).find((app) => app.id === appId || app.logicalAppId === appId || app.appInstanceId === appId)
}

const siteAppAt = <T extends Pick<DesktopAppItem, 'webHosts'>>(apps: readonly T[], origin: string) =>
  apps.find((app) => app.webHosts?.some((host) => {
    const address = webAppAddress(host)
    return address !== null && new URL(address).origin === origin
  }))

/** The installed App whose own site `origin` is. */
export async function installedAppAt(origin: string): Promise<DesktopAppItem | undefined> {
  return siteAppAt(await installedApps(), origin)
}

/** The App and the page of an address on an installed App's own site (`https://<host>.<zone>/…`), as an
 * `OpenAppRequest`: opening it that way signs the user in there first. Null for any other address. */
export function siteAppOfAddress(apps: readonly DesktopAppItem[], address: string): { app: string; path: string } | null {
  if (!URL.canParse(address)) return null
  const url = new URL(address)
  const path = `${url.pathname}${url.search}${url.hash}`
  if (url.username || url.password || !isAppPath(path)) return null
  const app = siteAppAt(apps, url.origin)
  return app ? { app: app.id, path } : null
}

export const SITE_LAUNCH_PATH = '/app-launch'

/** The desktop's page that signs the user in to an installed App's own site and goes on to `path` there. A page that
 * goes to the site itself would arrive without the App's session and be asked to sign in again. */
function siteLaunchAddress(app: DesktopAppItem, path = '/'): string | null {
  const host = app.webHosts?.[0]
  return host ? SITE_LAUNCH_PATH + '?' + new URLSearchParams({ app: app.appInstanceId ?? app.id, host, path }) : null
}

/** Where the address of an app without a page of its own goes: an installed App's own site, signed in, else the
 * desktop, which opens the app in a window. */
export async function forwardedAppAddress(appId: string, path: string): Promise<string> {
  const app = await installedApp(appId).catch(() => undefined)
  const site = app && (standaloneFrame.inClient || canOpenSiteTab(app)) && siteLaunchAddress(app, path)
  return site || systemOpenAppUrl(window.location.origin, path === '/' ? { app: appId } : { app: appId, path })
}

/**
 * A system app's tab has the window's id as its name, so the same window is the same tab; a tab already open is only
 * brought to the front unless the request names a page.
 */
function openTab(address: string, name: string, navigate: boolean) {
  const tab = window.open('', name)
  if (!tab) {
    window.location.assign(address)
    return
  }
  if (navigate || tab.location.href === 'about:blank') tab.location.href = address
  tab.focus()
}

export async function openInClient(app: DesktopAppItem, request: OpenWindowRequest): Promise<boolean> {
  const path = request.path ?? pathOfLaunch(app, request.launch)
  const reply = await standaloneFrame.openApp({
    app: app.logicalAppId ?? app.id,
    ...(path ? { path } : {}),
    ...(request.windowPath !== undefined ? { window: request.windowPath } : {}),
    ...(request.mode ? { mode: request.mode } : {}),
  }).catch(() => null)
  if (reply?.ok) return true
  if (request.fallback) request.fallback()
  else desktopUIStore.setFailure(translateNow('webFrame.unableToOpen').replace('{{app}}', () => appTitleNow(app)))
  return false
}

export function openStandaloneWindow(app: DesktopAppItem, request: OpenWindowRequest): string | null {
  if (app.id === AGENT_GUIDE_APP_ID) {
    void agentGuide.open()
    return null
  }
  if (standaloneFrame.inClient) {
    void openInClient(app, request)
    return app.id
  }
  if (app.webHosts?.length) return openSiteTab(app, request)
  const path = request.path ?? pathOfLaunch(app, request.launch)
  const catalogId = desktopCatalogIdForLogicalApp(app.logicalAppId ?? app.id)
  const name = request.mode === 'new' ? '_blank' : appWindowId(currentZoneHost(), app.id, request.windowPath)
  const address = systemAppAddress(catalogId, path)
  if (name === '_blank') window.open(address, name)
  else openTab(address, name, path !== undefined)
  return app.id
}

export function siteLaunchTarget(params: URLSearchParams) {
  const request = readAppOpenRequest({ app: params.get('app'), path: params.get('path') ?? '/' })
  const host = params.get('host')
  if (!request || !host || !/^[a-z0-9_](?:[a-z0-9_-]{0,61}[a-z0-9_])?$/i.test(host)) return
  const url = webAppAddress(host, request.path)
  if (url) return { app: request.app, url, host }
}

let siteTabs: (OpenAppWindow & { tab: Window; scope: string })[] = []

function showSiteTab(app: DesktopAppItem, request: OpenWindowRequest, address: string, path?: string) {
  const scope = presentationStore.getScope()
  const zone = currentZoneHost()
  const appInstance = app.appInstanceId ?? app.id
  siteTabs = siteTabs.filter(entry => entry.scope === scope && !entry.tab.closed)
  const declaration = windowDeclarationOf(app.manifest)
  if (request.multi) declaration.instance = 'multi'
  const decision = resolveOpenApp({ zone, app: appInstance, path, window: request.windowPath, mode: request.mode }, appInstance, declaration, siteTabs)
  const existing = siteTabs.find(entry => entry.id === decision.windowId)
  if (existing) {
    try {
      if (decision.action === 'focus' && decision.navigate) {
        existing.tab.location.replace(new URL(address, window.location.origin).href)
        existing.path = decision.navigate
      }
      existing.lastActive = performance.now()
      existing.tab.focus()
      return true
    } catch {
      siteTabs = siteTabs.filter(entry => entry !== existing)
    }
  }
  let tab: Window | null = null
  try {
    tab = window.open('about:blank', '_blank')
    if (!tab || tab.closed) return false
    tab.opener = null
    tab.location.replace(address)
    const windowPath = decision.action === 'create' ? decision.windowPath : existing?.windowPath ?? ''
    siteTabs.push({ id: decision.windowId, zone, appInstance, windowPath, path: path ?? '/', tab, scope, lastActive: performance.now() })
    return true
  } catch {
    tab?.close()
    return false
  }
}

export function openSiteTab(app: DesktopAppItem, request: OpenWindowRequest): string | null {
  const path = request.path ?? pathOfLaunch(app, request.launch)
  const standalone = canOpenSiteTab(app)
  const address = standalone ? siteLaunchAddress(app, path) : systemOpenAppUrl(window.location.origin, {
    app: app.appInstanceId ?? app.id, path, window: request.windowPath, mode: request.mode,
  })
  if (!address) return null
  const active = navigator.userActivation?.isActive !== false
  const mobile = desktopUIStore.getSnapshot().formFactor === 'mobile'
  if (!active && mobile && !desktopUIStore.isStandalone()) {
    window.setTimeout(() => window.location.assign(address))
    return app.id
  }
  const openTab = () => showSiteTab(app, request, address, path)
  if (!active || !openTab()) {
    const message = translateNow(requiresSiteTab(app) ? 'webFrame.tabRequired' : 'webFrame.openSeparately').replace('{{app}}', () => appTitleNow(app))
    desktopUIStore.setFailure({ message, appAddress: appEntryAddress(app), openTab, blocked: active })
  }
  return app.id
}

export function closeStandalonePage() {
  if (standaloneFrame.inClient) {
    standaloneFrame.requestClose()
    return
  }
  window.close()
  // A tab the user opened does not close itself; its app is left for the desktop.
  window.setTimeout(() => { if (!window.closed) window.location.assign('/') }, 300)
}
