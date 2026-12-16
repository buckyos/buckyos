import { useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { boundIds } from 'buckyos'
import { placeAction, placeDetailConfig, placePresentation, type PlaceActionEvent, type PlaceContext, type PlacePresentation, type Ref } from '@controls/placeDetail'
import type { Json } from '../../../api/types'
import { aiwsT } from '../../../i18n'
import { Emitter, perWorkspace } from '../../../state/emitter'
import { useDirectReadOnly, useSessionStatus, useStore } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'
import { readable } from '../../canvas/reading'
import { surfaceOf } from './params'

export type { PlaceContext, PlacePresentation, PlaceAction, PlaceRow, PlaceDetailConfig, Ref } from '@controls/placeDetail'

type Presenter = {
  valid: () => boolean
  canCommit: () => boolean
  sources: Set<string>
  render: (context: PlaceContext, signal: AbortSignal) => Promise<Json>
  activate: (event: PlaceActionEvent) => void
}
const session = perWorkspace(() => ({ events: new Emitter(), presenters: new Map<string, Presenter>() }))

/** A control page must check the same relationship as the bridge before starting a sibling's code. */
export function placePresenter(store: WorkspaceStore, mapId: string, surface: string | undefined, allowPhone = false) {
  const map = store.outline.get(mapId)
  if (!surface || !readable(store.outline.get(surface)) || !readable(map) || map.kind !== 'map' || surfaceOf(store, mapId) !== surface) return
  // Older maps register progress via mapPresentation only. This fallback never authorizes placeDetail.
  const phone = allowPhone && map.config?.phone_overview === true ? map.config.phone_presenter : undefined
  const id = placeDetailConfig(map.config?.place_detail).presenter?.entity_id ?? placeDetailConfig({ presenter: phone }).presenter?.entity_id
  const cell = id && store.outline.get(id)
  if (cell && readable(cell) && cell.type_id === 'buckyos.cell' && cell.view_type === 'html' && surfaceOf(store, id) === surface) return id
}

export function registerPlaceDetail(store: WorkspaceStore, mapId: string, presenter: Presenter) {
  const { presenters, events } = session(store)
  presenters.set(mapId, presenter)
  events.emit()
  return () => {
    if (presenters.get(mapId) !== presenter) return
    presenters.delete(mapId)
    events.emit()
  }
}

function scope(store: WorkspaceStore, presenter: Presenter, context: PlaceContext): PlaceContext | undefined {
  const map = store.outline.get(context.mapId)
  const allowed = (id: string) => presenter.sources.has(id) && readable(store.outline.get(id))
  if (!presenter.valid() || !allowed(context.place.entity_id) || !boundIds(map?.bindings?.places).includes(context.place.entity_id)) return
  const stops = boundIds(map?.bindings?.stops)[0]
  if (!stops || !allowed(stops)) return { mapId: context.mapId, place: context.place, records: [], routes: [] }
  const matches = (ref: Ref) => ref.entity_id === stops
  const records = context.records.filter(matches)
  const routes = context.routes.filter(matches)
  const focus = [...records, ...routes].find(r => r.selector.record_id === context.focus?.selector.record_id && r.entity_id === context.focus.entity_id)
  return { mapId: context.mapId, place: context.place, records, routes, focus, number: context.number }
}

type Result = { key: object; signal: AbortSignal; data?: PlacePresentation; error?: string }

export function usePlaceDetail(context?: PlaceContext) {
  const store = useStore()
  const { presenters, events } = session(store)
  const mapId = context?.mapId ?? ''
  const entry = useSyncExternalStore(events.subscribe, () => presenters.get(mapId))
  const status = useSessionStatus()
  const readOnly = useDirectReadOnly()
  const revision = () => entry && [...entry.sources].map(id => store.versions.get('e:' + id)).join('/')
  const rev = useSyncExternalStore(store.versions.subscribe, revision)
  const scoped = () => {
    if (!entry || !context) return
    const value = scope(store, entry, context)
    if (!value) return
    const map = store.outline.get(mapId)
    const shared = (key: string) => {
      const id = boundIds(map?.bindings?.[key])[0]
      return entry.sources.has(id) && readable(store.outline.get(id))
    }
    return JSON.stringify({
      context: { ...value, canCommit: !readOnly && entry.canCommit() }, config: placeDetailConfig(map?.config?.place_detail),
      photos: shared('photos'), footprints: shared('footprints'),
    })
  }
  const signature = useSyncExternalStore(store.outline.subscribe, scoped)
  const active = status.kind === 'live'
  const request = useMemo(() => active && entry && signature ? {
    entry, rev,
    ...JSON.parse(signature) as { context: PlaceContext; config: ReturnType<typeof placeDetailConfig>; photos: boolean; footprints: boolean },
  } : undefined, [active, entry, signature, rev])
  const [result, setResult] = useState<Result>()
  useEffect(() => {
    if (!request) return
    const controller = new AbortController()
    const { signal } = controller
    request.entry.render(request.context, signal)
      .then(value => placePresentation(value, request.context, request.config))
      .then(data => {
        if (signal.aborted) return
        if (!request.photos) { delete data.photos; delete data.onMore }
        if (!request.footprints && data.cornerImage && 'stamp' in data.cornerImage) delete data.cornerImage
        setResult({ key: request, data, signal })
      })
      .catch(() => { if (!signal.aborted) setResult({ key: request, error: aiwsT('aiworkspace.map.extensionFailed'), signal }) })
    return () => controller.abort()
  }, [request])
  const current = result?.key === request ? result : undefined
  const act = (id: string, target?: Ref) => {
    if (!request || !current?.data || current.signal.aborted || presenters.get(mapId) !== entry ||
      store.session.status().kind !== 'live' || scoped() !== signature || revision() !== rev) return
    const event = placeAction(request.context, current.data, id, target)
    if (event) request.entry.activate(event)
  }
  return { data: current?.data, loading: !!request && !current, error: current?.error, act }
}
