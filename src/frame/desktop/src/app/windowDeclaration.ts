/* ── An app's window declaration (AppDoc `window`, system-apps.json) ↔ the Shell's WindowManifest ── */

import type { AppWindowDeclaration } from 'buckyos/open-app'
import type { AppDefinition, FormFactor, WindowManifest } from '../models/ui'

export function canOpenSiteTab(app: AppDefinition) {
  return Boolean(app.webHosts?.length) && (app.manifest.browserOpenModes?.includes('tab') ?? true)
}

export function requiresSiteTab(app: AppDefinition) {
  return Boolean(app.webHosts?.length) && app.manifest.browserOpenModes?.includes('desktop') === false
}

export function browserSiteTarget(app: AppDefinition, formFactor: FormFactor) {
  if (!app.webHosts?.length) return undefined
  const { browserOpenModes, desktopBrowserOpen, mobileBrowserOpen } = app.manifest
  if (browserOpenModes?.length === 1) return browserOpenModes[0]
  return formFactor === 'mobile' ? mobileBrowserOpen ?? 'tab' : desktopBrowserOpen ?? 'desktop'
}

export function windowDeclarationOf(manifest: WindowManifest): AppWindowDeclaration {
  const { width, height, minWidth, minHeight } = manifest.desktopWindow ?? {}
  return {
    instance: manifest.instance ?? 'single',
    default_mode: manifest.defaultMode === 'windowed' ? 'windowed' : 'maximized',
    ...(width ? { width } : {}),
    ...(height ? { height } : {}),
    ...(minWidth ? { min_width: minWidth } : {}),
    ...(minHeight ? { min_height: minHeight } : {}),
    resizable: manifest.resizable ?? true,
    allow_minimize: manifest.allowMinimize,
    allow_maximize: manifest.allowMaximize,
    mobile_header: manifest.mobileStatusBarMode,
    ...(manifest.browserOpenModes ? { browser_open_modes: manifest.browserOpenModes } : {}),
    ...(manifest.desktopBrowserOpen ? { desktop_browser_open: manifest.desktopBrowserOpen } : {}),
    ...(manifest.mobileBrowserOpen ? { mobile_browser_open: manifest.mobileBrowserOpen } : {}),
  }
}

type DeclaredManifest = Pick<WindowManifest, 'defaultMode' | 'instance' | 'resizable' | 'allowMinimize' | 'allowMaximize' | 'mobileStatusBarMode' | 'browserOpenModes' | 'desktopBrowserOpen' | 'mobileBrowserOpen' | 'desktopWindow'>

export function windowManifestOf(declaration: AppWindowDeclaration): DeclaredManifest {
  const { width, height, min_width: minWidth, min_height: minHeight } = declaration
  return {
    defaultMode: declaration.default_mode,
    instance: declaration.instance,
    resizable: declaration.resizable,
    allowMinimize: declaration.allow_minimize,
    allowMaximize: declaration.allow_maximize,
    mobileStatusBarMode: declaration.mobile_header,
    ...(declaration.browser_open_modes ? { browserOpenModes: declaration.browser_open_modes } : {}),
    ...(declaration.desktop_browser_open ? { desktopBrowserOpen: declaration.desktop_browser_open } : {}),
    ...(declaration.mobile_browser_open ? { mobileBrowserOpen: declaration.mobile_browser_open } : {}),
    ...(width || height || minWidth || minHeight ? { desktopWindow: { ...(width ? { width } : {}), ...(height ? { height } : {}), ...(minWidth ? { minWidth } : {}), ...(minHeight ? { minHeight } : {}) } } : {}),
  }
}
