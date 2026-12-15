import clsx from 'clsx'
import { useEffect, useLayoutEffect, useRef, type CSSProperties } from 'react'
import type {
  LayoutState,
  SystemPreferencesInput,
  ThemeMode,
  WindowAppearancePreferences,
  WindowLaunch,
} from '../../models/ui'
import { AppContentRenderer } from '../../app/registry'
import { WindowAppPath } from './WindowAppPath'
import type { DesktopAppItem } from '../../app/types'
import {
  WindowDialogProvider,
  resolveWindowDialogPermissions,
} from './dialogs'
import { ShellTransferLayer } from '../../transfer/ShellTransferLayer'
import { hasSecondRow } from '../../shared/appframe/header'
import { headerHeight, headerInsetTop } from '../../shared/appframe/metrics'
import { watchScroll, watchScrollWithin } from '../../shared/appframe/scrollHide'
import { mobileHeaderKind } from '../shell'
import { useBottomGround } from './bottomGround'
import { MobileWindowScope, useWindowChrome, useWindowChromeStore } from './MobileNavContext'

/**
 * The phone's full-screen App. An immersive App's content starts at the top of the screen, under the floating title
 * row; a standard one starts below the row. The content root carries `--buckyos-inset-top` / `--buckyos-inset-bottom`:
 * how much of it the host's bars cover.
 */
export function MobileWindowSheet(props: {
  activityLog: string[]
  app?: DesktopAppItem
  windowId?: string
  hidden?: boolean
  launch?: WindowLaunch
  deadZone: LayoutState['deadZone']
  layoutState: LayoutState
  locale: string
  onSaveSettings: (values: SystemPreferencesInput) => void
  runtimeContainer: string
  safeAreaBottom?: number
  /** The safe area and dead zone above the title row. */
  safeTop: number
  themeMode: ThemeMode
  windowAppearance: WindowAppearancePreferences
}) {
  if (!props.app) return null
  return (
    <MobileWindowScope windowId={props.windowId}>
      <Sheet {...props} app={props.app} />
    </MobileWindowScope>
  )
}

function Sheet({
  activityLog,
  app,
  deadZone,
  layoutState,
  locale,
  onSaveSettings,
  runtimeContainer,
  safeAreaBottom = 0,
  safeTop,
  themeMode,
  windowAppearance,
  windowId,
  hidden,
  launch,
}: Parameters<typeof MobileWindowSheet>[0] & { app: DesktopAppItem }) {
  const chrome = useWindowChrome(windowId)
  const store = useWindowChromeStore()
  const windowRef = useRef<HTMLDivElement | null>(null)
  const contentRef = useRef<HTMLDivElement | null>(null)
  const kind = mobileHeaderKind(app)
  const second = hasSecondRow(chrome.header)
  const barHeight = headerHeight(kind, second, safeTop)
  const insetTop = headerInsetTop(kind, second, safeTop)
  const bottom = safeAreaBottom + deadZone.bottom
  const hasFullBleedContent = app.manifest.contentPadding === 'none'
  // The strip kept clear of the home indicator (and the dead zone) takes the colour of the App's bottom edge.
  const ground = useBottomGround(windowRef, bottom, hidden)

  // The title row's fade and an immersive second row follow the App's main scroller (or any it scrolls).
  const scroller = chrome.scroller
  useEffect(() => {
    const root = contentRef.current
    if (!windowId || !store || !root) return
    store.scrolled(windowId)
    const report = (sample: Parameters<typeof store.scrolled>[1]) => store.scrolled(windowId, sample)
    return scroller ? watchScroll(scroller, report) : watchScrollWithin(root, report)
  }, [scroller, store, windowId])

  useLayoutEffect(() => {
    if (windowId) store?.setInsets(windowId, { top: insetTop, bottom: 0 })
  }, [insetTop, store, windowId])

  const insets = { '--buckyos-inset-top': `${insetTop}px`, '--buckyos-inset-bottom': '0px' } as CSSProperties

  return (
    <div ref={windowRef} hidden={hidden} inert={hidden} data-window-id={windowId} data-header-kind={kind} className="fixed inset-0 z-40 overflow-hidden bg-[color:color-mix(in_srgb,var(--cp-bg)_94%,var(--cp-surface))]">
      {ground && bottom ? (
        <div aria-hidden="true" data-testid="mobile-window-bottom-ground" className="pointer-events-none absolute inset-x-0 bottom-0" style={{ height: bottom, background: ground }} />
      ) : null}
      <WindowDialogProvider
        insets={{
          top: barHeight,
          right: 0,
          bottom,
          left: 0,
        }}
        permissions={resolveWindowDialogPermissions(app)}
        surface="mobile"
      >
        <div
          className="flex h-full min-h-0 flex-col"
          style={{
            paddingTop: kind === 'standard' ? barHeight : 0,
            paddingBottom: bottom,
          }}
        >
          <div
            ref={contentRef}
            data-window-content=""
            className={clsx(
              'desktop-scrollbar min-h-0 flex-1 overscroll-y-contain',
              hasFullBleedContent ? 'overflow-hidden p-0' : 'overflow-y-auto p-4',
            )}
            style={hasFullBleedContent ? insets : { ...insets, paddingTop: 'calc(var(--buckyos-inset-top) + 14px)' }}
          >
            <WindowAppPath windowId={windowId} launchId={launch?.requestId}>
              <AppContentRenderer
                activityLog={activityLog}
                app={app}
                windowId={windowId}
                launch={launch}
                layoutState={layoutState}
                locale={locale}
                onSaveSettings={onSaveSettings}
                runtimeContainer={runtimeContainer}
                themeMode={themeMode}
                windowAppearance={windowAppearance}
              />
            </WindowAppPath>
          </div>
        </div>
      </WindowDialogProvider>
      {!hidden && <ShellTransferLayer />}
    </div>
  )
}
