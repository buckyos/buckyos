/* A point chosen on a map for a form (Table 内核与扩展 TODO E5): the form's coordinates centred, a pin placed by a tap,
 * moved by another, typed by hand or taken from the device when asked. "Use this location" hands the pair back to the
 * draft that asked and closes; nothing is written here, and no map, table or Block is made for it. The map is the Map
 * control's (the same tiles, the same projection), opened for this one choice. */

import { useWorkspaceRoot } from '../../window'
import { useEffect, useMemo, useRef, useState, type ClipboardEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { createPortal } from 'react-dom'
import { Locate, MapPin, Minus, Plus, X } from 'lucide-react'
import {
  fitCamera, MAX_ZOOM, MIN_ZOOM, OSM_ATTRIBUTION, OSM_COPYRIGHT_URL, panCamera, pointAt, screenPoint, tileTemplate, tileUrl, visibleTiles, WORLD_CAMERA, zoomCamera,
  type Camera, type LatLon, type Size,
} from '@controls/map'
import { parsePoint, pointText } from '@controls/tabledefs'
import { useMobileBackHandler } from '../../../../../desktop/windows/MobileNavContext'
import { useAiwsText } from '../../../useAiwsText'
import { useOverlayMounted } from '../../shell/popover'
import { usePhone } from '../../shell/shellContext'
import { pastePoint } from '../../table/pointRules'
import './map.css'

const SLOP = { mouse: 4, touch: 8 }

export interface PointPickerProps {
  /** The pair the form holds now; null: none yet. */
  initial: LatLon | null
  /** Places shown for orientation (the table's other records); never changed here. */
  places?: readonly (LatLon & { title: string })[]
  title: string
  onUse: (point: LatLon) => void
  onCancel: () => void
}

const NO_PLACES: readonly (LatLon & { title: string })[] = []

function usePointViewport() {
  const [view, setView] = useState<HTMLDivElement | null>(null)
  const [size, setSize] = useState({ w: 0, h: 0 })
  useEffect(() => {
    if (!view) return
    const measure = () => setSize({ w: view.clientWidth, h: view.clientHeight })
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(view)
    return () => observer.disconnect()
  }, [view])
  return { view, setView, size }
}

function PointLayers({ camera, size, point, preview }: { camera: Camera; size: Size; point: LatLon | null; preview?: boolean }) {
  const { t } = useAiwsText()
  const template = tileTemplate(undefined)
  const pin = point && screenPoint(camera, size, point.lat, point.lon)
  return <>
    <div className="aiws-map-tiles" aria-hidden="true">
      {visibleTiles(camera, size).map((tile) => (
        <img key={tile.key} src={tileUrl(template, tile.z, tile.x, tile.y)} alt="" draggable={false} decoding="async" referrerPolicy="strict-origin-when-cross-origin"
          style={{ left: tile.left, top: tile.top, width: tile.size, height: tile.size }} onError={(e) => { e.currentTarget.style.visibility = 'hidden' }} />
      ))}
    </div>
    {pin && point && <span className="aiws-point-pin" style={{ left: pin.x, top: pin.y }} data-testid={preview ? undefined : 'aiws-point-pin'}
      data-point={`${point.lat.toFixed(6)},${point.lon.toFixed(6)}`}><MapPin size={30} aria-hidden="true" /></span>}
    <div className="aiws-map-credit" title={t('aiworkspace.map.attributionTitle')}><a href={OSM_COPYRIGHT_URL} target="_blank" rel="noopener noreferrer">{OSM_ATTRIBUTION}</a></div>
  </>
}

export function PointPreview({ point, testId }: { point: LatLon; testId: string }) {
  const { setView, size } = usePointViewport()
  return <div ref={setView} className="aiws-point-preview" data-testid={testId} data-point={`${point.lat.toFixed(6)},${point.lon.toFixed(6)}`}>
    {size.w > 0 && size.h > 0 && <PointLayers camera={{ ...point, zoom: 15 }} size={size} point={point} preview />}
  </div>
}

export function PointPicker({ initial, places = NO_PLACES, title, onUse, onCancel }: PointPickerProps) {
  const { t } = useAiwsText()
  const phone = usePhone()
  useOverlayMounted()
  useMobileBackHandler(phone ? onCancel : null)
  const { view, setView, size } = usePointViewport()
  const [cam, setCam] = useState<Camera | null>(null)
  const [point, setPoint] = useState<LatLon | null>(initial)
  const [typed, setTyped] = useState(() => pointText(initial?.lat, initial?.lon))
  const [problem, setProblem] = useState<string | null>(null)
  const [locating, setLocating] = useState(false)
  const locationRequest = useRef(0)
  const drag = useRef<{ id: number; x: number; y: number; cam: Camera; moved: boolean } | null>(null)
  // the first camera: the pair the form has, else every place shown, else the world
  const camera = useMemo<Camera | null>(() => cam ?? (size.w && size.h ? (initial ? { ...initial, zoom: 15 } : places.length ? fitCamera(places, size) : WORLD_CAMERA) : null), [cam, size, initial, places])
  const place = (next: LatLon) => {
    locationRequest.current++
    setLocating(false)
    setPoint(next)
    setTyped(pointText(next.lat, next.lon))
    setProblem(null)
  }
  const center = (next: LatLon) => {
    place(next)
    setCam((old) => ({ ...next, zoom: Math.max(old?.zoom ?? 15, 15) }))
  }
  const paste = (event: ClipboardEvent<HTMLInputElement>) => pastePoint(event, next => {
    if (next) center(next)
    else setProblem(t('aiworkspace.table.form.pointPaste'))
  })

  useEffect(() => {
    if (!view || !camera) return
    const onWheel = (event: WheelEvent) => {
      event.preventDefault()
      const box = view.getBoundingClientRect()
      setCam(zoomCamera(camera, size, camera.zoom + (event.deltaY < 0 ? 0.5 : -0.5), { x: event.clientX - box.left, y: event.clientY - box.top }))
    }
    view.addEventListener('wheel', onWheel, { passive: false })
    return () => view.removeEventListener('wheel', onWheel)
  }, [view, camera, size])

  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!camera || (event.target as Element).closest('button, a, input')) return
    event.currentTarget.setPointerCapture(event.pointerId)
    drag.current = { id: event.pointerId, x: event.clientX, y: event.clientY, cam: camera, moved: false }
  }
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    const d = drag.current
    if (!d || d.id !== event.pointerId) return
    const [dx, dy] = [event.clientX - d.x, event.clientY - d.y]
    if (!d.moved && Math.hypot(dx, dy) < (event.pointerType === 'touch' ? SLOP.touch : SLOP.mouse)) return
    d.moved = true
    setCam(panCamera(d.cam, dx, dy))
  }
  const onPointerUp = (event: ReactPointerEvent<HTMLDivElement>, cancelled: boolean) => {
    const d = drag.current
    if (!d || d.id !== event.pointerId) return
    drag.current = null
    if (cancelled || d.moved || !view) return
    const box = view.getBoundingClientRect()
    place(pointAt(d.cam, size, event.clientX - box.left, event.clientY - box.top))
  }
  const typeAt = (next: { lat: string; lon: string }) => {
    locationRequest.current++
    setLocating(false)
    setTyped({ ...next, half: false })
    const parsed = parsePoint(next.lat, next.lon)
    if (!parsed.ok) { setPoint(null); setProblem(parsed.reason === 'both' ? null : t('aiworkspace.table.form.pointRange')); return }
    setProblem(null)
    setPoint(parsed.point)
    if (parsed.point && camera) setCam({ ...parsed.point, zoom: camera.zoom })
  }
  // the device is asked only when its button is pressed; a refusal leaves the map, the typed pair and the pin as they are
  const here = () => {
    const geo = window.isSecureContext ? navigator.geolocation : undefined
    if (!geo?.getCurrentPosition) { setProblem(t(window.isSecureContext ? 'aiworkspace.map.locationUnsupported' : 'aiworkspace.map.locationInsecure')); return }
    const request = ++locationRequest.current
    setLocating(true)
    geo.getCurrentPosition(({ coords }) => {
      if (request === locationRequest.current) center({ lat: coords.latitude, lon: coords.longitude })
    }, ({ code }) => {
      if (request !== locationRequest.current) return
      setLocating(false)
      setProblem(t(code === 1 ? 'aiworkspace.map.locationDenied' : code === 3 ? 'aiworkspace.map.locationTimeout' : 'aiworkspace.map.locationUnavailable'))
    }, { enableHighAccuracy: true, maximumAge: 0, timeout: 15000 })
  }
  const zoom = (by: number) => { if (camera) setCam(zoomCamera(camera, size, Math.max(MIN_ZOOM, Math.min(MAX_ZOOM, camera.zoom + by)))) }
  const host = useWorkspaceRoot()
  return createPortal(
    <div className={`aiws-point-picker${phone ? ' is-phone' : ''}`} role="dialog" aria-modal="true" aria-label={title} data-testid="aiws-point-picker"
      onKeyDown={(event) => { if (event.key === 'Escape') { event.stopPropagation(); onCancel() } }} onPointerDown={(event) => event.stopPropagation()}>
      <div className="aiws-point-picker-head">
        <MapPin size={16} aria-hidden="true" /><b>{title}</b>
        <button type="button" autoFocus className="aiws-table-btn" aria-label={t('aiworkspace.common.cancel')} title={t('aiworkspace.common.cancel')} data-testid="aiws-point-picker-cancel" onClick={onCancel}><X size={18} aria-hidden="true" /></button>
      </div>
      <div ref={setView} className="aiws-map-view is-picking" data-testid="aiws-point-picker-map" data-center={camera ? `${camera.lat.toFixed(5)},${camera.lon.toFixed(5)}` : undefined}
        onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={(e) => onPointerUp(e, false)} onPointerCancel={(e) => onPointerUp(e, true)}>
        {camera && <PointLayers camera={camera} size={size} point={point} />}
        {camera && places.map((p, index) => {
          const at = screenPoint(camera, size, p.lat, p.lon)
          return at.x < 0 || at.y < 0 || at.x > size.w || at.y > size.h ? null : <span key={index} className="aiws-point-other" style={{ left: at.x, top: at.y }} title={p.title} />
        })}
        <div className="aiws-map-tools">
          <div className="aiws-map-zoom">
            <button type="button" className="aiws-map-btn" aria-label={t('aiworkspace.map.zoomIn')} title={t('aiworkspace.map.zoomIn')} onClick={() => zoom(1)}><Plus size={16} aria-hidden="true" /></button>
            <button type="button" className="aiws-map-btn" aria-label={t('aiworkspace.map.zoomOut')} title={t('aiworkspace.map.zoomOut')} onClick={() => zoom(-1)}><Minus size={16} aria-hidden="true" /></button>
          </div>
          <button type="button" className="aiws-map-btn" aria-label={t('aiworkspace.table.form.here')} title={t('aiworkspace.table.form.here')} aria-busy={locating} data-testid="aiws-point-picker-here" onClick={here}><Locate size={15} aria-hidden="true" /></button>
        </div>
      </div>
      <div className="aiws-point-picker-foot">
        <label>{t('aiworkspace.table.form.lat')}<input inputMode="decimal" value={typed.lat} data-testid="aiws-point-picker-lat" onPaste={paste} onChange={(e) => typeAt({ lat: e.target.value, lon: typed.lon })} /></label>
        <label>{t('aiworkspace.table.form.lon')}<input inputMode="decimal" value={typed.lon} data-testid="aiws-point-picker-lon" onPaste={paste} onChange={(e) => typeAt({ lat: typed.lat, lon: e.target.value })} /></label>
        {problem && <span className="aiws-error" role="alert">{problem}</span>}
        <span className="aiws-point-picker-actions">
          <button type="button" onClick={onCancel}>{t('aiworkspace.common.cancel')}</button>
          <button type="button" className="is-primary" disabled={!point} data-testid="aiws-point-picker-use" onClick={() => { if (point) onUse(point) }}>{t('aiworkspace.table.form.usePoint')}</button>
        </span>
      </div>
    </div>,
    host,
  )
}
