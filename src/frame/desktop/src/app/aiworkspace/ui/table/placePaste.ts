import { useCallback, useContext, useEffectEvent, useLayoutEffect, useState } from 'react'
import { googleMapsPoint, isGoogleMapsUrl, PLACE_SCHEMA, recognizeShare } from 'buckyos/content'
import { parsePoint, parsePointPaste, pointText } from '@controls/tabledefs'
import type { LatLon } from '@controls/map'
import type { AiwsClient } from '../../api/client'
import { aiwsT } from '../../i18n'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import { ShellContext } from '../shell/shellContext'
import type { DraftFieldDef, useDraftRecord } from './RecordForm'
import type { WorkspaceStore } from '../../state/store'

export function notifyPlaceAdded(store: WorkspaceStore, open: (id: string) => void, id: string) {
  store.notify('info', aiwsT('aiworkspace.map.placeAdded'), { label: aiwsT('aiworkspace.map.viewPlace'), run: () => open(id) })
}

export function useExistingLink(source: string, field: string | undefined, url: string | undefined) {
  const store = useStore()
  const version = useVersion('e:' + source)
  const same = useLoad(useCallback(async () => {
    if (!field || !url) return null
    const result = await store.session.query({ source_id: source, filter: { op: 'cmp', field_id: field, operator: 'eq', value: url }, limit: 1 })
    return result.rows[0] ?? null
  }, [store, source, field, url]), version)
  return field && url && same.data?.values[field] === url ? same.data : null
}

export async function resolvePlacePoint(client: AiwsClient, url: string): Promise<LatLon | null> {
  let timer: number | undefined
  try {
    const response = await Promise.race([
      client.mapResolveLink(url),
      new Promise<null>(resolve => { timer = window.setTimeout(() => resolve(null), 6500) }),
    ])
    if (!response?.ok || !response.geo) return null
    const parsed = parsePoint(String(response.geo.lat), String(response.geo.lon))
    return parsed.ok ? parsed.point : null
  } catch {
    return null
  } finally {
    window.clearTimeout(timer)
  }
}

type PlacePaste = { values: Record<string, string>; resolve?: string }

function pointValues(point: LatLon) {
  const { lat, lon } = pointText(point.lat, point.lon)
  return { lat, lon }
}

export function canReadMapPoint(url: URL) {
  return !url.searchParams.has('pb') && !/^\/maps\/(embed|dir)(?:\/|$)/.test(url.pathname)
}

function readPlacePaste(text: string): PlacePaste | null {
  if (text.includes('<')) return null
  const point = parsePointPaste(text)
  if (point) return { values: pointValues(point) }
  const item = recognizeShare({ text })
  if (item?.kind !== 'link' || !isGoogleMapsUrl(item.url)) return null
  const url = new URL(item.url)
  if (/^\/maps\/dir(?:\/|$)/.test(url.pathname)) return null
  const place = item.data?.schema === PLACE_SCHEMA ? item.data.value : undefined
  const values: Record<string, string> = { url: item.url }
  if (typeof place?.name === 'string') values.title = place.name
  if (typeof place?.address === 'string') values.address = place.address
  if (canReadMapPoint(url)) {
    const geo = googleMapsPoint(item.url)
    if (geo) return { values: { ...values, ...pointValues(geo) } }
    if (url.hostname === 'maps.app.goo.gl' || url.hostname === 'goo.gl') return { values, resolve: item.url }
  }
  return { values }
}

type PasteState = { kind: 'invalid' | 'missing' } | { kind: 'asking'; url: string } | { kind: 'replace'; paste: PlacePaste; names: string[] }

export function usePlacePaste(fields: DraftFieldDef[], draft: ReturnType<typeof useDraftRecord>, enabled: boolean) {
  const client = useContext(ShellContext)?.client
  const [state, setState] = useState<PasteState | null>(null)
  const [link, setLink] = useState<string>()
  const hasPoint = fields.some(f => f.id === 'lat') && fields.some(f => f.id === 'lon')
  const apply = (paste: PlacePaste, replace = false) => {
    const values = paste.values
    const changes = fields.filter(f => Object.hasOwn(values, f.id) && (hasPoint || (f.id !== 'lat' && f.id !== 'lon')))
    const conflicts = changes.filter(f => {
      const current = String(draft.rawFor(f)).trim()
      return current && current !== values[f.id]
    })
    if (conflicts.length && !replace) {
      setState({ kind: 'replace', paste, names: conflicts.map(f => f.name) })
      return
    }
    for (const field of changes) draft.set(field.id, values[field.id])
    if (values.url) setLink(values.url)
    if (paste.resolve && client && hasPoint) setState({ kind: 'asking', url: paste.resolve })
    else setState(values.lat && hasPoint ? null : { kind: 'missing' })
  }
  const resolved = useEffectEvent((point: LatLon | null) => {
    if (point) apply({ values: pointValues(point) })
    else setState({ kind: 'missing' })
  })
  useLayoutEffect(() => {
    if (state?.kind !== 'asking' || !client || !enabled) return
    let live = true
    void resolvePlacePoint(client, state.url).then(point => { if (live) resolved(point) })
    return () => { live = false }
  }, [client, state, enabled])
  const cancel = () => setState(null)
  const set: typeof draft.set = (id, raw) => {
    if (id === 'lat' || id === 'lon' || id === 'url' || (state?.kind === 'replace' && Object.hasOwn(state.paste.values, id))) {
      const field = fields.find(f => f.id === id)
      if (field && draft.rawFor(field) !== raw) {
        cancel()
        if (id === 'url') setLink(undefined)
      }
    }
    draft.set(id, raw)
  }
  const paste = (text: string) => {
    const data = readPlacePaste(text)
    if (data) apply(data)
    else setState({ kind: 'invalid' })
  }
  const reset = () => { cancel(); setLink(undefined) }
  return { state, link, paste, cancel, reset, set, replace: () => { if (state?.kind === 'replace') apply(state.paste, true) } }
}
