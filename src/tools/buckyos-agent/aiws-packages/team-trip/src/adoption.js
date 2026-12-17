const adoptionRows = rows => rows.map(({ record_id, rev }) => [record_id, rev]).sort(([a], [b]) => a < b ? -1 : a > b ? 1 : 0)
const adoptionById = rows => new Map(rows.map(row => [row.record_id, row]))
const adoptionViewFields = new Set(['chosen', 'effective_place', 'place_address', 'place_category', 'place_cover', 'draft', 'original', 'from_draft'])
function draftForBudget(id, get = data) {
  const { team_size, currency, destination, origin, start_date, month } = get('trip').find(r => r.record_id === 'summary').values
  const trip = { team_size, currency, destination, origin, start_date, month }
  const own = name => get(name).filter(r => r.values.draft === id && !r.tree?.context)
  const plan = own('draft_plan'), choices = own('draft_choices')
  const version = keyFor('plan', id, team_size, currency, destination, origin, month, adoptionRows(plan), adoptionRows(choices))
  return { plan, choices, trip, version }
}
function pricingRequest(scope, notes) {
  const { plan, choices, trip, version } = scope
  const selected = new Set(choices.map(r => localId(r.values.selected, 'draft_plan')))
  const ignored = new Set([...adoptionViewFields, 'materials', 'walk_asset', 'walk', 'path'])
  return { notes, version, trip, plan: plan.filter(r => !r.values.choice || selected.has(r.record_id)).map(({ record_id, values }) =>
    ({ record_id, values: Object.fromEntries(Object.entries(values).filter(([k, v]) => !ignored.has(k) && v != null)) })),
    choices: choices.map(({ record_id, values: { title, selected } }) => ({ record_id, values: { title, selected } })) }
}
const quoteCurrency = (v, base) => (String(v.currency || '').trim() || String(base || '').trim() || '—').toUpperCase()
function estimateBudget(row, scope, get = data) {
  const b = row.values
  const quotes = get('quotes').filter(q => q.values.budget === row.record_id)
  const orders = adoptionById(quotes)
  const selected = new Set(scope.choices.map(r => localId(r.values.selected, 'draft_plan')))
  const items = adoptionById(scope.plan.filter(r => !r.values.choice || selected.has(r.record_id)))
  const people = Number.isSafeInteger(b.people) && b.people > 0 ? b.people : null
  const groups = new Map()
  let valid = true
  for (const { values: v } of quotes) {
    if (v.status !== 'to-book' || v.paid != null || v.parent && !orders.has(v.parent) ||
        v.items != null && (!Array.isArray(v.items) || v.items.some(id => !items.has(id))) ||
        v.nights != null && (!Number.isInteger(v.nights) || v.nights < 1) ||
        v.quote != null && !(Number.isFinite(v.quote) && v.quote >= 0)) valid = false
    if (['summary', 'included'].includes(v.billing)) continue
    const currency = quoteCurrency(v, b.currency)
    const group = groups.get(currency) || { currency, known: 0, missing: 0, amount: 0 }
    if (Number.isFinite(v.quote) && v.quote >= 0) {
      group.known++
      group.amount += v.quote
    } else group.missing++
    groups.set(currency, group)
  }
  const sums = [...groups.values()].map(g => {
    const digits = /^[A-Z]{3}$/.test(g.currency) ? new Intl.NumberFormat('en', { style: 'currency', currency: g.currency }).resolvedOptions().maximumFractionDigits : 2
    const round = n => Number(n.toFixed(digits))
    const limit = Number.isFinite(b.limit) && g.currency !== '—' && quoteCurrency(b) === g.currency
    return { ...g, amount: round(g.amount), average: people && g.known ? round(g.amount / people) : null,
      balance: limit && g.known && !g.missing && groups.size === 1 ? round(b.limit - g.amount) : null }
  })
  const stale = b.version !== scope.version
  const complete = b.complete && quotes.length > 0
  return { row, quotes, sums, people, valid, complete, stale, usable: complete && !stale && valid,
    version: keyFor('budget', row.record_id, row.rev, adoptionRows(quotes)) }
}
const budgetMoney = n => n.toLocaleString(aiws.locale, { maximumFractionDigits: 3 })
function estimateText(estimate) {
  return estimate.sums.map(g => [
    g.currency, g.known ? (g.missing ? tr('已知小计 ', 'Subtotal ') : tr('参考合计 ', 'Estimate ')) + budgetMoney(g.amount) : '',
    g.average != null && tr('人均 ', 'Per person ') + budgetMoney(g.average),
    g.missing && tr('待询价 ', 'Missing prices ') + g.missing,
    g.balance != null && (g.balance < 0 ? tr('超出 ', 'Over ') : tr('余 ', 'Remaining ')) + budgetMoney(Math.abs(g.balance)),
  ].filter(Boolean).join(' · ')).join(' / ')
}
function renderEstimate(parent, estimate, scope) {
  const { row, people, complete, stale, quotes } = estimate
  const b = row.values, grid = el('div'), table = el('table'), header = el('tr')
  const card = el('details', null, 'budget-' + row.record_id)
  const name = el('summary', b.title)
  name.append(el('strong', estimateText(estimate)))
  card.append(name)
  if (!estimate.usable) {
    card.dataset.state = 'review'
    name.append(el('span', stale ? tr('草案或人数有变，请重新估价', 'Draft or group changed. Reprice to use this estimate.') :
      !complete ? tr('等待完整报价', 'Waiting for complete estimate') : tr('请复核订单关联、价格或状态', 'Check order links, prices or statuses')))
  }
  card.append(el('p', [b.notes, people ? people + tr(' 人', ' people') : tr('人数待核对', 'Verify group size'),
    b.limit != null && [tr('全团预算', 'Group budget'), quoteCurrency(b), budgetMoney(b.limit)].join(' '), b.assumptions].filter(Boolean).join(' · ')))
  const items = adoptionById(scope.plan)
  for (const label of [tr('订单与日常费用', 'Orders and costs'), tr('日程', 'Schedule'), tr('人数与计价', 'Party and quantity'),
    tr('参考总价', 'Quote'), tr('计费与预订', 'Billing and booking'), tr('依据与缺口', 'Basis and gaps')]) header.append(el('th', label))
  table.append(header)
  for (const { values: v } of quotes) {
    const line = el('tr')
    const labels = { summary: tr('汇总单', 'Summary'), included: tr('已含', 'Included'), independent: tr('独立', 'Independent') }
    const when = [v.date, v.service_time, v.nights && v.nights + tr(' 晚', ' nights'), ...strings(v.items).map(id =>
      stale ? id : items.get(id)?.values.title || id)]
    for (const value of [v.title, when.filter(Boolean).join(' · '), [v.member_names, v.quantity].filter(Boolean).join(' · '),
      Number.isFinite(v.quote) ? quoteCurrency(v, b.currency) + ' ' + budgetMoney(v.quote) : tr('待询价', 'Unknown'),
      [labels[v.billing || 'independent'], v.needs_booking ? tr('待预订', 'To book') : tr('费用', 'Expense')].join(' · '), v.basis]) {
      line.append(el('td', value || '—'))
    }
    table.append(line)
  }
  grid.className = 'trip-quote-grid'
  grid.append(table)
  card.append(grid)
  parent.append(card)
}

function adoptionIds(incoming, existing) {
  const active = adoptionById(existing)
  const byDraft = new Map(existing.map(row => [row.values.from_draft, row.record_id]))
  const assigned = new Set(), map = new Map()
  for (const row of incoming) {
    const previous = byDraft.get(row.record_id) || row.values.original
    const id = active.has(previous) ? previous : newId()
    if (assigned.has(id)) throw new Error(t('conflict'))
    assigned.add(id)
    map.set(row.record_id, id)
  }
  return map
}
function adoptionPlan(scope, get) {
  const stops = get('stops'), choices = get('choices')
  const activityIds = adoptionIds(scope.plan, stops), groupIds = adoptionIds(scope.choices, choices)
  const invalid = () => { throw new Error(tr('请核对草案的父项、备选组、选中项和日期。', 'Check parents, choices, selections and dates in this draft.')) }
  const mapped = (ref, from, to, ids) => {
    const id = ids.get(localId(ref, from))
    if (!id) invalid()
    return localRef(to, id)
  }
  const selected = new Map()
  const groups = scope.choices.map(({ record_id, values: v }) => {
    const values = { title: v.title, from_draft: record_id }
    if (v.selected) {
      values.selected = mapped(v.selected, 'draft_plan', 'stops', activityIds)
      const chosen = localId(v.selected, 'draft_plan')
      if (localId(scope.plan.find(r => r.record_id === chosen)?.values.choice, 'draft_choices') !== record_id) invalid()
      selected.set(record_id, chosen)
    }
    return { record_id: groupIds.get(record_id), values }
  })
  const active = new Set()
  const plan = scope.plan.map(({ record_id, values: v }) => {
    const values = Object.fromEntries(Object.entries(v).filter(([field]) => !adoptionViewFields.has(field)))
    values.from_draft = record_id
    if (v.parent) values.parent = mapped(v.parent, 'draft_plan', 'stops', activityIds)
    if (v.choice) values.choice = mapped(v.choice, 'draft_choices', 'choices', groupIds)
    if (!v.choice || selected.get(localId(v.choice, 'draft_choices')) === record_id) active.add(record_id)
    return { record_id: activityIds.get(record_id), values }
  })
  if (!active.size) invalid()
  return { plan, groups, activityIds, active }
}
function replacePlan(name, before, after, fields) {
  const valid = fields.map(f => f.field_id).filter(k => !adoptionViewFields.has(k) || k === 'from_draft')
  const previous = adoptionById(before), ids = adoptionById(after)
  const edits = [], inserts = [], deleted = []
  for (const { record_id, values } of after) {
    const row = previous.get(record_id)
    if (!row) {
      inserts.push({ record_id, values })
      continue
    }
    const changes = {}
    for (const key of valid) {
      if (!Object.hasOwn(values, key) && !['choice', 'selected', 'parent'].includes(key) && !row.values.from_draft) continue
      if (['materials', 'walk_asset'].includes(key) && !values[key]) continue
      if (JSON.stringify(row.values[key] ?? null) !== JSON.stringify(values[key] ?? null)) changes[key] = values[key] ?? null
    }
    if (Object.keys(changes).length) edits.push(...change(name, row, changes).values)
  }
  for (const r of before) if (!ids.has(r.record_id)) deleted.push(...remove(name, r).records)
  const source_id = source(name).entity_id, ops = []
  if (inserts.length) ops.push({ op: 'table.insert_records', source_id, records: inserts })
  if (edits.length) ops.push({ op: 'table.set_values', source_id, values: edits })
  if (deleted.length) ops.push({ op: 'table.delete_records', source_id, records: deleted, owned_bodies: 'detach' })
  return ops
}

function archivePlan(get, title) {
  const clean = row => ({ record_id: row.record_id, values: row.values, body_ref: row.body_ref })
  const previous = get('trip').find(r => r.record_id === 'summary').values
  const text = JSON.stringify({ start_date: previous.start_date, timezone: previous.timezone, adoption: previous.adoption, style: previous.style,
    stops: get('stops').map(clean), choices: get('choices').map(clean), current: get('current').map(clean), coverage: get('coverage').map(clean) })
  const batch = newId(), records = []
  for (let pos = 0; pos < text.length;) {
    let end = pos + 60000
    if (/[\uD800-\uDBFF]/.test(text[end - 1] || '')) end--
    records.push({ record_id: newId(), values: { batch, title, part: records.length, snapshot: text.slice(pos, end) } })
    pos = end
  }
  return { op: 'table.insert_records', source_id: source('plan_history').entity_id, records }
}
function renderPlanHistory(parent) {
  const batches = new Map()
  for (const { values } of data('plan_history')) {
    if (!batches.has(values.batch)) batches.set(values.batch, [])
    batches.get(values.batch).push(values)
  }
  for (const batch of [...batches.values()].reverse()) {
    const card = el('details', null, 'plan-history')
    card.append(el('summary', batch[0].title))
    card.ontoggle = () => {
      if (!card.open || card.children.length > 1) return
      try {
        const past = JSON.parse(batch.sort((a, b) => a.part - b.part).map(p => p.snapshot).join(''))
        for (const { record_id, values: v } of past.stops) {
          const orders = past.coverage.filter(c => localId(c.values.item, 'stops') === record_id)
          const line = el('p', [v.date, v.time || v.period, v.title, v.note, record_id, v.materials?.entity_id].filter(Boolean).join(' · '))
          for (const o of orders) {
            const record = localId(o.values.booking, 'bookings')
            if (record) line.append(button(t('orders') + ' · ' + record, () => aiws.emit('order', { record })))
          }
          card.append(line)
        }
      } catch { card.append(el('p', t('unavailable'))) }
    }
    parent.append(card)
  }
}

function adoptionWork(mapping, estimate, get, d0, accounting) {
  const { plan, activityIds, active } = mapping
  const byId = adoptionById(plan), before = adoptionById(get('stops'))
  const previousStart = get('trip').find(r => r.record_id === 'summary').values.start_date
  const live = new Set([...active].map(id => activityIds.get(id)))
  const tasks = adoptionById(get('todos')), orders = adoptionById(get('bookings'))
  const day = date => resolveRelDate(date, { base: { date: d0 } })
  const changes = [], review = new Set(), covered = new Set(), locked = new Set(), pending = new Map()
  const orderLinks = new Map(), links = get('coverage')
  for (const { values } of links) {
    const id = localId(values.booking, 'bookings')
    if (!orderLinks.has(id)) orderLinks.set(id, new Set())
    orderLinks.get(id).add(localId(values.item, 'stops'))
  }
  const selected = (estimate?.quotes || []).filter(q => q.values.needs_booking)
  const selectedIds = adoptionById(selected)
  const automatic = r => r.values.from_quote && r.values.status === 'to-book' && r.values.paid == null &&
    !r.values.assignee?.length && r.revs.from_quote === r.rev
  const retired = new Set()
  for (const order of orders.values()) {
    const { record_id: id, values: v } = order
    if (v.status === 'cancelled') continue
    const items = orderLinks.get(id) || new Set()
    if (automatic(order) && !selectedIds.has(v.from_quote)) {
      changes.push(change('bookings', order, { status: 'cancelled', ...(accounting ? { quote: null } : {}) }))
      retired.add(id)
      continue
    }
    if (v.from_quote) pending.set(v.from_quote, order)
    for (const item of items) {
      if (live.has(item)) covered.add(item)
      if (!automatic(order)) locked.add(item)
      const now = byId.get(item)?.values, old = before.get(item)?.values
      if (!live.has(item) || !old || !now || day(now.date) !== resolveRelDate(old.date, { base: { date: previousStart } }) ||
          ['time', 'place', 'origin', 'destination', 'audience', 'members', 'group_ids', 'member_names', 'duration_min', 'start_tz', 'end_tz', 'needs_booking'].some(k =>
            JSON.stringify(now[k] ?? null) !== JSON.stringify(old[k] ?? null))) review.add(id)
    }
  }
  for (const id of review) {
    const op = reviewTask(orders.get(id), tasks.get('review-' + id), true)
    if (op) changes.push(op)
  }
  const keep = new Set()
  const execution = (stop, type, title, date, order, nights, members) => {
    const id = keyFor('arrange', order || '', order ? '' : stop.record_id)
    const prior = tasks.get(id)
    const lodging = type === 'lodging'
    const parent = lodging ? 'hotel' : 'tickets'
    const scope = members || (stop && (stop.values.audience === 'members' ? [...people(stop.values), ...strings(stop.values.group_ids)].join(', ') :
      stop.values.audience === 'pending' ? tr('成员待核对', 'Check party') : tr('全团', 'Everyone')))
    const label = [lodging ? tr('订房', 'Book stay') : type === 'transport' || type === 'ticket' ? tr('买票', 'Buy tickets') : tr('预订', 'Reserve'),
      title, nights && nights + tr(' 晚', ' nights'), scope].filter(Boolean).join(' · ')
    const ext = { source: { kind: 'trip-adoption' }, title: label }
    const values = { title: label, status: 'todo', category: 'booking', ext }
    if (tasks.has(parent)) values.parent = localRef('todos', parent)
    if (stop) values.item = localRef('stops', stop.record_id)
    if (order) values.booking = localRef('bookings', order)
    if (date) values.due = date
    keep.add(id)
    if (!prior) changes.push(insert('todos', id, values))
    else if (prior.values.ext?.source?.kind === ext.source.kind && prior.values.title === prior.values.ext.title &&
        prior.values.status === 'todo' && prior.rev === prior.revs.ext) changes.push(change('todos', prior, values))
  }
  const targets = q => idsOf(q.values.items).map(id => activityIds.get(id))
  const candidates = selected.filter(q => !targets(q).some(id => locked.has(id)))
  const orderIds = new Map(candidates.map(q => [q.record_id, pending.get(q.record_id)?.record_id || newId()]))
  let added = 0
  for (const { record_id: key, values: v } of candidates) {
    const id = orderIds.get(key), old = pending.get(key)
    if (old && !automatic(old)) continue
    const items = targets(selectedIds.get(key))
    const first = byId.get(items[0])
    const date = v.date || first?.values.date
    const service = day(date)
    if (date && !service) throw new Error(t('dates'))
    const values = { title: v.title, status: 'to-book', from_quote: key, kind: v.kind || 'other' }
    if (service) values.date = service
    if (service && v.nights) values.end_date = resolveRelDate('D' + v.nights, { base: { date: service } })
    if (v.member_names) values.member_names = v.member_names
    if (v.service_time) values.service_time = v.service_time
    if (v.quantity) values.tips = v.quantity
    if (orderIds.has(v.parent)) values.parent = localRef('bookings', orderIds.get(v.parent))
    if (accounting) {
      values.billing = v.billing || 'independent'
      const currency = quoteCurrency(v, estimate.row.values.currency)
      if (currency !== '—') {
        values.currency = currency
        if (v.quote != null) values.quote = v.quote
      }
    }
    if (!old) {
      added++
      changes.push(insert('bookings', id, values))
    } else changes.push(change('bookings', old, values))
    for (const item of items) {
      covered.add(item)
      byId.get(item).values.needs_booking = true
      if (orderLinks.get(id)?.has(item)) continue
      const link = { title: v.title, booking: localRef('bookings', id), item: localRef('stops', item) }
      if (v.nights) link.nights = v.nights
      changes.push(insert('coverage', newId(), link))
    }
    execution(first, v.kind, v.title, date, id, v.nights, v.member_names)
  }
  for (const row of get('current')) {
    if (row.values.item && !live.has(localId(row.values.item, 'stops'))) changes.push(change('current', row, { item: null }))
  }
  for (const row of plan) {
    const v = row.values
    if (live.has(row.record_id) && v.needs_booking && !covered.has(row.record_id))
      execution(row, v.kind === 'visit' ? 'ticket' : v.kind, v.title, v.date)
  }
  for (const task of tasks.values()) {
    const { values: v } = task
    if (task.record_id === 'departure' && v.status === 'todo') changes.push(change('todos', task, { status: 'done', done_at: new Date().toISOString() }))
    if (v.ext?.source?.kind !== 'trip-adoption' || keep.has(task.record_id) || v.assignee?.length || v.status !== 'todo' || task.rev !== task.revs.ext) continue
    if (retired.has(localId(v.booking, 'bookings')) || !v.booking && v.item) changes.push(change('todos', task, { status: 'skipped' }))
  }
  return { changes, review, retired, added, skipped: selected.length - candidates.length, live }
}

async function adoptDraft(row, scope, estimate, d0, zone) {
  if (!/^\d{4}-\d\d-\d\d$/.test(d0) || !Number.isFinite(Date.parse(d0)) || new Date(d0).toISOString().slice(0, 10) !== d0 || !zone) throw new Error(t('dates'))
  new Intl.DateTimeFormat('en', { timeZone: zone })
  const names = ['trip', 'drafts', 'draft_plan', 'draft_choices', 'stops', 'choices', 'bookings', 'coverage', 'current', 'todos', 'footprints', 'places',
    ...(estimate ? ['budgets', 'quotes'] : [])]
  const entities = await Promise.all(names.map(name => aiws.read(source(name).entity_id)))
  const guards = entities.map(({ entity_id, content_rev }) => ({ target: { entity_id }, expect: { rev: content_rev } }))
  const meta = name => entities[names.indexOf(name)].content
  const values = await Promise.all(names.map(name => aiws.input(name).records()))
  const get = name => values[names.indexOf(name)]
  const current = get('trip').find(r => r.record_id === 'summary')
  const prev = current.values
  const latest = get('drafts').find(r => r.record_id === row.record_id)
  const check = draftForBudget(row.record_id, get)
  if (!latest || latest.values.archived || latest.rev !== row.rev || check.version !== scope.version ||
      !check.plan.length || prev.start_date !== summary().values.start_date || prev.timezone !== summary().values.timezone) throw new Error(t('conflict'))
  if (estimate) {
    const b = get('budgets').find(r => r.record_id === estimate.row.record_id && r.values.draft === row.record_id)
    const fresh = b && estimateBudget(b, check, get)
    if (!fresh?.usable || fresh.version !== estimate.version) throw new Error(t('conflict'))
    estimate = fresh
  }
  const adoption = { draft: row.record_id, title: row.values.title, outline: row.values.outline, version: check.version,
    budget: estimate?.row.record_id || '', budget_version: estimate?.version || '', start_date: d0, timezone: zone, style_rev: row.revs.style || 0 }
  if (prev.start_date === d0 && prev.timezone === zone && Object.entries(adoption).every(([k, v]) => prev.adoption?.[k] === v)) {
    aiws.notify(tr('此版本已经生效', 'Already adopted'))
    return aiws.emit('preview', { route: '' })
  }
  const mapping = adoptionPlan(check, get)
  const accounting = prev.accounting !== 'off' && ['quote', 'currency', 'billing'].every(id => meta('bookings').fields.some(f => f.field_id === id))
  const work = adoptionWork(mapping, estimate, get, d0, accounting)
  const dates = mapping.plan.filter(r => work.live.has(r.record_id)).map(r => resolveRelDate(r.values.date, { base: { date: d0 } })).filter(Boolean).sort()
  const end = dates.at(-1) || d0
  const outline = await aiws.outline('root', 32)
  const pages = outline.filter(e => e.kind === 'surface' && e.entity_id.startsWith('trip-day-'))
  const ops = []
  const overview = cfg.overview?.entity_id
  const root = !prev.adoption && context.manage && cfg.start_on_adoption === true && context.surface_id && overview
    ? await read('root') : null
  const changeHome = root && root.payload.config?.default_surface === context.surface_id
  if (changeHome) ops.push(configure('root', { default_surface: overview }, root.key_revs))
  if (get('stops').length || get('choices').length) ops.push(archivePlan(get,
    [tr('历史行程', 'Previous plan'), prev.adoption?.title || prev.title, prev.start_date, new Date().toISOString().slice(0, 16)].filter(Boolean).join(' · ')))
  ops.push(...replacePlan('choices', get('choices'), mapping.groups, meta('choices').fields),
    ...replacePlan('stops', get('stops'), mapping.plan, meta('stops').fields), ...work.changes)
  if (prev.timezone !== zone) {
    for (const name of ['stops', 'draft_plan', 'todos', 'events']) {
      const { payload, key_revs } = name === 'events' ? await read(source(name).entity_id) : meta(name)
      ops.push({ op: 'entity.set_keys', ...source(name), keys: [{ key: 'base_date', value: { ...payload.base_date, tz: zone }, expect: { rev: key_revs.base_date ?? 0 } }] })
    }
    for (const e of outline.filter(e => e.view_type === 'directory' && e.source_id === source('photos').entity_id)) {
      ops.push(configure(e.entity_id, { tz: zone }, (await read(e.entity_id)).key_revs))
    }
  }
  const style = { ...(prev.style?.banner ? { banner: prev.style.banner } : {}), ...latest.values.style }
  ops.push(change('trip', current, { start_date: d0, end_date: end, timezone: zone, style,
    adoption: { ...adoption, at: new Date().toISOString() } }))
  const unmatched = get('stops').filter(r => !work.live.has(r.record_id))
  const removed = new Set(unmatched.map(r => r.record_id))
  const detached = name => get(name).filter(r => removed.has(localId(r.values.item, 'stops'))).length
  const orderNames = ids => get('bookings').filter(r => ids.has(r.record_id)).map(r => r.values.title).join(', ')
  const lines = [
    [tr('设为正式行程', 'Adopt itinerary'), data('outlines').find(r => r.record_id === adoption.outline)?.values.title, adoption.title].filter(Boolean).join(' · '),
    [d0 + ' – ' + end, zone, tr('活动 ', 'Activities ') + work.live.size, latest.values.snapshot?.lodging].filter(Boolean).join(' · '),
    estimate ? [estimate.row.values.title, estimateText(estimate), !accounting && tr('未开启记账，仅带入预订事项', 'Expenses off. Reservations only.')].filter(Boolean).join(' · ') :
      tr('不带入预算', 'Skip budget'),
    changeHome && tr('将工作区首页切换到行程总览', 'Set itinerary overview as the workspace home'),
    tr('新增待预订 ', 'New reservations to arrange ') + work.added,
    get('stops').length && tr('将保存原行程快照。原活动 ', 'Previous itinerary will be archived. Activities ') + get('stops').length,
    unmatched.length && tr('未匹配或停用 ', 'Unmatched or inactive ') + unmatched.map(r => r.values.title + ' (' + r.record_id + ')').join(', '),
    detached('current') && tr('清除未匹配的当前活动 ', 'Clear unmatched current activities ') + detached('current'),
    detached('footprints') && tr('保留足迹，原活动见历史行程 ', 'Visits preserved with the old plan ') + detached('footprints'),
    work.retired.size && tr('取消未修改的旧建议单 ', 'Retire untouched old suggestions ') + orderNames(work.retired),
    work.skipped && tr('已有订单覆盖，请核对，不重复导入 ', 'Already linked to existing orders. Review skipped suggestions ') + work.skipped,
    work.review.size && tr('订单需复核 ', 'Review orders ') + orderNames(work.review),
    pages.length && tr('保留手册及补充内容，需复核 ', 'Check preserved guides ') + pages.map(p => p.title).join(', '),
    get('todos').some(t => t.values.assignee?.length) && tr('保留已分配待办，请核对 ', 'Check retained assignments ') +
      get('todos').filter(t => t.values.assignee?.length).map(t => t.values.title).join(', '),
    tr('保留票面日期、实付和凭证，不会实际下单。确认采用？', 'Ticket dates, payments and receipts are preserved. No booking is placed. Confirm?'),
  ]
  if (!await aiws.confirm(lines.filter(Boolean).join('\n'))) return
  const outcome = await aiws.submit(ops, lines[0], guards)
  if (outcome.status === 'saved_locally') {
    aiws.notify(tr('已保存在本机，同步后请核对是否生效。', 'Saved locally. Check after sync.'))
    return
  }
  if (outcome.status !== 'accepted') throw new Error((outcome.detail || outcome.status) + ' · ' + t('conflict'))
  await aiws.emit('preview', { route: '' })
}

const adoptionForms = new Map()
function renderAdoption(parent, row) {
  const scope = draftForBudget(row.record_id)
  const estimates = data('budgets').filter(r => r.values.draft === row.record_id).map(r => estimateBudget(r, scope))
  const trip = summary().values
  const state = adoptionForms.get(row.record_id) || {}
  adoptionForms.set(row.record_id, state)
  const box = el('section', null, 'adoption')
  box.className = 'trip-adoption'
  const adopt = el('details', null, 'adopt-draft')
  const price = el('details', null, 'start-budget')
  const toggle = (key, node, label) => {
    node.open = !!state[key]
    node.ontoggle = () => { state[key] = node.open }
    node.append(el('summary', label))
  }
  toggle('pricing', price, tr('开始完整筹备', 'Estimate trip costs'))
  const presets = el('div')
  price.append(el('p', tr('先比较费用，不会下单。', 'Compare costs without making reservations.')), presets)
  const input = prepField(price, 'drafts', row, 'budget_note', tr('预算要求', 'Budget brief'), 'budget-note',
    tr('全团或人均预算、币种、是否包含机票、住宿上限…', 'Group or per-person limit, currency, flights, lodging…'), true)
  input.rows = 3
  for (const [title, text] of [
    [tr('总额上限', 'Hard cap'), tr('全团不能超过 ___，含往返机票。', 'Group total must stay below ___ including return flights.')],
    [tr('人均目标', 'Per person'), tr('人均尽量在 ___ 以内，机票另算。', 'Aim for ___ per person, excluding flights.')],
    [tr('住宿上限', 'Lodging'), tr('住宿最多 ___，交通和门票分开列。', 'Limit lodging to ___. List transport and tickets separately.')],
  ]) presets.append(button(title, () => {
    input.value = [input.value, text].filter(Boolean).join('\n')
    input.oninput()
    input.focus()
  }, null, input.disabled))
  const saveNote = () => savePrepFields('drafts', row, ['budget_note'])
  const controls = el('div')
  controls.append(button(t('save'), saveNote, 'save-budget', input.disabled), button(tr('分析本草案预算', 'Estimate this draft'), async () => {
    const values = await saveNote()
    await requestPrep('budget', pricingRequest(scope, values.budget_note || ''), row.record_id)
  }, 'estimate-draft', !scope.plan.length || input.disabled || !can('prep_jobs')))
  price.append(controls)
  box.append(price)
  for (const estimate of estimates) renderEstimate(box, estimate, scope)
  toggle('adopting', adopt, tr('设为正式行程', 'Adopt itinerary'))
  const d0 = el('input', null, 'adopt-start'), zone = el('input', null, 'adopt-zone')
  d0.type = 'date'
  d0.value = state.start ?? trip.start_date ?? ''
  zone.value = state.zone ?? trip.timezone ?? ''
  d0.oninput = () => { state.start = d0.value }
  zone.oninput = () => { state.zone = zone.value }
  const usable = estimates.filter(e => e.usable)
  const label = tr('带入预订事项', 'Reservation estimates')
  const budget = picker(label, [['', tr('不带入预算', 'Skip budget')], ...usable.map(e =>
    [e.row.record_id, [e.row.values.title, e.row.values.notes, estimateText(e)].filter(Boolean).join(' · ')])], state.budget || '', 'adopt-budget')
  if (budget.selectedIndex < 0) {
    budget.value = ''
    state.budget = ''
  }
  budget.onchange = () => { state.budget = budget.value }
  const form = el('div')
  form.className = 'trip-adoption-form'
  for (const [control, name] of [[d0, tr('出发日 D0', 'Departure D0')], [zone, t('timezone')], [budget, label]]) {
    if (control === budget && !estimates.length) continue
    const field = el('label', name)
    field.append(control)
    form.append(field)
  }
  const writable = ['trip', 'stops', 'choices', 'todos'].every(can)
  adopt.append(form, button(tr('核对并采用', 'Review and adopt'), async () => {
    if (!d0.value) {
      d0.focus()
      throw new Error(tr('请确定出发日 D0', 'Choose departure date D0'))
    }
    const selected = usable.find(e => e.row.record_id === budget.value)
    await adoptDraft(row, scope, selected, d0.value, zone.value.trim())
  }, 'confirm-adopt', !writable || !scope.plan.length))
  if (trip.adoption?.draft === row.record_id) {
    box.append(el('small', trip.adoption.version === scope.version ? tr('当前正式行程来源', 'Source of current itinerary') :
      tr('此草案已修改，正式行程保持原样。', 'Edited draft. The current itinerary is unchanged.')))
  }
  box.append(adopt)
  parent.append(box)
}
