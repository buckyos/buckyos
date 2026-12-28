const app = document.getElementById('app')
const allRows = new Map()
const rows = id => allRows.get(id) || []
const data = name => rows(bindings[name]?.entity_id)
const can = name => context.interactive && bindings[name]?.capabilities?.includes('update')
const summary = () => data('trip').find(r => r.record_id === 'summary')
const dayOf = date => Math.round((Date.parse(date) - Date.parse(summary()?.values.start_date)) / 86400000)
const read = async id => (await aiws.read(id)).content
const el = (tag, text, id) => {
  const node = document.createElement(tag)
  if (text != null) node.textContent = text
  if (id) node.dataset.testid = 'trip-' + id
  return node
}
const error = e => aiws.notify(String(e.message || e))
const button = (label, action, id, disabled = false) => {
  const b = el('button', label, id)
  b.disabled = disabled || !context.interactive
  b.onclick = async () => {
    b.disabled = true
    try { await action() } catch (e) { error(e) } finally { b.disabled = disabled }
  }
  return b
}
const change = (name, row, values) => ({
  op: 'table.set_values', source_id: source(name).entity_id, values: Object.entries(values).map(([field_id, value]) =>
    ({ record_id: row.record_id, field_id, value, expect: { rev: row.revs[field_id] ?? 0 } })),
})
const configure = (entity_id, props, revs) => ({
  op: 'entity.set_props', entity_id, props, key: 'config',
  expect: Object.fromEntries(Object.keys(props).map(k => [k, revs['p:config.' + k] ?? 0])),
})
async function commit(label, operations, guards) {
  const outcome = await aiws.submit(operations, label, guards)
  if (!['accepted', 'saved_locally'].includes(outcome.status)) throw new Error(outcome.errors?.[0]?.detail || outcome.detail || outcome.status + ' · ' + t('conflict'))
}
function orders() {
  const trip = summary()?.values
  const needs = bookingNeeds(bindings, rows, trip?.start_date)
  app.append(el('strong', t('reviewTitle')), el('p', t('privacy')))
  const currency = cfg.accounting === 'on' ? String(trip?.currency || '').trim().toUpperCase() : ''
  if (currency) app.append(el('p', tr('默认记账货币', 'Default currency') + ' · ' + currency, 'currency'))
  if (!needs.length) app.append(el('p', t('markBooking')))
  for (const item of needs) {
    const row = el('article', null, 'need-' + item.stop.record_id)
    row.dataset.state = item.status
    row.append(el('small', [item.date || item.stop.values.date, item.stop.values.time].filter(Boolean).join(' · ')),
      el('b', item.stop.values.title + ' · ' + t(item.status)))
    if (item.verify) row.append(el('p', tr('名单待核对', 'Verify membership')))
    if (item.missing.length) row.append(el('p', t('remaining') + ' · ' + item.missing.join(', ')))
    for (const { order, link } of item.coverage) {
      row.append(button(order.values.title, () => aiws.emit('order', { record: order.record_id })),
        [order.values.date, order.values.service_time, strings(order.values.assignee).join(', ')].filter(Boolean).join(' · '))
      if (!item.verify && can('coverage') && link.values.confirmed_version !== item.version) {
        row.append(button(t('confirmPlan'), () => commit(t('confirmPlan'), [change('coverage', link, { confirmed_version: item.version })])))
      }
    }
    app.append(row)
  }
  if (cfg.accounting === 'off') return
  for (const [unit, v] of totals(data('bookings'), data('expenses'), bindings, currency)) {
    app.append(el('p', [unit, t('quote') + ' ' + (v.quoted ? v.quote : '—'), t('budget') + ' ' + v.budget, t('paid') + ' ' + v.paid].join(' · ')))
  }
}

let draft, promptText, first = 1, last = 1, stop = '', failed = []
async function save() {
  const { row, start, end, zone } = draft
  if (end && (!start || end < start)) throw new Error(t('dates'))
  new Intl.DateTimeFormat('en', { timeZone: zone })
  const current = summary()
  if (row.rev !== current.rev) throw new Error(t('conflict'))
  const ops = [change('trip', row, { start_date: start, end_date: end, timezone: zone })]
  const entities = await aiws.outline('root', 32)
  if (start !== current.values.start_date) {
    const needs = bookingNeeds(bindings, rows, start)
    const affected = new Map(needs.flatMap(n => n.coverage.filter(c => c.review).map(c => [c.order.record_id, c.order])))
    const pages = entities.filter(e => e.kind === 'surface' && e.entity_id.startsWith('trip-day-'))
    const due = data('todos').filter(r => String(r.values.due).startsWith('D'))
    if (!await aiws.confirm([t('shift'), t('affectedOrders') + ' · ' + [...affected.values()].map(r => r.values.title).join(', '),
      'Day · ' + pages.map(p => p.title).join(', '), t('deadlines') + ' · ' + due.length].join('\n'))) return
    const fields = affected.size ? (await read(source('todos').entity_id)).fields : []
    const linked = fields.some(f => f.field_id === 'booking' && f.ref_table === source('bookings').entity_id) &&
      fields.some(f => f.field_id === 'category' && f.type === 'text')
    for (const [id, order] of affected) {
      const task = reviewTask(order, data('todos').find(r => r.record_id === 'review-' + id), linked)
      if (task) ops.push(task)
    }
  }
  if (zone !== current.values.timezone) {
    for (const name of ['stops', 'todos', 'events', 'draft_plan']) {
      if (!bindings[name]) continue
      const { payload, key_revs } = await read(source(name).entity_id)
      ops.push({ op: 'entity.set_keys', ...source(name), keys: [{ key: 'base_date', value: { ...payload.base_date, tz: zone }, expect: { rev: key_revs.base_date ?? 0 } }] })
    }
    for (const e of entities.filter(e => e.view_type === 'directory' && e.source_id === source('photos').entity_id)) {
      ops.push(configure(e.entity_id, { tz: zone }, (await read(e.entity_id)).key_revs))
    }
  }
  await commit('Trip · D0', ops)
  draft = undefined
  await refresh()
}
async function create(days) {
  failed = []
  let opened
  for (const day of days) {
    try {
      const id = await aiws.page(await pageSpec(day), false)
      opened ||= id
    } catch (e) { failed.push(day); error(e) }
  }
  if (failed.length) await refresh()
  else if (opened) await aiws.openPage(opened)
}
function tripSettings() {
  const row = summary()
  if (!row) throw new Error(t('unavailable'))
  const current = draft || { row, start: row.values.start_date, end: row.values.end_date, zone: row.values.timezone }
  const saveButton = button(t('save'), save, 'save', !draft || !can('trip'))
  const state = picker(tr('旅行状态', 'Trip status'), states(), row.values.status || 'preparing', 'status')
  state.disabled = !can('trip')
  state.onchange = async () => {
    state.disabled = true
    try {
      await commit(state.selectedOptions[0].textContent, [change('trip', row, { status: state.value })])
      await refresh()
    }
    catch (e) { state.disabled = false; state.value = row.values.status || 'preparing'; error(e) }
  }
  app.append(el('strong', row.values.title), state)
  for (const [key, label] of [['start', 'D0'], ['end', t('end')], ['zone', t('timezone')]]) {
    const field = el('label', label + ' ')
    const input = el('input', null, key)
    input.type = key === 'zone' ? 'text' : 'date'
    input.value = current[key] || ''
    input.disabled = !can('trip')
    input.size = 12
    input.oninput = () => { draft = { ...(draft || current), [key]: input.value }; saveButton.disabled = false }
    field.append(input)
    app.append(field)
  }
  app.append(saveButton)
  if (draft && draft.row.rev !== row.rev) app.append(button(t('keepDraft') + ' · ' + [row.values.start_date, row.values.end_date, row.values.timezone].join(' / '),
    () => { draft.row = row; return refresh() }))
  renderPlanHistory(app)
  const from = el('input'), to = el('input'), select = el('select'), text = el('textarea')
  from.type = to.type = 'number'
  from.min = '0'
  to.min = from.value = String(first)
  from.max = to.max = '999'
  to.value = String(last)
  select.setAttribute('aria-label', t('selectStop'))
  select.add(new Option(t('allStops'), ''))
  for (const r of data('stops')) select.add(new Option(r.values.title, r.record_id))
  select.value = stop
  const compose = (label = 'suggestPrompt') => {
    const refs = ['stops', 'places', 'choices', 'trip', 'bookings', 'coverage'].map(k => k + '=' + source(k).entity_id +
      (k === 'stops' && stop ? '/' + stop : k === 'trip' ? '/summary' : ''))
    text.value = promptText = ['D' + first + ' – D' + last, pageId(first), ...refs].join(' · ') + '\n' + t(label)
  }
  from.onchange = () => { first = last = +from.value; to.min = to.value = from.value; compose() }
  to.onchange = () => { last = +to.value; compose() }
  select.onchange = () => { stop = select.value; compose() }
  text.oninput = () => { promptText = text.value }
  if (promptText == null) compose()
  else text.value = promptText
  text.rows = 3
  app.append(el('span', 'Day'), from, '–', to, button(t('open'), () => {
    if (!from.checkValidity() || !to.checkValidity() || last < first) throw new Error(t('dates'))
    return create(Array.from({ length: last - first + 1 }, (_, i) => i + first))
  }, 'create'))
  if (failed.length) app.append(button(t('retry') + ' ' + failed.join(', '), () => create(failed)))
  app.append(select)
  for (const [title, prompt] of [['suggest', 'suggestPrompt'], ['askAgent', 'publishPrompt'], ['checkOrders', 'assignmentPrompt']]) {
    app.append(button(t(title), () => compose(prompt)))
  }
  app.append(text, button(t('copyPrompt'), () => aiws.copy(text.value)))
  if (context.agent) app.append(button(t('copyAndOpen'), () => aiws.copy(text.value, true)))
}
const home = pageId(null)
async function memory() {
  if (await aiws.openPage(home)) return
  await aiws.page(await pageSpec(null))
}
async function review() {
  const id = home + '-highlights'
  const before = await read(id)
  if (before.payload.source_ref?.entity_id !== source('photos').entity_id || context.surface_id !== home) throw new Error(t('idConflict'))
  const original = before.payload.config?.picks || []
  const listing = await aiws.input('photos').listing({ places: 'places', items: 'stops', footprints: 'footprints',
    item_fields: cfg.item_fields, timezone: summary()?.values.timezone })
  if (!listing || listing.truncated) throw new Error(t('incomplete'))
  const selected = new Set(data('footprints').filter(r => ['signed', 'self'].includes(r.values.attribution))
    .map(r => recordAt(r.values.place, source('places').entity_id)).filter(Boolean))
  const choices = Object.entries(listing.members).flatMap(([name, file]) =>
    file.kind === 'file' && /^(image|video)(\/|$)/.test(file.media || file.media_type || '') ?
      [{ name, object_id: file.object_id, group: file.place || '', title: file.place_title || file.place || t('noPlace'), score: file.rating?.total ?? 0 }] : [])
  choices.sort((a, b) => b.score - a.score || a.name.localeCompare(b.name))
  const view = el('section', null, 'review')
  const cancel = button('×', () => { view.remove(); aiws.expand(0) })
  const render = () => {
    const picks = [...original]
    const seen = new Set(original.map(p => p.object_id))
    view.replaceChildren(cancel, el('strong', t('reviewAdditions')), el('p', t('pickHelp')))
    const groups = new Map(choices.map(c => [c.group, c.title]))
    for (const [group, title] of groups) {
      const line = el('label'), check = el('input')
      check.type = 'checkbox'
      check.checked = selected.has(group)
      check.onchange = () => { if (check.checked) selected.add(group); else selected.delete(group); render() }
      line.append(check, title)
      view.append(line)
      if (!check.checked) continue
      for (const c of choices) {
        if (c.group !== group || seen.has(c.object_id) || picks.filter(p => p.group === group).length >= 5) continue
        picks.push({ object_id: c.object_id, group, manual: true })
        seen.add(c.object_id)
        view.append(el('p', '+ ' + c.name))
      }
    }
    view.append(button(t('confirmAdditions') + ' +' + (picks.length - original.length), async () => {
      await commit(t('addHighlights'), [configure(id, { picks }, before.key_revs)])
      view.remove()
      await aiws.expand(0)
    }, 'add-picks', picks.length === original.length))
    aiws.expand(Math.max(310, app.scrollHeight + 12))
  }
  app.querySelector('section')?.remove()
  app.prepend(view)
  render()
}
async function finish(publish) {
  const task = data('todos').find(r => r.record_id === cfg.task)
  if (!task) return
  if (!context.action) app.append(el('strong', task.values.title))
  if (!publish) {
    app.append(button(t('resume'), memory, 'memory'))
  } else {
    const root = await read('root')
    const settings = root.payload.config || {}
    if (context.create) app.append(button(t('suggestHighlights'), review, 'suggest'))
    if (context.manage) {
      app.append(button(t('chooseCover'), () => aiws.chooseCover()))
      app.append(button(t('makeHome'), async () => {
        if (context.surface_id !== home || !await aiws.confirm(t('publishConfirm'))) return
        const ops = [configure('root', { default_surface: home, tags: [...new Set([...(settings.tags || []), '旅游'])] }, root.key_revs)]
        if (task.values.status !== 'done') ops.push(change('todos', task, { status: 'done', done_at: new Date().toISOString() }))
        await commit(t('makeHome'), ops)
        aiws.notify(t('published'))
      }, 'publish-home', !settings.cover))
    }
  }
}
async function action(a) {
  if (a.kind === 'record' && a.source === source('todos').entity_id && a.record === cfg.task) return finish(false)
  if (a.source !== source('stops').entity_id) return
  if (a.kind === 'record') return currentActions(a.record)
  if (a.kind === 'calendar') {
    const n = dayOf(a.date)
    if (n >= 0 && n <= 999) app.append(button(t('map') + ' · D' + n, () => aiws.emit('locate', { day: 'D' + n }), 'calendar-day'))
  }
  if (a.kind === 'discussion' && can('choices')) {
    const { payload } = await read(a.note)
    const id = recordAt(payload.target, a.source)
    const place = recordAt(payload.resolution?.ref, source('places').entity_id)
    if (id !== a.record || !place) return
    const groupOf = r => recordAt(r?.values.choice, source('choices').entity_id)
    const group = groupOf(data('stops').find(r => r.record_id === id))
    const choice = data('choices').find(r => r.record_id === group)
    if (!choice) return
    for (const r of data('stops')) {
      if (groupOf(r) !== group || recordAt(r.values.place, source('places').entity_id) !== place) continue
      app.append(button(t('adopt') + ' · ' + r.values.title, async () => {
        const fresh = (await read(a.note)).payload
        if (recordAt(fresh.resolution?.ref, source('places').entity_id) !== place || recordAt(fresh.target, a.source) !== id) throw new Error(t('conflict'))
        const selected = { ...source('stops'), version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: r.record_id } }
        await commit(r.values.title, [change('choices', choice, { selected })])
        aiws.notify(t('adopted'))
      }, 'adopt-' + r.record_id, recordAt(choice.values.selected, a.source) === r.record_id))
    }
  }
}
async function dayPage() {
  const relative = 'D' + cfg.day
  const date = resolveRelDate(relative, { base: { date: summary()?.values.start_date } })
  app.append(el('strong', 'Day ' + cfg.day + ' · ' + (date || t('datePending'))))
  handbookWarning(app, cfg, data('stops'), summary()?.values)
  const local = new Set((await aiws.outline(context.surface_id)).map(e => e.source_id))
  const moved = []
  for (const n of await linkedNotes()) {
    const stop = data('stops').find(r => r.record_id === n.id)
    if (local.has(n.entity_id) && stop && stop.values.date !== relative) moved.push(stop.values.title + ' → ' + (stop.values.date || t('unscheduled')))
  }
  if (moved.length) app.append(el('p', t('moved') + ' · ' + [...new Set(moved)].join(', ')))
}

let generation = 0, dependencies
async function refresh() {
  const ticket = ++generation
  try {
    const [values, groups, table] = await Promise.all([
      Promise.all(dependencies.map(name => aiws.input(name).records(['stops', 'draft_plan'].includes(name) ? { dateField: 'date' } : undefined))),
      aiws.groups().catch(() => ({ complete: false, groups: [] })),
      cfg.mode === 'planning' ? read(source('stops').entity_id) : null,
    ])
    const params = cfg.mode === 'research' ? await aiws.params.get() : {}
    if (generation !== ticket) return
    team = groups
    planFields = table?.fields || []
    dependencies.forEach((name, i) => allRows.set(source(name).entity_id, values[i]))
    const focused = document.activeElement
    const selection = focused?.dataset.testid && [focused.dataset.testid, focused.selectionStart, focused.selectionEnd]
    const expanded = [...app.querySelectorAll('details[open]')].map(d => d.dataset.testid).filter(Boolean)
    app.replaceChildren()
    if (context.action) await action(context.action)
    else if (cfg.mode === 'planning') await planning(ticket)
    else if (cfg.mode === 'prepare') await prepare()
    else if (cfg.mode === 'research') research(params)
    else if (cfg.mode === 'outline') outlinePanel()
    else if (cfg.mode === 'draft') draftPanel()
    else if (cfg.mode === 'materials') materialsPanel(app)
    else if (cfg.mode === 'handbook') await handbookMedia(app)
    else if (cfg.mode === 'orders') orders()
    else if (cfg.mode === 'day') await dayPage()
    else await finish(cfg.mode === 'publish')
    if (generation !== ticket) return
    for (const d of app.querySelectorAll('details')) if (expanded.includes(d.dataset.testid)) d.open = true
    if (selection && document.activeElement === document.body) {
      const next = app.querySelector('[data-testid="' + CSS.escape(selection[0]) + '"]')
      next?.focus({ preventScroll: true })
      if (selection[1] != null && next?.setSelectionRange) next.setSelectionRange(selection[1], selection[2])
    }
  } catch (e) {
    if (generation === ticket) app.replaceChildren(el('p', e.message))
  }
}
function mount() {
  document.body.className = 'panel'
  app.dataset.testid = 'trip-' + cfg.mode
  if (context.action) app.className = 'compact'
  else if (['day','handbook'].includes(cfg.mode)) new ResizeObserver(() => aiws.expand(app.offsetHeight)).observe(app)
  const orderInputs = ['trip', 'stops', 'choices', 'bookings', 'coverage', 'roster']
  dependencies = {
    prepare: ['trip', 'stops', 'todos', 'bookings', 'coverage', 'roster', 'places', 'outlines', 'drafts', 'draft_plan', 'choices', 'prep_jobs', 'budgets', 'quotes', 'plan_history'],
    research: ['prep_jobs', 'places', 'outlines', 'drafts', 'media'],
    outline: ['outlines', 'places', 'trip', 'drafts'],
    draft: ['prep_jobs', 'drafts', 'draft_plan', 'draft_choices', 'budgets', 'quotes', 'trip', 'places', 'outlines', 'roster'],
    materials: ['prep_jobs', 'trip', 'stops', 'places', 'media'], handbook: ['places'],
    calendar: ['trip'], record: context.action?.source === source('stops').entity_id ? ['current', 'roster', 'stops'] : ['todos'],
    planning: ['trip', 'stops', 'places', 'choices', 'routes', 'notices', 'roster'], discussion: ['stops', 'choices'], day: ['stops', 'trip'],
    finish: ['todos'], publish: ['todos', 'footprints', 'trip'],
    orders: cfg.accounting === 'off' ? orderInputs : [...orderInputs, 'expenses'],
  }[context.action?.kind || cfg.mode] || [...orderInputs, 'todos']
  dependencies = dependencies.filter(name => bindings[name]?.capabilities.includes('read'))
  for (const name of dependencies) aiws.watch(name, refresh)
  if (cfg.mode === 'research') aiws.params.watch(refresh)
  if (cfg.mode === 'handbook') aiws.watch('$notes', refresh)
  if (cfg.mode === 'materials' || cfg.mode === 'prepare') {
    for (const dir of ['materials', 'stamps']) if (bindings[dir]) aiws.watch(dir, refresh)
  }
  if (cfg.mode === 'planning') aiws.watch('$notes', () => { if (tab === 'notices') refresh() })
  if (cfg.mode === 'publish') aiws.watch('$root', refresh)
  aiws.ready()
  if (cfg.mode === 'prepare' && cfg.start_on_adoption && !context.action) {
    return read(context.surface_id).then(page => { prepState.manual = !page.payload.config?.visible_when_populated?.length }).then(refresh, refresh)
  }
  return refresh()
}
