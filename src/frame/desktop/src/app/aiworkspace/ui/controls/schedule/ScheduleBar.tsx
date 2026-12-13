import { useMemo, useState } from 'react'
import { Clock3, ListFilter, Map, Table2 } from 'lucide-react'
import { relativeDayNumber, resolveRelDate, REL_MAX } from 'buckyos'
import { navigateHere, placeItem } from '@controls/map'
import { lastDay, recordAt, strings, tagsOf, textOf } from '@controls/stops'
import type { QueryRow } from '../../../api/types'
import { useStore, useWorkspaceUi } from '../../../state/hooks'
import { usePresence } from '../../../state/presence'
import { useAiwsText } from '../../../useAiwsText'
import { showFullscreen, useFullscreen } from '../../canvas/fullscreen'
import { atTarget } from '../../notes/model'
import { usePhone } from '../../shell/shellContext'
import { anchorOf, ControlPanel, type AnchorRect } from '../data/ControlPopover'
import { useProjectedRecords, useRecords } from '../data/records'
import { optionLabel } from '../map/PlaceDetail'
import { atScheduleTime, chronological, useSchedule } from './state'
import './scheduleBar.css'

type Bar = { surfaceId: string; onOpenDay: (day: number) => void }
type Panel = { anchor: AnchorRect; kind: 'filter' | 'now'; time: number }

export function ScheduleBar({ surfaceId, onOpenDay }: Bar) {
  const { t, intl } = useAiwsText()
  const store = useStore()
  const phone = usePhone()
  const presence = usePresence()
  const ui = useWorkspaceUi()
  const focus = useFullscreen(store, surfaceId)
  const schedule = useSchedule(surfaceId, 'bar')
  const { params, update, stopsId, choicesId, placesId, summaryId, tableId, mapId, fields: f } = schedule
  const plan = useProjectedRecords(stopsId, tableId)
  const { snapshot: groups } = useRecords(choicesId)
  const { snapshot: places } = useRecords(placesId)
  const { snapshot: trip } = useRecords(summaryId)
  const summary = trip.rows.find(r => r.record_id === schedule.refs?.summary?.record_id)
  const [panel, setPanel] = useState<Panel | null>(null)
  const base = plan.base
  const fmt = useMemo(() => new Intl.DateTimeFormat(intl, { month: 'short', day: 'numeric', timeZone: 'UTC' }), [intl])
  const day = (date: string) => relativeDayNumber('date', date, { base })
  const selected = /^D\d+$/.test(params.day) ? day(params.day) : null
  const plans = useMemo(() => [...plan.rows].sort(chronological(f, base)), [plan.rows, base, f])
  const end = Math.min(REL_MAX, lastDay(plans, f, day, textOf(summary?.values.end_date)))
  const label = (n: number) => {
    const date = resolveRelDate('D' + n, { base })
    return 'D' + n + (date ? ' · ' + fmt.format(new Date(date + 'T00:00:00Z')) : '')
  }
  const error = schedule.error || plan.error || places.error || groups.error || trip.error
  if (error) return <span className="aiws-error" role="alert">{error}</span>
  if (!tableId || !mapId || !stopsId || !placesId || plan.loading || trip.loading || places.loading || groups.loading) return <span role="status">{t('aiworkspace.blocks.loading')}</span>
  const all = t('aiworkspace.map.allDays')
  const clear = () => { update(null); setPanel(null) }
  const showDay = (n: number) => { update({ day: 'D' + n }); setPanel(null) }
  const activeFilters = [presence.members.find(m => m.principal === params.member)?.name || params.member, params.route, params.tag && '#' + params.tag].filter(Boolean).join(' · ')
  const hasFilter = Boolean(activeFilters)
  const filters = <div className="aiws-schedule-filters">
    {([
      ['member', t('aiworkspace.map.member'), plans.flatMap(row => strings(row.values[f.members]))],
      ['route', t('aiworkspace.map.routes'), plans.map(row => textOf(row.values[f.route]))],
      ['tag', t('aiworkspace.map.tag'), places.rows.flatMap(row => tagsOf(row.values[f.tags]))],
    ] as const).map(([key, title, list]) =>
      <label key={key}>{title}
        <select data-testid={'aiws-schedule-' + key} value={params[key]} onChange={e => update({ [key]: e.target.value })}>
          <option value="">{all}</option>
          {[...new Set([...list, params[key]])].filter(Boolean).map(id => <option key={id} value={id}>
            {key === 'member' ? presence.members.find(m => m.principal === id)?.name ?? id : id}
          </option>)}
        </select>
      </label>)}
    <button className="aiws-link" type="button" onClick={clear}>{t('aiworkspace.map.clearFilters')}</button>
  </div>

  const current = (now: number) => {
    const { today, status } = atScheduleTime(plans, groups.rows, stopsId, choicesId, f, base, now, store.session.principal ?? undefined)
    const describe = (row: QueryRow) => {
      const v = row.values
      const notes = atTarget(ui.annotations, stopsId, row.record_id)
      const resolution = notes.filter(n => n.payload.resolution).sort((a, b) =>
        (b.envelope.resolution_at ?? b.envelope.content_rev) - (a.envelope.resolution_at ?? a.envelope.content_rev))[0]?.payload.resolution
      const id = recordAt(resolution?.ref ?? v[f.place], placesId)
      const record = places.rows.find(place => place.record_id === id)
      const place = record ? placeItem(id, record.values) : null
      const url = place && navigateHere(place)
      const when = textOf(v[f.time]) || optionLabel(plan.fields, f.period, textOf(v[f.period]))
      const locate = () => {
        schedule.select(row.record_id, 'bar', { day: 'D' + day(textOf(v[f.date])), tag: '', route: '', member: '' })
        if (phone) showFullscreen(store, place?.lat != null && place.lon != null ? mapId : tableId)
        setPanel(null)
      }
      return <div className="aiws-schedule-stop" key={row.record_id}>
        <button type="button" data-testid={'aiws-schedule-go-' + row.record_id} onClick={locate}>
          <b>{[when, textOf(v[f.title]), textOf(v[f.route])].filter(Boolean).join(' · ')}</b>
          <span>{place?.title || textOf(v[f.location_text])}</span>
          {resolution?.text && <span>{resolution.text}</span>}
        </button>
        {url && <a className="aiws-link" href={url} target="_blank" rel="noopener">{t('aiworkspace.map.navigateHere')}</a>}
      </div>
    }
    const empty = !status.current.length && !status.next.length && !status.vague.length
    return <div className="aiws-schedule-current">
      {today === null ? t('aiworkspace.map.unknownStart') : <b>{label(today)} · {base?.tz}</b>}
      {today !== null && empty && <span>{today < 0 ? t('aiworkspace.map.early') : today > end ? t('aiworkspace.map.late') : t('aiworkspace.map.noStops')}</span>}
      {status.current.map(describe)}
      {status.next.length > 0 && <b>{t('aiworkspace.map.nextStop')}</b>}
      {status.next.map(describe)}
      {empty && status.recent && <><b>{t('aiworkspace.map.recentStop')}</b>{describe(status.recent)}</>}
      {status.vague.length > 0 && <b>{t('aiworkspace.map.periodOnly')}</b>}
      {status.vague.map(describe)}
      {empty && status.nearest != null && <button type="button" className="aiws-link" onClick={() => showDay(status.nearest!)}>{label(status.nearest)}</button>}
    </div>
  }
  const open = (el: HTMLElement, kind: Panel['kind']) => setPanel({ kind, anchor: anchorOf(el), time: Date.now() })
  const nowLabel = t('aiworkspace.map.now')
  const filterLabel = t('aiworkspace.map.filters')
  const filterTitle = [filterLabel, activeFilters].filter(Boolean).join(' · ')
  const openDay = selected !== null && <button type="button" className="aiws-schedule-open" data-testid="aiws-schedule-open" onClick={() => { setPanel(null); onOpenDay(selected) }}>
    {t('aiworkspace.map.openDay', { n: selected })}
  </button>
  return <div className="aiws-schedule-bar" data-testid="aiws-schedule-bar" data-phone={phone || undefined}>
    <select aria-label={t('aiworkspace.map.days')} data-testid="aiws-schedule-day" value={params.day} onChange={e => update({ day: e.target.value })}>
      <option value="all">{all}</option>
      {Array.from({ length: end + 1 }, (_, n) => <option key={n} value={'D' + n}>{label(n)}</option>)}
      {selected !== null && selected > end && <option value={params.day}>{label(selected)}</option>}
      <option value="none">{t('aiworkspace.map.unplanned')}</option>
    </select>
    <button type="button" className="is-now" data-testid="aiws-schedule-now" onClick={e => open(e.currentTarget, 'now')}>
      {!phone && <Clock3 size={16} />}{nowLabel}
    </button>
    <button type="button" className="is-filter" aria-label={filterTitle} title={filterTitle} data-testid="aiws-schedule-filters" aria-pressed={hasFilter} onClick={e => open(e.currentTarget, 'filter')}>
      <ListFilter size={17} />{!phone && (activeFilters || filterLabel)}
    </button>
    {phone ? <button type="button" data-testid="aiws-schedule-switch" onClick={() => showFullscreen(store, focus === tableId ? mapId : tableId)}>
      {focus === tableId ? <><Map size={15} />{t('aiworkspace.map.title')}</> : <><Table2 size={15} />Plan</>}
    </button> : openDay}
    {phone && hasFilter && <span className="aiws-schedule-applied" title={filterTitle}>{activeFilters}</span>}
    {panel && <ControlPanel label={panel.kind === 'filter' ? filterLabel : nowLabel} anchor={panel.anchor} side="below" onClose={() => setPanel(null)} testId={'aiws-schedule-panel-' + panel.kind}>
      {panel.kind === 'filter' ? filters : current(panel.time)}
      {phone && openDay}
    </ControlPanel>}
  </div>
}
