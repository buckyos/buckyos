/* ── The phone's footer tabs: a floating glass capsule (proposals/mobile-app-frame §3.4) ──
 *
 * The only bottom navigation an App draws on a phone. It steps aside while the content scrolls on (§3.5) and while
 * the soft keyboard is up, and keeps the room it needs at the end of the content (`--buckyos-inset-bottom` on the
 * content root), shown or not, so nothing jumps.
 */

import clsx from 'clsx'
import { useEffect, useLayoutEffect, useRef, useState, type ReactNode } from 'react'
import { useWindowScrollState } from '../desktop/windows/MobileNavContext'
import { badgeLabel } from '@buckyos/desktop-shared/activity/model'
import { footerMetrics } from '@buckyos/desktop-shared/appframe/metrics'
import { nextScrollHide, scrollHideStart, watchScroll } from '@buckyos/desktop-shared/appframe/scrollHide'

export interface FloatingTabItem {
  id: string
  label: string
  icon: ReactNode
  /** A count (grey, at most 99+), or an alert dot (`true`) or `!`. */
  badge?: number | boolean | '!'
  /** An action, not a tab: a round accent button without a label that never becomes the selected one. */
  action?: boolean
}

// `--sab`: the bottom safe area inside the viewport (`viewportGap` in desktop/safeArea.ts), else the whole of it.
const safeBottom = 'var(--sab, env(safe-area-inset-bottom, 0px))'
const bottom = `calc(max(${safeBottom}, ${footerMetrics.minBottom}px) + ${footerMetrics.lift}px)`
/** Room at the end of the content: the capsule, its distance from the edge, and a gap. */
export const floatingTabInset = `calc(${footerMetrics.height + footerMetrics.lift + footerMetrics.contentGap}px + max(${safeBottom}, ${footerMetrics.minBottom}px))`

/** The soft keyboard is up: the visual viewport is much shorter than the layout viewport. */
function useKeyboardOpen() {
  const [open, setOpen] = useState(false)
  useEffect(() => {
    const viewport = window.visualViewport
    if (!viewport) return
    const update = () => setOpen(window.innerHeight - viewport.height > 150)
    update()
    viewport.addEventListener('resize', update)
    return () => viewport.removeEventListener('resize', update)
  }, [])
  return open
}

function Badge({ badge }: { badge: NonNullable<FloatingTabItem['badge']> }) {
  if (badge === false || badge === 0) return null
  if (typeof badge === 'number') {
    return (
      <span className="absolute -right-2.5 -top-1.5 min-w-[18px] rounded-full bg-[color:color-mix(in_srgb,var(--cp-text)_55%,var(--cp-bg))] px-1 text-center text-[10px] font-semibold leading-[18px] text-white" data-testid="floating-tab-badge">
        {badgeLabel(badge)}
      </span>
    )
  }
  return (
    <span className={clsx('absolute flex items-center justify-center rounded-full bg-[color:var(--cp-danger)] text-[10px] font-bold leading-none text-white', badge === '!' ? '-right-2 -top-1 size-4' : '-right-1 -top-0.5 size-2.5')} data-testid="floating-tab-alert">
      {badge === '!' ? '!' : null}
    </span>
  )
}

export function FloatingTabBar({ items, activeId, onSelect, scrollEl, ariaLabel, testId = 'floating-tab-bar' }: {
  items: FloatingTabItem[]
  activeId: string
  onSelect: (id: string) => void
  /** The scroller it follows; without one it follows the window's main scroller (`useAppScrollContainer`). */
  scrollEl?: Element | Window | null
  ariaLabel?: string
  testId?: string
}) {
  const ref = useRef<HTMLElement | null>(null)
  const windowScroll = useWindowScrollState()
  const [ownHidden, setOwnHidden] = useState(false)
  const keyboard = useKeyboardOpen()

  // The tab shown changed: the bar is back.
  useEffect(() => {
    if (!scrollEl) return
    let state = scrollHideStart()
    return watchScroll(scrollEl, (sample) => {
      state = nextScrollHide(state, sample)
      setOwnHidden(state.hidden)
    })
  }, [scrollEl, activeId])

  // The content keeps room for the bar at its end.
  useLayoutEffect(() => {
    const root = ref.current?.parentElement?.closest<HTMLElement>('[data-window-content], main') ?? document.documentElement
    const before = root.style.getPropertyValue('--buckyos-inset-bottom')
    root.style.setProperty('--buckyos-inset-bottom', floatingTabInset)
    return () => {
      if (before) root.style.setProperty('--buckyos-inset-bottom', before)
      else root.style.removeProperty('--buckyos-inset-bottom')
    }
  }, [])

  const hidden = keyboard || (scrollEl ? ownHidden : windowScroll.hidden)

  return (
    <nav
      ref={ref}
      aria-label={ariaLabel}
      data-testid={testId}
      data-hidden={hidden ? '' : undefined}
      inert={hidden || undefined}
      className={clsx(
        'mobile-glass fixed left-1/2 z-40 flex items-stretch rounded-full px-1 transition-[transform,opacity] duration-200 ease-[var(--cp-ease-smooth)] motion-reduce:transition-opacity',
        hidden ? 'pointer-events-none opacity-0' : 'opacity-100',
      )}
      style={{
        bottom,
        height: footerMetrics.height,
        width: `min(${footerMetrics.maxWidth}px, calc(100% - ${footerMetrics.side * 2}px))`,
        boxShadow: '0 8px 24px color-mix(in srgb, var(--cp-shadow) 18%, transparent)',
        transform: `translateX(-50%) translateY(${hidden ? `calc(100% + ${bottom})` : '0'})`,
      }}
    >
      {items.map((item) => {
        const active = !item.action && item.id === activeId
        return (
          <button
            key={item.id}
            type="button"
            aria-current={active ? 'page' : undefined}
            aria-label={item.label}
            data-testid={`floating-tab-${item.id}`}
            onClick={() => onSelect(item.id)}
            className="relative flex min-w-0 flex-1 flex-col items-center justify-center"
          >
            {item.action ? (
              <span className="flex size-10 items-center justify-center rounded-full bg-[color:var(--cp-accent)] text-white shadow-[0_2px_8px_color-mix(in_srgb,var(--cp-accent)_40%,transparent)]">
                {item.icon}
              </span>
            ) : (
              <>
                {active ? <span aria-hidden="true" className="absolute inset-x-1 inset-y-1.5 rounded-full bg-[color:var(--cp-tab-active-bg)]" /> : null}
                <span className={clsx('relative flex size-6 items-center justify-center', active ? 'text-[color:var(--cp-accent)]' : 'text-[color:var(--cp-text)]')}>
                  {item.icon}
                  {item.badge !== undefined ? <Badge badge={item.badge} /> : null}
                </span>
                <span className={clsx('relative mt-0.5 max-w-full truncate px-1 text-[11px] font-medium leading-[14px]', active ? 'text-[color:var(--cp-accent)]' : 'text-[color:var(--cp-text)]')}>
                  {item.label}
                </span>
              </>
            )}
          </button>
        )
      })}
    </nav>
  )
}
