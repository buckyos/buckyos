/* ── The mobile shell's one title row: the home screen's, or the front window's (`MobileAppHeader`) ── */

import { useMemo } from 'react'
import { useI18n } from '../i18n/provider'
import { useAppText } from '../presentation/appText'
import type { AppDefinition } from '../models/ui'
import { headerKind, headerModel } from '@buckyos/desktop-shared/appframe/header'
import { headerMetrics } from '@buckyos/desktop-shared/appframe/metrics'
import { useFrontWindowTransferCommands } from '../transfer/names'
import { HeaderAvatar, HeaderCapsule, MobileAppHeader, type HeaderSystemItem } from './MobileAppHeader'
import type { CurrentUser } from './taskbarHooks'
import type { ConnectionState } from './shell'
import { MessageTray, NotificationTray } from './tray/TrayButtons'
import type { TraySnapshot } from './tray/trayModel'
import { useWindowChrome, useWindowChromeStore } from './windows/MobileNavContext'

/** The home screen's row: the avatar (system taskbar) and the message and notification trays; no title. */
export function MobileHomeHeader({
  connectionState,
  onNavigate,
  onOpenSidebar,
  safeTop,
  taskbarOpen,
  tray,
  user,
}: {
  connectionState: ConnectionState
  onNavigate: (path: string) => void
  onOpenSidebar: () => void
  safeTop: number
  taskbarOpen: boolean
  tray: TraySnapshot
  user: CurrentUser | null
}) {
  const { t } = useI18n()
  return (
    <header
      role="banner"
      aria-label={t('common.statusBar')}
      data-testid="mobile-home-header"
      className="pointer-events-none fixed inset-x-0 top-0 z-50"
      style={{ paddingTop: safeTop }}
    >
      <div className="relative flex items-center gap-2" style={{ height: headerMetrics.controlRow, paddingInline: headerMetrics.sidePadding }}>
        <HeaderAvatar kind="immersive" user={user} connectionState={connectionState} onClick={onOpenSidebar} taskbarOpen={taskbarOpen} showConnection />
        <HeaderCapsule kind="immersive" testId="mobile-home-trays" className="ml-auto !overflow-visible">
          <div className="flex items-center gap-1.5 px-2 text-xs text-[color:var(--cp-muted)]">
            <MessageTray onNavigate={onNavigate} snapshot={tray.messages} />
            <NotificationTray onNavigate={onNavigate} snapshot={tray} />
          </div>
        </HeaderCapsule>
      </div>
    </header>
  )
}

/** The front window's row, from what the App registered for that window. */
export function MobileWindowHeader({
  app,
  connectionState,
  mainWindow,
  onMinimize,
  onOpenTab,
  onOpenSidebar,
  safeTop,
  taskbarOpen,
  user,
  windowId,
}: {
  app: AppDefinition
  connectionState: ConnectionState
  /** Not one of the extra windows of a `multi` App: its root page shows the avatar. */
  mainWindow: boolean
  onMinimize: () => void
  onOpenTab?: () => void
  onOpenSidebar: () => void
  safeTop: number
  taskbarOpen: boolean
  user: CurrentUser | null
  windowId: string
}) {
  const { t } = useI18n()
  const appText = useAppText()
  const store = useWindowChromeStore()
  const chrome = useWindowChrome(windowId)
  const transfer = useFrontWindowTransferCommands()
  const systemItems = useMemo<HeaderSystemItem[]>(
    () => [
      ...(app.isStaticWeb && chrome.reopen ? [{ id: 'reopen', label: t('webFrame.reopen'), run: chrome.reopen }] : []),
      ...(onOpenTab ? [{ id: 'open-tab', label: t('filebrowser.menu.openNewTab'), run: onOpenTab }] : []),
      ...transfer.map((command) => ({ id: `transfer.${command.key}`, label: t(command.labelKey), run: command.run })),
    ],
    [transfer, t, onOpenTab, app.isStaticWeb, chrome.reopen],
  )
  const model = headerModel({ ...chrome.header, menu: chrome.menu }, {
    kind: headerKind(app.manifest.mobileStatusBarMode),
    fallbackTitle: appText(app).title,
    mainWindow,
    canGoBack: chrome.canGoBack,
    systemMenu: systemItems.map(({ id, label }) => ({ id, label })),
    minimize: true,
  })
  return (
    <MobileAppHeader
      connectionState={connectionState}
      model={model}
      onAvatar={onOpenSidebar}
      onBack={() => { if (!store?.goBack(windowId)) onMinimize() }}
      onEvent={(event) => store?.dispatch(windowId, event)}
      onMenu={(id) => store?.selectMenu(windowId, id)}
      onMinimize={onMinimize}
      safeTop={safeTop}
      scrolled={chrome.scroll.top > 0}
      secondRowHidden={chrome.scroll.hidden}
      systemItems={systemItems}
      taskbarOpen={taskbarOpen}
      user={user}
    />
  )
}
