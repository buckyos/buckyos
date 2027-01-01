import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { onZoneRecovered } from '../../../api/zone_link'
import { foldMessageRelations, messageObjId } from '../../../components/conversation/history/relations'
import type { ConversationMessageReader } from '../../../components/conversation/history/types'
import { getMockNotifyBackend } from '../mock/notify'
import { identityKey, parseCurrentIdentity, type NotifyCategory, type NotifyStatus } from 'buckyos'
import { messageNotify, type MessageObject } from '../../../components/conversation/model/msgobj'
import { isMessageHubMock } from '../store'
import { createApiNotifyBackend } from './api'
import { notifyFilterMatches, type NotifyFilter } from './model'
import { NotifyWatch, type NotifyEntry } from './watch'

let instance: NotifyWatch | null = null
let subject = ''
let detach: (() => void) | undefined
function currentSubject() {
  try {
    const identity = parseCurrentIdentity(JSON.parse(localStorage.getItem('buckyos.identity') ?? 'null'))
    return location.host + '/' + (identity ? identityKey(identity) : '')
  } catch { return '' }
}

/** One notification cache for every MessageHub view: all cards of a notification read the same entry. */
export function getNotifyWatch(): NotifyWatch {
  const key = currentSubject()
  if (instance && key === subject) return instance
  detach?.()
  subject = key
  const isCurrent = (): boolean => instance === watch && key === currentSubject()
  const watch = new NotifyWatch(isMessageHubMock() ? getMockNotifyBackend() : createApiNotifyBackend(isCurrent))
  instance = watch
  if (typeof window !== 'undefined') {
    const resync = () => { if (isCurrent()) void watch.resync() }
    const onVisible = () => { if (document.visibilityState === 'visible') resync() }
    const stop = onZoneRecovered(resync)
    document.addEventListener('visibilitychange', onVisible)
    detach = () => {
      stop()
      document.removeEventListener('visibilitychange', onVisible)
    }
    if (import.meta.env.DEV) Object.assign(window, { __messageHubNotifyWatch: watch })
  }
  return watch
}

/** Watches a notification while the caller is mounted and `active`; what is already known of it is returned either way. */
export function useNotifyEntry(notifyId: string | undefined, active = true): NotifyEntry | undefined {
  const watch = getNotifyWatch()
  useEffect(() => notifyId && active ? watch.watch(notifyId) : undefined, [watch, notifyId, active])
  return useSyncExternalStore(watch.subscribe, () => notifyId ? watch.entry(notifyId) : undefined)
}

/** Reads every listed notification (once) and re-renders on any change; for views that filter by status. */
export function useNotifyStates(notifyIds: readonly string[]): number {
  const watch = getNotifyWatch()
  const key = useMemo(() => [...new Set(notifyIds)].sort().join('\n'), [notifyIds])
  useEffect(() => { if (key) watch.ensure(key.split('\n')) }, [watch, key])
  // Nothing listed (no filter applied): no re-render on every notification change.
  const subscribe = useCallback((listener: () => void) => key ? watch.subscribe(listener) : () => {}, [watch, key])
  return useSyncExternalStore(subscribe, () => key ? watch.version() : 0)
}

function hash(text: string): number {
  let value = 5381
  for (let index = 0; index < text.length; index++) value = ((value << 5) + value + text.charCodeAt(index)) | 0
  return value
}

/**
 * The rows of a notification session under a client-side filter: the cards
 * whose notification is pending (a question not answered yet) or handled
 * (closed, or a notice that was read). A card whose state is not read yet
 * shows only under "all". `all` is the reader itself.
 */
export function useNotifyFilteredReader(reader: ConversationMessageReader, filter: NotifyFilter): ConversationMessageReader {
  const timeline = reader.timeline
  // Only a question can be pending: the notices need no read for that filter.
  const ids = useMemo(() => filter === 'all' ? [] : (timeline ?? []).flatMap(message => {
    const data = messageNotify(message)
    return data && (filter === 'done' || data.kind === 'input') ? data.notify_id : []
  }), [timeline, filter])
  useNotifyStates(ids)
  const watch = getNotifyWatch()
  // `id=status` of every card: the rows change exactly when one of these does.
  const states = ids.map(id => `${id}=${watch.entry(id)?.view?.status ?? ''}`).join('\n')
  return useMemo(() => {
    if (filter === 'all') return reader
    const status = new Map(states.split('\n').map(item => [item.slice(0, item.lastIndexOf('=')), item.slice(item.lastIndexOf('=') + 1)]))
    const rows: MessageObject[] = foldMessageRelations(timeline ?? []).filter(message => {
      const data = messageNotify(message)
      return !!data && notifyFilterMatches(data.kind, (status.get(data.notify_id) || undefined) as NotifyStatus | undefined, filter)
    })
    return {
      readerKey: `${reader.readerKey}:notify:${filter}`,
      // Rows come and go in the middle as states arrive: every change is a new revision, never an append.
      revision: hash(rows.map(message => messageObjId(message) ?? String(message.ui_message_id)).join('\n')),
      totalCount: rows.length,
      timeline: rows,
      readRange: async (start: number, count: number) => rows.slice(Math.max(0, start), Math.max(0, start) + Math.max(0, count)),
    } as ConversationMessageReader
  }, [reader, timeline, filter, states])
}

const PENDING_COUNT_DELAY_MS = 200

/**
 * How many questions of a category session still wait for an answer: `notify.list {kind: input, status: [open],
 * category}`, read again when a question of the session arrives or changes. `undefined` until read.
 */
export function useNotifyPendingCount(category: NotifyCategory | null | undefined, timeline: readonly MessageObject[] | undefined): number | undefined {
  const watch = getNotifyWatch()
  const inputs = useMemo(() => (timeline ?? []).flatMap(message => {
    const data = messageNotify(message)
    return data?.kind === 'input' ? data.notify_id : []
  }), [timeline])
  const subscribe = useCallback((listener: () => void) => category ? watch.subscribe(listener) : () => {}, [watch, category])
  const states = useSyncExternalStore(subscribe, () => category ? inputs.map(id => `${id}=${watch.entry(id)?.view?.status ?? ''}`).join('\n') : '')
  const [count, setCount] = useState<{ category: NotifyCategory; value: number }>()
  useEffect(() => {
    if (!category) return
    let stopped = false
    // The cards of a session report their states one by one: one read for the burst.
    const timer = setTimeout(() => {
      void watch.list({ kind: 'input', status: ['open'], category }).then(views => { if (!stopped) setCount({ category, value: views.length }) }, () => undefined)
    }, PENDING_COUNT_DELAY_MS)
    return () => { stopped = true; clearTimeout(timer) }
  }, [watch, category, states])
  return category && count?.category === category ? count.value : undefined
}
