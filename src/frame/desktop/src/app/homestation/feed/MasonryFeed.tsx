import { useVirtualizer } from '@tanstack/react-virtual'
import { useCallback, useEffect, useLayoutEffect, useRef, useState, type RefObject } from 'react'
import { useHomeStationStore } from '../store/context'
import { MasonryTile } from './MasonryTile'
import { tileHeight } from './tileLayout'

const COLUMN = 236
const DESKTOP_GAP = 16
const PHONE_GAP = 8

function contentWidth(scroll: HTMLElement | null) {
  const body = scroll?.firstElementChild as HTMLElement | null
  return body ? body.clientWidth : 0
}

/**
 * The picture reading mode as a masonry (F6): phone 2 columns, desktop columns of about 236 px (3–5).
 * Each tile goes to the shortest column by its size known in advance; only tiles near the view render.
 */
export function MasonryFeed({ objIds, scrollRef, isMobile, hasMore, isLoadingMore, loadMore }: {
  objIds: string[]
  scrollRef: RefObject<HTMLDivElement | null>
  isMobile: boolean
  hasMore: boolean
  isLoadingMore: boolean
  loadMore: () => void
}) {
  const store = useHomeStationStore()
  const containerRef = useRef<HTMLDivElement>(null)
  const pad = isMobile ? PHONE_GAP : DESKTOP_GAP
  const [width, setWidth] = useState(() => Math.max(0, contentWidth(scrollRef.current) - pad * 2))
  const [margin, setMargin] = useState(0)

  useLayoutEffect(() => {
    const container = containerRef.current
    const scroll = scrollRef.current
    if (!container || !scroll) return
    const measure = () => {
      setWidth(container.clientWidth)
      setMargin(Math.round(container.getBoundingClientRect().top - scroll.getBoundingClientRect().top + scroll.scrollTop))
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(container)
    if (scroll.firstElementChild) observer.observe(scroll.firstElementChild)
    return () => observer.disconnect()
  }, [scrollRef])

  const gap = isMobile ? PHONE_GAP : DESKTOP_GAP
  const lanes = isMobile ? 2 : Math.min(5, Math.max(3, Math.floor((width + gap) / (COLUMN + gap))))
  const column = Math.max(0, (width - gap * (lanes - 1)) / lanes)
  const estimateSize = useCallback((index: number) => tileHeight(store.peekCard(objIds[index]), column), [column, objIds, store])
  // eslint-disable-next-line react-hooks/incompatible-library -- TanStack Virtual returns unstable functions by design; nothing here is memoised on them.
  const virtualizer = useVirtualizer({
    count: objIds.length,
    getScrollElement: () => scrollRef.current,
    estimateSize,
    getItemKey: index => objIds[index],
    lanes,
    gap,
    overscan: lanes * 3,
    scrollMargin: margin,
  })
  const items = virtualizer.getVirtualItems()
  const lastIndex = items[items.length - 1]?.index ?? -1

  useEffect(() => {
    if (hasMore && !isLoadingMore && lastIndex >= objIds.length - lanes * 4) loadMore()
  }, [hasMore, isLoadingMore, lanes, lastIndex, loadMore, objIds.length])

  return (
    <div className="hs-masonry" style={{ padding: `${pad}px ${pad}px 0` }} data-testid="hs-masonry" data-lanes={lanes}>
      <div ref={containerRef} className="relative" style={{ height: virtualizer.getTotalSize() }}>
        {items.map(row => (
          <div
            key={row.key}
            ref={virtualizer.measureElement}
            data-index={row.index}
            className="absolute top-0"
            style={{ left: row.lane * (column + gap), width: column, transform: `translateY(${row.start - margin}px)` }}
          >
            <MasonryTile objId={objIds[row.index]} width={column} />
          </div>
        ))}
      </div>
    </div>
  )
}
