/* The official map control's body (官网京都故事 TODO T19, T20): the places of the bound place tables (`places`,
 * `buckyos.place@1`) as pins on a slippy map of raster tiles — OpenStreetMap's unless the instance names others —
 * drawn by this control alone (no map library; the arithmetic is the shared module's, controls/map.ts).
 *
 *   moving      drag (a finger or the mouse) pans; the wheel, a pinch, a double tap and + / − zoom; ⤢ fits the places
 *   showing     a pin per place with a location, numbered in its day's order and coloured by day, a line joining a
 *               day's places in that order; all days or one; the places without a location are listed under the map
 *   a place     tap its pin: its details with "Navigate here", edit, set its location on the map, copy its link, delete
 *   a day       "Navigate in order" hands the day's places to Google Maps — in consecutive links when there are more
 *               stops than one link takes, each starting where the last ended
 *   adding      + then tap the map: name it; it joins the day shown, at the end
 *
 * The tiles follow the OpenStreetMap Tile Usage Policy: only those in view are fetched (no prefetching, no bulk or
 * offline download), as plain images the browser caches as the server says and sends with the page's referrer,
 * straight from the tile server (no proxy); the credit is always shown at the bottom right. A printed page has no
 * tiles: it lists the places by day. The day shown and whether lines are drawn are the person's (`block:<id>/view`);
 * the camera is the session's. */

import { LoadingOrb } from '../../../../../components/LoadingOrb'
import { useDiscussionRecords, rememberPosition } from '../../notes/scope'
import { useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type FormEvent, type PointerEvent as ReactPointerEvent } from 'react'
import { Ellipsis, Expand, Footprints, Locate, LocateFixed, MapPin, Minus, Navigation, Plus, Route, Spline, Table2, Undo2, X } from 'lucide-react'
import { instantiate, type ProjectedNode } from '@controls/projection'
import {
  dayGroups, mapDayFilter, projectStops, unreferencedPlaces, fitCamera, MAX_ZOOM, MIN_ZOOM, navigateHere, navigationLegs, navigationProvider, OSM_ATTRIBUTION, OSM_COPYRIGHT_URL, panCamera, PIN_SIZE, PIN_TEMPLATE,
  isSubactivity, located, mapRoutes, placeItem, PLACE_SCHEMA_ID, PLACES_BINDING, pointAt, routeGeometry, screenPoint, segmentPoints, tileTemplate, tileUrl, TRAVEL_MODES, visibleTiles, walkingTotal, withDayWalks, zoomCamera,
  type Camera, type DayGroup, type LatLon, type MapRoute, type NavPlatform, type NavStop, type TravelMode,
} from '@controls/map'
import { placeDetailConfig } from '@controls/placeDetail'
import { resolveForm } from '@controls/tabledefs'
import { selectedStops, stopFields, textOf } from '@controls/stops'
import { boundIds, relativeDayNumber, resolveRelDate, newRecordId, orderKeyBetween, setValuesOps, type Json as SdkJson } from 'buckyos'
import { describeError } from '../../../api/session'
import type { Json, Operation } from '../../../api/types'
import { printPackage } from '../../../print/renderer/assets'
import { useEntity, useReadOnlyReason, useStore, useWorkspaceUi, useWriteAccess } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { openBlockMenu } from '../../blockui/bus'
import { PublishActions } from '../../blockui/PublishActions'
import { UnboundSource } from '../data/BindDialogs'
import { bindControl } from '../data/binding'
import { DATA_COLORS } from '../data/colors'
import { anchorOf, ControlMenu, ControlPanel, type AnchorRect, type MenuItem } from '../data/ControlPopover'
import { bindDialogs } from '../data/dialogBus'
import { openControlPage, requestRecordFocus, useRecordFocus, type RecordFocus } from '../data/focus'
import { localPoint, LONG_PRESS_MS, type Point } from '../data/gestures'
import { registerControlKeys } from '../data/keys'
import { paint, projectedAt, ProjectedView } from '../data/ProjectedView'
import { MapStickers } from '../schedule/LinkedPhotos'
import { useMapPresentation, useMapView } from '../schedule/state'
import { paramExpression, useViewParams } from '../schedule/params'
import { FullscreenInsets, noFullscreenInsets, showFullscreen } from '../../canvas/fullscreen'
import { ReadingContext, readingTarget } from '../../canvas/reading'
import { optionToken } from '../../statusLook'
import { RecordNotes } from '../../notes/Targets'
import { insertRecordOp, missingRecordFields } from '../../table/insert'
import { titleFieldOf } from '../../table/model'
import { notifyPlaceAdded } from '../../table/placePaste'
import { TableRecordPanel, type RecordPanelState } from '../../table/RecordPanel'
import { outcomeReason } from '../../table/TableTree'
import { useRecordSets, useProjectedRecords, useRecords } from '../data/records'
import { useControlView } from '../data/viewState'
import { submitData } from '../data/write'
import { controlInputProps, type ControlBodyProps } from '../registry'
import { groupLabel, optionLabel, PlaceDetail, PlaceRows, placeTitle, VisitPins, type Place } from './PlaceDetail'
import { fitVisits, nearbyGroups, underTools, visitLayout, visitTools } from './visitLayout'
import { RouteLines } from './RouteLines'
import { RoutePanel, RouteRows } from './RoutePanel'
import { LocationPanel, LocationPins, type LocationPanelState } from './SharedLocations'
import { useMapLocations } from './useMapLocations'
import { useWalkingRoutes } from './useWalkingRoutes'
import { walkingSummary } from './walkingText'
import './map.css'

interface MapView extends Record<string, Json | undefined> {
  /** The day shown: `all`, a day number, a date (`YYYY-MM-DD`, places with only a date) or `none` (not planned). */
  day: Json
  lines: boolean
  show_unreferenced: boolean
}
const MAP_VIEW_KEYS = ['day', 'lines', 'show_unreferenced'] as const
const DEFAULT_VIEW: MapView = { day: 'all', lines: true, show_unreferenced: false }
/** Days take the first seven colours of the host's palette (its eighth is grey: places not planned). */
const DAY_COLORS = DATA_COLORS.slice(0, 7)
const UNPLANNED_COLOR = '#6b7280'
const HEX = /^#[0-9a-fA-F]{6}$/
const MOUSE_SLOP = 4
const TOUCH_SLOP = 8
const DOUBLE_TAP_MS = 320
const MAP_CONTROLS = 'button, a, input, .aiws-map-credit, .aiws-map-tools, .aiws-map-banner'

type Popover =
  | LocationPanelState
  | { kind: 'detail'; key: string; record?: string; anchor: AnchorRect }
  | { kind: 'menu' | 'new'; at: LatLon; anchor: AnchorRect }
  | { kind: 'record'; sourceId: string; state: RecordPanelState; starts?: Record<string, Json> }
  | { kind: 'legs'; group: string; anchor: AnchorRect }
  | { kind: 'routes'; anchor: AnchorRect }
  | { kind: 'unlocated'; anchor: AnchorRect }

type Picking = { kind: 'new' } | { kind: 'locate'; key: string }

type Gesture =
  | { kind: 'press'; start: Point; cam: Camera; hit: { item: string } | null; touch: boolean; panning: boolean }
  | { kind: 'pinch'; dist: number; mid: Point; cam: Camera }

let edits = 0
const nextEdit = () => ++edits
const round6 = (v: number) => Math.round(v * 1e6) / 1e6

const dayValue = (g: DayGroup): Json => (g.day !== null ? g.day : g.date ?? 'none')

/** Where a navigation link opens: the limits of a phone's (or a tablet's) browser, else a computer's. */
function navPlatform(phone: boolean, pointerType: 'mouse' | 'touch'): NavPlatform {
  if (phone || pointerType === 'touch') return 'mobile'
  if (typeof navigator !== 'undefined' && /Android|iPhone|iPad|iPod|Mobile/i.test(navigator.userAgent)) return 'mobile'
  if (typeof window !== 'undefined' && window.matchMedia?.('(pointer: coarse)').matches) return 'mobile'
  return 'desktop'
}

const refOf = (entity_id: string, record_id: string) => ({ entity_id, selector: { kind: 'table_record' as const, record_id } })
const samePlace = (a: Pick<Place, 'id' | 'sourceId'>, b: Place) => a.sourceId === b.sourceId && a.id === b.id
const stopOf = (p: Place): NavStop => ({ lat: p.lat, lon: p.lon, address: p.address, title: p.title })

export function MapBody({ containerId, mode, active, size, host, pointerType, phone }: ControlBodyProps) {
  const text = useAiwsText()
  const { t, intl } = text
  const store = useStore()
  const ui = useWorkspaceUi()
  const reading = useContext(ReadingContext)
  const container = useEntity(containerId)
  const readOnlyNow = useReadOnlyReason()
  const ctl = useControlView<MapView>(containerId, DEFAULT_VIEW, MAP_VIEW_KEYS)
  const view = ctl.view
  const config = useMemo(() => (container?.config ?? {}) as Record<string, Json>, [container?.config])
  const printing = printPackage() !== null
  const template = tileTemplate(config.tile_url)
  const ownTiles = template !== tileTemplate(undefined)
  const travelMode = TRAVEL_MODES.includes(config.travel_mode as TravelMode) ? config.travel_mode as TravelMode : undefined
  const platform = navPlatform(phone, pointerType)
  const dateFmt = useMemo(() => new Intl.DateTimeFormat(intl, { month: 'short', day: 'numeric', weekday: 'short', timeZone: 'UTC' }), [intl])

  // ---- the places
  const bindings = useMemo(() => container?.bindings ?? {}, [container?.bindings])
  const sourceIds = useMemo(() => boundIds(bindings[PLACES_BINDING]), [bindings])
  const { sets, snapshots } = useRecordSets(sourceIds, container)
  const stopsId = boundIds(bindings.stops)[0]
  const choicesId = boundIds(bindings.choices)[0]
  const schedule = useMapView(container, stopsId)
  const lists = config.selection_list as { source?: { entity_id?: string }; field: string; param: string; description: string; title: string; empty: string; preview?: string } | undefined
  const listSource = lists?.source?.entity_id
  const { snapshot: collections } = useRecords(listSource)
  const preferences = useViewParams(lists ? containerId : undefined)
  const listField = lists?.field ?? ''
  const focusId = lists && preferences.values[lists.param]
  const chosenIds = (collections.rows.find(r => r.record_id === focusId) ?? collections.rows[0])?.values[listField]
  const chosen = new Set(Array.isArray(chosenIds) ? chosenIds : [])
  const insets = useContext(FullscreenInsets)
  const phoneOverview = !printing && phone && host === 'page' && config.phone_overview === true
  const fieldMap = useMemo(() => {
    const fields = stopFields(config.stop_fields)
    if (phoneOverview && textOf(config.phone_prepare_walks)) fields.prepare_walks = textOf(config.phone_prepare_walks)
    return fields
  }, [config.stop_fields, config.phone_prepare_walks, phoneOverview])
  const ordered = !!stopsId && !!fieldMap.view_order
  const overview = phoneOverview && ordered
  const sharing = useMapLocations(containerId, !printing && !overview && sourceIds.length > 0)
  const { locations } = sharing
  const presentation = useMapPresentation(overview ? containerId : undefined)
  const { current: currentRecord, travel, colors: dayColors } = presentation ?? {}
  const dayParam = overview && paramExpression(config.day) ? config.day.$param : undefined
  const params = dayParam ? { ...schedule.preset.params, [dayParam]: schedule.params.definitions.find(d => d.id === dayParam)?.all_value ?? 'all' } : schedule.preset.params
  const visits = useProjectedRecords(schedule.error || schedule.loading ? undefined : stopsId, schedule.tableId, schedule.preset.filter, container, params)
  const withExtras = !overview && view.show_unreferenced === true && !schedule.filtered && !schedule.loading && !schedule.error && !visits.loading && !visits.error
  const { snapshot: unfiltered } = useRecords(overview || (withExtras && schedule.listId) ? stopsId : undefined)
  const { snapshot: choices } = useRecords(choicesId, container)
  const paletteId = ordered && fieldMap.route_param ? textOf(schedule.params.values[fieldMap.route_param]) : ''
  const { snapshot: palette } = useRecords(paletteId ? boundIds(bindings.palette)[0] : undefined, container)
  const chosenColor = textOf(palette.rows.find(row => row.record_id === paletteId)?.values[fieldMap.route_color])
  const routeColor = ordered ? [chosenColor, fieldMap.default_color].find(color => HEX.test(color)) : undefined
  const available = useMemo(() => {
    const out: Place[] = []
    for (const id of sourceIds) for (const row of snapshots.get(id)?.rows ?? []) out.push({ ...placeItem(row.record_id, row.values, fieldMap), key: `${id}/${row.record_id}`, sourceId: id, row })
    return out
  }, [sourceIds, snapshots, fieldMap])
  const projection = useMemo(() => stopsId ? projectStops(available, visits.rows, choices.rows, stopsId, choicesId ?? '', fieldMap,
    date => relativeDayNumber('date', date, { base: visits.base }), date => resolveRelDate(date, { base: visits.base }),
    overview ? { day: schedule.day, current: currentRecord, travel, colors: dayColors } : undefined) : null,
    [available, stopsId, visits, choices.rows, choicesId, fieldMap, overview, schedule.day, currentRecord, travel, dayColors])
  const places = useMemo(() => {
    if (!projection) return available
    const all = schedule.listId ? unfiltered : visits
    if (!withExtras || all.loading || all.error || !all.fields.some(f => f.field_id === fieldMap.place && f.ref_purpose === 'record')) return projection.places
    const extras = unreferencedPlaces(available, all.rows, fieldMap.place, fieldMap)
    return [...projection.places, ...extras.filter(p => !projection.visits.has(p.key))]
  }, [available, projection, fieldMap, withExtras, unfiltered, visits, schedule.listId])
  const byKey = useMemo(() => new Map((overview ? [...available, ...places] : places).map(p => [p.key, p])), [overview, available, places])
  const candidates = useMemo(() => {
    if (!overview || !stopsId || unfiltered.loading || unfiltered.error || choices.loading || choices.error) return []
    const all = selectedStops(unfiltered.rows, choices.rows, stopsId, choicesId ?? '', fieldMap.choice, fieldMap.selected)
    return unreferencedPlaces(available, all.filter(row => !isSubactivity(row)), fieldMap.place, fieldMap)
  }, [overview, stopsId, unfiltered.rows, unfiltered.loading, unfiltered.error, choices.rows, choices.loading, choices.error, choicesId, fieldMap, available])
  const groups = useMemo(() => projection?.routes ?? dayGroups(places), [places, projection])
  const colorConfig = config.colors
  const colors = useMemo(() => {
    const set = (colorConfig ?? {}) as Record<string, Json>
    const own = (k: string) => (typeof set[k] === 'string' && HEX.test(set[k] as string) ? set[k] as string : null)
    const out = new Map<string, string>()
    let dated = 0
    for (const g of groups) {
      if (g.places[0]?.visit) out.set(g.key, g.places[0].visit.color)
      else if (routeColor) out.set(g.key, routeColor)
      else if (g.day !== null) out.set(g.key, own(String(g.day)) ?? DAY_COLORS[((projection ? dated++ : g.day - 1) + DAY_COLORS.length) % DAY_COLORS.length])
      else if (g.date) out.set(g.key, own(g.date) ?? DAY_COLORS[dated++ % DAY_COLORS.length])
      else out.set(g.key, UNPLANNED_COLOR)
    }
    return out
  }, [groups, colorConfig, projection, routeColor])
  /** Each place's day and its number in it (1, 2, … in order; none when not planned). */
  const placing = useMemo(() => {
    const out = new Map<string, { group: string; number: string }>()
    for (const g of groups) g.places.forEach((p, i) => {
      if (!out.has(p.key)) out.set(p.key, { group: g.key, number: g.key ? String(i + 1) : '' })
    })
    return out
  }, [groups])
  const colorTokenOf = (p: Place) => {
    if (lists) return chosen.has(p.id) ? '#08796a' : '#89969c'
    if (p.visit) return p.visit.color
    if (ordered) {
      const field = snapshots.get(p.sourceId)?.fields.find(f => f.field_id === 'category')
      return optionToken(field?.options?.find(o => o.option_id === p.category)?.color) ?? UNPLANNED_COLOR
    }
    return colors.get(placing.get(p.key)?.group ?? '') ?? UNPLANNED_COLOR
  }
  const colorOf = (p: Place) => paint(colorTokenOf(p)) ?? UNPLANNED_COLOR
  const numberOf = (p: Place) => lists ? (chosen.has(p.id) ? '✓' : '') : p.visit ? String(p.visit.dayNumber) : placing.get(p.key)?.number ?? (projection?.visits.has(p.key) ? '?' : '')
  const requested = projection || lists ? null : mapDayFilter(view.day)
  const filter = requested !== null && groups.some((g) => g.key === requested) ? requested : null
  const shownGroups = useMemo(() => (filter === null ? groups : groups.filter((g) => g.key === filter)), [groups, filter])
  const routes = useMemo(() => {
    if (ordered && projection) return projection.segments
    const list = projection ? [] : mapRoutes(config.routes, places)
    return travelMode === 'walking' ? withDayWalks(list, groups) : list
  }, [config.routes, places, groups, travelMode, projection, ordered])
  const visibleRoutes = useMemo(() => filter === null || printing ? routes : routes.filter((r) => r.group === filter), [routes, filter, printing])
  const showLines = !lists && (overview || view.lines !== false)
  const shownPlaces = useMemo(() => {
    if (filter === null) return places
    const stops = new Set(visibleRoutes.flatMap((r) => r.segments.map((s) => s.to)))
    return places.filter((p) => placing.get(p.key)?.group === filter || stops.has(p))
  }, [filter, places, placing, visibleRoutes])
  useDiscussionRecords(containerId, () => [
    ...shownPlaces.map((p): [string, string] => [p.sourceId, p.id]),
    ...(stopsId ? (overview && projection ? [...projection.confirmed] : visits.rows).map((r): [string, string] => [stopsId, r.record_id]) : []),
  ])
  const shownLocated = useMemo(() => shownPlaces.filter((p) => located(p)), [shownPlaces])
  const unlocated = useMemo(() => shownPlaces.filter((p) => !located(p)), [shownPlaces])

  // ---- what may be written
  const capsOf = (sourceId: string) => store.outline.get(sourceId)?.capabilities ?? []
  const writable = (sourceId: string) => !readOnlyNow && mode !== 'presentation_edit' && capsOf(sourceId).includes('update')
  const noWrite = readOnlyNow ?? (mode === 'presentation_edit' ? t('aiworkspace.datactl.notHere') : t('aiworkspace.datactl.noUpdate'))
  const mainSource = sourceIds[0] as string | undefined
  const target = useEntity(mainSource ?? '')
  const access = useWriteAccess(target, target?.capabilities.includes('update') ? 'update' : 'append')
  const placeTable = mainSource ? snapshots.get(mainSource) : undefined
  const dataMode = placeTable?.tablePayload?.data_mode
  const canAdd = !overview && mode !== 'presentation_edit' && access.editable && !target?.deleted && !target?.degraded &&
    placeTable?.schemaId === PLACE_SCHEMA_ID && (!dataMode || dataMode === 'embedded')
  const canBind = !readOnlyNow && mode !== 'presentation_edit' && (container?.capabilities ?? []).includes('update')

  // ---- session state
  const [selected, setSelected] = useState<string | null>(null)
  const [popover, setPopover] = useState<Popover | null>(null)
  const presenter = placeDetailConfig(config.place_detail).presenter
  const prepareLabel = fieldMap.prepare_walks || (presenter && textOf(config.phone_prepare_walks))
  const editor = ordered && fieldMap.walk && prepareLabel && writable(stopsId) && !printing
    ? { source: stopsId, fields: fieldMap, rows: visits.rows, places: available } : undefined
  const { planned: shownRoutes, retry, prepare, prepareOne, usesPublicRouting } = useWalkingRoutes(visibleRoutes, !printing && (showLines || popover?.kind === 'routes'), editor)
  const walks = useMemo(() => walkingTotal(shownRoutes.flatMap((r) => r.segments)), [shownRoutes])
  const [picking, setPicking] = useState<Picking | null>(null)
  const [pendingDetail, setPendingDetail] = useState<string | null>(null)
  const [panning, setPanning] = useState(false)
  const rootRef = useRef<HTMLDivElement>(null)
  const [viewEl, setViewEl] = useState<HTMLDivElement | null>(null)
  const [viewSize, setViewSize] = useState(() => ({ w: Math.max(120, size.w - 2), h: Math.max(120, size.h - 48) }))
  useLayoutEffect(() => {
    if (!viewEl) return
    const update = () => setViewSize((s) => (viewEl.clientWidth && viewEl.clientHeight && (s.w !== viewEl.clientWidth || s.h !== viewEl.clientHeight) ? { w: viewEl.clientWidth, h: viewEl.clientHeight } : s))
    update()
    const observer = new ResizeObserver(update)
    observer.observe(viewEl)
    return () => observer.disconnect()
  }, [viewEl])

  // ---- the camera: fitted to the places shown until the person moves it (per day shown)
  const point = lists?.preview && preferences.values[lists.preview]
  const [lat, lon] = typeof point === 'string' && point ? point.split(',').map(Number) : []
  const preview = Number.isFinite(lat) && Number.isFinite(lon) && Math.abs(lat) <= 90 && Math.abs(lon) <= 180
  const filterKey = preview ? 'preview:' + point : projection ? schedule.paramKey : filter ?? '*'
  const mapPins = useMemo(() => [...shownLocated, ...locations], [shownLocated, locations])
  const fitPoints = useMemo(() => {
    if (!showLines) return mapPins
    const points = shownRoutes.flatMap(r => r.segments.flatMap(s => typeof s.walk === 'object' ? routeGeometry(s) : segmentPoints(s)))
    if (overview && projection) for (const { start, end } of projection.arrows) points.push(start, end)
    return points.length ? [...mapPins, ...points] : mapPins
  }, [showLines, shownRoutes, mapPins, overview, projection])
  const tools = useMemo(() => overview ? visitTools(viewSize, insets) : undefined, [overview, viewSize, insets])
  const fitted = useMemo(() => tools ? fitVisits(fitPoints, viewSize, insets, tools)
    : fitCamera(fitPoints, viewSize, { padding: phone ? 40 : 56, maxZoom: 16 }), [fitPoints, viewSize, phone, tools, insets])
  const [moved, setMoved] = useState<{ filter: string; cam: Camera } | null>(null)
  const cam = moved && moved.filter === filterKey ? moved.cam : preview ? { lat, lon, zoom: 15 } : fitted
  const moveTo = (next: Camera) => setMoved({ filter: filterKey, cam: next })
  const requestedStop = overview && insets === noFullscreenInsets ? undefined : schedule.selected
  const focus = overview && requestedStop?.from === 'extension' ? requestedStop.focus : undefined
  const focusedPlace = focus && focus.record === requestedStop?.record
    ? places.find(p => p.visit?.number === focus.number && p.visit.records.includes(focus.record)) : undefined
  const requestedPlace = focusedPlace ?? (requestedStop ? projection?.targets.get(requestedStop.record) : undefined)
  const [locatedStop, setLocatedStop] = useState<typeof requestedStop>()
  const [priorKey, setPriorKey] = useState(filterKey)
  if (priorKey !== filterKey) {
    setPriorKey(filterKey)
    if (overview) { setMoved(null); setPendingDetail(null) }
    setSelected(null)
    setPicking(null)
    setPopover(null)
  }
  if (requestedStop && requestedStop !== locatedStop && requestedPlace) {
    setLocatedStop(requestedStop)
    setSelected(requestedPlace.key)
    if (overview && requestedStop.from === 'extension') setPendingDetail(requestedPlace.key)
    if (located(requestedPlace) && requestedStop.from !== 'map') {
      if (!overview) moveTo({ lat: requestedPlace.lat, lon: requestedPlace.lon, zoom: Math.max(cam.zoom, 15) })
      else if (tools && moved?.filter === filterKey) {
        const point = screenPoint(cam, viewSize, requestedPlace.lat, requestedPlace.lon)
        if (underTools(point, tools) || point.x < insets.left + 22 || point.x > viewSize.w - insets.right - 22 ||
          point.y < insets.top + 22 || point.y > viewSize.h - insets.bottom - 22) setMoved(null)
      }
    }
  }
  const zoomAt = (delta: number, at?: Point) => moveTo(zoomCamera(cam, viewSize, Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, cam.zoom + delta)), at))
  const fit = () => {
    setMoved(null)
    if (overview && selected && !byKey.get(selected)?.visit) setSelected(null)
  }
  const camRef = useRef(cam)
  const cameraActions = useRef({ zoomAt, moveTo })
  useLayoutEffect(() => { camRef.current = cam; cameraActions.current = { zoomAt, moveTo } })

  const [deviceLocation, setDeviceLocation] = useState<LatLon | 'pending' | null>(null)
  const [locationError, setLocationError] = useState<string | null>(null)
  const locating = deviceLocation === 'pending'
  const fitLabel = t(overview ? 'aiworkspace.map.fitItinerary' : 'aiworkspace.map.fit')
  const locationLabel = locating ? t('aiworkspace.map.locating') : t('aiworkspace.map.showLocation')
  const showLocation = (anchor: AnchorRect) => {
    if (locating) return
    setPicking(null)
    setPopover(null)
    const fail = (key: string) => {
      setDeviceLocation(null)
      setLocationError(key)
    }
    if (!window.isSecureContext) return fail('aiworkspace.map.locationInsecure')
    try {
      const geo = navigator.geolocation
      if (!geo?.getCurrentPosition) return fail('aiworkspace.map.locationUnsupported')
      setLocationError(null)
      setDeviceLocation('pending')
      geo.getCurrentPosition(({ coords }) => {
        const point = { lat: coords.latitude, lon: coords.longitude }
        rememberPosition(store, point)
        setDeviceLocation(point)
        cameraActions.current.moveTo({ ...point, zoom: Math.max(camRef.current.zoom, 15) })
        if (sharing.canShare) setPopover({ kind: 'shareLocation', point, anchor })
      }, ({ code }) => {
        if (code === 1) fail('aiworkspace.map.locationDenied')
        else if (code === 3) fail('aiworkspace.map.locationTimeout')
        else fail('aiworkspace.map.locationUnavailable')
      }, { enableHighAccuracy: true, maximumAge: 0, timeout: 15000 })
    } catch {
      fail('aiworkspace.map.locationUnavailable')
    }
  }

  // the wheel zooms the map (the canvas leaves an event the map took)
  useEffect(() => {
    if (!viewEl || !active || printing) return
    const onWheel = (event: WheelEvent) => {
      event.preventDefault()
      const dy = event.deltaMode === 1 ? event.deltaY * 32 : event.deltaMode === 2 ? event.deltaY * 400 : event.deltaY
      cameraActions.current.zoomAt(-dy * (event.ctrlKey ? 0.01 : 0.0025), localPoint(viewEl, event.clientX, event.clientY))
    }
    viewEl.addEventListener('wheel', onWheel, { passive: false })
    return () => viewEl.removeEventListener('wheel', onWheel)
  }, [viewEl, active, printing])

  // ---- writes
  const write = (sourceId: string, label: string, operations: SdkJson[], extra: { overlay?: Record<string, Record<string, Json | undefined>>; removed?: string[] } = {}) =>
    submitData(store, sets.get(sourceId) ?? null, { editId: `map:${sourceId}:${nextEdit()}`, label, operations: operations as unknown as Operation[], ...extra })
  const locate = (p: Place, at: LatLon) => {
    if (!writable(p.sourceId)) { store.notify('info', noWrite); return }
    const lat = round6(at.lat), lon = round6(at.lon)
    void write(p.sourceId, t('aiworkspace.map.locateOne', { title: placeTitle(t, p) }), setValuesOps(p.sourceId, p.row as never, { lat, lon }), { overlay: { [p.id]: { lat, lon } } })
    setSelected(p.key)
  }
  const openPlaceForm = (recordId?: string) => {
    if (!mainSource) return
    setPicking(null)
    setPopover({ kind: 'record', sourceId: mainSource, state: recordId ? { kind: 'edit', recordId } : { kind: 'new', focusPaste: true } })
  }
  const insertPlace = async (recordId: string, values: Record<string, Json>, addTo?: string) => {
    if (!mainSource || !canAdd) throw new Error(noWrite)
    const operations: Operation[] = [insertRecordOp(mainSource, placeTable.fields, recordId, values)]
    if (addTo) {
      const row = collections.rows.find(r => r.record_id === addTo)
      if (!row || !listSource || !writable(listSource)) throw new Error(noWrite)
      const ids = row.values[listField] ?? []
      if (!Array.isArray(ids)) throw new Error(t('aiworkspace.map.invalidBindings'))
      operations.push({ op: 'table.set_values', source_id: listSource, values: [
        { record_id: addTo, field_id: listField, value: [...new Set([...ids, recordId])], expect: { rev: row.revs[listField] ?? 0 } },
      ] })
    }
    const outcome = await store.submit({
      editId: `record:${mainSource}:${recordId}`, label: t('aiworkspace.map.addOne', { title: String(values.title) }),
      operations,
    })
    if (outcome.status === 'accepted' || outcome.status === 'saved_locally') {
      if (!container?.binding_selectors?.[mainSource]) sets.get(mainSource)?.inserted(recordId, values, outcome.status === 'accepted' ? outcome.seq : outcome.provisional_seq)
      setSelected(`${mainSource}/${recordId}`)
    }
    return outcome
  }
  const addPlace = async (recordId: string, title: string, at: LatLon, note?: string, addTo?: string) => {
    const group = filter !== null && filter !== '' ? groups.find((g) => g.key === filter) : undefined
    const values: Record<string, Json> = { title, lat: round6(at.lat), lon: round6(at.lon) }
    if (note && lists?.description) values[lists.description] = note
    if (group) {
      if (group.day !== null) values.day = group.day
      else if (group.date) values.date = group.date
      const last = group.places.map((p) => p.order).filter((o): o is string => o !== null).reduce<string | null>((m, o) => (m === null || o > m ? o : m), null)
      values.order = orderKeyBetween(last, null)
    }
    if (mainSource && canAdd && missingRecordFields(store.core, placeTable.fields, PLACE_SCHEMA_ID, values).length) {
      setPopover({ kind: 'record', sourceId: mainSource, state: { kind: 'new' }, starts: values })
      return
    }
    const outcome = await insertPlace(recordId, values, addTo)
    if (outcome.status !== 'accepted' && outcome.status !== 'saved_locally') throw new Error(outcomeReason(outcome) || t('aiworkspace.data.record.addFailed'))
    setPopover(current => current === popover ? null : current)
    notifyPlaceAdded(store, openPlaceForm, recordId)
  }
  const remove = (p: Place) => {
    if (!writable(p.sourceId)) { store.notify('info', noWrite); return }
    void write(p.sourceId, t('aiworkspace.map.deleteOne', { title: placeTitle(t, p) }), [{ op: 'table.delete_records', source_id: p.sourceId, records: [{ record_id: p.id, expect: { rev: p.row.rev } }] }], { removed: [p.id] })
    setSelected(null)
  }
  const chooseTables = async () => {
    setPopover(null)
    const result = await bindControl(store, containerId, 'rebind', bindDialogs(store), t('aiworkspace.datactl.source.bindLabel', { name: container?.title ?? t('aiworkspace.map.title') }))
    if (result !== 'done' && result !== 'cancelled') store.notify('error', t('aiworkspace.datactl.rejected', { reason: result }))
  }

  // ---- showing a place and the day's route
  const openDetail = (p: Place, el?: Element | null, record?: string) => {
    setSelected(p.key)
    const rect = (el as HTMLElement | null | undefined)?.getBoundingClientRect()
    setPopover({ kind: 'detail', key: p.key, record, anchor: rect ? { left: rect.left, top: rect.top, width: rect.width, height: rect.height } : anchorOf(viewEl ?? rootRef.current) })
  }
  const legsOf = (g: DayGroup<Place>) => g.disconnected ? [] : navigationLegs(g.navigation ?? g.places.map(stopOf), { platform, mode: travelMode })
  const legLabel = (g: DayGroup<Place>, leg: { from: number | null; to: number }, i: number) => {
    const at = (i: number) => (g.navigation ?? g.places)[i].title || t('aiworkspace.map.untitled')
    const to = at(leg.to)
    return leg.from === null ? t('aiworkspace.map.legFromHere', { n: i + 1, to }) : t('aiworkspace.map.leg', { n: i + 1, from: at(leg.from), to })
  }

  // ---- the press: a tap opens a pin or places a point, a drag pans, two fingers pinch
  const pointers = useRef(new Map<number, Point>())
  const gesture = useRef<Gesture | null>(null)
  const lastTap = useRef<{ at: number; p: Point } | null>(null)
  const holdTimer = useRef<number | undefined>(undefined)
  // A touch handled on pointerup can synthesize a click at the same coordinates in the newly mounted sheet.
  const consumedTap = useRef(false)
  const canAddHere = active && canAdd && !picking
  const cancelHold = () => window.clearTimeout(holdTimer.current)
  useLayoutEffect(() => cancelHold, [canAddHere, viewEl, mainSource])
  const openAt = (p: Point, kind: 'new' | 'menu') => {
    lastTap.current = null
    setPopover({ kind, at: pointAt(cam, viewSize, p.x, p.y), anchor: anchorOf(viewEl, { ...p, w: 0, h: 0 }) })
  }
  const twoOf = () => { const [a, b] = [...pointers.current.values()]; return { dist: Math.hypot(b.x - a.x, b.y - a.y) || 1, mid: { x: (a.x + b.x) / 2, y: (a.y + b.y) / 2 } } }
  const onTap = (g: Extract<Gesture, { kind: 'press' }>) => {
    const p = g.hit ? byKey.get(g.hit.item) : undefined
    if (p) { openDetail(p, viewEl?.querySelector(`[data-item="${CSS.escape(p.key)}"][data-node="pin"]`)); lastTap.current = null; return }
    if (picking) {
      if (picking.kind === 'locate') {
        const target = byKey.get(picking.key)
        if (target) locate(target, pointAt(cam, viewSize, g.start.x, g.start.y))
      } else openAt(g.start, 'new')
      setPicking(null)
      return
    }
    const now = Date.now()
    const last = lastTap.current
    if (last && now - last.at < DOUBLE_TAP_MS && Math.hypot(last.p.x - g.start.x, last.p.y - g.start.y) < 24) { lastTap.current = null; zoomAt(1, g.start); return }
    lastTap.current = { at: now, p: g.start }
    setSelected(null)
  }
  const onPointerDown = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!active || !viewEl) return
    if (event.pointerType === 'mouse' && event.button !== 0) return
    cancelHold()
    if ((event.target as Element).closest(MAP_CONTROLS)) return
    rootRef.current?.focus({ preventScroll: true })
    try { viewEl.setPointerCapture(event.pointerId) } catch { /* the pointer may be gone */ }
    const p = localPoint(viewEl, event.clientX, event.clientY)
    pointers.current.set(event.pointerId, p)
    if (pointers.current.size === 1) {
      const hit = projectedAt(event.target, viewEl)
      gesture.current = { kind: 'press', start: p, cam: camRef.current, hit: hit ? { item: hit.item } : null, touch: event.pointerType !== 'mouse', panning: false }
      if (canAddHere && !hit && event.pointerType === 'touch') {
        holdTimer.current = window.setTimeout(() => {
          gesture.current = null
          openAt(p, 'new')
        }, LONG_PRESS_MS)
      }
    } else if (pointers.current.size === 2) {
      gesture.current = { kind: 'pinch', ...twoOf(), cam: camRef.current }
      setPanning(true)
    }
  }
  const onPointerMove = (event: ReactPointerEvent<HTMLDivElement>) => {
    if (!viewEl || !pointers.current.has(event.pointerId)) return
    const p = localPoint(viewEl, event.clientX, event.clientY)
    pointers.current.set(event.pointerId, p)
    const g = gesture.current
    if (!g) return
    if (g.kind === 'press') {
      if (!g.panning) {
        if (Math.hypot(p.x - g.start.x, p.y - g.start.y) < (g.touch ? TOUCH_SLOP : MOUSE_SLOP)) return
        cancelHold()
        g.panning = true
        setPanning(true)
      }
      moveTo(panCamera(g.cam, p.x - g.start.x, p.y - g.start.y))
    } else if (pointers.current.size >= 2) {
      const now = twoOf()
      const zoomed = zoomCamera(g.cam, viewSize, Math.min(MAX_ZOOM, Math.max(MIN_ZOOM, g.cam.zoom + Math.log2(now.dist / g.dist))), g.mid)
      moveTo(panCamera(zoomed, now.mid.x - g.mid.x, now.mid.y - g.mid.y))
    }
  }
  const onPointerEnd = (event: ReactPointerEvent<HTMLDivElement>, cancelled: boolean) => {
    if (!pointers.current.delete(event.pointerId)) return
    consumedTap.current = !cancelled && event.pointerType !== 'mouse'
    cancelHold()
    const g = gesture.current
    if (g?.kind === 'press' && !g.panning && !cancelled) onTap(g)
    if (g?.kind === 'pinch' && pointers.current.size === 1) {
      // the finger left on the map goes on panning from here
      const [rest] = [...pointers.current.values()]
      gesture.current = { kind: 'press', start: rest, cam: camRef.current, hit: null, touch: true, panning: true }
      return
    }
    if (pointers.current.size === 0) { gesture.current = null; setPanning(false) }
  }

  // ---- keys (while the control is selected, or its body focused)
  const onKey = (event: KeyboardEvent): boolean => {
    if (popover) return false
    if (event.metaKey || event.ctrlKey || event.altKey) return false
    if (event.key === 'Escape' && picking) { setPicking(null); return true }
    if (event.key === '+' || event.key === '=') { zoomAt(1); return true }
    if (event.key === '-' || event.key === '_') { zoomAt(-1); return true }
    const step = 80
    if (event.key === 'ArrowLeft') { moveTo(panCamera(cam, step, 0)); return true }
    if (event.key === 'ArrowRight') { moveTo(panCamera(cam, -step, 0)); return true }
    if (event.key === 'ArrowUp') { moveTo(panCamera(cam, 0, step)); return true }
    if (event.key === 'ArrowDown') { moveTo(panCamera(cam, 0, -step)); return true }
    const p = selected ? byKey.get(selected) : undefined
    if (event.key === 'Enter' && p) { openDetail(p, viewEl?.querySelector(`[data-item="${CSS.escape(p.key)}"][data-node="pin"]`)); return true }
    if (!overview && (event.key === 'Delete' || event.key === 'Backspace') && p) { remove(p); return true }
    if (event.key === 'Escape' && selected) { setSelected(null); return true }
    return false
  }
  const keyRef = useRef<(event: KeyboardEvent) => boolean>(() => false)
  useEffect(() => { keyRef.current = onKey })
  useEffect(() => registerControlKeys(containerId, (event) => keyRef.current(event)), [containerId])

  const focusPlace = (p: Place) => {
    const group = placing.get(p.key)?.group ?? ''
    if (filter !== null && filter !== group) ctl.set({ day: 'all' })
    if (p.lat !== null && p.lon !== null) setMoved({ filter: filter !== null && filter !== group ? '*' : filterKey, cam: { lat: p.lat, lon: p.lon, zoom: Math.max(cam.zoom, 15) } })
    setSelected(p.key)
    setPendingDetail(p.key)
  }
  const card = overview && insets !== noFullscreenInsets ? schedule.place : undefined
  const [locatedCard, setLocatedCard] = useState<typeof card>()
  if (card && card !== locatedCard && !schedule.loading && !visits.loading) {
    const p = places.find(x => x.sourceId === card.source && x.id === card.record) ?? byKey.get(card.source + '/' + card.record)
    if (p) {
      setLocatedCard(card)
      if (located(p)) {
        setPendingDetail(null)
        setPopover(null)
        setPicking(null)
        setSelected(p.key)
        moveTo({ lat: p.lat, lon: p.lon, zoom: cam.zoom })
      }
    }
  }
  const [link, setLink] = useState<RecordFocus>()
  useRecordFocus(containerId, setLink)
  useEffect(() => {
    if (!link || !sourceIds.length || schedule.loading || visits.loading || choices.loading || sourceIds.some(id => snapshots.get(id)?.loading)) return
    const source = link.occurrence?.startsWith('place:') ? link.occurrence.slice(6) : undefined
    const p = places.find(x => x.id === link.record && (!source || x.sourceId === source)) ?? (overview ? byKey.get((source ?? mainSource) + '/' + link.record) : undefined)
    const timer = window.setTimeout(() => {
      setLink(undefined)
      if (p) focusPlace(p)
    }, 0)
    return () => window.clearTimeout(timer)
  })
  useEffect(() => {
    if (!pendingDetail) return
    const p = byKey.get(pendingDetail)
    if (!p) return
    const timer = window.setTimeout(() => {
      setPendingDetail(null)
      openDetail(p, viewEl?.querySelector(`[data-item="${CSS.escape(p.key)}"][data-node="pin"]`), requestedPlace?.key === p.key ? requestedStop?.record : undefined)
    }, 60)
    return () => window.clearTimeout(timer)
  })

  // the view menu (UI 框架 PRD §10.1): the Block's ⋯, its toolbar's "more", the phone's context window, the page's bar
  const viewItems: (MenuItem | 'separator')[] = [
    { id: 'lines', label: t('aiworkspace.map.lines'), checked: view.lines !== false, icon: <Spline size={14} />, run: () => ctl.set({ lines: view.lines === false }) },
    ...(stopsId ? [{ id: 'unreferenced', label: t('aiworkspace.map.unreferenced'), checked: view.show_unreferenced === true, icon: <MapPin size={14} />,
      disabled: schedule.filtered ? t('aiworkspace.map.clearFilters') : false as const, run: () => ctl.set({ show_unreferenced: view.show_unreferenced !== true }) }] : []),
    ...(canBind ? ['separator', { id: 'tables', label: t('aiworkspace.map.chooseTables'), icon: <Table2 size={14} />, run: () => void chooseTables() }] as (MenuItem | 'separator')[] : []),
    ...(host !== 'page' ? [{ id: 'page', label: t('aiworkspace.datactl.openAsPage'), icon: <Expand size={14} />, run: () => openControlPage(store, containerId) } as MenuItem] : []),
    'separator',
    { id: 'set-default', label: t('aiworkspace.datactl.setDefault'), disabled: ctl.setDefault ? false : ctl.canChange ? t('aiworkspace.datactl.alreadyDefault') : t('aiworkspace.datactl.noUpdate'), run: () => ctl.setDefault?.() },
    { id: 'reset', label: t('aiworkspace.datactl.resetView'), icon: <Undo2 size={14} />, disabled: Object.keys(ctl.personal).length ? false : t('aiworkspace.datactl.alreadyDefault'), run: () => ctl.reset() },
  ]

  if (!container) return null
  if (!sourceIds.length) return <div className="aiws-dc aiws-map"><UnboundSource containerId={containerId} /></div>
  const errors = [schedule.error, visits.error, choices.error, unfiltered.error, ...sourceIds.map((id) => snapshots.get(id)?.error)].filter(Boolean)
  const loading = schedule.loading || visits.loading || choices.loading || sourceIds.some((id) => snapshots.get(id)?.loading)
  const selectRoute = (record: string) => {
    if (!overview) { selectVisit(record); return }
    const arrival = shownRoutes.find(route => route.record === record)?.arrival
    const to = arrival && shownPlaces.find(place => place.visit?.number === arrival)
    if (to) openDetail(to, null, record)
  }
  const selectVisit = (id: string) => {
    setPopover(null)
    if (!schedule.listId) { ui.openEntity(stopsId); return }
    schedule.select(id, 'map')
    if (!schedule.tableId) requestRecordFocus(store, schedule.listId, id)
    if (reading) readingTarget(store, schedule.surfaceId, null)
    else if (phone) showFullscreen(store, schedule.listId)
  }
  const listVisits = (rows: typeof visits.rows) => rows.map(row => {
    const v = row.values
    const f = fieldMap
    const period = optionLabel(visits.fields, f.period, textOf(v[f.period]))
    return <div className="aiws-schedule-stop" key={row.record_id}>
      <button type="button" data-testid={'aiws-stop-' + row.record_id} aria-pressed={schedule.selected?.record === row.record_id}
        onClick={() => selectVisit(row.record_id)}>
        <b>{[projection?.confirmed.has(row) ? '' : t('aiworkspace.map.alternative'), textOf(v[f.title]), textOf(v[f.route])].filter(Boolean).join(' · ')}</b>
        <span>{[textOf(v[f.date]), period, textOf(v[f.time]), textOf(v[f.location_text])].filter(Boolean).join(' · ')}</span>
      </button>
      <RecordNotes table={stopsId} record={row.record_id} mode="card" />
    </div>
  })
  const unresolved = unlocated.length + (projection?.missing.length ?? 0)

  const header = (
    <div className="aiws-dc-head" data-testid={`aiws-map-head-${containerId}`}>
      {host !== 'flow' && <span className="aiws-dc-title">{container.title || t('aiworkspace.map.title')}</span>}
      {!lists && !projection && groups.length > 0 && !printing && (
        <div className="aiws-map-days" role="radiogroup" aria-label={t('aiworkspace.map.days')} data-testid={`aiws-map-days-${containerId}`}>
          <button type="button" role="radio" aria-checked={filter === null} className={`aiws-map-day${filter === null ? ' is-on' : ''}`} {...controlInputProps(active)} data-testid="aiws-map-day-all"
            onClick={() => ctl.set({ day: 'all' })}>{t('aiworkspace.map.allDays')}</button>
          {groups.map((g) => (
            <button key={g.key || 'none'} type="button" role="radio" aria-checked={filter === g.key} className={`aiws-map-day${filter === g.key ? ' is-on' : ''}`} {...controlInputProps(active)}
              data-testid={`aiws-map-day-${g.key ? g.key.replace(':', '-') : 'none'}`} title={g.day !== null && g.date ? dateFmt.format(new Date(`${g.date}T00:00:00Z`)) : undefined}
              onClick={() => ctl.set({ day: dayValue(g) })}>
              <span className="aiws-map-dot" style={{ background: colors.get(g.key) }} />{groupLabel(t, g, dateFmt)}
            </button>
          ))}
        </div>
      )}
      {(lists || projection || groups.length === 0 || printing) && <span className="aiws-dc-spacer" />}
      {!lists && !printing && (projection ? shownGroups.length > 0 : shownRoutes.length > 0 || canBind) && (
        <button type="button" className="aiws-map-day aiws-map-route-button" {...controlInputProps(active)} data-testid={`aiws-map-route-list-${containerId}`}
          onClick={(e) => { setPicking(null); setPopover({ kind: 'routes', anchor: anchorOf(e.currentTarget) }) }}>
          <Route size={14} aria-hidden="true" />{t('aiworkspace.map.routes')}{shownRoutes.length > 0 && <b>{shownRoutes.length}</b>}
        </button>
      )}
      {canAdd && !printing && <button type="button" className="aiws-dc-iconbtn" {...controlInputProps(active)} aria-label={t('aiworkspace.map.addPlace')} title={t('aiworkspace.map.addPlace')} data-testid={`aiws-map-add-${containerId}`}
        onClick={() => { setPopover(null); setPicking(picking?.kind === 'new' ? null : { kind: 'new' }) }}><Plus size={16} aria-hidden="true" /></button>}
      {host === 'canvas' && !printing && <button type="button" className="aiws-dc-iconbtn" {...controlInputProps(active)} aria-label={t('aiworkspace.blockui.menu')} title={t('aiworkspace.blockui.menu')} data-testid={`aiws-map-menu-${containerId}`}
        onClick={(e) => openBlockMenu(store, containerId, e.currentTarget)}><Ellipsis size={16} aria-hidden="true" /></button>}
    </div>
  )

  // a printed page: the places by day (there are no tiles to print)
  if (printing) {
    return (
      <div className="aiws-dc aiws-map is-print" data-testid={`aiws-map-${containerId}`}>
        {header}
        <div className="aiws-map-print aiws-map-list">
          {groups.map((g) => (
            <div key={g.key || 'none'}>
              <div className="aiws-map-list-head">{groupLabel(t, g, dateFmt)}</div>
              <PlaceRows places={g.places} colorOf={colorOf} numberOf={numberOf} />
              <RouteRows routes={shownRoutes.filter((r) => r.group === g.key)} colors={colors} />
            </div>
          ))}
          {groups.length === 0 && <div className="aiws-dc-empty">{t('aiworkspace.map.noPlaces')}</div>}
        </div>
      </div>
    )
  }

  // ---- what is drawn
  const tiles = visibleTiles(cam, viewSize)
  const devicePoint = deviceLocation && !locating ? deviceLocation : null
  const here = devicePoint && screenPoint(cam, viewSize, devicePoint.lat, devicePoint.lon)
  const layout = tools && visitLayout(shownLocated, cam, viewSize, insets, selected, projection?.arrows ?? [], shownRoutes, tools)
  const highlighted = overview && selected ? byKey.get(selected) : undefined
  const otherPins = highlighted && !highlighted.visit && !candidates.includes(highlighted) ? [...candidates, highlighted] : candidates
  const pending = lists && popover?.kind === 'new' ? popover.at : preview ? { lat, lon } : undefined
  const pointer = pending && screenPoint(cam, viewSize, pending.lat, pending.lon)
  const pinNodes: ProjectedNode[] = []
  const anchors: { key: string; id: string; sourceId: string; at: Point }[] = []
  const pins = [...shownLocated].sort((a, b) => (b.lat ?? 0) - (a.lat ?? 0))
  for (const p of pins) {
    const s = screenPoint(cam, viewSize, p.lat!, p.lon!)
    if (s.x < -PIN_SIZE.w || s.x > viewSize.w + PIN_SIZE.w || s.y < -8 || s.y > viewSize.h + PIN_SIZE.h) continue
    if (schedule.enabled && s.x >= 0 && s.x <= viewSize.w && s.y >= 0 && s.y <= viewSize.h) anchors.push({ key: p.key, id: p.id, sourceId: p.sourceId, at: s })
    if (overview) continue
    const rect = { x: s.x - PIN_SIZE.w / 2, y: s.y - PIN_SIZE.h, w: PIN_SIZE.w, h: PIN_SIZE.h }
    pinNodes.push(...instantiate(containerId, PIN_TEMPLATE, { key: p.key, scope: { item: { number: numberOf(p), color: colorTokenOf(p), stroke: selected === p.key ? 'text' : '#ffffff' } } }, rect))
  }
  const dayShown = !overview && (filter !== null || (projection && shownGroups.length === 1)) ? shownGroups[0] : undefined
  const dayLegs = dayShown && !shownRoutes.some((r) => r.index >= 0) ? legsOf(dayShown) : []
  const walkAction = prepare && fieldMap.prepare_walks ? (
    <button type="button" className="aiws-dc-ghostbtn" {...controlInputProps(active, walks.pending === 0)} data-testid={'aiws-prepare-walks-' + containerId}
      title={usesPublicRouting ? t('aiworkspace.map.walkSend') : undefined} onClick={prepare}>
      {walks.failed ? t('aiworkspace.map.walkRetry') : fieldMap.prepare_walks}
    </button>
  ) : !ordered && walks.failed > 0 ? (
    <button type="button" className="aiws-dc-ghostbtn" {...controlInputProps(active)} onClick={retry}>
      {t('aiworkspace.map.walkRetry')}
    </button>
  ) : null
  const pickingTitle = picking?.kind === 'locate' ? placeTitle(t, byKey.get(picking.key) ?? { title: '' } as Place) : ''
  const requestedDetail = popover?.kind === 'detail' ? byKey.get(popover.key) : undefined
  const readable = (p: Place) => capsOf(p.sourceId).includes('read') && !snapshots.get(p.sourceId)?.error
  const detail = requestedDetail && readable(requestedDetail) ? requestedDetail : undefined
  const group = detail && nearbyGroups([...shownLocated, ...otherPins], cam, viewSize).find(g => g.places.includes(detail))
  const nearby = new Map<string, Place>()
  if (detail) for (const p of group?.places ?? [detail]) {
    const key = JSON.stringify([p.sourceId, p.id])
    if (readable(p) && !nearby.has(key)) nearby.set(key, samePlace(p, detail) ? detail : p)
  }
  const visit = detail?.visit
  const same = detail ? shownPlaces.filter(p => samePlace(p, detail)) : []
  const readStops = projection && !visits.error && capsOf(stopsId).includes('read')
  const arrivals = detail && readStops ? shownRoutes.filter(r => r.record && (r.arrival != null
    ? same.some(p => p.visit?.number === r.arrival) : r.to && samePlace(r.to, detail))) : []
  const arrival = visit ? arrivals.find(route => route.arrival === visit.number) : undefined
  const related = readStops
    ? [...new Map(same.flatMap(p => projection.visits.get(p.key) ?? []).map(row => [row.record_id, row])).values()] : []
  const selectedRecord = popover?.kind === 'detail' && popover.record
  const record = selectedRecord && related.some(row => row.record_id === selectedRecord) ? selectedRecord : visit?.record
  // Older mapPresentation controls supply labels and callbacks. Offer the same icon row and target picker.
  const alternatives = !presenter && arrival?.record && arrival.record !== visit?.record
    ? related.filter(row => row.record_id === visit?.record || row.record_id === arrival.record).map(row => ({
      label: textOf(row.values[fieldMap.title]) || row.record_id, record: refOf(stopsId, row.record_id),
    })) : []
  const activity = related.find(r => r.record_id === record)?.values
  const time = textOf(activity?.[fieldMap.time]) || optionLabel(visits.fields, fieldMap.period, textOf(activity?.[fieldMap.period]))
  const routeDetail = (route?: MapRoute, compact = false) => {
    if (!route) return null
    const walk = route.segments[0]?.walk
    return <div key={route.index} className="aiws-map-place-route">
      {compact && route.mode === 'walking'
        ? <span>{walkingSummary(text, walkingTotal(route.segments))}</span>
        : <RouteRows routes={[route]} colors={colors} />}
      {route.mode === 'walking' && <>
        {prepareOne && route.input && (walk === 'idle' || walk === 'failed') &&
          <button type="button" data-testid={'aiws-prepare-walks-' + containerId} onClick={() => prepareOne(route.input!)}>
            {walk === 'failed' ? t('aiworkspace.map.walkRetry') : prepareLabel}
          </button>}
        {usesPublicRouting && <span className="aiws-map-walk-credit">
          {typeof walk !== 'object' && t('aiworkspace.map.walkSend') + ' '}
          <a href="https://routing.openstreetmap.de/about.html" target="_blank" rel="noopener noreferrer">OSRM · FOSSGIS</a>
          {' · '}<a href="https://www.openstreetmap.org/fixthemap" target="_blank" rel="noopener noreferrer">{t('aiworkspace.map.fixMap')}</a>
        </span>}
      </>}
    </div>
  }
  const legsGroup = popover?.kind === 'legs' ? groups.find((g) => g.key === popover.group) : undefined
  const attribution = ownTiles && typeof config.tile_attribution === 'string' && config.tile_attribution.trim() ? config.tile_attribution.trim().slice(0, 256) : null
  const credit = <div className="aiws-map-credit" data-testid={`aiws-map-credit-${containerId}`} title={t('aiworkspace.map.attributionTitle')}>
    {attribution && <>{attribution} · </>}
    <a href={OSM_COPYRIGHT_URL} target="_blank" rel="noopener noreferrer">{OSM_ATTRIBUTION}</a>
  </div>

  return (
    <div ref={rootRef} className={`aiws-dc aiws-map${active ? ' is-active' : ''}${phone ? ' is-phone' : ''}${overview ? ' is-overview' : ''}`} data-testid={`aiws-map-${containerId}`} data-host={host}
      data-role={active ? 'editor' : undefined} tabIndex={active ? 0 : -1} data-zoom={cam.zoom.toFixed(2)} data-center={`${cam.lat.toFixed(5)},${cam.lon.toFixed(5)}`}
      onPointerDownCapture={() => { consumedTap.current = false }}
      onClickCapture={event => {
        if (!consumedTap.current || !event.detail) return
        consumedTap.current = false
        event.preventDefault()
        event.stopPropagation()
      }}
      onKeyDown={(event) => { if (event.target === rootRef.current && keyRef.current(event.nativeEvent)) { event.preventDefault(); event.stopPropagation() } }}>
      {!overview && header}
      {errors.length > 0 && <div className="aiws-dc-note aiws-error" style={overview ? { top: insets.top } : undefined} role="alert">{t('aiworkspace.datactl.readFailed', { error: errors[0]! })}</div>}
      {locationError && (
        <div className="aiws-map-location-error" role="alert"
          style={tools && { top: tools.y, left: insets.left + 12, right: viewSize.w - tools.x + 8 }}>
          {t(locationError)}
          <button type="button" className="aiws-dc-iconbtn" {...controlInputProps(active)} aria-label={t('aiworkspace.common.close')}
            onClick={() => setLocationError(null)}><X size={15} aria-hidden="true" /></button>
        </div>
      )}
      <div ref={setViewEl} className={`aiws-map-view${panning ? ' is-panning' : ''}${picking ? ' is-picking' : ''}`} data-testid={`aiws-map-view-${containerId}`}
        onPointerDown={onPointerDown} onPointerMove={onPointerMove} onPointerUp={(e) => onPointerEnd(e, false)}
        onPointerCancel={(e) => onPointerEnd(e, true)} onLostPointerCapture={(e) => onPointerEnd(e, true)}
        onContextMenu={(event) => {
          if (!canAddHere || (event.target as Element).closest(MAP_CONTROLS) || projectedAt(event.target, viewEl)) return
          event.preventDefault()
          event.stopPropagation()
          if (pointers.current.size || (event.nativeEvent as PointerEvent).pointerType === 'touch') return
          openAt(localPoint(viewEl, event.clientX, event.clientY), 'menu')
        }}>
        <div className="aiws-map-tiles" aria-hidden="true">
          {tiles.map((tile) => (
            <img key={tile.key} src={tileUrl(template, tile.z, tile.x, tile.y)} alt="" draggable={false} decoding="async" referrerPolicy="strict-origin-when-cross-origin"
              style={{ left: tile.left, top: tile.top, width: tile.size, height: tile.size }} onError={(e) => { e.currentTarget.style.visibility = 'hidden' }} />
          ))}
        </div>
        {pointer && <MapPin data-testid="aiws-map-preview-pin" size={28} style={{ position: 'absolute', pointerEvents: 'none', left: pointer.x - 14, top: pointer.y - 28, color: '#bc412a', zIndex: 3 }} />}
        {otherPins.map(place => {
          if (!located(place)) return null
          const { x, y } = screenPoint(cam, viewSize, place.lat, place.lon)
          if (x < -20 || x > viewSize.w + 20 || y < -8 || y > viewSize.h + 32) return null
          return <div key={place.key} role="button" tabIndex={0} aria-label={placeTitle(t, place)}
            className={'aiws-map-candidate' + (selected === place.key ? ' is-selected' : '')} style={{ left: x, top: y }}
            data-proj={containerId + '~candidate~' + place.key} data-item={place.key} data-node="pin" data-place={place.id}
            onClick={e => { if (!e.detail) openDetail(place, e.currentTarget) }}
            onKeyDown={e => {
              if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); openDetail(place, e.currentTarget) }
            }}>
            <MapPin size={22} aria-hidden="true" />
          </div>
        })}
        {showLines && <RouteLines containerId={containerId} cam={cam} size={viewSize} groups={shownGroups} routes={shownRoutes} colors={colors} mode={travelMode}
          overview={layout} sequence={ordered ? projection?.arrows : undefined} onSelect={ordered && !picking && active ? selectRoute : undefined} pins={devicePoint ? [...mapPins, devicePoint] : mapPins} />}
        {!overview && ordered && showLines && !!projection?.arrows.length && <span className="aiws-map-sequence" data-testid="aiws-map-sequence">
          {fieldMap.order_label || t('aiworkspace.map.sequence')}
        </span>}
        {projection && schedule.enabled && !picking && <MapStickers schedule={schedule} pins={anchors} visits={projection.visits} size={viewSize} />}
        {layout && <VisitPins pins={layout.pins} selected={selected} current={presentation?.currentLabel || t('aiworkspace.map.now')} containerId={containerId} onOpen={openDetail} />}
        {pinNodes.map(n => {
          const p = n.node === 'pin' && active && !picking ? byKey.get(n.item) : undefined
          return <ProjectedView key={n.id} node={n} className={selected === n.item ? 'is-selected' : undefined}>
            {p && <button type="button" className="aiws-map-pin-focus" aria-label={placeTitle(t, p)}
              onClick={e => { if (!e.detail) openDetail(p, e.currentTarget) }} />}
          </ProjectedView>
        })}
        {!picking && <LocationPins cam={cam} size={viewSize} locations={locations} active={active} open={setPopover} />}
        {here && here.x >= 0 && here.x <= viewSize.w && here.y >= 0 && here.y <= viewSize.h && (
          <span className="aiws-map-location" role="img" aria-label={t('aiworkspace.map.currentLocation')} data-testid={`aiws-map-location-${containerId}`}
            style={{ left: here.x, top: here.y }} />
        )}
        {loading && projection && <div className="aiws-map-empty" role="status">{t('aiworkspace.blocks.loading')}</div>}
        {!errors.length && !loading && mapPins.length === 0 && !picking && !here && !otherPins.some(located) && (
          <div className="aiws-map-empty" data-testid={`aiws-map-empty-${containerId}`}>{places.length === 0 ? t('aiworkspace.map.noPlaces') : t('aiworkspace.map.noLocations')}</div>
        )}
        {picking && (
          <div className={`aiws-map-banner${picking.kind === 'new' ? ' is-new' : ''}`} role="status" data-testid={`aiws-map-picking-${containerId}`}>
            <Locate size={14} aria-hidden="true" />
            <span>{picking.kind === 'new' ? t('aiworkspace.map.pickNew') : t('aiworkspace.map.pickLocate', { title: pickingTitle })}</span>
            {picking.kind === 'new' && canAdd && <button type="button" data-testid={`aiws-map-paste-${containerId}`} onClick={() => openPlaceForm()}>{t('aiworkspace.map.pastePlace')}</button>}
            <button type="button" onClick={() => setPicking(null)}>{t('aiworkspace.common.cancel')}</button>
          </div>
        )}
        <div className="aiws-map-tools" style={tools && { top: tools.y, left: tools.x, width: tools.w, height: tools.h }}>
          <div className="aiws-map-zoom">
            <button type="button" className="aiws-map-btn" {...controlInputProps(active)} aria-label={t('aiworkspace.map.zoomIn')} title={`${t('aiworkspace.map.zoomIn')} (+)`} data-testid={`aiws-map-zoomin-${containerId}`}
              onClick={() => zoomAt(1)}><Plus size={16} aria-hidden="true" /></button>
            <button type="button" className="aiws-map-btn" {...controlInputProps(active)} aria-label={t('aiworkspace.map.zoomOut')} title={`${t('aiworkspace.map.zoomOut')} (−)`} data-testid={`aiws-map-zoomout-${containerId}`}
              onClick={() => zoomAt(-1)}><Minus size={16} aria-hidden="true" /></button>
          </div>
          <button type="button" className="aiws-map-btn is-alone" {...controlInputProps(active)} aria-label={fitLabel} title={fitLabel} data-testid={`aiws-map-fit-${containerId}`}
            onClick={fit}><Expand size={15} aria-hidden="true" /></button>
          <button type="button" className="aiws-map-btn is-alone aiws-map-locate" {...controlInputProps(active, !locating)} aria-label={locationLabel} title={locationLabel}
            aria-busy={locating} data-testid={`aiws-map-show-location-${containerId}`} onClick={(e) => showLocation(anchorOf(e.currentTarget))}>
            {locating ? <LoadingOrb size={17} decorative /> : <LocateFixed size={18} aria-hidden="true" />}
          </button>
        </div>
        {!overview && dayShown && dayLegs.length === 1 && (
          <a className="aiws-map-go" href={dayLegs[0].url} target="_blank" rel="noopener" data-testid={`aiws-map-navigate-day-${containerId}`}>
            <Navigation size={15} aria-hidden="true" />{t('aiworkspace.map.navigateDay')}
          </a>
        )}
        {!overview && dayShown && dayLegs.length > 1 && (
          <button type="button" className="aiws-map-go" {...controlInputProps(active)} data-testid={`aiws-map-navigate-day-${containerId}`}
            onClick={(e) => setPopover({ kind: 'legs', group: dayShown.key, anchor: anchorOf(e.currentTarget) })}>
            <Navigation size={15} aria-hidden="true" />{t('aiworkspace.map.navigateDay')}
          </button>
        )}
        {(!phone || !detail) && credit}
      </div>
      {!overview && (showLines || popover?.kind === 'routes') && walks.total > 0 && (
        <div className="aiws-map-walking-total" data-testid="aiws-map-walk-total" role="status">
          <Footprints size={15} aria-hidden="true" />{t('aiworkspace.map.walkTotal')}
          <strong>{walkingSummary(text, walks)}</strong>
          {walkAction}
          {usesPublicRouting && <span className="aiws-map-walk-credit" title={t('aiworkspace.map.walkSend')}>
            <a href="https://routing.openstreetmap.de/about.html" target="_blank" rel="noopener noreferrer">OSRM · FOSSGIS</a>
            {' · '}<a href="https://www.openstreetmap.org/fixthemap" target="_blank" rel="noopener noreferrer">{t('aiworkspace.map.fixMap')}</a>
          </span>}
        </div>
      )}
      {!overview && unresolved > 0 && (
        <button type="button" className="aiws-map-unlocated" {...controlInputProps(active)} data-testid={`aiws-map-unlocated-${containerId}`}
          onClick={(e) => setPopover({ kind: 'unlocated', anchor: anchorOf(e.currentTarget) })}>
          <MapPin size={13} aria-hidden="true" />{t('aiworkspace.map.unlocated', { n: unresolved })}
        </button>
      )}

      {(popover?.kind === 'shareLocation' || popover?.kind === 'people') && (
        <LocationPanel panel={popover} sharing={sharing} close={() => setPopover((current) => current === popover ? null : current)}
          focus={({ lat, lon }) => moveTo({ lat, lon, zoom: Math.max(cam.zoom, 15) })} />
      )}
      {popover?.kind === 'detail' && detail && (
        <PlaceDetail place={detail} credit={credit} places={[...nearby.values()]} fields={snapshots.get(detail.sourceId)?.fields} payload={snapshots.get(detail.sourceId)?.tablePayload} dateFmt={dateFmt} tagsField={fieldMap.tags}
          anchor={popover.anchor} onClose={() => setPopover(null)} onSwitch={p => {
            setSelected(p.key)
            setPopover({ kind: 'detail', key: p.key, anchor: popover.anchor })
          }}
          context={{
            mapId: containerId, place: refOf(detail.sourceId, detail.id), number: visit?.number,
            records: related.map(row => refOf(stopsId, row.record_id)),
            routes: arrivals.flatMap(r => r.record ? [refOf(stopsId, r.record)] : []),
            focus: record && stopsId ? refOf(stopsId, record) : undefined,
          }}
          canWrite={writable(detail.sourceId)} noWrite={noWrite} navigateUrl={navigateHere(stopOf(detail), { mode: travelMode })}
          onLocate={() => { setPopover(null); setPicking({ kind: 'locate', key: detail.key }) }}
          onDelete={() => { setPopover(null); remove(detail) }}
          select={selectVisit} route={id => routeDetail(arrivals.find(route => route.record === id), true)}
          walking={id => arrivals.some(route => route.record === id && route.mode === 'walking')}
          progress={!presenter && record && presentation?.setLabel && !readOnlyNow && mode !== 'presentation_edit' ? {
            actions: [{
              id: 'set', order: -20, icon: 'flag', label: presentation.setLabel,
              disabled: !alternatives.length && !!presentation.clearLabel && record === presentation.current,
              targets: alternatives.length ? alternatives : undefined,
            }, ...presentation.clearLabel ? [{ id: 'clear', order: -10, icon: 'flag-off' as const, label: presentation.clearLabel }] : []],
            act: (id, target) => presentation.onAction(target?.selector.record_id ?? record, id === 'clear' ? 'clear' : 'set'),
          } : undefined}
          legacy={readStops && (visit || arrivals.length > 0 || related.length > 0) && <>
            {visit && <span data-testid="aiws-map-detail-when">
              {[detail.date || (visit.day === 'none' ? t('aiworkspace.map.unplanned') : visit.day), time, visit.current && presentation?.currentLabel].filter(Boolean).join(' · ')}
            </span>}
            {arrivals.map(route => routeDetail(route))}
            {related.length > 0 && <div className="aiws-schedule-current">{listVisits(related)}</div>}
          </>} />
      )}
      {popover?.kind === 'menu' && canAddHere && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={`${round6(popover.at.lat)}, ${round6(popover.at.lon)}`} width={220} testId={`aiws-map-popover-${containerId}`}>
          <ControlMenu label={t('aiworkspace.map.title')} onClose={() => setPopover(null)} items={[
            { id: 'add-here', label: t('aiworkspace.map.addHere'), icon: <MapPin size={14} />, run: () => setPopover({ ...popover, kind: 'new' }) },
          ]} />
        </ControlPanel>
      )}
      {popover?.kind === 'record' && popover.sourceId === mainSource && placeTable && !overview && (
        <TableRecordPanel host={null} sourceId={mainSource} schemaId={placeTable.schemaId} cellId={null} fields={[...placeTable.fields]}
          titleField={titleFieldOf(placeTable.fields, placeTable.tablePayload?.title_field_id)} state={popover.state} starts={popover.starts} rows={placeTable.rows}
          canAppend={canAdd} canUpdate={canAdd && writable(mainSource)} canDelete={canAdd && capsOf(mainSource).includes('delete')}
          readOnlyReason={canAdd && writable(mainSource) ? null : noWrite} base={placeTable.base}
          computed={new Set(Object.keys(placeTable.tablePayload?.view?.columns ?? {}))} form={resolveForm(placeTable.tablePayload?.config)}
          onInsert={insertPlace} onOpen={openPlaceForm} onClose={() => setPopover(null)} />
      )}
      {popover?.kind === 'new' && canAdd && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.map.newPlace')} width={300} testId={`aiws-map-popover-${containerId}`}>
          <NewPlace key={mainSource} at={popover.at} options={lists && { title: lists.title, empty: lists.empty,
            description: placeTable?.fields.find(f => f.field_id === lists.description)?.name,
            rows: listSource && writable(listSource) ? collections.rows.map(r => [r.record_id, String(r.values[collections.titleField ?? 'title'] || r.record_id)]) : [] }}
            onAdd={(id, title, note, addTo) => addPlace(id, title, popover.at, note, addTo)} />
        </ControlPanel>
      )}
      {popover?.kind === 'legs' && legsGroup && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.map.legsTitle')} width={320} testId={`aiws-map-popover-${containerId}`}>
          <div className="aiws-map-list" data-testid="aiws-map-legs">
            <div className="aiws-map-list-note">{t('aiworkspace.map.legsNote', { max: navigationProvider().maxWaypoints(platform) })}</div>
            {legsOf(legsGroup).map((leg, i) => (
              <a key={leg.url} className="aiws-map-leg" href={leg.url} target="_blank" rel="noopener" data-testid={`aiws-map-leg-${i}`}>{legLabel(legsGroup, leg, i)}</a>
            ))}
          </div>
        </ControlPanel>
      )}
      {popover?.kind === 'routes' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.map.routes')} width={400} testId={`aiws-map-popover-${containerId}`}>
          {projection && (!ordered || !shownRoutes.length) ? projection.routes.map(g => (
            <div key={g.key} className="aiws-schedule-current">
              <b>{[groupLabel(t, g, dateFmt), g.route].filter(Boolean).join(' · ')}</b>
              <span>{g.navigation.map(p => p.title || t('aiworkspace.map.untitled')).join(g.disconnected ? ' · ' : ' → ')}</span>
              {legsOf(g).map((leg, i) => <a className="aiws-link" key={i} href={leg.url} target="_blank" rel="noopener">{legLabel(g, leg, i)}</a>)}
            </div>
          )) : <RoutePanel containerId={containerId} routes={shownRoutes} colors={colors} places={places} filter={filter} groups={shownGroups} dateFmt={dateFmt}
            configured={config.routes} canEdit={canBind && !projection && !loading} walkAction={walkAction} defaultMode={travelMode} onShow={(points) => {
              if (!showLines) ctl.set({ lines: true })
              moveTo(fitCamera(points, viewSize, { padding: phone ? 40 : 56, maxZoom: 17 }))
              setPopover(null)
            }} />}
        </ControlPanel>
      )}
      {popover?.kind === 'unlocated' && (
        <ControlPanel anchor={popover.anchor} onClose={() => setPopover(null)} label={t('aiworkspace.map.unlocatedTitle')} width={340} testId={`aiws-map-popover-${containerId}`}>
          <div className="aiws-map-list" data-testid="aiws-map-unlocated-list">
            {projection && listVisits(projection.missing)}
            <PlaceRows places={unlocated} colorOf={colorOf} numberOf={numberOf} canLocate={(p) => writable(p.sourceId)}
              onOpen={(p, el) => openDetail(p, el)} onLocate={(p) => { setPopover(null); setPicking({ kind: 'locate', key: p.key }) }} />
          </div>
        </ControlPanel>
      )}
      <PublishActions containerId={containerId} items={viewItems} />
    </div>
  )
}

/** A new place's name (its location is the point tapped). */
function NewPlace({ onAdd, at, options }: {
  at: LatLon
  options?: { title: string; empty: string; description?: string; rows: [string, string][] }
  onAdd: (id: string, title: string, note?: string, addTo?: string) => Promise<void>
}) {
  const [note, setNote] = useState('')
  const [list, setList] = useState('')
  const { t } = useAiwsText()
  const [id] = useState(() => newRecordId('p'))
  const [title, setTitle] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const submit = async (event: FormEvent) => {
    event.preventDefault()
    if (!title.trim() || busy) return
    setBusy(true)
    setError('')
    try { await onAdd(id, title.trim(), note.trim(), list) } catch (e) { setError(describeError(e)) } finally { setBusy(false) }
  }
  return (
    <form className="aiws-map-new" onSubmit={submit}>
      {options && <output>{round6(at.lat)}, {round6(at.lon)}</output>}
      <input autoFocus value={title} disabled={busy} placeholder={t('aiworkspace.map.namePlaceholder')} aria-label={t('aiworkspace.map.namePlaceholder')} data-testid="aiws-map-new-title" onChange={(e) => setTitle(e.target.value)} />
      {options?.description && <textarea aria-label={options.description} placeholder={options.description} data-testid="aiws-map-new-description" disabled={busy} value={note} onChange={e => setNote(e.target.value)} />}
      {!!options?.rows.length && <select aria-label={options.title} disabled={busy} data-testid="aiws-map-new-list" value={list} onChange={e => setList(e.target.value)}>
        <option value="">{options.empty}</option>
        {options.rows.map(([key, label]) => <option key={key} value={key}>{label}</option>)}
      </select>}
      {error && <div role="alert" className="aiws-error">{error}</div>}
      <div className="aiws-ctl-form-actions">
        <button type="submit" className="aiws-primary" disabled={!title.trim() || busy} data-testid="aiws-map-new-add">{t('aiworkspace.map.add')}</button>
      </div>
    </form>
  )
}
