function totals(orders, expenses, trip, defaultCurrency) {
  const groups = new Map()
  const counted = new Set()
  const excluded = new Set(orders.filter(row => ['summary', 'included'].includes(row.values.billing)).map(row => row.record_id))
  for (const rows of [orders, expenses]) for (const row of rows) {
    const v = row.values
    const order = rows === orders ? row.record_id : recordAt(v.booking, trip.bookings.entity_id)
    if (excluded.has(order)) continue
    const id = order ? 'order:' + order : 'expense:' + row.record_id
    const currency = (String(v.currency || '').trim() || defaultCurrency || '—').toUpperCase()
    const group = groups.get(currency) ?? { paid: 0, budget: 0, quote: 0, quoted: 0 }
    if (typeof v.budget === 'number') group.budget += v.budget
    if (typeof v.quote === 'number') { group.quote += v.quote; group.quoted++ }
    if (typeof v.paid === 'number' && !counted.has(currency + id)) {
      counted.add(currency + id)
      group.paid += v.paid
    }
    groups.set(currency, group)
  }
  for (const [unit, group] of groups) {
    if (!/^[A-Z]{3}$/.test(unit)) continue
    const digits = new Intl.NumberFormat('en', { style: 'currency', currency: unit }).resolvedOptions().maximumFractionDigits
    for (const key of ['paid', 'quote', 'budget']) group[key] = Number(group[key].toFixed(digits))
  }
  return groups
}

function reviewTask(order, existing, linked) {
  const id = order.record_id
  const record_id = 'review-' + id
  const fields = linked ? { booking: localRef('bookings', id), category: 'booking' } : {}
  if (!existing) {
    const values = { title: t('reviewOrder') + ' · ' + order.values.title, status: 'todo', assignee: order.values.assignee ?? [], ...fields }
    return { op: 'table.insert_records', source_id: source('todos').entity_id, records: [{ record_id, values }] }
  }
  if (linked && existing.values.booking && localId(existing.values.booking, 'bookings') !== id) throw new Error(t('conflict'))
  const updates = {}
  if (linked && !existing.values.booking) updates.booking = fields.booking
  if (linked && !existing.values.category) updates.category = fields.category
  if (['done', 'skipped'].includes(existing.values.status)) Object.assign(updates, { status: 'todo', done_at: null })
  return Object.keys(updates).length ? change('todos', existing, updates) : null
}

const names = (value) => typeof value === 'string' ? value.split(/[,，、\n]+/).map(n => n.trim()).filter(Boolean) : []
const people = (v) => [...strings(v.members), ...names(v.member_names)]
function bookingNeeds(trip, rows, start) {
  const orders = new Map(rows(trip.bookings.entity_id).map(r => [r.record_id, r]))
  const aliases = identityMap(rows(trip.roster.entity_id))
  const roster = rows(trip.roster.entity_id).map(r => ({ id: String(r.values.did || r.values.user_id || r.values.title), name: String(r.values.title) }))
  const links = rows(trip.coverage.entity_id)
  const choices = trip.choices ? rows(trip.choices.entity_id) : []
  return chosenRows(rows(trip.stops.entity_id), choices).filter(r => r.values.needs_booking).map(stop => {
    const v = stop.values
    const date = resolveRelDate(String(v.date ?? ''), { base: { date: start || null } })
    const groupIds = v.audience === 'members' ? idsOf(v.group_ids).sort() : []
    const groups = groupIds.map(id => team.groups.find(g => g.group_id === id))
    const verify = v.audience === 'pending' || groups.some(g => !g?.members)
    const canonical = id => id.startsWith('did:') ? id : aliases.get(id) || id
    const wanted = idsOf((v.audience === 'members' ? [...people(v), ...groups.flatMap(g => g?.members || [])] :
      v.audience === 'pending' ? [] : roster.map(m => m.id)).map(canonical)).sort()
    const version = JSON.stringify([date || v.date, v.time, v.duration_min, v.place, v.origin, v.destination, v.audience, groupIds, wanted, v.start_tz, v.end_tz])
    const coverage = links.flatMap(link => {
      if (recordAt(link.values.item, trip.stops.entity_id) !== stop.record_id) return []
      const order = orders.get(recordAt(link.values.booking, trip.bookings.entity_id) ?? '')
      if (!order) return []
      const service = order.values.date
      const changed = !verify && !!link.values.confirmed_version && link.values.confirmed_version !== version
      const rescheduled = !!order.values.service_time && !!v.time && order.values.service_time !== v.time
      const mismatch = !!date && typeof service === 'string' && (date < service ||
        Date.parse(date) - Date.parse(service) >= Math.max(1, Number(link.values.nights ?? 1)) * 86400000)
      return [{ link, order, review: order.values.status !== 'cancelled' && (changed || rescheduled || mismatch || order.values.status === 'review') }]
    })
    const confirmed = coverage.filter(c => ['booked', 'partial'].includes(String(c.order.values.status)))
    const covered = new Set(confirmed.flatMap(c => people(c.order.values).map(canonical)))
    const missing = wanted.filter(id => !covered.has(id)).map(id => roster.find(m => m.id === id)?.name ?? id)
    const status = coverage.some(c => c.review) ? 'review' : !coverage.length ? 'missing' : coverage.every(c => c.order.values.status === 'cancelled')
      ? 'cancelled' : !confirmed.length ? 'pending' : verify || missing.length || !wanted.length ? 'partial' : 'booked'
    return { stop, date, status, coverage, missing, version, verify }
  })
}
