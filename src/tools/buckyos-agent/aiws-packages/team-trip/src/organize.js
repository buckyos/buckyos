let team = { groups: [], complete: false }, planFields = [], tab = 'routes', checkedRoute = ''
const keyFor = (prefix, ...parts) => {
  let h = 2166136261
  for (const c of JSON.stringify(parts)) h = Math.imul(h ^ c.codePointAt(0), 16777619) >>> 0
  return prefix + '-' + h.toString(36)
}
const newId = () => 'r-' + crypto.getRandomValues(new Uint32Array(3)).join('-')
const insert = (name, record_id, values) => ({ op: 'table.insert_records', source_id: source(name).entity_id, records: [{ record_id, values }] })
const remove = (name, r) => ({ op: 'table.delete_records', source_id: source(name).entity_id, records: [{ record_id: r.record_id, expect: { rev: r.rev } }] })
function picker(label, options, value, id) {
  const node = el('select', null, id)
  node.setAttribute('aria-label', label)
  for (const [key, name] of options) node.add(new Option(name, key))
  node.value = value
  return node
}
function setCurrent(existing, scope_type, scope_id, title, item) {
  const values = { title, scope_type, scope_id, item }
  const op = existing ? change('current', existing, values) : insert('current', keyFor('current', scope_type, scope_id), values)
  return commit(tr('设为当前活动', 'Set current activity'), [op])
}
function currentActions(id, container = app, reload = refresh) {
  const stop = data('stops').find(r => r.record_id === id)
  if (!stop) return
  const ids = new Set([context.did, ...data('roster').map(r => r.values.did), ...data('stops').flatMap(r => strings(r.values.members))].filter(v => /^did:/.test(v)))
  const scopes = [['all', 'all', tr('全团', 'Everyone')], ...team.groups.map(g => ['group', g.group_id, g.title]),
    ...[...ids].map(did => ['member', did, did])]
  const title = tr('设为当前活动', 'Set current activity')
  const mine = container !== app && context.did ? scopes.findIndex(s => s[0] === 'member' && s[1] === context.did) : 0
  const choose = picker(title, scopes.map((s, i) => [String(i), s[2]]), String(Math.max(0, mine)), 'scope')
  const actions = el('span')
  function update() {
    const [scope_type, scope_id, label] = scopes[+choose.value]
    const existing = data('current').find(r => r.values.scope_type === scope_type && r.values.scope_id === scope_id)
    const set = async item => {
      await setCurrent(existing, scope_type, scope_id, label, item)
      await reload()
    }
    const linked = localId(existing?.values.item, 'stops')
    const labelText = scope_type === 'member' && scope_id === context.did ? tr('设为我的当前活动', 'Set as my current activity') : title
    actions.replaceChildren(button(labelText, () => set(localRef('stops', id)), 'set-current', !can('current') || linked === id))
    if (linked) actions.append(button(tr('清除', 'Clear'), () => set(null), 'clear-current', !can('current')))
  }
  choose.onchange = update
  container.append(choose, actions)
  update()
}
function editRoute(parent, row, initial, onSave) {
  const values = row?.values || {}
  const form = el('section', null, 'route-editor')
  form.className = 'route-editor'
  const field = (name, label, value, type = 'text') => {
    const input = el('input', null, 'route-' + name)
    input.type = type
    input.value = value || ''
    const line = el('label', label)
    line.append(input)
    form.append(line)
    return input
  }
  const title = field('title', tr('路线名称', 'Name'), values.title)
  const color = field('color', tr('颜色', 'Color'), values.color || '#087e73', 'color')
  const description = field('description', tr('说明', 'Description'), values.description)
  const names = [tr('工作区组 ID', 'Group ID'), tr('成员 DID', 'Member DID'), tr('日期 D1 等', 'Day, e.g. D1'), tr('活动类型 ID', 'Activity type'),
    tr('活动标签 ID', 'Activity tag'), tr('地点标签', 'Place tag'), tr('旧路线', 'Legacy route')]
  const inputs = {}
  for (const [i, key] of routeKeys.entries()) {
    if (key === 'legacy_route' && !initial[key]) continue
    const list = key === 'group' ? team.groups.filter(g => optionsOf(planFields, 'group_ids').some(o => o.option_id === g.group_id)).map(g => [g.group_id, g.title]) :
      ['kind', 'activity'].includes(key) ? optionsOf(planFields, key === 'kind' ? 'kind' : 'activity_tags').map(o => [o.option_id, o.label]) : null
    if (!list) inputs[key] = field(key, names[i], initial[key])
    else {
      if (initial[key] && !list.some(([id]) => id === initial[key])) list.push([initial[key], initial[key] + ' ?'])
      const label = el('label', names[i])
      inputs[key] = picker(names[i], [['', tr('不限', 'Any')], ...list], initial[key] || '', 'route-' + key)
      label.append(inputs[key])
      form.append(label)
    }
  }
  const status = el('small')
  form.append(button(t('save'), async () => {
    const filter = Object.fromEntries(Object.entries(inputs).flatMap(([key, field]) => field.value.trim() ? [[key, field.value.trim()]] : []))
    if (!title.value.trim() || routeIssue(filter, team.groups, planFields, data('places'))) {
      status.textContent = tr('请核对名称、组及筛选条件', 'Check name, groups and filters')
      return
    }
    const next = { title: title.value.trim(), filter, color: color.value, description: description.value.trim() }
    const id = row?.record_id || newId()
    await commit(t('save'), [row ? change('routes', row, next) : insert('routes', id, next)])
    form.remove()
    await onSave?.(id)
  }, 'save-route'), button(tr('取消', 'Cancel'), () => form.remove()), status)
  parent.querySelector('.route-editor')?.remove()
  parent.prepend(form)
  form.scrollIntoView({ block: 'nearest' })
}
function routeList() {
  const host = el('section')
  app.append(button(tr('新建旅游路线', 'New route'), () => editRoute(host, null, {}), 'add-route', !can('routes')), host)
  const list = data('routes').filter(r => r.record_id !== 'all')
  for (const row of [null, ...list]) {
    const v = row?.values || { title: allTitle(), filter: {} }
    const line = el('article', null, 'route-' + (row?.record_id || 'all'))
    if (/^#[a-f0-9]{6}$/i.test(v.color)) line.style.borderInlineStartColor = v.color
    line.append(el('b', v.title), el('p', v.description || ''))
    const bad = routeIssue(v.filter, team.groups, planFields, data('places'))
    if (bad) line.append(el('p', tr('条件失效或不可见，请核对', 'Review unavailable filters')))
    line.append(button(tr('预览', 'Preview'), () => aiws.emit('preview', { route: row?.record_id || '' }), 'preview', bad))
    if (row && can('routes')) {
      line.append(button(tr('编辑', 'Edit'), () => editRoute(host, row, v.filter || {}), 'edit-route'),
        button(tr('删除', 'Delete'), async () => {
          if (await aiws.confirm(tr('删除路线并保留全部活动？', 'Remove route and keep all activities?'))) await commit(v.title, [remove('routes', row)])
        }, 'delete-route'))
    }
    app.append(line)
  }
}
function teamList() {
  app.append(button(tr('工作区组设置', 'Workspace groups'), () => aiws.openPermissions(), 'permissions'))
  const field = planFields.find(f => f.field_id === 'group_ids')
  if (!field) return
  for (const g of team.groups) {
    const line = el('article', g.title + ' · ' + g.group_id)
    if (!field.options.some(o => o.option_id === g.group_id)) line.append(button(tr('加入行程选项', 'Include group'), () =>
      commit(g.title, [{ op: 'table.add_option', source_id: source('stops').entity_id, field_id: field.field_id,
        option: { option_id: g.group_id, label: g.group_id }, expect: { rev: field.def_rev } }]), 'include-' + g.group_id, !bindings.stops.capabilities.includes('structure')))
    app.append(line)
  }
  for (const o of field.options) if (!team.groups.some(g => g.group_id === o.option_id)) app.append(el('p', groupLabel(team.groups, o.option_id)))
  if (!team.complete) app.append(el('p', tr('部分组和名单不可见，预订待核对。', 'Some memberships are private. Verify booking coverage.')))
}
function transferEditor(parent, issue) {
  const { row, related, scope } = issue
  const places = new Map(data('places').map(p => [p.record_id, p.values]))
  const from = endpoint(related.values, true, places), to = endpoint(row.values, false, places)
  const view = el('section', null, 'transfer')
  const choices = [['', tr('待补', 'TBD')], ...[...places].map(([id, v]) => [id, v.title + ' · ' + id])]
  const origin = picker(tr('起点', 'Origin'), choices, from.id, 'origin')
  const destination = picker(tr('终点', 'Destination'), choices, to.id, 'destination')
  const method = picker(tr('方式', 'Mode'), [['walking', '步行'], ['driving', '驾车'], ['bicycling', '骑行'], ['transit', '公交']], 'walking', 'method')
  const minutes = el('input', null, 'duration')
  minutes.type = 'number'
  minutes.min = '0'
  minutes.placeholder = 'min'
  const title = el('input', null, 'transfer-title')
  title.value = [from.place?.title || '…', to.place?.title || '…'].join(' → ')
  const selected = scope.group ? 'g:' + scope.group : scope.member ? 'm:' + scope.member : ''
  const scopes = [['', tr('全团', 'Everyone')], ...optionsOf(planFields, 'group_ids').map(o => ['g:' + o.option_id, groupLabel(team.groups, o.option_id)]),
    ...idsOf(data('stops').flatMap(r => strings(r.values.members))).map(id => ['m:' + id, id])]
  const audience = picker(tr('参与范围', 'Audience'), scopes, selected, 'audience')
  view.append(title, origin, ' → ', destination, method, minutes, audience, button(tr('确认插入', 'Insert'), async () => {
    if (!title.value.trim() || !minutes.checkValidity() || audience.selectedIndex < 0) throw new Error(t('unavailable'))
    const [plan, choices, places] = await Promise.all(['stops', 'choices', 'places'].map(name => aiws.read(source(name).entity_id)))
    const side = await aiws.input('stops').sibling(row.record_id, 'before', 'date')
    const fresh = await aiws.input('stops').records({ dateField: 'date' })
    const still = checkPlan(fresh, await aiws.input('choices').records(), await aiws.input('places').records(), team.groups, summary().values, currentQuery(), data('roster'))
      .find(i => i.key === issue.key)
    if (!side.sort_key || !still || still.row.rev !== row.rev || still.related.rev !== related.rev) throw new Error(t('conflict'))
    const who = audience.value
    const values = { ...side, date: row.values.date, kind: 'transport', method: method.value, title: title.value.trim(),
      audience: who ? 'members' : 'all', group_ids: who.startsWith('g:') ? [who.slice(2)] : [], members: who.startsWith('m:') ? [who.slice(2)] : [] }
    if (origin.value) values.origin = localRef('places', origin.value)
    if (destination.value) values.destination = localRef('places', destination.value)
    if (minutes.value !== '') values.duration_min = +minutes.value
    const guard = [row, related].map(r => ({ target: { ...source('stops'), selector: { kind: 'table_record', record_id: r.record_id } }, expect: { rev: r.rev } }))
    for (const { entity_id, content_rev } of [plan, choices, places]) guard.push({ target: { entity_id }, expect: { rev: content_rev } })
    await commit(issue.label, [insert('stops', keyFor('segment', issue.key, row.rev, related.rev), values)], guard)
    await refresh()
  }, 'confirm-transfer'), button(tr('取消', 'Cancel'), () => view.remove()))
  parent.querySelector('section')?.remove()
  parent.append(view)
}
const currentQuery = () => data('routes').find(r => r.record_id === checkedRoute)?.values.filter || {}
function checks() {
  const route = picker(tr('旅游路线', 'Route'), [['', allTitle()], ...data('routes').filter(r => r.record_id !== 'all').map(r => [r.record_id, r.values.title])], checkedRoute, 'check-route')
  route.onchange = () => { checkedRoute = route.value; refresh() }
  app.append(route)
  if (route.selectedIndex < 0 || routeIssue(currentQuery(), team.groups, planFields, data('places'))) {
    app.append(el('p', tr('路线已失效，请重选。', 'Choose a valid route.')))
    return
  }
  const issues = checkPlan(data('stops'), data('choices'), data('places'), team.groups, summary().values, currentQuery(), data('roster'))
  app.append(el('small', issues.length + tr(' 条提示，不影响保存', ' suggestions. You can still save.')))
  for (const issue of issues) {
    const { row, related, scope } = issue
    const line = el('article', null, 'issue-' + issue.kind)
    line.append(el('b', [issue.day, scope.group && groupLabel(team.groups, scope.group), scope.member, issue.label].filter(Boolean).join(' · ')))
    for (const r of [related, row].filter(Boolean)) line.append(button(r.values.title, () => aiws.emit('edit', { record: r.record_id })))
    if (issue.kind === 'gap' && can('stops')) line.append(button(issue.label, () => transferEditor(line, issue), 'insert-gap'))
    line.append(button(tr('忽略', 'Dismiss'), () => line.remove()))
    app.append(line)
  }
}
async function readableNote(id) {
  try {
    const result = await aiws.read(id)
    const note = result.content.payload
    return result.type_id === 'buckyos.annotation' && note.kind === 'note' ? note : null
  } catch { return null }
}
const orderedNotices = list => [...list].sort((a, b) => (a.values.order || 0) - (b.values.order || 0) || a.record_id.localeCompare(b.record_id))
async function noticeList(ticket) {
  const list = orderedNotices(data('notices'))
  const outline = await aiws.outline('root', 32)
  const notes = outline.filter(e => e.type_id === 'buckyos.annotation')
  const threads = new Set(notes.map(e => e.entity_id))
  const placed = new Set(outline.filter(e => e.view_type === 'note').map(e => e.source_id))
  const options = []
  for (const { entity_id, target_id } of notes) {
    if (threads.has(target_id)) continue
    const note = await readableNote(entity_id)
    if (note && note.range?.kind !== 'aiws/photo' && (note.body || note.image_ref)) {
      options.push([entity_id, String(note.body || tr('图片便签', 'Photo note')).slice(0, 70)])
    }
    if (ticket !== generation) return
  }
  options.sort(([a], [b]) => Number(placed.has(b)) - Number(placed.has(a)))
  const note = picker('Notes', options, options[0]?.[0], 'notice-note')
  const input = el('input', null, 'notice-title')
  input.placeholder = tr('通知标题', 'Headline')
  input.maxLength = 80
  app.append(note, input, button(tr('发布', 'Publish'), async () => {
    if (!input.value.trim() || !await readableNote(note.value)) throw new Error(t('unavailable'))
    await commit(input.value, [insert('notices', newId(), { title: input.value.trim(), note: { entity_id: note.value, version: { mode: 'live_head' } }, enabled: true, order: (list.at(-1)?.values.order || 0) + 1 })])
  }, 'publish-notice', !options.length || !can('notices')))
  const readable = new Set(options.map(([id]) => id))
  list.forEach((r, i) => {
    const line = el('article', readable.has(r.values.note?.entity_id) ? r.values.title : t('unavailable'))
    line.append(button(r.values.enabled ? tr('撤下', 'Withdraw') : tr('启用', 'Enable'), () => commit(r.values.title,
      [change('notices', r, { enabled: !r.values.enabled })]), 'toggle-notice', !can('notices')))
    if (i) line.append(button('↑', () => commit(r.values.title, list.map((item, j) =>
      change('notices', item, { order: j === i ? i : j === i - 1 ? i + 1 : j + 1 }))), 'raise-notice', !can('notices')))
    app.append(line)
  })
}
function planning(ticket) {
  for (const [key, title] of [['routes', tr('旅游路线', 'Routes')], ['team', tr('团队', 'Team')], ['check', tr('检查行程', 'Check plan')], ['notices', tr('通知', 'Notices')]]) {
    const b = button(title, () => { tab = key; return refresh() }, key)
    b.setAttribute('aria-pressed', String(tab === key))
    app.append(b)
  }
  if (tab === 'routes') routeList()
  if (tab === 'team') teamList()
  if (tab === 'check') checks()
  if (tab === 'notices') return noticeList(ticket)
}
