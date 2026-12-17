/* eslint-disable react-refresh/only-export-components -- the place's panels and the label of its day */
/* A place of the map control (官网京都故事 TODO T19, T20): its details (tags, day, address, coordinates, note, link)
 * with "Navigate here" and its actions, its record form to edit every field, and the lists of places (the ones without a
 * location; a printed page's places by day). */

import { Check, Clipboard, Crosshair, ExternalLink, Flag, FlagOff, Footprints, MapPin, MapPinned, Navigation, Plus, Route, Send, Share, Star, Trash2 } from 'lucide-react'
import { PLACE_SCHEMA_ID, stopText } from '@controls/map'
import { placeDetailConfig, type PlaceAction, type PlaceContext, type PlacePresentation, type PlaceRow, type Ref } from '@controls/placeDetail'
import { PlaceNotes, type DiscussionPage } from '../../notes/Targets'
import { PlaceStamp } from '../../table/PlaceStamp'
import { LinkedFootprints } from '../data/LinkedFootprints'
import { ControlPanel, type AnchorRect } from '../data/ControlPopover'
import { recordLink } from '../data/focus'
import { usePlaceDetail } from '../schedule/placeDetail'
import { PlaceEditor, usePlaceEditable } from './PlaceEdit'
import { PlaceAttachments, PlaceCornerImage, PlacePhotos } from './PlaceMedia'
import { boundIds } from 'buckyos'
import type { DayGroup, PlaceItem } from '@controls/map'
import { tagsOf } from '@controls/stops'
import { formPlan, resolveForm } from '@controls/tabledefs'
import { useCallback, useLayoutEffect, useRef, useState, type KeyboardEvent, type ReactNode } from 'react'
import type { visitLayout } from './visitLayout'
import { placeIcons } from './placeIcons'
import type { FieldDef, Json, QueryRow, TableSourceContent } from '../../../api/types'
import { useEntity, useLoad, useStore, useVersion, useWorkspaceUi } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'
import { RecordForm, type FormField } from '../../table/RecordForm'
import { formParts, planFields } from '../../table/formParts'
import { PointLive } from '../../table/PointField'
import { cellEditId, writeOperation } from '../../table/model'
import { UNSET, type Input } from '../../values'
import { optionPillStyle, StatusIcon, statusScope, useOptionImages } from '../../statusLook'

export interface Place extends PlaceItem { key: string; sourceId: string; row: QueryRow }

type T = ReturnType<typeof useAiwsText>['t']

/** A day's name: "Day 3", a date, or "Not planned". */
export function groupLabel(t: T, g: Pick<DayGroup, 'day' | 'date' | 'key'>, dateFmt: Intl.DateTimeFormat): string {
  if (g.day !== null) return t('aiworkspace.map.day', { n: g.day })
  if (g.date) return dateFmt.format(new Date(`${g.date}T00:00:00Z`))
  return t('aiworkspace.map.unplanned')
}

export const placeTitle = (t: T, p: PlaceItem) => p.title || t('aiworkspace.map.untitled')

/** A select field's label for an option id (the table's own, in the language it was made in). */
export function optionLabel(fields: readonly FieldDef[] | undefined, fieldId: string, value: string | null): string | null {
  if (!value) return null
  return fields?.find((f) => f.field_id === fieldId)?.options?.find((o) => o.option_id === value)?.label ?? value
}

const placeIcon = (category: string | null) => placeIcons.get(category ?? '') ?? MapPin

export function VisitPins({ pins, selected, current, containerId, onOpen }: {
  pins: ReturnType<typeof visitLayout>['pins']; selected: string | null; current: string; containerId: string; onOpen: (p: Place, el: HTMLElement) => void
}) {
  const { t } = useAiwsText()
  const seen = new Set<string>()
  return pins.map(({ place, x, y, label, extra }) => {
    const visit = place.visit!
    const Icon = placeIcon(place.category)
    const id = place.sourceId + '/' + place.id
    const key = seen.has(id) ? place.key : id
    seen.add(id)
    return <div key={place.key} role="button" tabIndex={0} aria-label={[place.date || visit.day, visit.dayNumber, placeTitle(t, place), visit.current && current].filter(Boolean).join(' · ')}
      data-proj={containerId + '~pin~' + key} data-item={place.key} data-node="pin" data-place={place.id} data-number={visit.dayNumber} data-visit={visit.record}
      data-current={visit.current || undefined} className={'aiws-map-visit' + (selected === place.key ? ' is-selected' : '')}
      style={{ left: x, top: y, color: visit.color }}
      onClick={e => { if (!e.detail) onOpen(place, e.currentTarget) }}
      onKeyDown={e => {
        if (e.key === 'Enter' || e.key === ' ') { e.preventDefault(); e.stopPropagation(); onOpen(place, e.currentTarget) }
      }}>
      <span className="aiws-map-visit-number" data-proj={containerId + '~num~' + key} data-item={place.key} data-node="num"
        style={{ background: visit.color }}>{visit.dayNumber}</span>
      {extra > 0 && <small>+{extra}</small>}
      {label && <span className="aiws-map-visit-label" style={{ left: label.x - x + 22, top: label.y - y + 22, width: label.w }}>
        {visit.current ? <b style={{ background: visit.color }}>{current}</b> : <Icon size={13} aria-hidden="true" />}
        {label.w > 42 && <span>{place.title}</span>}
      </span>}
    </div>
  })
}

const actionIcons = { flag: Flag, 'flag-off': FlagOff, clipboard: Clipboard, check: Check, star: Star, plus: Plus, send: Send }

function mapLink(place: Place) {
  const query = stopText(place)
  if (!query) return
  if (/iPhone|iPad|iPod|Macintosh/.test(navigator.userAgent)) return 'https://maps.apple.com/?' + new URLSearchParams({ q: query })
  return 'https://www.google.com/maps/search/?' + new URLSearchParams({ api: '1', query })
}

function SharePlace({ place, mapId }: { place: Place; mapId: string }) {
  const { t } = useAiwsText()
  const store = useStore()
  const share = async () => {
    const url = recordLink(store, mapId, place.id, 'place:' + place.sourceId)
    try {
      if (navigator.share) return await navigator.share({ title: placeTitle(t, place), url })
    } catch (err) {
      if (err instanceof DOMException && err.name === 'AbortError') return
    }
    try {
      await navigator.clipboard.writeText(url)
      store.notify('info', t('aiworkspace.datactl.linkCopied'))
    } catch { store.notify('info', url) }
  }
  return <button type="button" className="aiws-tool" aria-label={t('aiworkspace.map.sharePlace')} title={t('aiworkspace.map.sharePlace')}
    data-testid="aiws-map-detail-link" onClick={() => void share()}><Share size={17} /></button>
}

function PlaceActions({ place, navigateUrl, actions, choose, act }: {
  place: Place; navigateUrl: string | null; actions: PlaceAction[]
  choose: (id: string) => void; act: (id: string, ref?: Ref) => void
}) {
  const { t } = useAiwsText()
  const open = mapLink(place)
  const buttons = [
    { order: 0, node: navigateUrl && <a key="navigate" href={navigateUrl} target="_blank" rel="noopener noreferrer" className="is-primary"
      aria-label={t('aiworkspace.map.navigateHere')} title={t('aiworkspace.map.navigateHere')} data-testid="aiws-map-navigate-here"><Navigation fill="currentColor" /></a> },
    { order: 10, node: open && <a key="open" href={open} target="_blank" rel="noopener noreferrer"
      aria-label={t('aiworkspace.map.openMap')} title={t('aiworkspace.map.openMap')} data-testid="aiws-map-open-place"><MapPinned /></a> },
    ...actions.map(({ id, icon, label, order = 30, disabled, targets }) => {
      const Icon = actionIcons[icon]
      const menu = targets && targets.length > 1
      return { order, node: <button type="button" key={'action-' + id} disabled={disabled} title={label} aria-label={label}
        data-testid={'aiws-map-action-' + id} aria-haspopup={menu ? 'menu' : undefined} onClick={e => {
          if (!e.isTrusted) return
          if (menu) choose(id)
          else act(id, targets?.[0]?.record)
        }}><Icon /></button> }
    }),
  ]
  if (!buttons.some(b => b.node)) return null
  return <div className="aiws-map-place-actions">{buttons.sort((a, b) => a.order - b.order).map(b => b.node)}</div>
}

function moveTarget(event: KeyboardEvent<HTMLDivElement>) {
  if (event.key !== 'ArrowUp' && event.key !== 'ArrowDown') return
  const options = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role=menuitem]'))
  const index = options.indexOf(event.target as HTMLButtonElement)
  if (index < 0) return
  event.preventDefault()
  options[(index + (event.key === 'ArrowUp' ? -1 : 1) + options.length) % options.length].focus()
}

function moveTab(event: KeyboardEvent<HTMLDivElement>) {
  if (!['ArrowRight', 'ArrowLeft', 'Home', 'End'].includes(event.key)) return
  const tabs = Array.from(event.currentTarget.querySelectorAll<HTMLButtonElement>('[role=tab]'))
  const index = tabs.indexOf(event.target as HTMLButtonElement)
  if (index === -1) return
  event.preventDefault()
  const next = event.key === 'Home' ? 0 : event.key === 'End' ? tabs.length - 1 : (index + (event.key === 'ArrowLeft' ? -1 : 1) + tabs.length) % tabs.length
  tabs[next].focus()
  tabs[next].click()
}

function PlaceTitle({ place, places, badge, onSwitch }: {
  place: Place; places: Place[]; badge?: PlacePresentation['badge']; onSwitch: (p: Place) => void
}) {
  const { t } = useAiwsText()
  const ref = useRef<HTMLButtonElement>(null)
  useLayoutEffect(() => { ref.current?.scrollIntoView({ block: 'nearest', inline: 'nearest' }) }, [place.key])
  const number = (p: Place) => {
    const item = p === place && badge ? badge : p.visit && { text: String(p.visit.dayNumber), color: p.visit.color }
    return item && <span className="aiws-map-num" style={{ background: item.color }}>{item.text}</span>
  }
  return places.length < 2 ? <h2 className="aiws-map-detail-title">{number(place)}{placeTitle(t, place)}</h2> :
    <div role="tablist" aria-label={t('aiworkspace.map.switchPlace')} className="aiws-map-place-tabs is-titles" onKeyDown={moveTab}>
      {places.map(p => <button type="button" role="tab" key={JSON.stringify([p.sourceId, p.id])} aria-selected={p === place} tabIndex={p === place ? 0 : -1}
        ref={p === place ? ref : undefined} data-testid={'aiws-map-place-' + p.sourceId + '/' + p.id} title={placeTitle(t, p)}
        onClick={() => { if (p !== place) onSwitch(p) }}>{number(p)}<span>{placeTitle(t, p)}</span></button>)}
    </div>
}

function PlaceTimeline({ rows, route, walking, select, place }: Pick<PlaceDetailProps, 'place' | 'select' | 'route' | 'walking'> & { rows: PlaceRow[] }) {
  const active = useRef<HTMLLIElement>(null)
  useLayoutEffect(() => { active.current?.scrollIntoView({ block: 'nearest' }) }, [])
  return <ol className="aiws-map-timeline">
    {rows.map((row, i) => {
      const id = row.record && row.record.entity_id !== place.sourceId ? row.record.selector.record_id : undefined
      const Icon = row.route ? walking(row.route.selector.record_id) ? Footprints : Route : id ? placeIcon(place.category) : Route
      const content = <><span><strong>{row.title}</strong>{row.subtitle && <small>{row.subtitle}</small>}</span>{row.time && <time>{row.time}</time>}</>
      return <li key={i} ref={row.active ? active : undefined} aria-current={row.active || undefined}>
        {(id || row.route || row.subtitle || row.time) && <Icon size={18} aria-hidden="true" />}
        {id ? <button type="button" data-testid={'aiws-stop-' + id} onClick={() => select(id)}>{content}</button> : <div>{content}</div>}
        {row.route && route(row.route.selector.record_id)}
      </li>
    })}
  </ol>
}

type PlaceDetailProps = {
  place: Place; places: Place[]; credit: ReactNode; anchor: AnchorRect; context: PlaceContext; fields: readonly FieldDef[] | undefined
  dateFmt: Intl.DateTimeFormat; tagsField: string; canWrite: boolean; noWrite: string; navigateUrl: string | null
  onClose: () => void; onSwitch: (p: Place) => void; onLocate: () => void; onDelete: () => void
  select: (record: string) => void; walking: (record: string) => boolean; route: (record: string) => ReactNode
  legacy: ReactNode
  progress?: { actions: PlaceAction[]; act: (id: string, target?: Ref) => void }
}

function PlaceTags({ place, fields, tagsField }: Pick<PlaceDetailProps, 'place' | 'fields' | 'tagsField'>) {
  const { t } = useAiwsText()
  const field = fields?.find(f => f.field_id === (tagsField || 'tags'))
  const tags = !field || field.field_id === 'category' ? [] : tagsOf(place.row.values[field.field_id])
  const labels = [...new Set(tags)].map(id => ({ id, option: field?.options?.find(o => o.option_id === id) }))
  const images = useOptionImages(labels.flatMap(label => label.option ? [label.option] : []))
  if (!labels.length) return null
  return <ul className="aiws-map-place-tags" data-testid="aiws-map-place-tags" aria-label={t('aiworkspace.map.tag')}>
    {labels.map(({ id, option }) => {
      const label = option?.label || id
      return <li key={id} className="aiws-pill" data-color={option?.color} style={optionPillStyle(option)}>
        {option?.icon ? <StatusIcon size={12} scope={statusScope(id, option, undefined, images)} /> : !label.startsWith('#') && '#'}
        {label}
      </li>
    })}
  </ul>
}

function PlaceOverview({ place, context, fields, dateFmt, data }: PlaceDetailProps & { data?: PlacePresentation }) {
  const { t } = useAiwsText()
  const { mapId } = context
  const map = useEntity(mapId)
  const mapping = placeDetailConfig(map?.config?.place_detail).overview
  const readText = (id: string) => {
    const value = place.row.values[id]
    return typeof value === 'string' && fields?.some(f => f.field_id === id && f.type === 'text') ? value.trim() : ''
  }
  const description = readText(mapping?.description ?? 'note')
  const links = (mapping?.links ?? ['url']).flatMap(id => {
    const href = readText(id)
    if (!/^https?:\/\//i.test(href)) return []
    try {
      const url = new URL(href)
      return [{ id, href, label: id === 'url' ? url.host : fields?.find(f => f.field_id === id)?.name || url.host }]
    } catch { return [] }
  })
  const when = [place.day !== null ? t('aiworkspace.map.day', { n: place.day }) : null, place.date ? dateFmt.format(new Date(`${place.date}T00:00:00Z`)) : null].filter(Boolean).join(' · ')
  return <div className="aiws-map-overview" data-testid="aiws-map-overview">
    {description && <div className="aiws-map-detail-note">{description}</div>}
    <PlaceAttachments {...{ place, mapId, fields, data }} />
    {links.length > 0 && <section>
      <h3>{t('aiworkspace.map.links')}</h3>
      {links.map(link => <a key={link.id} className="aiws-map-place-link" href={link.href} target="_blank" rel="noopener noreferrer">
        <ExternalLink size={16} aria-hidden="true" />{link.label}</a>)}
    </section>}
    {when && !place.visit && <span className="aiws-map-detail-meta" data-testid="aiws-map-detail-when">{when}</span>}
    {place.address && <div className="aiws-map-detail-row"><MapPin size={14} aria-hidden="true" /><span>{place.address}</span></div>}
    {place.lat !== null && place.lon !== null && (
      <div className="aiws-map-detail-row" title={t('aiworkspace.map.coordinates')}><Crosshair size={14} aria-hidden="true" /><span className="aiws-muted">{place.lat.toFixed(5)}, {place.lon.toFixed(5)}</span></div>
    )}
    <LinkedFootprints source={boundIds(map?.bindings?.footprints)[0]} field="place" target={place.sourceId} id={place.id} />
  </div>
}

export function PlaceDetail(props: PlaceDetailProps) {
  const { anchor, place, places, context, fields, canWrite, noWrite, navigateUrl, onClose, onSwitch, select, route, walking, progress, legacy } = props
  const { mapId } = context
  const { t } = useAiwsText()
  const ui = useWorkspaceUi()
  const { data, act, loading, error } = usePlaceDetail(context)
  const [expanded, setExpanded] = useState(false)
  const [tab, setTab] = useState('overview')
  const source = useEntity(place.sourceId)
  const editable = usePlaceEditable(place.sourceId) && canWrite
  const style = editable && source?.schema_id === PLACE_SCHEMA_ID && fields?.some(f => f.field_id === 'ext' && f.type === 'json')
  const fallback = !loading && !data
  const actions = data?.actions ?? (fallback ? progress?.actions : undefined) ?? []
  const activate = fallback && progress ? progress.act : act
  const [page, setPage] = useState<DiscussionPage | 'edit' | { action: string }>()
  const action = typeof page === 'object' ? actions.find(a => a.id === page.action && !a.disabled) : undefined
  const discussion = page === 'topics' || page === 'newTopic' ? page : undefined
  const editing = page === 'edit' && editable
  const child = !!(discussion || action || editing)
  const back = () => setPage(page === 'newTopic' ? 'topics' : undefined)
  // A presenter may use any tab ID. Keep its selection separate from the built-in editing tools.
  const tabs = [
    { key: 'overview', id: 'overview', title: t('aiworkspace.map.overview') },
    ...(data?.tabs ?? []).map(item => ({ ...item, key: 'extension/' + item.id })),
    ...fallback && legacy ? [{ key: 'visits', id: 'itinerary', title: t('aiworkspace.map.stops') }] : [],
    ...style ? [{ key: 'style', id: 'style', title: t('aiworkspace.foot.style') }] : [],
    ...editable ? [{ key: 'edit', id: 'edit', title: t('aiworkspace.map.editPlace') }] : [],
  ]
  const active = tabs.find(item => item.key === tab) ?? tabs[0]
  const timeline = data?.tabs?.find(item => 'extension/' + item.id === active.key)
  const notes = <PlaceNotes key={place.key} table={place.sourceId} record={place.id} page={discussion} open={setPage} />
  const media = { place, mapId, data, fields }
  const lines = data?.titleLines ?? []
  return <ControlPanel anchor={anchor} label={placeTitle(t, place)} width={408} onClose={onClose} testId={'aiws-map-popover-' + mapId}
    disclosure={{
      expanded: expanded || !!discussion || editing, toggle: () => setExpanded(!expanded),
      expandLabel: t('aiworkspace.map.expand'), collapseLabel: t('aiworkspace.map.collapse'),
      leading: <SharePlace place={place} mapId={mapId} />,
      back: child ? back : undefined, suspended: !!ui.annotationFilter, aboveSheet: props.credit,
    }}>
    <div className="aiws-map-detail" data-testid="aiws-map-detail" data-table-id={place.sourceId} data-record-id={place.id}>
      {editing ? <PlaceEdit place={place} fields={fields ?? []} canWrite={canWrite} noWrite={noWrite} /> :
        discussion ? notes : action ? <div className="aiws-map-targets" aria-label={action.label} role="menu" onKeyDown={moveTarget}>
          <strong>{action.label}</strong>
          {action.targets?.map(({ label, record }, index) => <button autoFocus={!index} role="menuitem" key={JSON.stringify(record)}
            type="button" data-testid={'aiws-map-target-' + record.selector.record_id} onClick={event => {
              if (!event.isTrusted) return
              back()
              activate(action.id, record)
            }}>{label}</button>)}
        </div> : <>
          <header className={places.length > 1 ? 'is-multiple' : ''}>
            <PlaceTitle place={place} places={places} badge={data?.badge} onSwitch={p => { setPage(undefined); setTab('overview'); onSwitch(p) }} />
            <PlaceCornerImage key={place.key} {...media} />
            {lines.slice(0, -1).map((line, index) => <div key={index} className="aiws-map-place-line">{line}</div>)}
            <div className="aiws-map-place-meta">
              {lines.length > 0 && <span className="aiws-map-place-line">{lines.at(-1)}</span>}
              <PlaceTags key={place.key} place={place} fields={fields} tagsField={props.tagsField} />
            </div>
          </header>
          <PlaceActions {...{ place, navigateUrl, actions }} act={activate} choose={action => setPage({ action })} />
          {notes}
          <PlacePhotos key={'photos-' + place.key} {...media} />
          {expanded && <>
            <div role="tablist" aria-label={t('aiworkspace.map.sections')} className="aiws-map-place-tabs is-sections" onKeyDown={moveTab}>
              {tabs.map(item => (
                <button type="button" role="tab" key={item.key} data-testid={'aiws-map-tab-' + item.id}
                  tabIndex={active === item ? 0 : -1} aria-selected={active === item} onClick={() => setTab(item.key)}>{item.title}</button>
              ))}
            </div>
            <div role="tabpanel" key={place.key} aria-label={active.title}>
              {loading && <span role="status" className="aiws-muted">{t('aiworkspace.blocks.loading')}</span>}
              {error && <span role="status" className="aiws-muted">{t('aiworkspace.map.extensionFailed')}</span>}
              {timeline ? <PlaceTimeline key={timeline.id} rows={timeline.rows} {...{ place, route, walking, select }} /> :
                active.key === 'visits' ? <div className="aiws-map-visits">{legacy}</div> :
                active.key === 'style' ? <PlaceStamp table={place.sourceId} record={place.id} onDone={() => setTab('overview')} /> :
                active.key === 'edit' ? <>
                  <PlaceEditor {...{ place, mapId, fields, canWrite, noWrite }} onMore={() => setPage('edit')} />
                  <div className="aiws-map-actions">
                    <button type="button" data-testid="aiws-map-detail-locate" onClick={props.onLocate}><Crosshair size={15} /> {t('aiworkspace.map.setLocation')}</button>
                    <button type="button" className="aiws-danger-link" data-testid="aiws-map-detail-delete" onClick={props.onDelete}><Trash2 size={15} /> {t('aiworkspace.common.delete')}</button>
                  </div>
                </> : <PlaceOverview {...props} data={data} />}
            </div>
          </>}
        </>}
    </div>
  </ControlPanel>
}

/** Every field of the place (but `ext`), each written on its own when it is left, as a table's record form. */
export function PlaceEdit({ place, fields, canWrite, noWrite }: { place: Place; fields: readonly FieldDef[]; canWrite: boolean; noWrite: string }) {
  const store = useStore()
  const write = async (field: FormField, input: Input, baseRev: number) => {
    const def = fields.find((f) => f.field_id === field.id)
    if (!def) return
    await store.submit({
      editId: field.editId, label: `${def.name} · ${place.title || place.id}`, mine: input === UNSET ? null : input, hasMine: true,
      operations: [writeOperation(place.sourceId, def, place.id, input, baseRev)],
    })
  }
  // the same form as the table's own: what the place table says a place is asked for, a position as one input
  const version = useVersion('e:' + place.sourceId)
  const load = useCallback(() => store.readBatched<TableSourceContent>(place.sourceId), [store, place.sourceId])
  const table = useLoad(load, version)
  const payload = table.data?.entity_id === place.sourceId ? table.data.content.payload : undefined
  const form = resolveForm(payload?.config)
  const computed = payload?.view?.columns ?? {}
  const plan = formPlan(form, fields, 'edit', { skip: (f) => f.field_id === 'ext' })
  const formFields: FormField[] = planFields(plan.entries).map((f) => ({
    id: f.field_id, name: f.name, def: f, value: place.row.values[f.field_id] as Json | undefined, rev: place.row.revs?.[f.field_id] ?? 0,
    editId: cellEditId(place.sourceId, place.id, f.field_id), testId: `aiws-map-field-${f.field_id}`, sourceId: place.sourceId, recordId: place.id,
    locked: !canWrite ? noWrite : f.submitter || f.field_id in computed ? '' : null,
  }))
  return <RecordForm key={place.key} fields={formFields} write={write} testId={`aiws-map-form-${place.id}`} autoFocusFirst
    parts={form ? formParts(plan.entries, (title, lat, lon) => <PointLive key={place.key + lat.id} title={title} lat={lat} lon={lon} />, (id) => formFields.find((f) => f.id === id)) : undefined} />
}

/** Places in a list, each with its number and colour (a day's, or the ones without a location). */
export function PlaceRows({ places, colorOf, numberOf, onOpen, onLocate, canLocate }: {
  places: readonly Place[]; colorOf: (p: Place) => string; numberOf: (p: Place) => string
  onOpen?: (p: Place, el: HTMLElement) => void; onLocate?: (p: Place) => void; canLocate?: (p: Place) => boolean
}) {
  const { t } = useAiwsText()
  return (
    <>
      {places.map((p, index) => (
        <div key={p.key + index} className="aiws-map-list-item" data-testid={`aiws-map-row-${p.id}`}>
          <span className="aiws-map-num" style={{ background: colorOf(p) }}>{numberOf(p)}</span>
          {onOpen ? <button type="button" className="aiws-map-name" onClick={(e) => onOpen(p, e.currentTarget)}>{placeTitle(t, p)}</button> : <span className="aiws-map-name">{placeTitle(t, p)}</span>}
          {p.address && !onLocate && <span className="aiws-map-sub">{p.address}</span>}
          {onLocate && <button type="button" className="aiws-dc-ghostbtn" disabled={canLocate ? !canLocate(p) : false} data-testid={`aiws-map-locate-${p.id}`} onClick={() => onLocate(p)}><Crosshair size={13} aria-hidden="true" /> {t('aiworkspace.map.setLocation')}</button>}
        </div>
      ))}
    </>
  )
}
