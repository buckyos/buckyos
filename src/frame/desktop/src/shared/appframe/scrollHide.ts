/* ── Bars that step aside while the content scrolls on (the footer tabs, an immersive header's second row) ──
 *
 * TODO.md §3.5: scrolling on (`scrollTop` grows) by more than 24px past the first 56px hides them; scrolling back by
 * more than 12px, reaching the top or the end, or a reset (another tab, an App opened or closed) shows them again.
 * A pure state machine; each host feeds it from its own scroll events (`watchScroll`, or `frame.scroll`).
 */

export interface ScrollSample {
  /** `scrollTop` of the main scroller. */
  top: number
  /** Within a few pixels of the end, or nothing to scroll. */
  end: boolean
}

export interface ScrollHideState {
  hidden: boolean
  top: number
  /** Distance run in the current direction: positive on, negative back. */
  run: number
}

export const scrollHideThresholds = { hide: 24, show: 12, minTop: 56, edge: 8 } as const

export function scrollHideStart(top = 0): ScrollHideState {
  return { hidden: false, top, run: 0 }
}

export function nextScrollHide(state: ScrollHideState, sample: ScrollSample): ScrollHideState {
  const top = Math.max(0, sample.top)
  const delta = top - state.top
  if (top < scrollHideThresholds.edge || sample.end) return { hidden: false, top, run: 0 }
  if (delta === 0) return state
  const run = delta > 0 ? (state.run > 0 ? state.run + delta : delta) : (state.run < 0 ? state.run + delta : delta)
  let hidden = state.hidden
  if (!hidden && run > scrollHideThresholds.hide && top > scrollHideThresholds.minTop) hidden = true
  else if (hidden && -run > scrollHideThresholds.show) hidden = false
  return { hidden, top, run: hidden === state.hidden ? run : 0 }
}

/** Where a scroller (an element, or the document for the window) is. */
export function scrollSampleOf(target: Element | Window): ScrollSample {
  const el = 'scrollTop' in target ? target : (document.scrollingElement ?? document.documentElement)
  const top = Math.max(0, el.scrollTop)
  return { top, end: el.scrollHeight - el.clientHeight - top <= scrollHideThresholds.edge }
}

/** Calls `onSample` at most once a frame while `target` scrolls (and once at the start); returns the stop. */
export function watchScroll(target: Element | Window, onSample: (sample: ScrollSample) => void): () => void {
  let frame = 0
  const run = () => {
    frame = 0
    onSample(scrollSampleOf(target))
  }
  const schedule = () => { if (!frame) frame = requestAnimationFrame(run) }
  target.addEventListener('scroll', schedule, { passive: true })
  run()
  return () => {
    target.removeEventListener('scroll', schedule)
    if (frame) cancelAnimationFrame(frame)
  }
}

/**
 * For a page that registered no scroller: follows whichever vertical scroller inside `root` (or `root` itself) the
 * user scrolls. Scroll events do not bubble, so this listens in the capture phase; a horizontal strip is ignored.
 */
export function watchScrollWithin(root: Element, onSample: (sample: ScrollSample) => void): () => void {
  let frame = 0
  let target: Element = root
  const tops = new WeakMap<Element, number>()
  const run = () => {
    frame = 0
    onSample(scrollSampleOf(target))
  }
  const onScroll = (event: Event) => {
    const el = event.target instanceof Element ? event.target : null
    if (!el || el.scrollHeight <= el.clientHeight + 1) return
    const last = tops.get(el)
    tops.set(el, el.scrollTop)
    if (last === el.scrollTop) return
    target = el
    if (!frame) frame = requestAnimationFrame(run)
  }
  root.addEventListener('scroll', onScroll, { capture: true, passive: true })
  return () => {
    root.removeEventListener('scroll', onScroll, { capture: true })
    if (frame) cancelAnimationFrame(frame)
  }
}
