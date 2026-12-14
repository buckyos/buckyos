import { resolveRelDate } from 'buckyos'
import { recordAt, strings } from '@controls/stops'
import type { Json, QueryRow } from '../../api/types'
import type { Trip } from './pages'

export function totals(orders: readonly QueryRow[], expenses: readonly QueryRow[], trip: Trip) {
  const groups = new Map<string, { paid: number; quote: number; budget: number; quoted: number }>()
  const counted = new Set<string>()
  for (const rows of [orders, expenses]) for (const row of rows) {
    const v = row.values
    const order = rows === orders ? row.record_id : recordAt(v.booking, trip.bookings.entity_id)
    const id = order ? 'order:' + order : 'expense:' + row.record_id
    const currency = String(v.currency || '—').toUpperCase()
    const group = groups.get(currency) ?? { paid: 0, budget: 0, quote: 0, quoted: 0 }
    if (typeof v.budget === 'number') group.budget += v.budget
    if (typeof v.quote === 'number') { group.quote += v.quote; group.quoted++ }
    if (typeof v.paid === 'number' && !counted.has(currency + id)) {
      counted.add(currency + id)
      group.paid += v.paid
    }
    groups.set(currency, group)
  }
  return groups
}

const names = (value: Json) => typeof value === 'string' ? value.split(/[,，、\n]+/).map(n => n.trim()).filter(Boolean) : []
const people = (v: QueryRow['values']) => [...strings(v.members), ...names(v.member_names)]
export function bookingNeeds(trip: Trip, rows: (id: string) => readonly QueryRow[], start: string) {
  const orders = new Map(rows(trip.bookings.entity_id).map(r => [r.record_id, r]))
  const roster = rows(trip.roster.entity_id).map(r => ({ id: String(r.values.user_id || r.values.did || r.values.title), name: String(r.values.title) }))
  const links = rows(trip.coverage.entity_id)
  return rows(trip.stops.entity_id).filter(r => r.values.needs_booking).map(stop => {
    const v = stop.values
    const date = resolveRelDate(String(v.date ?? ''), { base: { date: start || null } })
    const version = JSON.stringify([date || v.date, v.time, v.duration_min, v.place, v.audience, people(v), v.start_tz])
    const wanted = v.audience === 'members' ? people(v) : v.audience === 'pending' ? [] : roster.map(m => m.id)
    const coverage = links.flatMap(link => {
      if (recordAt(link.values.item, trip.stops.entity_id) !== stop.record_id) return []
      const order = orders.get(recordAt(link.values.booking, trip.bookings.entity_id) ?? '')
      if (!order) return []
      const service = order.values.date
      const changed = !!link.values.confirmed_version && link.values.confirmed_version !== version
      const rescheduled = !!order.values.service_time && !!v.time && order.values.service_time !== v.time
      const mismatch = !!date && typeof service === 'string' && (date < service ||
        Date.parse(date) - Date.parse(service) >= Math.max(1, Number(link.values.nights ?? 1)) * 86400000)
      return [{ link, order, review: order.values.status !== 'cancelled' && (changed || rescheduled || mismatch || order.values.status === 'review') }]
    })
    const confirmed = coverage.filter(c => ['booked', 'partial'].includes(String(c.order.values.status)))
    const covered = new Set(confirmed.flatMap(c => people(c.order.values)))
    const missing = wanted.filter(id => !covered.has(id)).map(id => roster.find(m => m.id === id)?.name ?? id)
    const status = coverage.some(c => c.review) ? 'review' : !coverage.length ? 'missing' : coverage.every(c => c.order.values.status === 'cancelled')
      ? 'cancelled' : !confirmed.length ? 'pending' : missing.length || !wanted.length ? 'partial' : 'booked'
    return { stop, date, status, coverage, missing, version }
  })
}
