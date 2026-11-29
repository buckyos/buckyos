import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import type { AICCMgr, UsageBreakdownDimension, UsageBreakdownRow, UsageScope } from '../../../../api/aicc_mgr'

/**
 * The usage dashboard loads each of its parts on its own: one slow or failed query only holds up its
 * own card. Every load supersedes the previous one of the same part, so a late response (an older
 * scope, filter or refresh) is dropped instead of replacing newer data; the last data stays visible
 * while a part reloads.
 */
export interface UsageSection<T> {
  data?: T
  loading: boolean
  failed: boolean
  retry: () => void
}

/** `load` must be memoized on what it reads; `null` leaves the part unloaded. */
export function useUsageSection<T>(load: (() => Promise<T>) | null): UsageSection<T> {
  const [attempt, setAttempt] = useState(0)
  // The load an answer belongs to: until the current one answers, the part is loading.
  const request = useMemo(() => (load ? { load, attempt } : null), [attempt, load])
  const [state, setState] = useState<{ data?: T; failed: boolean; settled: unknown }>({ failed: false, settled: null })
  useEffect(() => {
    if (!request) return
    let live = true
    request.load().then(
      (data) => { if (live) setState({ data, failed: false, settled: request }) },
      (error) => {
        if (!live) return
        console.error('aicc.usage.query section failed', error)
        setState((current) => ({ ...current, failed: true, settled: request }))
      },
    )
    return () => { live = false }
  }, [request])
  const retry = useCallback(() => setAttempt((value) => value + 1), [])
  const loading = request !== null && state.settled !== request
  return { data: state.data, loading, failed: state.failed && !loading, retry }
}

export interface UsageBreakdownSection {
  rows: UsageBreakdownRow[]
  /** The first page has arrived. */
  loaded: boolean
  hasMore: boolean
  loading: boolean
  failed: boolean
  retry: () => void
  loadMore: () => void
}

/** The largest page AICC returns; a reload asks for every row already shown, up to this. */
const MAX_PAGE = 1000

interface BreakdownState {
  rows: UsageBreakdownRow[]
  nextOffset?: number
  /** The first-page request the rows answer. */
  settled: unknown
  failure: 'page' | 'more' | null
  moreLoading: boolean
}

/**
 * A breakdown that loads `pageSize` rows at a time, largest first. A reload (scope, refresh, retry)
 * starts again from the first page but keeps as many rows as were shown; a "more" page of an
 * earlier load is dropped.
 */
export function useUsageBreakdown(
  store: AICCMgr,
  scope: UsageScope,
  dimension: UsageBreakdownDimension,
  pageSize: number,
  enabled: boolean,
  version: number,
): UsageBreakdownSection {
  const [attempt, setAttempt] = useState(0)
  const request = useMemo(
    () => (enabled ? { store, scope, dimension, pageSize, version, attempt } : null),
    [attempt, dimension, enabled, pageSize, scope, store, version],
  )
  const [state, setState] = useState<BreakdownState>({ rows: [], settled: null, failure: null, moreLoading: false })
  // A "more" page applies only while the request it extends is still the current one.
  const current = useRef<unknown>(null)
  const shown = useRef(0)
  useEffect(() => {
    shown.current = state.rows.length
  }, [state.rows.length])

  useEffect(() => {
    current.current = request
    if (!request) return
    const limit = Math.min(Math.max(request.pageSize, shown.current), MAX_PAGE)
    request.store.queryUsageBreakdown(request.scope, request.dimension, { limit }).then(
      (page) => {
        if (current.current === request) setState({ rows: page.rows, nextOffset: page.nextOffset, settled: request, failure: null, moreLoading: false })
      },
      (error) => {
        if (current.current !== request) return
        console.error('aicc.usage.query breakdown failed', request.dimension, error)
        setState((value) => ({ ...value, settled: request, failure: 'page', moreLoading: false }))
      },
    )
    return () => { current.current = null }
  }, [request])

  const pageLoading = request !== null && state.settled !== request
  const loading = pageLoading || state.moreLoading
  const { nextOffset } = state
  const loadMore = useCallback(() => {
    if (!request || loading || nextOffset == null) return
    setState((value) => ({ ...value, moreLoading: true, failure: null }))
    request.store.queryUsageBreakdown(request.scope, request.dimension, { limit: request.pageSize, offset: nextOffset }).then(
      (page) => {
        if (current.current !== request) return
        setState((value) => {
          const keys = new Set(value.rows.map((row) => row.key))
          return { ...value, rows: [...value.rows, ...page.rows.filter((row) => !keys.has(row.key))], nextOffset: page.nextOffset, moreLoading: false }
        })
      },
      (error) => {
        if (current.current !== request) return
        console.error('aicc.usage.query breakdown page failed', request.dimension, error)
        setState((value) => ({ ...value, failure: 'more', moreLoading: false }))
      },
    )
  }, [loading, nextOffset, request])

  const failure = pageLoading ? null : state.failure
  const retry = useCallback(() => {
    if (failure === 'more') loadMore()
    else setAttempt((value) => value + 1)
  }, [failure, loadMore])

  return {
    rows: state.rows,
    loaded: (state.settled !== null && state.failure !== 'page') || state.rows.length > 0,
    hasMore: state.nextOffset != null,
    loading,
    failed: failure !== null,
    retry,
    loadMore,
  }
}
