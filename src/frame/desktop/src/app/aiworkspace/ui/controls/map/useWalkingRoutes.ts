import { useEffect, useMemo, useRef, useState } from 'react'
import { matchesStops, segmentPoints, walkingResponse, type LatLon, type MapRoute, type Walk, type WalkState } from '@controls/map'

import { useStore } from '../../../state/hooks'
import { saveWalk, usePreparedWalks, type WalkEditor } from './usePreparedWalks'

const publicFoot = 'https://routing.openstreetmap.de/routed-foot'
const endpoint = (import.meta.env.VITE_AIWS_WALKING_URL ?? publicFoot).trim().replace(/\/+$/, '')
const configured = /^https?:\/\/[^/?#\s]+(?:\/[^?#\s]*)?$/.test(endpoint)
const cache = new Map<string, Walk>()
const jobs = new Map<string, { users: number; promise: Promise<Walk | 'failed'> }>()
let queue = Promise.resolve()
let nextRequest = 0

function subscribe(url: string, stops: LatLon[], receive: (value: Walk | 'failed') => void) {
  let job = jobs.get(url)
  if (!job) {
    const run = async (): Promise<Walk | 'failed'> => {
      const cached = cache.get(url)
      if (cached) return cached
      if (!jobs.get(url)?.users) return 'failed'
      await new Promise((resolve) => setTimeout(resolve, Math.max(0, nextRequest - Date.now())))
      if (!jobs.get(url)?.users) return 'failed'
      nextRequest = Date.now() + 1050
      const controller = new AbortController()
      const timeout = window.setTimeout(() => controller.abort(), 12000)
      try {
        const response = await fetch(url, { signal: controller.signal, credentials: 'omit', redirect: 'error', referrerPolicy: 'strict-origin' })
        if (!response.ok) return 'failed'
        const walk = walkingResponse(await response.json())
        if (!walk || !matchesStops(walk, stops)) return 'failed'
        cache.set(url, walk)
        if (cache.size > 128) cache.delete(cache.keys().next().value!)
        return walk
      } catch { return 'failed' }
      finally { window.clearTimeout(timeout) }
    }
    const promise = queue.then(run).finally(() => jobs.delete(url))
    queue = promise.then(() => {})
    job = { users: 0, promise }
    jobs.set(url, job)
  }
  let live = true
  job.users++
  void job.promise.then((value) => { if (live) receive(value) })
  return () => { live = false; job.users-- }
}

export function useWalkingRoutes(visible: MapRoute[], enabled: boolean, editor?: WalkEditor) {
  const store = useStore()
  const routes = usePreparedWalks(visible)
  const active = useRef(new Map<string, () => void>())
  const canSave = !!editor && configured
  const [results, setResults] = useState(new Map<string, WalkState>())
  const requests = useMemo(() => routes.map((route) => route.segments.map((segment) => {
    if (segment.mode !== 'walking' || (segment.walk && !(route.asset && segment.walk === 'failed'))) return null
    const stops = segmentPoints(segment)
    const coords = stops.map(({ lat, lon }) => `${+lon.toFixed(6)},${+lat.toFixed(6)}`).join(';')
    const url = `${endpoint}/route/v1/foot/${coords}?overview=full&geometries=geojson&steps=false&generate_hints=false`
    return { stops, url, route }
  })), [routes])

  useEffect(() => {
    if (!enabled || !configured) return
    const unique = new Map<string, LatLon[]>()
    for (const request of requests.flat()) {
      if (request?.route.record || !request?.stops.length || request.url.length >= 8000 || cache.has(request.url) || results.has(request.url)) continue
      unique.set(request.url, request.stops)
    }
    const unsubscribe = [...unique].map(([url, stops]) => subscribe(url, stops, (walk) => {
      setResults((previous) => new Map(previous).set(url, walk))
    }))
    return () => unsubscribe.forEach((off) => off())
  }, [requests, enabled, results])

  useEffect(() => {
    const pending = active.current
    return () => { pending.forEach(off => off()); pending.clear() }
  }, [store])
  useEffect(() => {
    const live = new Set(canSave ? routes.map(route => route.input) : [])
    for (const [input, off] of active.current) {
      if (live.has(input)) continue
      off()
      active.current.delete(input)
      setResults(previous => {
        const next = new Map(previous)
        next.delete(input)
        return next
      })
    }
  }, [canSave, routes])

  const prepareOne = (target?: string) => {
    if (!configured || !editor) return
    for (const request of requests.flat()) {
      if (!request || request.url.length >= 8000) continue
      const { route, stops, url } = request
      const { input } = route
      if (!input || (target && target !== input) || active.current.has(input)) continue
      setResults(previous => new Map(previous).set(input, 'pending'))
      const live = () => active.current.get(input) === off
      const off = subscribe(url, stops, async walk => {
        let saved = false
        try {
          if (walk !== 'failed') saved = await saveWalk(store, editor, route, walk, live)
        } catch { saved = false }
        if (!live()) return
        active.current.delete(input)
        setResults(previous => new Map(previous).set(input, saved ? 'idle' : 'failed'))
      })
      active.current.set(input, off)
    }
  }

  const planned = useMemo(() => routes.map((route, i) => ({
    ...route,
    segments: route.segments.map((segment, j) => {
      const request = requests[i][j]
      if (!request) return segment
      const { url, stops } = request
      const walk: WalkState = !stops.length ? 'missing' : !configured ? 'idle' : url.length >= 8000 ? 'failed'
        : route.record ? results.get(route.input ?? '') ?? segment.walk ?? 'idle'
        : cache.get(url) ?? results.get(url) ?? (enabled ? 'pending' : 'idle')
      return { ...segment, walk }
    }),
  })), [routes, requests, results, enabled])
  const retry = () => setResults((previous) => new Map([...previous].filter(([, value]) => value !== 'failed')))
  const usesPublicRouting = endpoint === publicFoot && routes.some(route => route.segments.some(s => s.mode === 'walking' && segmentPoints(s).length))
  const hasRequests = canSave && requests.some(parts => parts.some(request => request?.route.input && request.url.length < 8000))
  return { planned, retry, prepare: hasRequests ? () => prepareOne() : undefined, prepareOne: hasRequests ? prepareOne : undefined, usesPublicRouting }
}
