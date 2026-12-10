/* eslint-disable react-refresh/only-export-components */
import { useI18n } from '../../i18n/provider'
import clsx from 'clsx'
import { X } from 'lucide-react'
import {
  createContext,
  useCallback,
  useContext,
  useEffect,
  useMemo,
  useRef,
  useState,
  type CSSProperties,
  type MutableRefObject,
  type ReactNode,
} from 'react'
import type { AppDefinition } from '../../models/ui'
import { useMobileBackHandler, useMobileHeader, useWindowScope } from './MobileNavContext'

export type WindowDialogSurface = 'desktop' | 'mobile'
export type WindowDialogPresentation = 'auto' | 'modal' | 'sheet' | 'fullscreen' | 'page'
export type WindowDialogSize = 'sm' | 'md' | 'lg' | 'fullscreen'

export interface WindowDialogInsets {
  top: number
  right: number
  bottom: number
  left: number
}

export interface WindowDialogControls<TResult = unknown> {
  close: (result?: TResult) => void
  dismiss: () => void
}

export interface WindowDialogOptions<TResult = unknown> {
  ariaLabel?: string
  title?: string
  description?: string
  presentation?: WindowDialogPresentation
  size?: WindowDialogSize
  dismissible?: boolean
  closeOnBackdrop?: boolean
  renderBody: (controls: WindowDialogControls<TResult>) => ReactNode
  renderActions?: (controls: WindowDialogControls<TResult>) => ReactNode
}

export interface WindowDialogApi {
  canPresent: (presentation: WindowDialogPresentation) => boolean
  /** This layer is in a phone window: a full-screen or `page` dialog is a page of the window (`WindowDialogPage`), and
   * every dialog takes the window's title row while it is open (`WindowDialogRow`). */
  fullscreenAsPage: boolean
  close: (dialogId: string, result?: unknown) => void
  dismiss: (dialogId: string) => void
  dismissTop: () => void
  isOpen: boolean
  open: <TResult = unknown>(
    options: WindowDialogOptions<TResult>,
  ) => Promise<TResult | undefined>
  permissions: WindowDialogPermissions
  stackDepth: number
  surface: WindowDialogSurface
}

export interface WindowDialogPermissions {
  fullscreen: boolean
}

interface ActiveWindowDialog<TResult = unknown> {
  id: string
  options: WindowDialogOptions<TResult>
  resolve: (result: TResult | undefined) => void
}

const WindowDialogContext = createContext<WindowDialogApi | null>(null)

export class WindowDialogPermissionError extends Error {
  code = 'permission_denied' as const
  presentation: WindowDialogPresentation

  constructor(presentation: WindowDialogPresentation) {
    super(`Permission denied for dialog presentation: ${presentation}`)
    this.name = 'WindowDialogPermissionError'
    this.presentation = presentation
  }
}

function resolvePresentation(
  surface: WindowDialogSurface,
  presentation: WindowDialogPresentation,
  size: WindowDialogSize = 'md',
  phoneWindow = false,
): Exclude<WindowDialogPresentation, 'auto'> {
  if (presentation === 'page') {
    return phoneWindow ? 'page' : surface === 'mobile' ? 'sheet' : 'modal'
  }
  if (presentation !== 'auto') {
    return presentation
  }

  return phoneWindow && (size === 'md' || size === 'lg') ? 'page' : 'modal'
}

const WindowDialogBackContext = createContext<MutableRefObject<(() => void) | null> | null>(null)

export function useWindowDialogBack(handler: () => void) {
  const slotRef = useContext(WindowDialogBackContext)
  const latest = useRef(handler)
  useEffect(() => { latest.current = handler })
  useEffect(() => {
    if (!slotRef) return
    const back = () => latest.current()
    slotRef.current = back
    return () => { if (slotRef.current === back) slotRef.current = null }
  }, [slotRef])
}

function hostInset(edge: 'top' | 'bottom', layerInset: number, extra = 0) {
  return `calc(max(0px, var(--buckyos-inset-${edge}, 0px) - ${layerInset}px) + ${extra}px)`
}

function isPresentationAllowed(
  permissions: WindowDialogPermissions,
  presentation: WindowDialogPresentation,
) {
  if (presentation !== 'fullscreen') {
    return true
  }

  return permissions.fullscreen
}

function dialogSizeClass(size: WindowDialogSize, presentation: WindowDialogPresentation) {
  if (presentation === 'fullscreen' || size === 'fullscreen') {
    return 'max-w-none'
  }

  if (presentation === 'sheet') {
    return 'max-w-none'
  }

  switch (size) {
    case 'sm':
      return 'max-w-md'
    case 'lg':
      return 'max-w-3xl'
    case 'md':
    default:
      return 'max-w-xl'
  }
}

function settleDialog(
  dialogs: ActiveWindowDialog[],
  dialogId: string,
  result?: unknown,
) {
  const target = dialogs.find((dialog) => dialog.id === dialogId)
  if (!target) {
    return dialogs
  }

  target.resolve(result)
  return dialogs.filter((dialog) => dialog.id !== dialogId)
}

function WindowDialogOverlay({
  asPage,
  dialog,
  insets,
  surface,
  onClose,
}: {
  asPage: boolean
  dialog: ActiveWindowDialog
  insets: WindowDialogInsets
  onClose: (result?: unknown) => void
  surface: WindowDialogSurface
}) {
  const size = dialog.options.size ?? 'md'
  const presentation = resolvePresentation(
    surface,
    dialog.options.presentation ?? 'auto',
    size,
    asPage,
  )
  const dismissible = dialog.options.dismissible ?? true
  const controls: WindowDialogControls = {
    close: (result) => onClose(result),
    dismiss: () => {
      if (dismissible) {
        onClose(undefined)
      }
    },
  }
  const isFullscreen = presentation === 'fullscreen' || size === 'fullscreen'
  const page = asPage && (isFullscreen || presentation === 'page')
  const bodyBack = useRef<(() => void) | null>(null)
  const latestDismiss = useRef(controls.dismiss)
  useEffect(() => { latestDismiss.current = controls.dismiss })
  const back = useCallback(() => (bodyBack.current ?? latestDismiss.current)(), [])

  return (
    <WindowDialogBackContext.Provider value={bodyBack}>
      {asPage ? <WindowDialogRow title={page ? dialog.options.title ?? dialog.options.ariaLabel ?? '' : null} onBack={back} /> : null}
      {page ? (
        <WindowDialogPage dialog={dialog} insets={insets} controls={controls} scrolls={!isFullscreen} />
      ) : (
        <WindowDialogCard dialog={dialog} insets={insets} controls={controls} presentation={presentation} size={size} surface={surface} dismissible={dismissible} />
      )}
    </WindowDialogBackContext.Provider>
  )
}

function WindowDialogCard({
  controls,
  dialog,
  dismissible,
  insets,
  presentation,
  size,
  surface,
}: {
  controls: WindowDialogControls
  dialog: ActiveWindowDialog
  dismissible: boolean
  insets: WindowDialogInsets
  presentation: WindowDialogPresentation
  size: WindowDialogSize
  surface: WindowDialogSurface
}) {
  const { t } = useI18n()
  const closeOnBackdrop = dialog.options.closeOnBackdrop ?? false
  const isSheet = presentation === 'sheet'
  const isFullscreen = presentation === 'fullscreen' || size === 'fullscreen'
  const clear: CSSProperties | undefined = surface === 'mobile'
    ? { paddingTop: hostInset('top', insets.top, 12), paddingBottom: hostInset('bottom', insets.bottom, 12) }
    : undefined

  return (
    <div
      className="absolute inset-0 z-[90]"
      data-testid="window-dialog-layer"
      style={{
        top: insets.top,
        right: insets.right,
        bottom: insets.bottom,
        left: insets.left,
      }}
    >
      <div
        aria-hidden="true"
        className="absolute inset-0 bg-[color:color-mix(in_srgb,var(--cp-shadow)_24%,transparent)]"
        data-testid="window-dialog-backdrop"
        onClick={() => {
          if (closeOnBackdrop && dismissible) {
            controls.dismiss()
          }
        }}
        onPointerDown={(event) => event.stopPropagation()}
      />
      <div
        className={clsx(
          'absolute inset-0 flex p-3 sm:p-4',
          isSheet ? 'items-end justify-stretch' : 'items-center justify-center',
        )}
        style={clear}
        onPointerDown={(event) => event.stopPropagation()}
      >
        <section
          aria-modal="true"
          aria-label={dialog.options.ariaLabel ?? dialog.options.title}
          role="dialog"
          data-testid="window-dialog"
          className={clsx(
            'relative flex max-h-full w-full flex-col overflow-hidden rounded-[16px] border border-[color:var(--cp-border)] bg-[color:var(--cp-surface-opaque)] shadow-[var(--cp-panel-shadow)]',
            isFullscreen && 'h-full',
            dialogSizeClass(size, presentation),
          )}
        >
          {dismissible ? (
            <button
              type="button"
              aria-label={t('shell.closeDialog')}
              className="absolute right-3 top-3 z-10 flex h-8 w-8 items-center justify-center rounded-full border border-[color:color-mix(in_srgb,var(--cp-border)_82%,transparent)] bg-[color:color-mix(in_srgb,var(--cp-surface)_92%,transparent)] text-[color:var(--cp-muted)] transition-colors duration-150 hover:text-[color:var(--cp-text)]"
              onClick={() => controls.dismiss()}
            >
              <X className="size-4 stroke-[2]" />
            </button>
          ) : null}

          {dialog.options.title || dialog.options.description ? (
            <header className="border-b border-[color:color-mix(in_srgb,var(--cp-border)_74%,transparent)] px-5 pb-4 pt-5 pr-14">
              {dialog.options.title ? (
                <h2 className="text-lg font-medium text-[color:var(--cp-text)]">
                  {dialog.options.title}
                </h2>
              ) : null}
              {dialog.options.description ? (
                <p className="mt-2 text-sm leading-6 text-[color:var(--cp-muted)]">
                  {dialog.options.description}
                </p>
              ) : null}
            </header>
          ) : null}

          <div className="desktop-scrollbar min-h-0 flex-1 overflow-y-auto px-5 py-5">
            {dialog.options.renderBody(controls)}
          </div>

          {dialog.options.renderActions ? (
            <footer className="flex flex-wrap items-center justify-end gap-3 border-t border-[color:color-mix(in_srgb,var(--cp-border)_74%,transparent)] px-5 py-4">
              {dialog.options.renderActions(controls)}
            </footer>
          ) : null}
        </section>
      </div>
    </div>
  )
}

/**
 * A full-screen or `page` dialog in a phone window is a page of the window. It covers the window on the window's
 * ground, under the status bar and the title row, and keeps its body between the row and the host's bottom bars: the
 * layer's insets where the shell's sheet hosts it, `--buckyos-inset-top` / `--buckyos-inset-bottom` where an App's own
 * layer sits under an immersive row and over the bars. The row names the page and its Back dismisses it
 * (`WindowDialogRow`), so it draws no header or close button of its own; a body may put its own title into the row
 * (`useMobileHeader` with `cover`). A `page` body scrolls in the page with the usual margins; a full-screen one fills it.
 */
function WindowDialogPage({
  controls,
  dialog,
  insets,
  scrolls,
}: {
  controls: WindowDialogControls
  dialog: ActiveWindowDialog
  insets: WindowDialogInsets
  scrolls: boolean
}) {
  return (
    <section
      aria-modal="true"
      aria-label={dialog.options.ariaLabel ?? dialog.options.title}
      role="dialog"
      data-testid="window-dialog"
      data-presentation="page"
      className="absolute inset-0 z-[90] flex flex-col"
      style={{
        background: 'var(--cp-bg)',
        paddingTop: `max(${insets.top}px, var(--buckyos-inset-top, 0px))`,
        paddingRight: insets.right,
        paddingBottom: `max(${insets.bottom}px, var(--buckyos-inset-bottom, 0px))`,
        paddingLeft: insets.left,
      }}
      onPointerDown={(event) => event.stopPropagation()}
    >
      {dialog.options.description ? (
        <p className="px-5 pt-2 text-sm leading-6 text-[color:var(--cp-muted)]">{dialog.options.description}</p>
      ) : null}
      {scrolls ? (
        <div className="desktop-scrollbar min-h-0 flex-1 overflow-y-auto overscroll-y-contain px-4 pb-6 pt-3" data-testid="window-dialog-page-body">
          {dialog.options.renderBody(controls)}
        </div>
      ) : (
        <div className="relative flex min-h-0 flex-1 flex-col">{dialog.options.renderBody(controls)}</div>
      )}
      {dialog.options.renderActions ? (
        <footer className="flex flex-wrap items-center justify-end gap-3 border-t border-[color:color-mix(in_srgb,var(--cp-border)_74%,transparent)] px-5 py-4">
          {dialog.options.renderActions(controls)}
        </footer>
      ) : null}
    </section>
  )
}

/**
 * While a dialog is open in a phone window it is the window's whole state, title row included: the row shows only the
 * page's title (a card or a sheet over the page) or the dialog's (a page), not the page's search, tabs, list button or
 * "more" menu entries, so nothing there opens another dialog over it; Back closes it, and with Back the host's
 * bottom tabs step aside. Before the body in the tree, so a title row registration of the body mounts later and wins.
 */
function WindowDialogRow({ title, onBack }: { title: string | null; onBack: () => void }) {
  useMobileHeader(title === null ? {} : { title }, undefined, { cover: true, keepTitle: title === null })
  useMobileBackHandler(onBack)
  return null
}

export function WindowDialogProvider({
  children,
  insets = { top: 0, right: 0, bottom: 0, left: 0 },
  permissions,
  surface,
}: {
  children: ReactNode
  insets?: WindowDialogInsets
  permissions: WindowDialogPermissions
  surface: WindowDialogSurface
}) {
  const [dialogs, setDialogs] = useState<ActiveWindowDialog[]>([])
  // Only a window has a title row to take; a page of its own (a portal) keeps the full-screen card.
  const windowScope = useWindowScope()
  const fullscreenAsPage = surface === 'mobile' && windowScope !== ''
  const dialogsRef = useRef<ActiveWindowDialog[]>([])
  const nextIdRef = useRef(1)

  useEffect(() => {
    dialogsRef.current = dialogs
  }, [dialogs])

  useEffect(() => {
    return () => {
      dialogsRef.current.forEach((dialog) => dialog.resolve(undefined))
      dialogsRef.current = []
    }
  }, [])

  // Callers pass `permissions` as a fresh object literal on every render;
  // normalise it to a stable identity keyed on its only field.
  const allowFullscreen = permissions.fullscreen
  const stablePermissions = useMemo<WindowDialogPermissions>(
    () => ({ fullscreen: allowFullscreen }),
    [allowFullscreen],
  )
  const stackDepth = dialogs.length

  // The api object is the context value: keep it stable unless something a
  // consumer can observe changed, otherwise every `useWindowDialog()` caller
  // re-renders whenever the hosting window re-renders (e.g. while dragging).
  const api = useMemo<WindowDialogApi>(
    () => ({
      canPresent: (presentation) =>
        isPresentationAllowed(
          stablePermissions,
          resolvePresentation(surface, presentation),
        ),
      close: (dialogId, result) => {
        setDialogs((prev) => settleDialog(prev, dialogId, result))
      },
      dismiss: (dialogId) => {
        setDialogs((prev) => settleDialog(prev, dialogId))
      },
      fullscreenAsPage,
      dismissTop: () => {
        const topDialog = dialogsRef.current[dialogsRef.current.length - 1]
        if (topDialog) {
          setDialogs((prev) => settleDialog(prev, topDialog.id))
        }
      },
      isOpen: stackDepth > 0,
      open: (options) =>
        new Promise((resolve, reject) => {
          const resolvedPresentation = resolvePresentation(
            surface,
            options.presentation ?? 'auto',
          )

          if (!isPresentationAllowed(stablePermissions, resolvedPresentation)) {
            reject(new WindowDialogPermissionError(resolvedPresentation))
            return
          }

          const dialog: ActiveWindowDialog = {
            id: `window-dialog-${nextIdRef.current++}`,
            options,
            resolve: (result) => resolve(result as never),
          }

          setDialogs((prev) => [...prev, dialog])
        }),
      permissions: stablePermissions,
      stackDepth,
      surface,
    }),
    [fullscreenAsPage, stablePermissions, stackDepth, surface],
  )

  const activeDialog = dialogs[dialogs.length - 1]

  return (
    <WindowDialogContext.Provider value={api}>
      <>
        {children}
        {activeDialog ? (
          <WindowDialogOverlay
            key={activeDialog.id}
            asPage={fullscreenAsPage}
            dialog={activeDialog}
            insets={insets}
            onClose={(result) => api.close(activeDialog.id, result)}
            surface={surface}
          />
        ) : null}
      </>
    </WindowDialogContext.Provider>
  )
}

/** The window's dialog layer, or null on a page that has none (a Workspace's own-origin page, an embed page). */
export function useOptionalWindowDialog() {
  return useContext(WindowDialogContext)
}

export function useWindowDialog() {
  const value = useContext(WindowDialogContext)

  if (!value) {
    throw new Error('useWindowDialog must be used within WindowDialogProvider')
  }

  return value
}

export function resolveWindowDialogPermissions(
  app: Pick<AppDefinition, 'tier'>,
): WindowDialogPermissions {
  // Mock policy: fullscreen dialogs are runtime-gated and reserved for system apps.
  return {
    fullscreen: app.tier === 'system',
  }
}
