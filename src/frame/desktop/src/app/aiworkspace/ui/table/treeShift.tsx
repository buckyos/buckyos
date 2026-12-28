/* eslint-disable react-refresh/only-export-components -- the phone's tree shift: its hook, its swipe and its edge lines */
/* A tree on a phone (树形表格 TODO H4): the whole tree moves left by whole levels so that the deepest row on screen
 * keeps most of the width for its title; the rows above it lose their start. It moves again only when the deepest level
 * on screen changes. A line at the left edge stands for each level moved out. A tap on a row whose start is cut, or a
 * swipe to the right over it, brings the tree back until that row's start shows. */

import { useRef, useState, type CSSProperties, type TouchEvent as ReactTouchEvent } from 'react'
import { TREE_ARROW, TREE_INDENT } from './tree'

/** The part of the width the deepest row's title keeps. */
const TITLE_SHARE = 0.6

/** How many levels move out at the left so that a row `deepest` levels in keeps its share of `width`. */
export function shiftFor(deepest: number, width: number): number {
  if (width <= 0) return 0
  const room = Math.max(0, Math.floor((width * (1 - TITLE_SHARE) - TREE_ARROW) / TREE_INDENT))
  return Math.max(0, deepest - room)
}

export interface TreeShift {
  /** Levels moved out at the left. */
  shift: number
  /** Bring the tree back for a row at `depth`: true when its start was cut and the tree moved. */
  reveal: (depth: number) => boolean
  /** A swipe to the right over a row (`data-tree-depth`) does the same. */
  swipe: { onTouchStart: (event: ReactTouchEvent<HTMLElement>) => void; onTouchEnd: (event: ReactTouchEvent<HTMLElement>) => void }
  style: CSSProperties
}

/** `deepest`: the deepest level among the rows on screen; `width`: what a title has (the first column, a card). */
export function useTreeShift(enabled: boolean, deepest: number, width: number): TreeShift {
  const [back, setBack] = useState<{ deepest: number; shift: number } | null>(null)
  const auto = enabled ? shiftFor(deepest, width) : 0
  // what the person brought back holds until the deepest level on screen changes
  const shift = back && back.deepest === deepest ? Math.min(back.shift, auto) : auto
  const reveal = (depth: number) => {
    if (depth >= shift) return false
    setBack({ deepest, shift: depth })
    return true
  }
  const start = useRef<{ x: number; y: number; depth: number } | null>(null)
  const swipe = {
    onTouchStart: (event: ReactTouchEvent<HTMLElement>) => {
      const row = (event.target as Element).closest<HTMLElement>('[data-tree-depth]')
      const touch = event.touches[0]
      start.current = row && touch && shift > 0 && event.currentTarget.scrollLeft === 0 ? { x: touch.clientX, y: touch.clientY, depth: Number(row.dataset.treeDepth) } : null
    },
    onTouchEnd: (event: ReactTouchEvent<HTMLElement>) => {
      const from = start.current
      const touch = event.changedTouches[0]
      start.current = null
      if (from && touch && touch.clientX - from.x > 48 && Math.abs(touch.clientY - from.y) < 28) reveal(from.depth)
    },
  }
  return { shift, reveal, swipe, style: { '--aiws-tree-shift': shift, '--aiws-tree-indent': `${TREE_INDENT}px` } as CSSProperties }
}

/** The lines stand in the scrolling box (its first child, kept at its top left corner): down its whole height, or in a
 * grid from under the header row at the first column's start. */
function fitEdge(el: HTMLDivElement | null) {
  const host = el?.parentElement
  if (!el || !host) return
  const fit = () => {
    const box = host.getBoundingClientRect()
    const scale = box.width / host.offsetWidth || 1
    const head = host.querySelector<HTMLElement>('.aiws-grid-top')
    const first = head?.querySelector<HTMLElement>('[role="columnheader"]')
    const top = head ? Math.max(0, (head.getBoundingClientRect().bottom - box.top) / scale) : 0
    const left = first ? Math.max(0, (first.getBoundingClientRect().left - box.left) / scale) : 0
    el.style.setProperty('--aiws-tree-edge-top', `${top}px`)
    el.style.setProperty('--aiws-tree-edge-left', `${left}px`)
    el.style.setProperty('--aiws-tree-edge-height', `${Math.max(0, host.clientHeight - top)}px`)
  }
  fit()
  const observer = new ResizeObserver(fit)
  observer.observe(host)
  return () => observer.disconnect()
}

/** One thin line at the left edge for each level moved out. */
export function TreeEdge({ levels }: { levels: number }) {
  if (levels <= 0) return null
  return (
    <div ref={fitEdge} className="aiws-tree-edge" aria-hidden="true" data-testid="aiws-tree-edge" data-levels={levels}>
      {Array.from({ length: levels }, (_, i) => <i key={i} style={{ '--aiws-tree-edge-at': `${1 + i * 4}px` } as CSSProperties} />)}
    </div>
  )
}
