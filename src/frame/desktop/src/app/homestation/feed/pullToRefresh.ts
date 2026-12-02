import { useEffect, useRef, useState, type RefObject } from 'react'

/** How far the finger travels for each pixel the indicator moves, and where letting go refreshes. */
const RESISTANCE = 0.5
export const PULL_TRIGGER = 64
const MAX_PULL = 96

export interface PullState {
  /** How far the indicator is pulled down, 0 when idle. */
  pull: number
  refreshing: boolean
}

/**
 * Phone: pulling the feed down from its top checks for new items at once (the store's `refresh`). Touch only; the
 * listeners are passive, so scrolling is never held up.
 */
export function usePullToRefresh(ref: RefObject<HTMLElement | null>, refresh: (() => Promise<void>) | null): PullState {
  const [state, setState] = useState<PullState>({ pull: 0, refreshing: false })
  const refreshing = useRef(false)
  useEffect(() => {
    const element = ref.current
    if (!element || !refresh) return
    let start: number | null = null
    let pull = 0
    const show = (next: number) => {
      if (next === pull) return
      pull = next
      setState(current => ({ ...current, pull: next }))
    }
    const down = (event: TouchEvent) => {
      start = !refreshing.current && event.touches.length === 1 && element.scrollTop <= 0 ? event.touches[0].clientY : null
    }
    const move = (event: TouchEvent) => {
      if (start === null) return
      const travel = event.touches[0].clientY - start
      // Moving up first, or the list scrolled: this touch scrolls, it does not pull.
      if (travel <= 0 || element.scrollTop > 0) {
        start = null
        show(0)
        return
      }
      show(Math.min(MAX_PULL, Math.round(travel * RESISTANCE)))
    }
    const up = () => {
      const pulled = pull
      start = null
      show(0)
      if (pulled < PULL_TRIGGER || refreshing.current) return
      refreshing.current = true
      setState({ pull: 0, refreshing: true })
      void refresh().catch(() => undefined).finally(() => {
        refreshing.current = false
        setState({ pull: 0, refreshing: false })
      })
    }
    element.addEventListener('touchstart', down, { passive: true })
    element.addEventListener('touchmove', move, { passive: true })
    element.addEventListener('touchend', up, { passive: true })
    element.addEventListener('touchcancel', up, { passive: true })
    return () => {
      element.removeEventListener('touchstart', down)
      element.removeEventListener('touchmove', move)
      element.removeEventListener('touchend', up)
      element.removeEventListener('touchcancel', up)
    }
  }, [ref, refresh])
  return state
}
