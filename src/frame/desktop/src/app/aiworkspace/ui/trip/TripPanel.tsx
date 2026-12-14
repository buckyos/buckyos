import { travelTag } from '../../../../i18n/aiworkspace/scene'
import { ReadingContext } from '../canvas/reading'
import { useContext, useState } from 'react'
import { recordAt } from '@controls/stops'
import { REL_MAX, resolveRelDate } from 'buckyos'
import type { Json, KeyedContent, Operation, QueryRow } from '../../api/types'
import { useEntity, useReadOnlyReason, useStore, useWorkspaceUi } from '../../state/hooks'
import { setConfigOp, useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { useSurfaceConfig } from '../canvas/surfaceManage'
import { useRecords, useRecordSets } from '../controls/data/records'
import { usePeople } from '../people'
import { requestRecordFocus } from '../controls/data/focus'
import { ScheduleBar } from '../controls/schedule/ScheduleBar'
import { requestCoverDialog } from '../cover/cover'
import { openJarvis, canChatWithAgent } from '../jarvis/open'
import { useShell } from '../shell/shellContext'
import { bookingNeeds, totals } from './bookings'
import { change, ensurePage, pageId, tripOf, type Trip } from './pages'
import { SelectMemories } from './SelectMemories'
import './trip.css'

function useTrip(trip: Trip) {
  const store = useStore()
  const ui = useWorkspaceUi()
  const shell = useShell()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const canCreate = !readOnly && !!ui.byId.get('surfaces')?.capabilities.includes('structure')
  const run = async (task: () => Promise<unknown>) => {
    try { await task() } catch (e) { store.notify('error', String(e)) }
  }
  const write = async (id: string, operations: Operation[]) => {
    const res = await store.submit({ editId: id, label: id, operations })
    if (res.status !== 'accepted') throw new Error(res.status + ' · ' + t('aiworkspace.scene.trip.conflict'))
  }
  const open = async (day: number | null, create: boolean) => ui.openEntity(await ensurePage(store, trip, day, ui.annotations, create))
  return { t, store, shell, ui, run, write, open, canCreate, readOnly }
}

function useBookings(trip: Trip) {
  const { snapshots } = useRecordSets([trip.stops, trip.bookings, trip.coverage, trip.expenses, trip.roster, trip.summary, trip.todos].map(r => r.entity_id))
  const rows = (id: string) => snapshots.get(id)?.rows ?? []
  const summary = rows(trip.summary.entity_id).find(r => r.record_id === trip.summary.record_id)
  const error = [...snapshots.values()].find(s => s.error)?.error
  return { rows, summary, error, loading: [...snapshots.values()].some(s => s.loading) }
}

function Orders({ trip }: { trip: Trip }) {
  const { t, run, write, ui, readOnly } = useTrip(trip)
  const { rows, summary, error, loading } = useBookings(trip)
  const people = usePeople()
  const reading = useContext(ReadingContext)
  const openOrder = (record: string) => {
    requestRecordFocus(trip.orders.entity_id, record)
    if (!reading) ui.openEntity(trip.orders.entity_id)
  }
  const can = !readOnly && ui.byId.get(trip.coverage.entity_id)?.capabilities.includes('update')
  if (error || loading) return <span>{error || '…'}</span>
  const needs = bookingNeeds(trip, rows, String(summary?.values.start_date ?? ''))
  const statuses: Record<string, string> = { missing: t('aiworkspace.scene.trip.missing'), pending: t('aiworkspace.scene.trip.pending'), review: t('aiworkspace.scene.trip.review'), cancelled: t('aiworkspace.scene.trip.cancelled'),
    partial: t('aiworkspace.scene.trip.partial'), booked: t('aiworkspace.scene.trip.booked') }
  return <>
    <strong>{t('aiworkspace.scene.trip.reviewTitle')}</strong>
    <p>{t('aiworkspace.scene.trip.privacy')}</p>
    {!needs.length && <p>{t('aiworkspace.scene.trip.markBooking')}</p>}
    {needs.map(item => <div key={item.stop.record_id} className="aiws-trip-need" data-state={item.status} data-testid={'trip-need-' + item.stop.record_id}>
      <div className="aiws-trip-date">{[item.date || item.stop.values.date, item.stop.values.time].filter(Boolean).join(' · ')}</div>
      <b>{String(item.stop.values.title)} · <span>{statuses[item.status]}</span></b>
      {!!item.missing.length && <p>{t('aiworkspace.scene.trip.remaining')} · {item.missing.join(', ')}</p>}
      {item.coverage.map(({ link, order }) => <div key={link.record_id}>
        <button type="button" disabled={!ui.byId.get(trip.orders.entity_id)?.capabilities.includes('read')} onClick={() => openOrder(order.record_id)}>{String(order.values.title)}</button>
        {[order.values.date, order.values.service_time, Array.isArray(order.values.assignee) ? order.values.assignee.map(id => people.nameOf(String(id))).join(', ') : order.values.assignee && people.nameOf(String(order.values.assignee))].filter(Boolean).join(' · ')}
        {can && link.values.confirmed_version !== item.version && <button onClick={() => void run(() => write('Confirm ' + link.record_id, [change(trip.coverage, link, { confirmed_version: item.version })]))}>
          {t('aiworkspace.scene.trip.confirmPlan')}</button>}
      </div>)}
    </div>)}
    {[...totals(rows(trip.bookings.entity_id), rows(trip.expenses.entity_id), trip)].map(([unit, values]) => <p key={unit}><b>{unit}</b> · {t('aiworkspace.scene.trip.quote')} {values.quoted ? values.quote : '—'} · {t('aiworkspace.scene.trip.budget')} {values.budget} · {t('aiworkspace.scene.trip.paid')} {values.paid}</p>)}
    <button onClick={() => ui.openEntity(trip.orders.entity_id)}>{t('aiworkspace.scene.trip.orders')}</button>
  </>
}

function Prepare({ trip }: { trip: Trip }) {
  const { summary, rows, error, loading } = useBookings(trip)
  const { store, run, open, t, write, ui, shell, canCreate, readOnly } = useTrip(trip)
  const [draft, edit] = useState<{ row: QueryRow; start: string; end: string; zone: string }>()
  const [day, setDay] = useState(1)
  const [last, setLast] = useState(1)
  const [stop, setStop] = useState('')
  const [prompt, setPrompt] = useState<string>()
  const [failed, setFailed] = useState<number[]>([])
  if (loading || error || !summary) return <span>{error ?? '…'}</span>
  const live = { row: summary, start: String(summary.values.start_date ?? ''), end: String(summary.values.end_date ?? ''), zone: String(summary.values.timezone ?? '') }
  const current = draft ?? live
  const { start, end, zone } = current
  const editable = !readOnly && ui.byId.get(trip.summary.entity_id)?.capabilities.includes('update')
  const save = async () => {
    if ((!start && end) || (end && end < start)) throw new Error(t('aiworkspace.scene.trip.dates'))
    new Intl.DateTimeFormat('en', { timeZone: zone })
    const moves = start !== live.start
    const affected = bookingNeeds(trip, rows, start).flatMap(n => n.coverage.filter(c => c.review).map(c => c.order))
    const orders = new Map(affected.map(o => [o.record_id, o]))
    const todos = rows(trip.todos.entity_id)
    const pages = ui.entities.filter(e => e.kind === 'surface' && e.entity_id.startsWith(trip.day_prefix))
    const due = todos.filter(r => String(r.values.due).startsWith('D'))
    if (moves && !window.confirm([t('aiworkspace.scene.trip.shift'),
      t('aiworkspace.scene.trip.affectedOrders') + ' · ' + [...orders.values()].map(r => r.values.title).join(', '),
      'Day · ' + pages.map(p => p.title).join(', '), t('aiworkspace.scene.trip.deadlines') + ' · ' + due.length].join('\n'))) return
    const ops: Operation[] = [change(trip.summary, current.row, { start_date: start, end_date: end, timezone: zone })]
    if (zone !== live.zone) {
      for (const source of [trip.stops, trip.todos, trip.events]) {
        const { content } = await store.session.read<KeyedContent<{ base_date: Record<string, Json> }>>(source.entity_id)
        ops.push({ op: 'entity.set_keys', ...source, keys: [{ key: 'base_date', value: { ...content.payload.base_date, tz: zone }, expect: { rev: content.key_revs.base_date ?? 0 } }] })
      }
      for (const e of ui.entities.filter(e => e.source_id === trip.photos.entity_id && e.view_type === 'directory')) {
        const read = await store.session.read<KeyedContent<object>>(e.entity_id)
        ops.push(setConfigOp(e.entity_id, { tz: zone }, read.content.key_revs))
      }
    }
    if (moves) for (const [id, order] of orders) {
      const record_id = 'review-' + id
      const existing = todos.find(r => r.record_id === record_id)
      const values = { title: t('aiworkspace.scene.trip.reviewOrder') + ' · ' + order.values.title, status: 'todo', assignee: order.values.assignee ?? [] }
      if (!existing) ops.push({ op: 'table.insert_records', source_id: trip.todos.entity_id, records: [{ record_id, values }] })
      else if (existing.values.status === 'done' || existing.values.status === 'skipped') ops.push(change(trip.todos, existing, { ...values, done_at: null }))
    }
    await write('Trip · D0', ops)
    edit(undefined)
  }
  const batch = async (days: number[]) => {
    const errors: number[] = []
    let first = ''
    for (const n of days) {
      try {
        const id = await ensurePage(store, trip, n, ui.annotations, canCreate)
        first ||= id
      } catch (e) { errors.push(n); store.notify('error', String(e)) }
    }
    setFailed(errors)
    if (first && !errors.length) ui.openEntity(first)
  }
  const defaultPrompt = t('aiworkspace.scene.trip.suggestPrompt')
  const publish = t('aiworkspace.scene.trip.publishPrompt')
  const assignment = t('aiworkspace.scene.trip.assignmentPrompt')
  const draftText = ['D' + day + ' – D' + last, trip.day_prefix + day, 'Plan=' + trip.stops.entity_id + (stop ? '/' + stop : ''),
    'places=' + trip.places.entity_id, 'choices=' + trip.choices.entity_id, 'summary=' + trip.summary.entity_id + '/' + trip.summary.record_id,
    'orders=' + trip.bookings.entity_id, 'coverage=' + trip.coverage.entity_id].join(' · ') + '\n' + defaultPrompt
  return <>
    <strong>{String(summary.values.title)}</strong>
    <div><label>D0 <input type="date" disabled={!editable} data-testid="trip-start" value={start} onChange={e => edit({ ...current, start: e.target.value })}/></label>
      <label>{t('aiworkspace.scene.trip.end')} <input type="date" disabled={!editable} value={end} onChange={e => edit({ ...current, end: e.target.value })}/></label>
      <input aria-label={t('aiworkspace.scene.trip.timezone')} size={12} disabled={!editable} value={zone} onChange={e => edit({ ...current, zone: e.target.value })}/>
      <button disabled={!draft} onClick={() => void run(save)} data-testid="trip-save">{t('aiworkspace.scene.trip.save')}</button>
      {draft && draft.row.rev !== summary.rev && <button onClick={() => edit({ ...draft, row: summary })}>{t('aiworkspace.scene.trip.keepDraft')} · {live.start} / {live.end} {live.zone}</button>}</div>
    <div>Day <input type="number" min="0" max={REL_MAX} value={day} onChange={e => { setDay(+e.target.value); setLast(+e.target.value); setPrompt(undefined) }}/> – <input type="number" min={day} max={REL_MAX} value={last} onChange={e => { setLast(+e.target.value); setPrompt(undefined) }}/>
      <button data-testid="trip-create" disabled={last < day || last > REL_MAX || day < 0} onClick={() => void run(() => day === last ? open(day, canCreate) : batch(Array.from({ length: last - day + 1 }, (_, i) => day + i)))}>
        {t('aiworkspace.scene.trip.open')}</button>
      {!!failed.length && <button onClick={() => void run(() => batch(failed))}>{t('aiworkspace.scene.trip.retry')} {failed.join(', ')}</button>}
      <select aria-label={t('aiworkspace.scene.trip.selectStop')} value={stop} onChange={e => { setStop(e.target.value); setPrompt(undefined) }}>
        <option value="">{t('aiworkspace.scene.trip.allStops')}</option>
        {rows(trip.stops.entity_id).map(r => <option key={r.record_id} value={r.record_id}>{String(r.values.title)}</option>)}
      </select>
      <button onClick={() => setPrompt(draftText)}>{t('aiworkspace.scene.trip.suggest')}</button>
      <button onClick={() => setPrompt(draftText.replace(defaultPrompt, publish))}>{t('aiworkspace.scene.trip.askAgent')}</button>
      <button onClick={() => setPrompt(draftText.replace(defaultPrompt, assignment))}>{t('aiworkspace.scene.trip.checkOrders')}</button>
    </div>
    <textarea rows={3} value={prompt ?? draftText} onChange={e => setPrompt(e.target.value)}/>
    <div><button onClick={() => void run(() => navigator.clipboard.writeText(prompt ?? draftText))}>{t('aiworkspace.scene.trip.copyPrompt')}</button>
      {canChatWithAgent(shell.identity) && <button onClick={() => void run(async () => { await navigator.clipboard.writeText(prompt ?? draftText); openJarvis() })}>{t('aiworkspace.scene.trip.copyAndOpen')}</button>}</div>
  </>
}

function Finish({ trip, publish }: { trip: Trip; publish: boolean }) {
  const { run, open, t, canCreate, store, ui, write, readOnly } = useTrip(trip)
  const settings = useWorkspaceSettings()
  const { snapshot } = useRecords(trip.todos.entity_id)
  const task = snapshot.rows.find(r => r.record_id === trip.finish.record_id)
  const home = trip.memory.entity_id
  const finish = async () => {
    if (!task || !settings.value.cover || settings.writeReason || !window.confirm(t('aiworkspace.scene.trip.publishConfirm'))) return
    const tags = [...new Set([...(settings.value.tags ?? []), travelTag])]
    if (settings.value.default_surface !== home || !settings.value.tags?.includes(travelTag)) {
      const result = await settings.update({ default_surface: home, tags })
      if (result.status !== 'accepted') throw new Error(result.status)
    }
    const { config } = (await store.session.read<KeyedContent<{ config: Record<string, Json> }>>('root')).content.payload
    if (config.default_surface !== home || !Array.isArray(config.tags) || !config.tags.includes(travelTag) || !config.cover) throw new Error(t('aiworkspace.scene.trip.verify'))
    if (task.values.status !== 'done') await write('Memories', [change(trip.todos, task, { status: 'done', done_at: new Date().toISOString() })])
    store.notify('info', t('aiworkspace.scene.trip.published'))
  }
  return <>
    <strong>{String(task?.values.title ?? t('aiworkspace.scene.trip.memories'))}</strong>
    {publish && <SelectMemories trip={trip}/>}
    {!publish ? <button disabled={!task || (!canCreate && !ui.byId.has(home))} data-testid="trip-memory" onClick={() => void run(() => open(null, canCreate))}>{t('aiworkspace.scene.trip.resume')}</button>
      : settings.writeReason ? <span>{settings.writeReason}</span> : <>
        <button onClick={requestCoverDialog}>{t('aiworkspace.scene.trip.chooseCover')}</button>
        <button disabled={!task || !settings.value.cover || !!readOnly} data-testid="trip-publish-home" onClick={() => void run(finish)}>{t('aiworkspace.scene.trip.makeHome')}</button>
      </>}
    <button onClick={() => ui.openEntity(trip.overview.entity_id)}>Overview</button>
    <button disabled={!ui.byId.has(trip.orders.entity_id)} onClick={() => ui.openEntity(trip.orders.entity_id)}>{t('aiworkspace.scene.trip.bookings')}</button>
    <button disabled={!ui.byId.has(trip.notes.entity_id)} onClick={() => ui.openEntity(trip.notes.entity_id)}>Notes</button>
    <button disabled={!ui.byId.has(trip.album.entity_id)} onClick={() => ui.openEntity(trip.album.entity_id)}>{t('aiworkspace.scene.trip.photos')}</button>
  </>
}

function TripBody({ trip, surfaceId, kind, day }: { trip: Trip; surfaceId: string; kind: string; day: number }) {
  const reading = useContext(ReadingContext)
  const { run, ui, t, open, canCreate } = useTrip(trip)
  const { snapshot } = useRecords(kind === 'day' ? trip.stops.entity_id : undefined)
  const moved = kind !== 'day' || snapshot.loading || snapshot.error ? [] : ui.annotations.flatMap(note => {
    const id = recordAt(note.payload.target, trip.stops.entity_id)
    const item = snapshot.rows.find(row => row.record_id === id)
    if (!item || item.values.date === 'D' + day || !ui.entities.some(e => e.parent_id === surfaceId && e.source_id === note.entityId)) return []
    return [String(item.values.title) + ' → ' + (item.values.date || t('aiworkspace.scene.trip.unscheduled'))]
  })
  if (kind === 'bar') return <ScheduleBar reading={reading} surfaceId={surfaceId} onOpenDay={n => {
    const exists = ui.byId.has(pageId(trip, n))
    if (exists || !canCreate || window.confirm(t('aiworkspace.scene.trip.createDay') + ' · Day ' + n + '?')) void run(() => open(n, canCreate))
  }}/>
  return <div className="aiws-trip-panel" data-testid={'trip-' + kind} onPointerDown={e => e.stopPropagation()} onDoubleClick={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}>
    {kind === 'prepare' ? <Prepare trip={trip}/> : kind === 'orders' ? <Orders trip={trip}/> : kind === 'day' ? <>
      <strong>Day {day} · {resolveRelDate('D' + day, { base: snapshot.base }) ?? t('aiworkspace.scene.trip.datePending')}</strong>
      {([['overview', 'Overview'], ['orders', t('aiworkspace.scene.trip.bookings')], ['notes', 'Notes'], ['album', t('aiworkspace.scene.trip.photos')]] as const).map(([key, title]) =>
        <button key={key} disabled={!ui.byId.has(trip[key].entity_id)} onClick={() => ui.openEntity(trip[key].entity_id)}>{title}</button>)}
      {!!moved.length && <span role="status">{t('aiworkspace.scene.trip.moved')} · {[...new Set(moved)].join(', ')}</span>}
    </> : <Finish trip={trip} publish={kind === 'publish'}/>}
  </div>
}

export function TripPanel({ surfaceId, kind }: { surfaceId: string; kind: string }) {
  const { config } = useSurfaceConfig(surfaceId)
  const surface = useEntity(surfaceId)
  const trip = tripOf(config.trip)
  return trip && surface?.kind === 'surface' ? <TripBody trip={trip} surfaceId={surfaceId} kind={kind} day={Number(config.trip_day)}/> : null
}
