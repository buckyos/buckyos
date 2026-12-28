import { useCallback, useEffect, useMemo, useRef, useSyncExternalStore } from 'react'
import { setValuesOps, type Json as SdkJson } from 'buckyos'
import { matchesStops, placeItem, projectStops, readWalk, segmentPoints, type MapRoute, type Walk } from '@controls/map'
import type { StopFields } from '@controls/stops'
import { randomId } from '../../../api/ids'
import type { AssetContent, CellPayload, Operation, QueryRow } from '../../../api/types'
import { ASSET_SIZE_CAP } from '../../../offline/protocol'
import { useLoad, useStore } from '../../../state/hooks'
import type { WorkspaceStore } from '../../../state/store'
import { orderKeyAfter } from '../../surfaces/tree'
import { useRecords } from '../data/records'
import type { Place } from './PlaceDetail'

interface SavedWalk { id: string; rev: number; walk: Walk }

export function usePreparedWalks(routes: MapRoute[]) {
  const store = useStore()
  const key = useSyncExternalStore(store.outline.subscribe, () => JSON.stringify(routes.flatMap(({ input, asset }) => {
    const entity = asset && store.outline.get(asset)
    return input && entity && entity.type_id === 'buckyos.asset-ref' && !entity.deleted && entity.capabilities.includes('read')
      ? [[input, [asset, entity.content_rev]]] : []
  })))
  const files = useMemo(() => new Map<string, [string, number]>(JSON.parse(key)), [key])
  const previous = useRef(new Map<string, SavedWalk>())
  const load = useCallback(async () => {
    const loaded = new Map<string, SavedWalk>()
    const pending = [...files]
    const read = async () => {
      for (let file; (file = pending.pop());) {
        const [input, [id, rev]] = file
        const known = previous.current.get(input)
        if (known?.id === id && known.rev === rev) { loaded.set(input, known); continue }
        try {
          const result = await store.readBatched<AssetContent>(id)
          const data = result.content.payload
          if (result.type_id !== 'buckyos.asset-ref' || result.content_rev !== rev || (data.size ?? Infinity) > ASSET_SIZE_CAP) continue
          const blob = await store.session.fetchAsset(data.object_id)
          if (blob.size > ASSET_SIZE_CAP) continue
          const raw = JSON.parse(await blob.text())
          const walk = raw?.input === input && readWalk(raw)
          if (walk) loaded.set(input, { id, rev, walk })
        } catch { continue }
      }
    }
    await Promise.all(Array.from({ length: Math.min(pending.length, 4) }, read))
    return { files, loaded }
  }, [files, store])
  const { data } = useLoad(load)
  useEffect(() => { if (data) previous.current = data.loaded }, [data])
  return useMemo(() => routes.map(route => {
    if (!route.asset || !route.input) return route
    const segment = route.segments[0]
    const file = files.get(route.input)
    const cached = data?.loaded.get(route.input)
    const saved = file && cached?.id === file[0] && cached.rev === file[1] && cached.walk
    const walk = saved && matchesStops(saved, segmentPoints(segment)) ? saved : data?.files === files ? 'failed' as const : 'pending' as const
    return { ...route, segments: [{ ...segment, walk }] }
  }), [data, files, routes])
}

export function useCardRoutes(source: string, bindings: CellPayload['bindings'], rows: readonly QueryRow[], fields?: StopFields) {
  const enabled = !!fields?.segment_kind && rows.some(row => row.values[fields.kind] === fields.segment_kind)
  const placesId = enabled ? bindings?.places?.entity_id : undefined
  const choicesId = enabled ? bindings?.choices?.entity_id : undefined
  const { snapshot: places } = useRecords(placesId)
  const { snapshot: choices } = useRecords(choicesId)
  const routes = useMemo(() => {
    if (!fields || !placesId) return []
    const available = places.rows.map(row => ({
      ...placeItem(row.record_id, row.values, fields), sourceId: placesId, key: placesId + '/' + row.record_id,
    }))
    const legs = rows.filter(row => row.values[fields.kind] === fields.segment_kind)
    return projectStops(available, legs, choices.rows, source, choicesId ?? '', fields, () => null, () => null).segments
  }, [places.rows, placesId, rows, choices.rows, choicesId, source, fields])
  const resolved = usePreparedWalks(routes)
  return useMemo(() => new Map(resolved.map(route => [route.record, route])), [resolved])
}

export interface WalkEditor {
  fields: StopFields
  source: string
  rows: readonly QueryRow[]
  places: readonly Place[]
}

export async function saveWalk(store: WorkspaceStore, { fields, source, rows, places }: WalkEditor, route: MapRoute, walk: Walk, live: () => boolean) {
  const row = rows.find(r => r.record_id === route.record)
  const from = places.find(p => p.sourceId === route.from?.sourceId && p.id === route.from.id)
  const to = places.find(p => p.sourceId === route.to?.sourceId && p.id === route.to.id)
  if (!row || !from || !to || !route.input || !matchesStops(walk, segmentPoints(route.segments[0]))) return false
  const guard = (place: Place, names: string[]) => names.filter(Boolean).map(field_id => ({
    target: { entity_id: place.sourceId, selector: { kind: 'table_cell', record_id: place.id, field_id } },
    expect: { rev: place.row.revs[field_id] ?? 0 },
  }))
  const entrance = ['lat', 'lon']
  const preconditions = [
    { target: { entity_id: source, selector: { kind: 'table_record', record_id: row.record_id } }, expect: { rev: row.rev } },
    ...guard(from, [fields.exit_lat, fields.exit_lon, ...(from.exit ? [] : entrance)]), ...guard(to, entrance),
  ]
  const summary = { input: route.input, metres: walk.metres, seconds: walk.seconds }
  const result = { ...summary, points: walk.points.map(({ lat, lon }) => ({ lat, lon })) }
  const file = new Blob([JSON.stringify(result)], { type: 'application/json' })
  const operations: Operation[] = []
  const changes: Record<string, SdkJson | undefined> = { [fields.walk]: result }
  if (fields.walk_asset) changes[fields.walk_asset] = undefined
  if (file.size > 16 * 1024) {
    const parent = store.outline.get(source)?.parent_id
    if (!fields.walk_asset || !parent || file.size > ASSET_SIZE_CAP) return false
    const id = randomId('a')
    const name = 'walk-' + row.record_id + '.json'
    const { object_id } = await store.session.uploadAsset(file, name)
    operations.push({ op: 'entity.create', type_id: 'buckyos.asset-ref', entity_id: id, parent_id: parent,
      order_key: orderKeyAfter(store, parent, null), payload: { object_id, file_name: name } })
    changes[fields.walk] = summary
    changes[fields.walk_asset] = { entity_id: id }
  }
  if (!live()) return false
  operations.push(...setValuesOps(source, row, changes) as Operation[])
  const outcome = await store.submit({ editId: 'walk:' + source + ':' + row.record_id, label: fields.prepare_walks, operations, preconditions })
  return outcome.status === 'accepted' || outcome.status === 'saved_locally'
}
