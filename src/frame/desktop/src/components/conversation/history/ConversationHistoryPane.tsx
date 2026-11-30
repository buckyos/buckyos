import { useI18n } from '../../../i18n/provider'
import {
  forwardRef,
  memo,
  startTransition,
  useCallback,
  useEffect,
  useImperativeHandle,
  useLayoutEffect,
  useMemo,
  useRef,
  useState,
} from 'react'
import { useVirtualizer } from '@tanstack/react-virtual'
import type { DID } from 'buckyos'
import { getMessageStableId } from '../model/msgobj'
import { preloadWindowImageDimensions } from '../media/source'
import {
  buildConversationProjection,
  extendConversationProjection,
  materializeConversationWindow,
} from './data-source'
import { findMessage } from './locate'
import { continuesMessageRun } from './messageRun'
import { messageRelations } from './relations'
import { ConversationListRow } from './renderers'
import type {
  ConversationListItem,
  ConversationMaterializedWindow,
  ConversationMessageReader,
  ConversationStatusDescriptor,
} from './types'

type PaneProjection = Awaited<ReturnType<typeof buildConversationProjection>> & { readerRevision: number }
type PaneWindow = ConversationMaterializedWindow & { projection: PaneProjection }

function getReaderRevision(reader: ConversationMessageReader): number {
  const value = (reader as { revision?: unknown }).revision
  return typeof value === 'number' ? value : 0
}

const DEFAULT_VISIBLE_ITEM_COUNT = 12
const READING_BLOCKS = '[data-no-details] > *, p, li, pre, [data-testid="message-media-caption"]'

interface ReadingAnchor {
  key: string
  offset: number
  block?: { element: Element; index: number; offset: number }
}

function visibleMessageAnchors(container: HTMLElement, topInset: number): ReadingAnchor[] {
  const viewport = container.getBoundingClientRect()
  const visibleTop = viewport.top + topInset
  const anchors: ReadingAnchor[] = []
  for (const row of container.querySelectorAll<HTMLElement>('[data-message-key]')) {
    const rect = row.getBoundingClientRect()
    if (rect.bottom <= visibleTop) continue
    if (rect.top >= viewport.bottom) break
    const anchor: ReadingAnchor = { key: row.dataset.messageKey!, offset: rect.top - viewport.top }
    // In a long message, keep the attachment or paragraph being read in place as earlier attachments expand.
    if (rect.top < visibleTop) {
      for (const [index, block] of row.querySelectorAll(READING_BLOCKS).entries()) {
        const bounds = block.getBoundingClientRect()
        if (bounds.top <= visibleTop && bounds.bottom > visibleTop) {
          anchor.block = { element: block, index, offset: bounds.top - viewport.top }
          break
        }
      }
    }
    anchors.push(anchor)
  }
  return anchors
}

interface HistoryViewport {
  // null follows the latest message. Otherwise the first surviving visible message is the reading position.
  anchors: ReadingAnchor[] | null
  offset: number
}

function setScrollOffset(container: HTMLElement, viewport: HistoryViewport, target: number) {
  if (Math.abs(container.scrollTop - target) >= 0.5) container.scrollTop = target
  viewport.offset = container.scrollTop
}

interface ViewportProfile {
  isMobileViewport: boolean
  visibleItemCount: number
}

export interface ConversationHistoryPaneHandle {
  scrollToBottom: () => void
  /** Brings the row of a message (by the ObjId of its anchor) into view once it is in the loaded history. */
  scrollToMessage: (messageId: string) => void
}

const ConversationHistoryPaneInner = forwardRef<ConversationHistoryPaneHandle, {
  reader: ConversationMessageReader
  selfDid: DID
  isGroup: boolean
  peerMarkdown?: boolean
  showActions?: boolean
  emptyLabel?: string
  statusItems?: readonly ConversationStatusDescriptor[]
  hasOlder?: boolean
  onLoadOlder?: () => Promise<boolean>
  onVisibleMessages?: (recordIds: string[]) => void
  /** Space kept free above the first row (a floating session panel). */
  topInset?: number
  /** Space kept free below the last row (a composer floating over the end of the history). */
  bottomInset?: number
}>(function ConversationHistoryPane({
  reader,
  selfDid,
  isGroup,
  peerMarkdown = false,
  statusItems,
  showActions = true,
  emptyLabel,
  hasOlder = false,
  onLoadOlder,
  onVisibleMessages,
  topInset = 0,
  bottomInset = 0,
}, ref) {
  const { t } = useI18n()
  const loadingOlderRef = useRef(false)
  const visibleReportRef = useRef<string>('')
  const scrollRef = useRef<HTMLDivElement>(null)
  const rowsRef = useRef<HTMLDivElement>(null)
  const [viewportProfile, setViewportProfile] = useState<ViewportProfile>({
    isMobileViewport: false,
    visibleItemCount: DEFAULT_VISIBLE_ITEM_COUNT,
  })
  const [projection, setProjection] = useState<PaneProjection | null>(null)
  const [windowState, setWindowState] = useState<PaneWindow | null>(null)
  const projectionRef = useRef<PaneProjection | null>(null)
  const viewportRef = useRef<HistoryViewport>({ anchors: null, offset: 0 })
  const restoreViewportRef = useRef<() => void>(() => {})
  const [readingKey, setReadingKey] = useState<string | null | undefined>(null)
  const showScrollToBottom = readingKey !== null
  const [focusRequest, setFocusRequest] = useState<{ messageId: string } | null>(null)
  const [highlightKey, setHighlightKey] = useState<string | null>(null)
  const hasProjection = projection !== null
  const { isMobileViewport, visibleItemCount } = viewportProfile
  // Rows of a window materialized for an earlier projection are carried over
  // by their stable key until the current window is ready, so a rebuild never
  // swaps rendered messages (and their loaded media) for placeholders.
  const itemsByIndex = useMemo(() => {
    const map = new Map<number, ConversationListItem>()
    if (!windowState || !projection) return map

    if (windowState.projection === projection) {
      windowState.items.forEach((item) => {
        map.set(item.index, item)
      })
      return map
    }

    const byKey = new Map(windowState.items.map(item => [item.key, item]))
    projection.entries.forEach((entry, index) => {
      const item = byKey.get(entry.key)
      if (!item || item.kind !== entry.kind) return
      map.set(index, item.kind === 'message' && entry.kind === 'message' ? { ...item, index, messageIndex: entry.messageIndex } : { ...item, index })
    })
    return map
  }, [windowState, projection])

  useEffect(() => {
    const element = scrollRef.current
    if (!element) {
      return
    }

    const resizeObserver = new ResizeObserver((entries) => {
      const entry = entries[0]
      if (entry) {
        setViewportProfile((previous) => {
          const next = getViewportProfile(entry.contentRect.width, entry.contentRect.height)

          return previous.isMobileViewport === next.isMobileViewport
            && previous.visibleItemCount === next.visibleItemCount
            ? previous
            : next
        })
      }
    })

    resizeObserver.observe(element)
    setViewportProfile(getViewportProfile(element.clientWidth, element.clientHeight))

    return () => {
      resizeObserver.disconnect()
    }
  }, [hasProjection])

  const followBottom = useCallback(() => {
    viewportRef.current.anchors = null
    setReadingKey(null)
    const element = scrollRef.current
    if (element) setScrollOffset(element, viewportRef.current, element.scrollHeight - element.clientHeight)
  }, [])

  useEffect(() => {
    projectionRef.current = projection
  }, [projection])

  useEffect(() => {
    let cancelled = false
    const currentProjection = projectionRef.current
    const statusItemsSignature = getStatusItemsSignature(statusItems)
    const readerRevision = getReaderRevision(reader)
    const revisionChanged = Boolean(currentProjection && currentProjection.readerKey === reader.readerKey && currentProjection.readerRevision !== readerRevision)
    const isAppendOnlyUpdate = Boolean(
      currentProjection
      && !revisionChanged
      && currentProjection.showActions === showActions
      && currentProjection.readerKey === reader.readerKey
      && currentProjection.statusItemsSignature === statusItemsSignature
      && reader.totalCount > currentProjection.messageCount
    )

    if (currentProjection
      && !revisionChanged
      && currentProjection.showActions === showActions
      && currentProjection.readerKey === reader.readerKey
      && currentProjection.statusItemsSignature === statusItemsSignature
      && reader.totalCount === currentProjection.messageCount) {
      return () => {
        cancelled = true
      }
    }

    if (isAppendOnlyUpdate && currentProjection) {
      const appendStartIndex = currentProjection.messageCount
      const appendedCount = reader.totalCount - currentProjection.messageCount

      void reader.readRange(appendStartIndex, appendedCount).then((messages) => {
        if (cancelled || messages.length !== appendedCount) {
          return
        }

        startTransition(() => {
          setProjection((activeProjection) => {
            if (!activeProjection) {
              return activeProjection
            }

            if (activeProjection.readerKey !== currentProjection.readerKey
              || activeProjection.statusItemsSignature !== statusItemsSignature) {
              return activeProjection
            }

            const consumedCount = Math.max(0, activeProjection.messageCount - appendStartIndex)
            const remainingMessages = messages.slice(consumedCount)

            if (remainingMessages.length === 0) {
              return activeProjection
            }

            return { ...extendConversationProjection(activeProjection, remainingMessages, statusItems), readerRevision: activeProjection.readerRevision }
          })
        })
      })

      return () => {
        cancelled = true
      }
    }

    if (currentProjection && currentProjection.readerKey !== reader.readerKey) {
      followBottom()
      setProjection(null)
    }

    void buildConversationProjection(reader, statusItems, showActions).then(nextProjection => {
      if (cancelled) return
      startTransition(() => {
        setProjection({ ...nextProjection, readerRevision })
      })
    })

    return () => {
      cancelled = true
    }
  }, [reader, statusItems, showActions, followBottom])

  // eslint-disable-next-line react-hooks/incompatible-library
  const virtualizer = useVirtualizer({
    count: projection?.totalCount ?? 0,
    getScrollElement: () => scrollRef.current,
    getItemKey: (index) => projection?.entries[index]?.key ?? index,
    paddingStart: topInset,
    paddingEnd: bottomInset,
    estimateSize: (index) => (
      projection?.entries[index]?.kind === 'message' ? 180 : 52
    ),
    measureElement: (element, entry) => (
      entry?.borderBoxSize[0]?.blockSize ?? element.getBoundingClientRect().height
    ),
    overscan: isMobileViewport
      ? Math.max(visibleItemCount * 5, 72)
      : Math.max(visibleItemCount * 3, 36),
  })

  const virtualItems = virtualizer.getVirtualItems()

  // Native scrolling (including touch momentum, keyboard and the scrollbar) takes precedence over a pending layout.
  const recordScroll = useCallback(() => {
    const container = scrollRef.current
    if (!container) return
    const viewport = viewportRef.current
    const end = Math.max(0, container.scrollHeight - container.clientHeight)
    // Shrinking content can clamp scrollTop without any scrolling input.
    if (Math.abs(container.scrollTop - Math.min(viewport.offset, end)) < 0.5) return
    const atBottom = end - container.scrollTop <= 1
    viewport.offset = container.scrollTop
    viewport.anchors = atBottom ? null : visibleMessageAnchors(container, topInset)
    setReadingKey(atBottom ? null : viewport.anchors?.[0]?.key)
  }, [topInset])

  useLayoutEffect(() => {
    virtualizer.shouldAdjustScrollPositionOnItemSizeChange = () => false
    const restore = () => {
      const container = scrollRef.current
      if (!container || !projection) return
      recordScroll()
      const viewport = viewportRef.current
      if (!viewport.anchors) {
        setScrollOffset(container, viewport, container.scrollHeight - container.clientHeight)
        return
      }
      for (const anchor of viewport.anchors) {
        const row = container.querySelector<HTMLElement>(`[data-message-key="${CSS.escape(anchor.key)}"]`)
        if (row) {
          setReadingKey(anchor.key)
          const block = anchor.block && (row.contains(anchor.block.element)
            ? anchor.block.element
            : row.querySelectorAll(READING_BLOCKS)[anchor.block.index])
          const expected = block && anchor.block ? anchor.block.offset : anchor.offset
          const drift = (block ?? row).getBoundingClientRect().top - container.getBoundingClientRect().top - expected
          setScrollOffset(container, viewport, container.scrollTop + drift)
          return
        }
        // Prepending a page can move this message out of the mounted window. Bring its key back into range.
        const index = projection.entries.findIndex(entry => entry.key === anchor.key)
        if (index >= 0) {
          const estimate = virtualizer.getOffsetForIndex(index, 'start')
          if (estimate) setScrollOffset(container, viewport, estimate[0] - anchor.offset)
          return
        }
      }
      viewport.anchors = visibleMessageAnchors(container, topInset)
      setReadingKey(viewport.anchors[0]?.key)
    }
    restoreViewportRef.current = restore
    restore()
  })

  useLayoutEffect(() => {
    const container = scrollRef.current, rows = rowsRef.current
    if (!container || !rows) return
    container.addEventListener('scroll', recordScroll, { capture: true, passive: true })
    const observer = new ResizeObserver(() => restoreViewportRef.current())
    observer.observe(container)
    observer.observe(rows)
    return () => {
      observer.disconnect()
      container.removeEventListener('scroll', recordScroll, true)
    }
  }, [hasProjection, recordScroll])

  // An image can change a sibling's position inside the same tall message in a child-only React commit.
  useLayoutEffect(() => {
    if (!readingKey) return
    const row = rowsRef.current?.querySelector(`[data-message-key="${CSS.escape(readingKey)}"]`)
    if (!row) return
    const restore = () => restoreViewportRef.current()
    const observer = new MutationObserver(restore)
    observer.observe(row, { subtree: true, childList: true, attributes: true, attributeFilter: ['style', 'class', 'width', 'height'] })
    row.addEventListener('load', restore, true)
    return () => {
      observer.disconnect()
      row.removeEventListener('load', restore, true)
    }
  }, [readingKey, windowState])

  useImperativeHandle(ref, () => ({
    scrollToBottom: followBottom,
    scrollToMessage(messageId) {
      setFocusRequest({ messageId })
    },
  }), [followBottom])

  // A requested message is looked up again on every projection until its row
  // exists: its page may still be loading when the request is made.
  useEffect(() => {
    if (!focusRequest || !projection) return
    let cancelled = false
    void findMessage(reader, focusRequest.messageId).then((result) => {
      if (cancelled || !result) return
      const index = projection.entries.findIndex(entry => entry.kind === 'message' && entry.messageIndex === result.index)
      if (index < 0) return
      viewportRef.current.anchors = []
      virtualizer.scrollToIndex(index, { align: 'center' })
      setHighlightKey(projection.entries[index].key)
      setFocusRequest(null)
    })
    return () => { cancelled = true }
  }, [focusRequest, projection, reader, virtualizer])

  useEffect(() => {
    if (!highlightKey) return
    const timer = setTimeout(() => setHighlightKey(null), 2400)
    return () => clearTimeout(timer)
  }, [highlightKey])

  useEffect(() => {
    if (!projection || virtualItems.length === 0) {
      return
    }

    const firstVisibleIndex = virtualItems[0].index
    const lastVisibleIndex = virtualItems[virtualItems.length - 1].index
    const buffer = visibleItemCount * 2
    const startIndex = Math.max(0, firstVisibleIndex - buffer)
    const endIndex = Math.min(
      projection.totalCount,
      lastVisibleIndex + buffer + visibleItemCount,
    )

    if (windowState?.projection === projection && hasWindowCoverage(windowState, startIndex, endIndex)) {
      return
    }

    let cancelled = false

    void materializeConversationWindow(
      projection,
      reader,
      startIndex,
      endIndex,
    ).then(preloadWindowImageDimensions).then((nextWindow) => {
      if (!cancelled) {
        setWindowState({ ...nextWindow, projection })
      }
    })

    return () => {
      cancelled = true
    }
  }, [projection, reader, virtualItems, visibleItemCount, windowState])

  const firstVisibleIndex = virtualizer.range?.startIndex ?? Infinity
  useEffect(() => {
    if (!projection || virtualItems.length === 0) return
    // Older history: request the previous page when the top of the loaded
    // range comes into view. The anchor logic above keeps the viewport still.
    if (hasOlder && onLoadOlder && !loadingOlderRef.current && firstVisibleIndex <= 4 && viewportRef.current.anchors !== null) {
      loadingOlderRef.current = true
      void onLoadOlder().finally(() => { loadingOlderRef.current = false })
    }
    if (onVisibleMessages) {
      const visible = virtualItems
        .map((virtualItem) => itemsByIndex.get(virtualItem.index))
        .filter((item): item is Extract<ConversationListItem, { kind: 'message' }> => item?.kind === 'message')
        .map((item) => ({ id: getMessageStableId(item.data, item.messageIndex), editedAt: messageRelations(item.data)?.edited?.at, threadCount: messageRelations(item.data)?.thread?.length ?? 0 }))
      // A newly folded edit or Q/A message is reported again: its own record still has to be marked read.
      const signature = visible.map(item => `${item.id}:${item.editedAt ?? ''}:${item.threadCount}`).join('|')
      if (signature && signature !== visibleReportRef.current) {
        visibleReportRef.current = signature
        onVisibleMessages(visible.map(item => item.id))
      }
    }
  }, [projection, virtualItems, firstVisibleIndex, itemsByIndex, hasOlder, onLoadOlder, onVisibleMessages])

  if (!projection) {
    return (
      <div
        className="h-full min-h-0 flex-1 overflow-hidden px-3 py-2"
        style={{ background: 'var(--cp-message-canvas)' }}
      >
        <div className="h-full animate-pulse rounded-3xl" style={{
          background: 'color-mix(in srgb, var(--cp-text) 4%, transparent)',
        }}
        />
      </div>
    )
  }

  const lastItem = virtualItems.at(-1)
  const tailAtBottom = !showScrollToBottom && lastItem?.index === projection.totalCount - 1
  const readingIndex = virtualItems.find(item => item.key === readingKey)?.index ?? -1

  return (
    <div className="relative h-full min-h-0 flex-1" data-testid="conversation-history" data-raw-count={reader.totalCount} data-visible-count={projection.totalCount}>
      {projection.totalCount === 0 && <p className="absolute inset-0 flex items-center justify-center px-6 text-center text-sm text-[color:var(--cp-muted)]" style={{ paddingBottom: bottomInset }} role="status">{reader.totalCount ? t('messagehub.filteredMessages') : emptyLabel ?? t('messagehub.noMessages')}</p>}
      <div
        ref={scrollRef}
        className="flex h-full flex-col overflow-y-auto px-3 py-2 shell-scrollbar"
        style={{
          contain: 'strict',
          overflowAnchor: 'none',
          WebkitOverflowScrolling: 'touch',
        }}
      >
        <div
          className="relative mt-auto w-full shrink-0"
          style={tailAtBottom ? { height: virtualizer.getTotalSize() } : {
            paddingTop: virtualItems[0]?.start ?? 0,
            paddingBottom: Math.max(0, virtualizer.getTotalSize() - (lastItem?.end ?? 0)),
          }}
        >
          <div ref={rowsRef} className={tailAtBottom ? 'absolute inset-x-0 bottom-0' : undefined}>
            {virtualItems.map((virtualItem) => {
              const item = itemsByIndex.get(virtualItem.index)

              return (
                <div
                  key={virtualItem.key}
                  // Before the reading anchor, commit a changed height together with its scroll correction.
                  style={virtualItem.index < readingIndex ? { height: virtualItem.size, overflow: 'clip' } : undefined}
                >
                  <div
                    ref={item ? virtualizer.measureElement : undefined}
                    data-index={virtualItem.index}
                    data-message-key={projection.entries[virtualItem.index]?.kind === 'message' ? virtualItem.key.toString() : undefined}
                    data-message-index={item?.kind === 'message' ? item.messageIndex : undefined}
                    data-highlight={highlightKey !== null && virtualItem.key === highlightKey ? true : undefined}
                    className="mh-row flow-root"
                    style={{
                      height: item ? undefined : virtualItem.size,
                    }}
                  >
                    {item ? (
                      <ConversationListRow
                        item={item}
                        isGroup={isGroup}
                        selfDid={selfDid}
                        continued={continuesMessageRun(itemsByIndex.get(virtualItem.index - 1), item)}
                        peerMarkdown={peerMarkdown}
                      />
                    ) : (
                      <ListItemPlaceholder />
                    )}
                  </div>
                </div>
              )
            })}
          </div>
        </div>
      </div>
      {showScrollToBottom && (
        <button
          type="button"
          onClick={followBottom}
          className="absolute right-4 flex h-9 w-9 items-center justify-center rounded-full shadow-lg transition-opacity hover:opacity-80 active:scale-95"
          style={{
            bottom: bottomInset + 16,
            background: 'var(--cp-surface)',
            color: 'var(--cp-text)',
            border: '1px solid color-mix(in srgb, var(--cp-text) 12%, transparent)',
            zIndex: 10,
          }}
          aria-label={t('messagehub.scrollToBottom', 'Scroll to bottom')}
        >
          <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2.5" strokeLinecap="round" strokeLinejoin="round">
            <polyline points="6 9 12 15 18 9" />
          </svg>
        </button>
      )}
    </div>
  )
})

ConversationHistoryPaneInner.displayName = 'ConversationHistoryPane'

export const ConversationHistoryPane = memo(ConversationHistoryPaneInner)

function getStatusItemsSignature(
  statusItems: readonly ConversationStatusDescriptor[] = [],
) {
  return statusItems.map((item) => (
    `${item.id}:${item.position ?? 'tail'}:${item.status}:${item.label}:${item.createdAtMs ?? ''}`
  )).join('|')
}

function getViewportProfile(width: number, height: number): ViewportProfile {
  const isMobileViewport = width > 0 && width < 769
  const effectiveViewportHeight = isMobileViewport
    ? Math.round(height * 7)
    : height

  return {
    isMobileViewport,
    visibleItemCount: Math.max(
      DEFAULT_VISIBLE_ITEM_COUNT,
      Math.ceil(effectiveViewportHeight / 88),
    ),
  }
}

function hasWindowCoverage(
  windowState: ConversationMaterializedWindow | null,
  startIndex: number,
  endIndex: number,
) {
  if (!windowState) {
    return false
  }

  return (
    windowState.startIndex <= startIndex
    && windowState.endIndex >= endIndex
  )
}

function ListItemPlaceholder() {
  return (
    <div className="py-2">
      <div
        className="h-14 rounded-3xl"
        style={{
          background: 'color-mix(in srgb, var(--cp-text) 5%, transparent)',
        }}
      />
    </div>
  )
}
