import { useId, useRef, type ReactNode } from 'react'
import { Modal as MuiModal, useMediaQuery } from '@mui/material'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'

/** Keep the dialog inside the app's window so the desktop and the mobile Back button remain reachable. */
export function Modal({ title, onClose, children, testId, busy = false, small = false }: {
  title: string
  onClose: () => void
  children: ReactNode
  testId?: string
  busy?: boolean
  small?: boolean
}) {
  const anchor = useRef<HTMLSpanElement>(null)
  const titleId = useId()
  const mobile = useMediaQuery('(max-width: 767px)')
  const dismiss = () => { if (!busy) onClose() }
  useMobileBackHandler(mobile ? dismiss : null)

  return <>
    <span hidden ref={anchor} />
    <MuiModal open onClose={dismiss} container={() => anchor.current?.closest<HTMLElement>('[role="tabpanel"], main') ?? document.body}
      data-testid={testId} className="flex items-end justify-center md:items-center"
      style={{ zIndex: 50 }} slotProps={{ backdrop: { style: { backgroundColor: 'rgba(0,0,0,0.4)' } } }}>
      <section role="dialog" aria-modal="true" aria-labelledby={titleId} tabIndex={-1}
        className={`relative w-full overflow-y-auto overscroll-contain rounded-t-xl p-5 shadow-lg outline-none md:mx-4 md:rounded-xl md:p-6 ${small ? 'md:max-w-sm' : 'md:max-w-lg'}`}
        style={{ maxHeight: 'min(100%, calc(100dvh - 1rem))', background: 'var(--cp-surface)', color: 'var(--cp-text)', paddingBottom: 'calc(1.25rem + env(safe-area-inset-bottom))' }}>
        <h3 id={titleId} className="mb-3 text-base font-semibold">{title}</h3>
        {children}
      </section>
    </MuiModal>
  </>
}
