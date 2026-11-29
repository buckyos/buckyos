import { useEffect, useId, useRef, type ReactNode } from 'react'
import { Modal as MuiModal, useMediaQuery } from '@mui/material'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'

/** Keep the dialog inside the app's window so the desktop and the mobile Back button remain reachable. */
export function Modal({ title, onClose, children, testId, busy = false, small = false, footer }: {
  title: string
  onClose: () => void
  children: ReactNode
  testId?: string
  busy?: boolean
  small?: boolean
  footer?: ReactNode
}) {
  const anchor = useRef<HTMLSpanElement>(null)
  const dialog = useRef<HTMLElement>(null)
  const hasFooter = footer != null
  const titleId = useId()
  const mobile = useMediaQuery('(max-width: 767px)')
  const dismiss = () => { if (!busy) onClose() }
  useMobileBackHandler(mobile ? dismiss : null)

  // MUI first moves focus into the portal so it can restore the opener on dismissal.
  useEffect(() => {
    if (!hasFooter) return
    const frame = requestAnimationFrame(() => {
      const input = dialog.current?.querySelector<HTMLInputElement>('input[data-dialog-autofocus]:enabled')
      if (input && document.activeElement === dialog.current) {
        input.focus({ preventScroll: true })
        input.select()
      }
    })
    return () => cancelAnimationFrame(frame)
  }, [hasFooter])

  return <>
    <span hidden ref={anchor} />
    <MuiModal
      open
      onClose={dismiss}
      container={() => anchor.current?.closest<HTMLElement>('[role="tabpanel"], main') ?? document.body}
      data-testid={testId}
      className="flex items-end justify-center md:items-center"
      style={{ zIndex: 50 }}
      slotProps={{ backdrop: { style: { backgroundColor: 'rgba(0,0,0,0.4)' } } }}
    >
      <section
        role="dialog"
        aria-modal="true"
        aria-labelledby={titleId}
        tabIndex={-1}
        ref={dialog}
        className={`relative w-full rounded-t-xl shadow-lg outline-none md:mx-4 md:rounded-xl ${small ? 'md:max-w-sm' : 'md:max-w-lg'} ${hasFooter
          ? 'flex flex-col overflow-hidden'
          : 'overflow-y-auto overscroll-contain p-5 md:p-6'}`}
        style={{
          maxHeight: hasFooter ? 'min(calc(100% - 2.5rem), calc(100dvh - 4rem))' : 'min(100%, calc(100dvh - 1rem))',
          paddingBottom: hasFooter ? undefined : 'calc(1.25rem + env(safe-area-inset-bottom))',
          background: 'var(--cp-surface)',
          color: 'var(--cp-text)',
        }}
      >
        <h3 id={titleId} className={hasFooter ? 'shrink-0 px-5 pb-2 pt-5 text-lg font-semibold md:px-6 md:pt-6' : 'mb-3 text-base font-semibold'}>{title}</h3>
        {hasFooter ? <>
          <div className="min-h-0 overflow-y-auto overscroll-contain px-5 pb-5 md:px-6">{children}</div>
          <footer
            className="flex shrink-0 flex-wrap items-center justify-end gap-2 border-t px-5 pt-3 md:px-6"
            style={{ borderColor: 'var(--cp-border)', paddingBottom: 'calc(0.75rem + env(safe-area-inset-bottom))' }}
          >
            {footer}
          </footer>
        </> : children}
      </section>
    </MuiModal>
  </>
}
