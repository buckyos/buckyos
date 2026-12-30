import clsx from 'clsx'
import { Check, ExternalLink, Link2, RotateCw, X } from 'lucide-react'
import {
  useCallback,
  useEffect,
  useLayoutEffect,
  useRef,
  type CSSProperties,
  type PointerEvent as ReactPointerEvent,
  type ReactNode,
  type Ref,
} from 'react'
import { AppIcon } from '../../components/DesktopVisuals'
import { useCopyText } from '../../components/useCopyText'
import { standaloneFrame } from '../../app/standalone/frame'
import { appEntryAddress, openSiteTab } from '../../app/standalone/host'
import { canOpenSiteTab } from '../../app/windowDeclaration'
import { useI18n } from '../../i18n/provider'
import { useAppText } from '../../presentation/appText'
import type { ThemeMode, WindowAppearancePreferences } from '../../models/ui'
import {
  WindowDialogProvider,
  resolveWindowDialogPermissions,
} from './dialogs'
import type { DesktopWindowDataModel, ResizeDirection } from './types'
import { hasSecondRow } from '@buckyos/desktop-shared/appframe/header'
import { headerHeight, headerInsetTop } from '@buckyos/desktop-shared/appframe/metrics'
import { watchScroll, watchScrollWithin } from '@buckyos/desktop-shared/appframe/scrollHide'
import { mobileHeaderKind } from '../shell'
import { useBottomGround } from './bottomGround'
import { useWindowChrome, useWindowChromeStore } from './MobileNavContext'

export interface MobileWindowPresentation {
  hidden: boolean
  safeTop: number
  bottom: number
}

function WindowMinimizeIcon() {
  return (
    <svg
      viewBox="0 0 10 10"
      aria-hidden="true"
      className="h-2.5 w-2.5"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.15"
      strokeLinecap="square"
    >
      <path d="M1.5 5.5h7" />
    </svg>
  )
}

function WindowMaximizeIcon() {
  return (
    <svg
      viewBox="0 0 10 10"
      aria-hidden="true"
      className="h-2.5 w-2.5"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.05"
      strokeLinecap="square"
      strokeLinejoin="miter"
    >
      <rect x="1.5" y="1.5" width="7" height="7" />
    </svg>
  )
}

function WindowRestoreIcon() {
  return (
    <svg
      viewBox="0 0 10 10"
      aria-hidden="true"
      className="h-2.5 w-2.5"
      fill="none"
      stroke="currentColor"
      strokeWidth="1.05"
      strokeLinecap="square"
      strokeLinejoin="miter"
    >
      <path d="M3 1.5h5.5V7" />
      <path d="M1.5 3h5.5v5.5H1.5z" />
    </svg>
  )
}

function WindowChromeButton({
  ariaLabel,
  title,
  children,
  className,
  onClick,
}: {
  ariaLabel: string
  title?: string
  children: ReactNode
  className?: string
  onClick: () => void
}) {
  return (
    <button
      type="button"
      aria-label={ariaLabel}
      title={title}
      className={clsx(
        'flex h-6 w-6 items-center justify-center rounded-[6px] border-0 bg-transparent text-[color:var(--cp-muted)] transition-colors duration-150 hover:bg-[color:color-mix(in_srgb,var(--cp-text)_8%,transparent)] hover:text-[color:var(--cp-text)] focus-visible:outline-none focus-visible:ring-1 focus-visible:ring-[color:var(--cp-accent)]',
        className,
      )}
      onPointerDown={(event) => event.stopPropagation()}
      onClick={(event) => {
        event.stopPropagation()
        onClick()
      }}
    >
      {children}
    </button>
  )
}

function shouldIgnoreWindowFocus(target: EventTarget | null) {
  if (!(target instanceof HTMLElement)) {
    return false
  }

  return Boolean(
    target.closest(
      'button, input, select, textarea, a, [role="button"], [role="tab"], [role="switch"], [role="checkbox"], [role="radio"], [role="slider"], [contenteditable="true"], .MuiButtonBase-root, .MuiInputBase-root',
    ),
  )
}

function clampOpacityPercent(value: number) {
  return Math.min(Math.max(value, 0), 100)
}

function mixWithTransparency(color: string, opacityPercent: number) {
  return `color-mix(in srgb, ${color} ${clampOpacityPercent(opacityPercent)}%, transparent)`
}

/**
 * With `mobile`, the phone's full-screen App. An immersive App's content starts at the top of the screen, under the
 * floating title row; a standard one starts below the row. The content root carries `--buckyos-inset-top` /
 * `--buckyos-inset-bottom`: how much of it the host's bars cover.
 */
export function DesktopWindowContainer({
  children,
  isFront,
  mobile,
  ref,
  onClose,
  onDragPointerDown,
  onFocus,
  onMaximize,
  onMinimize,
  onResizePointerDown,
  style,
  themeMode,
  uiModel,
  windowAppearance,
}: {
  children: ReactNode
  isFront: boolean
  mobile?: MobileWindowPresentation
  onClose: () => void
  onDragPointerDown: (event: ReactPointerEvent<HTMLDivElement>) => void
  onFocus: () => void
  onMaximize: () => void
  onMinimize: () => void
  onResizePointerDown: (
    direction: ResizeDirection,
  ) => (event: ReactPointerEvent<HTMLDivElement>) => void
  /** The window element; the layer writes drag/resize geometry to it directly. */
  ref?: Ref<HTMLDivElement>
  style: CSSProperties
  themeMode: ThemeMode
  uiModel: DesktopWindowDataModel
  windowAppearance: WindowAppearancePreferences
}) {
  const { t } = useI18n()
  const appText = useAppText()
  const { app } = uiModel
  const windowId = uiModel.id
  const chrome = useWindowChrome(windowId)
  const chromeStore = useWindowChromeStore()
  const { reopen } = chrome
  const siteActions = !mobile && !standaloneFrame.inClient && canOpenSiteTab(app)
  const { state: copyState, copy } = useCopyText()
  const copyLabel = t(copyState === 'copied' ? 'common.copied' : copyState === 'failed' ? 'delivery.failure.copyText' : 'webFrame.copyAddress')
  const windowRef = useRef<HTMLDivElement | null>(null)
  const contentRef = useRef<HTMLDivElement | null>(null)
  const setWindowNode = useCallback(
    (node: HTMLDivElement | null) => {
      windowRef.current = node
      if (typeof ref === 'function') ref(node)
      else if (ref) ref.current = node
    },
    [ref],
  )
  const isMobile = Boolean(mobile)
  const isHidden = mobile ? mobile.hidden : uiModel.state === 'minimized'
  const isMaximized = uiModel.state === 'maximized'
  const hasFullBleedContent = app.manifest.contentPadding === 'none'
  const kind = mobileHeaderKind(app)
  const second = hasSecondRow(chrome.header)
  const barHeight = mobile ? headerHeight(kind, second, mobile.safeTop) : 0
  const insetTop = mobile ? headerInsetTop(kind, second, mobile.safeTop) : 0
  const bottom = mobile?.bottom ?? 0
  const ground = useBottomGround(windowRef, bottom, !mobile || mobile.hidden)

  const scroller = chrome.scroller
  useEffect(() => {
    const root = contentRef.current
    if (!isMobile || !chromeStore || !root) return
    chromeStore.scrolled(windowId)
    const report = (sample: Parameters<typeof chromeStore.scrolled>[1]) => chromeStore.scrolled(windowId, sample)
    return scroller ? watchScroll(scroller, report) : watchScrollWithin(root, report)
  }, [isMobile, scroller, chromeStore, windowId])

  const toldInsets = useRef(false)
  useLayoutEffect(() => {
    if (!isMobile && !toldInsets.current) return
    toldInsets.current = isMobile
    chromeStore?.setInsets(windowId, { top: insetTop, bottom: 0 })
    chromeStore?.setTitleRow(windowId, isMobile)
  }, [isMobile, insetTop, chromeStore, windowId])

  const titleBarOpacity = clampOpacityPercent(windowAppearance.titleBarOpacity)
  const backgroundOpacity = clampOpacityPercent(windowAppearance.backgroundOpacity)
  const titleBarStyle = {
    background: mixWithTransparency(
      isFront ? 'var(--cp-surface-2-opaque)' : 'var(--cp-surface-opaque)',
      titleBarOpacity,
    ),
  }
  const windowStyle = (mobile
    ? { display: isHidden ? 'none' : undefined }
    : {
        ...style,
        display: isHidden ? 'none' : undefined,
        background: mixWithTransparency('var(--cp-surface-opaque)', backgroundOpacity),
      }) satisfies CSSProperties
  const titleTextColor = isFront ? 'var(--cp-text)' : 'var(--cp-muted)'
  const insets = { '--buckyos-inset-top': `${insetTop}px`, '--buckyos-inset-bottom': '0px' } as CSSProperties

  return (
    <div
      ref={setWindowNode}
      data-testid={`window-${app.id}`}
      // The window's runtime id, for Shell code and tests that look a window up in the DOM.
      data-window-id={windowId}
      data-header-kind={mobile ? kind : undefined}
      hidden={mobile?.hidden || undefined}
      inert={mobile?.hidden || undefined}
      // Positioned by `transform` (see desktopWindowTransform) so a move is
      // compositor-only; `left/top` stay at 0.
      className={clsx(
        'pointer-events-auto flex flex-col overflow-hidden',
        mobile
          ? 'fixed inset-0 bg-[color:color-mix(in_srgb,var(--cp-bg)_94%,var(--cp-surface))]'
          : [
              'shell-window absolute left-0 top-0 transition-[box-shadow,opacity] duration-200 ease-[var(--cp-ease-smooth)]',
              // A maximized window fills the workspace edge to edge.
              isMaximized ? 'rounded-none border-0' : 'rounded-[12px] border border-[color:var(--cp-border)]',
              isFront ? 'opacity-100' : 'opacity-[0.97]',
            ],
      )}
      style={windowStyle}
      onMouseDown={(event) => {
        if (mobile || shouldIgnoreWindowFocus(event.target)) {
          return
        }

        onFocus()
      }}
    >
      {mobile && ground && bottom ? (
        <div aria-hidden="true" data-testid="mobile-window-bottom-ground" className="pointer-events-none absolute inset-x-0 bottom-0" style={{ height: bottom, background: ground }} />
      ) : null}
      <WindowDialogProvider
        insets={mobile ? { top: barHeight, right: 0, bottom, left: 0 } : undefined}
        permissions={resolveWindowDialogPermissions(app)}
        surface={mobile ? 'mobile' : 'desktop'}
      >
        {mobile ? null : (
        <div
          data-testid={`window-drag-${app.id}`}
          className="relative flex h-8 shrink-0 cursor-move select-none items-center justify-end border-b border-[color:var(--cp-border)] pr-1"
          style={titleBarStyle}
          onPointerDown={onDragPointerDown}
          onDoubleClick={(event) => {
            if (
              !app.manifest.allowMaximize ||
              shouldIgnoreWindowFocus(event.target)
            ) {
              return
            }

            event.preventDefault()
            onMaximize()
          }}
        >
          <div
            className={clsx(
              'absolute inset-y-0 flex min-w-0 items-center gap-2',
              siteActions ? 'right-40' : reopen ? 'right-28' : 'right-20',
              isMaximized ? [siteActions ? 'left-40' : reopen ? 'left-28' : 'left-20', 'justify-center'] : 'left-3 justify-start',
            )}
          >
            <span
              className="flex size-4 shrink-0 items-center justify-center"
              style={{ color: titleTextColor }}
            >
              <AppIcon
                iconKey={app.iconKey}
                iconUrl={app.iconUrl}
                monochrome
                className={clsx(
                  'size-[12px] text-inherit',
                  themeMode === 'light' ? 'stroke-[1.9]' : 'stroke-[1.6]',
                )}
              />
            </span>
            <p
              className="truncate text-xs font-medium"
              style={{ color: titleTextColor }}
            >
              {uiModel.title ?? appText(app).title}
            </p>
          </div>
          <div
            className="relative flex items-center gap-px"
            onPointerDown={(event) => event.stopPropagation()}
          >
            {siteActions && <>
              <WindowChromeButton
                ariaLabel={copyLabel}
                title={copyLabel}
                onClick={() => void copy(appEntryAddress(app))}
              >
                {copyState === 'copied' ? <Check size={14} /> : <Link2 size={14} className={copyState === 'failed' ? 'text-[color:var(--cp-danger)]' : undefined} />}
              </WindowChromeButton>
              <WindowChromeButton
                ariaLabel={t('filebrowser.menu.openNewTab')}
                title={t('webFrame.openHint')}
                onClick={() => openSiteTab(app, { path: uiModel.path, launch: uiModel.launch, windowPath: uiModel.windowPath })}
              >
                <ExternalLink size={13} />
              </WindowChromeButton>
            </>}
            {reopen && (
              <WindowChromeButton
                ariaLabel={t('webFrame.reopen')}
                title={t('webFrame.reopen')}
                onClick={reopen}
              >
                <RotateCw className="size-[13px]" />
              </WindowChromeButton>
            )}
            {app.manifest.allowMinimize ? (
              <WindowChromeButton
                ariaLabel={t('common.minimize')}
                className={isFront ? 'text-[color:var(--cp-text)]' : undefined}
                onClick={onMinimize}
              >
                <WindowMinimizeIcon />
              </WindowChromeButton>
            ) : null}
            {app.manifest.allowMaximize ? (
              <WindowChromeButton
                ariaLabel={
                  isMaximized
                    ? t('common.restoreWindow')
                    : t('common.maximize')
                }
                className={isFront ? 'text-[color:var(--cp-text)]' : undefined}
                onClick={onMaximize}
              >
                {isMaximized ? <WindowRestoreIcon /> : <WindowMaximizeIcon />}
              </WindowChromeButton>
            ) : null}
            <WindowChromeButton
              ariaLabel={t('common.close')}
              className={isFront ? 'text-[color:var(--cp-text)]' : undefined}
              onClick={onClose}
            >
              <X className="size-[12px] stroke-[2]" />
            </WindowChromeButton>
          </div>
        </div>
        )}

        <div
          className="flex min-h-0 flex-1 flex-col"
          style={mobile ? { paddingTop: kind === 'standard' ? barHeight : 0, paddingBottom: bottom } : undefined}
        >
          <div
            ref={contentRef}
            data-window-content=""
            className={clsx(
              'desktop-scrollbar min-h-0 flex-1',
              mobile && 'overscroll-y-contain',
              hasFullBleedContent ? 'overflow-hidden p-0' : ['overflow-y-auto', mobile ? 'p-4' : 'p-5'],
            )}
            style={
              mobile
                ? hasFullBleedContent ? insets : { ...insets, paddingTop: 'calc(var(--buckyos-inset-top) + 14px)' }
                : undefined
            }
          >
            {children}
          </div>
        </div>

        {!mobile && !isMaximized && app.manifest.resizable !== false ? (
          <>
            <div
              data-testid={`window-resize-left-${app.id}`}
              className="absolute inset-y-0 left-0 z-20 w-1.5 cursor-ew-resize"
              onPointerDown={onResizePointerDown('left')}
            />
            <div
              data-testid={`window-resize-right-${app.id}`}
              className="absolute inset-y-0 right-0 z-20 w-1.5 cursor-ew-resize"
              onPointerDown={onResizePointerDown('right')}
            />
            <div
              data-testid={`window-resize-bottom-${app.id}`}
              className="absolute bottom-0 left-0 right-0 z-20 h-1.5 cursor-ns-resize"
              onPointerDown={onResizePointerDown('bottom')}
            />
            <div
              data-testid={`window-resize-bottom-left-${app.id}`}
              className="absolute bottom-0 left-0 z-30 h-3.5 w-3.5 cursor-nesw-resize"
              onPointerDown={onResizePointerDown('bottom-left')}
            />
            <div
              data-testid={`window-resize-bottom-right-${app.id}`}
              className="absolute bottom-0 right-0 z-30 h-3.5 w-3.5 cursor-nwse-resize"
              onPointerDown={onResizePointerDown('bottom-right')}
            />
          </>
        ) : null}
      </WindowDialogProvider>
    </div>
  )
}
