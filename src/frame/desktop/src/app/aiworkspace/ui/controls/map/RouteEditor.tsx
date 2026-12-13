import { useState, type FormEvent } from 'react'
import { Plus, Trash2, X } from 'lucide-react'
import { dayKey, mapRoutes, segmentPoints, TRAVEL_MODES, type MapRoute, type RouteSegment, type RouteStop, type TravelMode } from '@controls/map'
import type { Json } from '../../../api/types'
import { useAiwsText } from '../../../useAiwsText'
import { placeTitle, type Place } from './PlaceDetail'

export interface RouteEditorProps {
  places: Place[]
  filter: string | null
  defaultMode?: TravelMode
  route?: MapRoute
  busy: boolean
  error: string
  onSave: (value: Json) => void
  onCancel: () => void
}

const placeKey = (stop?: RouteStop | null) => !stop ? '' : 'id' in stop ? `${stop.sourceId}/${stop.id}` : 'custom'
const pathText = (s?: RouteSegment) => s?.path.map((p) => `${p.lat}, ${p.lon}`).join('\n') ?? ''
function parsePath(text: string) {
  const points = []
  for (const row of text.split('\n')) {
    if (!row.trim()) continue
    const pair = row.trim().split(/[,，\s]+/)
    const [lat, lon] = pair.map(Number)
    if (pair.length !== 2 || !pair.every(Boolean) || !Number.isFinite(lat) || !Number.isFinite(lon) || Math.abs(lat) > 90 || Math.abs(lon) > 180) return null
    points.push({ lat, lon })
  }
  return points
}

function draftPart(s?: RouteSegment) {
  const stop = s?.to && !('id' in s.to) ? s.to : null
  return {
    mode: s?.mode ?? 'transit', line: s?.line ?? '', path: pathText(s), to: placeKey(s?.to),
    title: stop?.title ?? '', lat: stop ? String(stop.lat) : '', lon: stop ? String(stop.lon) : '',
  }
}

export function RouteEditor({ places, filter, defaultMode, route, busy, error, onSave, onCancel }: RouteEditorProps) {
  const { t } = useAiwsText()
  const departures = filter === null ? places : places.filter((p) => dayKey(p) === filter)
  const [from, setFrom] = useState(route ? placeKey(route.from) : departures[0]?.key ?? '')
  const [to, setTo] = useState(route ? placeKey(route.to) : '')
  const [mode, setMode] = useState<TravelMode>(route?.mode ?? defaultMode ?? 'walking')
  const [path, setPath] = useState(() => route?.mode === 'walking' ? pathText(route.segments[0]) : '')
  const [parts, setParts] = useState(() => route?.mode === 'transit' ? route.segments.map(draftPart) : [draftPart()])
  const [invalid, setInvalid] = useState(false)
  const update = (i: number, patch: Partial<ReturnType<typeof draftPart>>) =>
    setParts(parts.map((part, index) => index === i ? { ...part, ...patch } : part))
  const ref = (key: string) => {
    const place = places.find((p) => p.key === key)
    return place ? { entity_id: place.sourceId, record_id: place.id } : null
  }
  const submit = (event: FormEvent) => {
    event.preventDefault()
    const data: Record<string, Json> = { from: ref(from), to: ref(to), mode }
    if (!data.from || !data.to || from === to) return
    if (mode === 'walking') {
      const points = parsePath(path)
      if (!points) { setInvalid(true); return }
      if (points.length) data.path = points
    }
    if (mode === 'transit') {
      const segments = []
      for (const [i, part] of parts.entries()) {
        const segment: Record<string, Json> = { mode: part.mode }
        if (i < parts.length - 1) {
          segment.to = part.to === 'custom' ? { title: part.title.trim(), lat: Number(part.lat), lon: Number(part.lon) } : ref(part.to)
          if (!segment.to) return
        }
        if (part.mode === 'transit' && part.line.trim()) segment.line = part.line.trim()
        if (part.mode === 'walking') {
          const points = parsePath(part.path)
          if (!points) { setInvalid(true); return }
          if (points.length) segment.path = points
        }
        segments.push(segment)
      }
      data.segments = segments
    }
    if (route?.segments.some((s) => typeof s.walk === 'object')) {
      const key = (s: RouteSegment) => JSON.stringify(segmentPoints(s).map(({ lat, lon }) => [lat, lon]))
      const saved = new Map(route.segments.map((s) => [key(s), s.walk]))
      const parts = Array.isArray(data.segments) ? data.segments : [data]
      mapRoutes([data], places)[0]?.segments.forEach((s, i) => {
        const walk = saved.get(key(s))
        if (s.mode === 'walking' && typeof walk === 'object') {
          const { points, metres, seconds } = walk
          const part = parts[i] as Record<string, Json>
          part.walk = { points: points.map(({ lat, lon }) => ({ lat, lon })), metres, seconds }
        }
      })
    }
    onSave(data)
  }
  const modes = TRAVEL_MODES.map((m) => <option key={m} value={m}>{t(`aiworkspace.map.mode.${m}`)}</option>)
  const options = (items: Place[]) => items.map((p) => (
    <option key={p.key} value={p.key}>{placeTitle(t, p)}{p.day ? ` · ${t('aiworkspace.map.day', { n: p.day })}` : p.date ? ` · ${p.date}` : ''}</option>
  ))
  const walking = (text: string, change: (value: string) => void) => (
    <details className="aiws-map-walk" open={text.length > 0 || undefined}>
      <summary>{t('aiworkspace.map.path')}</summary>
      <div className="aiws-dc-note">{t('aiworkspace.map.pathNote')}</div>
      <textarea aria-label={t('aiworkspace.map.path')} value={text} placeholder={t('aiworkspace.map.pathHelp')} rows={3}
        onChange={(e) => change(e.target.value)} />
    </details>
  )
  return (
    <form className="aiws-map-route-form" onSubmit={submit} data-testid="aiws-map-route-editor" onChange={() => setInvalid(false)}>
      <div className="aiws-map-route-pair">
        <label>{t('aiworkspace.map.from')}<select required value={from} onChange={(e) => setFrom(e.target.value)}>
          <option value="">—</option>{options(departures)}
        </select></label>
        <label>{t('aiworkspace.map.to')}<select required value={to} onChange={(e) => setTo(e.target.value)}>
          <option value="">—</option>{options(places)}
        </select></label>
      </div>
      <label>{t('aiworkspace.map.travelMode')}<select value={mode} onChange={(e) => setMode(e.target.value as TravelMode)}>{modes}</select></label>
      {mode === 'walking' && walking(path, setPath)}
      {mode === 'transit' && <>
        {parts.map((p, i) => (
          <fieldset key={i}>
            <legend>{t('aiworkspace.map.segment', { n: i + 1 })}</legend>
            <div className="aiws-map-route-pair">
              <select aria-label={t('aiworkspace.map.segment', { n: i + 1 })} value={p.mode} onChange={(e) => update(i, { mode: e.target.value as TravelMode })}>{modes}</select>
              {p.mode === 'transit' && <input aria-label={t('aiworkspace.map.line')} placeholder={t('aiworkspace.map.line')} value={p.line} onChange={(e) => update(i, { line: e.target.value })} />}
              {i < parts.length - 1 && <button type="button" className="aiws-dc-iconbtn" aria-label={t('aiworkspace.map.removeTransfer')}
                onClick={() => setParts(parts.filter((_, j) => j !== i))}><X size={14} /></button>}
            </div>
            {i < parts.length - 1 && <>
              <select required aria-label={t('aiworkspace.map.transfer')} value={p.to} onChange={(e) => update(i, { to: e.target.value })}>
                <option value="">{t('aiworkspace.map.transfer')}</option>
                <option value="custom">{t('aiworkspace.map.customStop')}</option>
                {options(places)}
              </select>
              {p.to === 'custom' && <div className="aiws-map-route-pair">
                <input aria-label={t('aiworkspace.map.stopName')} placeholder={t('aiworkspace.map.stopName')} value={p.title} onChange={(e) => update(i, { title: e.target.value })} />
                {(['lat', 'lon'] as const).map((key) => <input key={key} type="number" step="any" required min={key === 'lat' ? -90 : -180} max={key === 'lat' ? 90 : 180}
                  aria-label={t(`aiworkspace.map.${key}`)} placeholder={t(`aiworkspace.map.${key}`)} value={p[key]} onChange={(e) => update(i, { [key]: e.target.value })} />)}
              </div>}
            </>}
            {p.mode === 'walking' && walking(p.path, (value) => update(i, { path: value }))}
          </fieldset>
        ))}
        <button type="button" className="aiws-dc-ghostbtn" onClick={() => setParts([...parts.slice(0, -1), { ...parts[parts.length - 1], to: '' }, draftPart()])}>
          <Plus size={14} />{t('aiworkspace.map.addTransfer')}
        </button>
      </>}
      {(error || invalid) && <div className="aiws-error" role="alert">{invalid ? t('aiworkspace.map.pathHelp') : error}</div>}
      <div className="aiws-ctl-form-actions">
        {route && <button type="button" className="aiws-danger-link" disabled={busy} onClick={() => onSave(null)}><Trash2 size={14} />{t('aiworkspace.map.deleteRoute')}</button>}
        <button type="button" disabled={busy} onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>
        <button type="submit" className="aiws-primary" disabled={busy || !from || !to || from === to}>{t('aiworkspace.common.save')}</button>
      </div>
    </form>
  )
}
