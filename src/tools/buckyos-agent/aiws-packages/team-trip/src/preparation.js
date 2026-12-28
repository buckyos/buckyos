const prepState = { edits: new Map(), note: '', search: '', scope: false, point: {} }
const prepNode = (tag, className, text, id) => {
  const node = el(tag, text, id)
  node.className = className
  return node
}
const prepPrimary = (...args) => {
  const b = button(...args)
  b.className = 'prep-primary'
  return b
}
const prepSection = (title, id, open = false) => {
  const section = el('details', null, id)
  section.open = open
  section.append(el('summary', title))
  return section
}
const tripFields = ['destination', 'month', 'days', 'team_size', 'team_type', 'note', 'origin', 'accounting', 'currency', 'start_date', 'end_date', 'timezone']
const prepTrip = (values = summary()?.values) => Object.fromEntries(tripFields.map(k => [k, values?.[k] || '']))
const prepOutline = row => ({ title: row.values.title, places: [...new Set(strings(row.values.places))].sort(), notes: row.values.notes || '', lodging: row.values.lodging || '', trip: prepTrip() })
const openDrafts = () => data('drafts').filter(r => !r.values.archived)
const branchId = (type, id) => keyFor('prep-' + type, id)
async function jumpPrep(type, id) {
  if (context.create && can('drafts')) await ensureBranchViews(true)
  return aiws.focusBlock(branchId(type, id))
}
const briefEdits = (row, key) => prepState.edits.get(row.record_id + '/' + key)
function prepField(parent, name, row, key, label, id, hint = '', multiline = false) {
  const group = prepNode('label', 'prep-field', label)
  const input = el(multiline ? 'textarea' : 'input', null, id)
  const edit = briefEdits(row, key)
  const conflict = edit && edit.rev !== (row.revs[key] || 0) && edit.value !== row.values[key]
  input.placeholder = hint
  input.value = edit?.value ?? row.values[key] ?? ''
  input.disabled = !can(name)
  input.oninput = () => prepState.edits.set(row.record_id + '/' + key, { rev: edit?.rev ?? (row.revs[key] || 0), value: input.value })
  group.append(input)
  if (conflict) group.append(button(tr('已变更，查看并确认', 'Review change'), async () => {
    if (await aiws.confirm([row.values[key], tr('改为我的输入？', 'Replace with your edit?'), input.value].join('\n'))) {
      prepState.edits.set(row.record_id + '/' + key, { rev: row.revs[key] || 0, value: input.value })
    } else prepState.edits.delete(row.record_id + '/' + key)
    await refresh()
  }))
  parent.append(group)
  return input
}
async function savePrepFields(name, row, keys) {
  const updates = {}
  for (const key of keys) {
    const edit = briefEdits(row, key)
    if (!edit || edit.value === row.values[key]) continue
    if (edit.rev !== (row.revs[key] || 0)) throw new Error(t('conflict'))
    if (key === 'title' && !edit.value.trim()) throw new Error(tr('请填写名称', 'Add a title'))
    updates[key] = edit.value
  }
  if (Object.keys(updates).length) await commit(t('save'), [change(name, row, updates)])
  for (const key of keys) {
    if (briefEdits(row, key)?.value === (updates[key] ?? row.values[key])) prepState.edits.delete(row.record_id + '/' + key)
  }
  return { ...row.values, ...updates }
}
function quickTasks(parent) {
  const tasks = prepSection(tr('随手记与筹备检查', 'Quick tasks & checks'), 'quick-tasks')
  const field = el('input', null, 'quick-note')
  field.value = prepState.note
  field.placeholder = tr('问问同行人想去哪里…', 'Ask the group about their plans…')
  field.oninput = () => { prepState.note = field.value }
  const add = button(tr('记下', 'Add'), async () => {
    const title = field.value.trim()
    if (!title) return
    await commit(title, [insert('todos', newId(), { title, status: 'todo', category: 'manual' })])
    prepState.note = ''
    await refresh()
  }, 'quick-add', !can('todos'))
  tasks.append(field, add, button(tr('请 Agent 补充检查', 'Ask Agent for checks'), async () => {
    const trip = await savePrepFields('trip', summary(), tripFields)
    await requestPrep('checks', { trip: prepTrip(trip) })
  }, 'checks', !can('prep_jobs')))
  for (const task of data('todos').filter(r => r.values.category === 'manual' || r.values.request)) {
    const label = el('label'), check = el('input')
    check.type = 'checkbox'
    check.checked = task.values.status === 'done'
    check.disabled = !can('todos')
    check.onchange = () => commit(task.values.title, [change('todos', task, { status: check.checked ? 'done' : 'todo' })])
      .catch(e => { check.checked = !check.checked; error(e) })
    label.append(check, task.values.title)
    tasks.append(label)
  }
  parent.append(tasks)
}
async function newOutline() {
  if (cfg.mode === 'prepare') await savePrepFields('trip', summary(), tripFields)
  const id = newId()
  const title = tr('路线 ', 'Route ') + (data('outlines').length + 1)
  await commitBranches(title, [insert('outlines', id, { title, places: [] })])
}
async function prepare() {
  const row = summary()
  if (!row) throw new Error(t('unavailable'))
  if (!bindings.outlines) return tripSettings()
  const formal = data('stops').length > 0
  const started = formal || data('places').length || data('outlines').length
  app.className = 'prep brief'
  const head = prepNode('div', 'prep-head')
  head.append(el('strong', tr('这次旅行，想怎样过？', 'What would make this trip yours?')),
    el('small', row.values.accounting === 'off' ? tr('不记账 · 草案可估价', 'No ledger · estimates available') : [tr('记账', 'Ledger'), row.values.currency].filter(Boolean).join(' · ')))
  app.append(head)
  const form = prepNode('div', 'prep-form')
  prepField(form, 'trip', row, 'note', tr('旅行意图', 'Travel brief'), 'brief-note', tr('想看秋景、尝当地小店，不购物。每天慢一点…', 'Autumn walks, local food, an easy pace…'), true)
  for (const [key, label, hint] of [
    ['destination', tr('目的地', 'Destination'), tr('城市或地区', 'Cities or regions')],
    ['month', tr('出行时间', 'When'), tr('秋天、11 月…', 'Fall, November…')],
    ['days', tr('预计天数', 'Duration'), tr('约 5 天', 'About 5 days')],
    ['team_size', tr('团队规模', 'Group size'), tr('4 位大人、2 个孩子', '4 adults, 2 kids')],
    ['team_type', tr('团队特点与偏好', 'Preferences'), tr('午后休息，少爬楼', 'Fewer stairs')],
    ['origin', tr('出发地（可后补）', 'From (optional)'), ''],
  ]) prepField(form, 'trip', row, key, label, 'brief-' + key, hint)
  app.append(form)
  const saveBrief = async () => {
    const values = await savePrepFields('trip', row, tripFields)
    return { trip: prepTrip(values) }
  }
  const actions = prepNode('div', 'prep-actions')
  actions.append(prepPrimary(tr('生成计划', 'Generate plan'), () => { prepState.scope = true; return refresh() }, 'generate', !can('trip') || !can('prep_jobs')),
    button(tr('保存意图', 'Save brief'), async () => { await saveBrief(); aiws.notify(tr('已保存', 'Saved')) }, 'save-brief', !can('trip')),
    button(tr('手动建大纲', 'New outline'), newOutline, 'add-outline', !can('outlines')))
  app.append(actions)
  if (prepState.scope) {
    const scope = prepNode('div', 'prep-scope')
    scope.setAttribute('role', 'dialog')
    scope.append(el('strong', tr('这次请个人 Agent 做到哪一步？', 'What should your Agent prepare?')))
    for (const [kind, name, help] of [
      ['places', tr('只生成地点（推荐）', 'Places only · recommended'), tr('按偏好分类，预选一两组地点。先研究，再安排每天。', 'Explore places and one or two suggested sets before planning days.')],
      ['full', tr('生成全部计划', 'Generate the full plan'), tr('先交付地点，再安排住宿、交通和每日活动。需要等得久一些。', 'Places first, then lodging, transport and daily activities. Takes longer.')],
    ]) {
      const option = button(name, async () => {
        const input = await saveBrief()
        prepState.scope = false
        await requestPrep(kind, input)
      }, 'scope-' + kind)
      option.append(el('small', help))
      scope.append(option)
    }
    scope.append(button(tr('取消', 'Cancel'), () => { prepState.scope = false; return refresh() }, 'cancel-scope'))
    app.append(scope)
  }
  quickTasks(app)
  renderPrepJobs(app)
  if (started) {
    const links = prepNode('div', 'prep-actions')
    for (const [id, label] of [['research', tr('选地点', 'Explore')], ['materials', tr('素材与手册', 'Materials & guides')], ['tasks', tr('待办', 'Tasks')]]) links.append(button(label, () => aiws.emit(id, {}), 'go-' + id))
    if (formal) links.append(button(tr('正式行程', 'Itinerary'), () => aiws.emit('official', {})), button(tr('从当前行程另建草案', 'Copy to draft'), copyFormal, 'copy-plan', !can('drafts')))
    for (const row of data('outlines')) links.append(button(row.values.title, () => jumpPrep('outline', row.record_id)))
    for (const row of openDrafts()) links.append(button(row.values.title, () => jumpPrep('draft', row.record_id)))
    app.append(links)
  }
  if (formal || prepState.manual || !cfg.start_on_adoption) tripSettings()
  else if (context.manage) app.append(button(tr('手工编辑正式表', 'Show official tables'), async () => {
    await saveBrief()
    const page = await read(context.surface_id)
    if (page.payload.config?.visible_when_populated?.length) {
      await commit(tr('展开正式表', 'Show official tables'), [configure(context.surface_id, { visible_when_populated: [] }, page.key_revs)])
    }
    prepState.manual = true
    await aiws.emit('official', {})
    await refresh()
  }, 'show-tools'))
  if (data('outlines').length && context.interactive && context.create && can('drafts')) await ensureBranchViews().catch(e => app.append(el('p', e.message), button(t('retry'), refresh)))
}
function prepBranches(outlines, drafts, top = 1150) {
  const blocks = []
  let column = 0
  const box = (y, h) => ({ x: column * 914, y: top + y, w: 880, h, viewport: { anchor: 'top-left', device: 'phone', w: 880, h, fill: 'alternate' } })
  for (const row of outlines) {
    blocks.push({ type: 'outline', row, placement: box(0, 342) })
    const versions = drafts.filter(d => d.values.outline === row.record_id)
    for (const version of versions) {
      blocks.push({ type: 'table', row: version, placement: box(376, 456) }, { type: 'draft', row: version, placement: box(866, 650) })
      column++
    }
    if (!versions.length) column++
  }
  return blocks
}
let arranged = ''
let prepGesture = false
if (cfg.mode === 'prepare') {
  for (const kind of ['pointerdown', 'keydown', 'click']) window.addEventListener(kind, e => { if (e.isTrusted) prepGesture = true }, true)
}
async function commitBranches(title, operations) {
  if (context.create) {
    const added = name => operations.filter(o => o.op === 'table.insert_records' && o.source_id === source(name).entity_id).flatMap(o => o.records)
    const views = prepBranches([...data('outlines'), ...added('outlines')], [...openDrafts(), ...added('drafts')], cfg.branch_top)
    operations.push(...await branchOperations(views))
  }
  await commit(title, operations)
}
async function ensureBranchViews(explicit = false) {
  const views = prepBranches(data('outlines'), openDrafts(), cfg.branch_top)
  const signature = JSON.stringify(views.map(v => [v.type, v.row.record_id, v.placement.x]))
  if (signature === arranged) return
  const ticket = generation
  const ops = await branchOperations(views)
  if (ticket !== generation && !explicit) return
  if (ops.length) {
    const label = tr('展开筹备方案', 'Show planning branches')
    if (!explicit && !prepGesture) {
      app.append(prepPrimary(label, () => ensureBranchViews(true).then(refresh), 'show-branches'))
      return
    }
    await commit(label, ops)
  }
  arranged = signature
}
async function branchOperations(views) {
  const items = new Map((await aiws.outline(context.surface_id)).map(e => [e.entity_id, e]))
  const origin = (await read(context.cell_id)).payload
  const ops = []
  for (const { type, row, placement } of views) {
    const id = row.record_id
    const entity_id = branchId(type, id)
    if (items.has(entity_id)) {
      const prev = await aiws.read(entity_id)
      const config = prev.content.payload.config
      if (config?.branch !== id || prev.parent_id !== context.surface_id) throw new Error(t('idConflict'))
      if (prev.placement?.x !== placement.x && prev.placement?.x === config.slot_x && prev.placement.y === placement.y) {
        ops.push({ op: 'tree.place', entity_id, placement: { ...prev.placement, x: placement.x }, expect: { rev: prev.struct_rev } },
          configure(entity_id, { slot_x: placement.x }, prev.content.key_revs))
      }
      continue
    }
    const title = row.values.title
    const config = { branch: id, slot_x: placement.x }
    const payload = type === 'table' ? {
      view: { type: 'table' }, title: title + ' · Plan', source_ref: source('draft_plan'),
      bindings: { places: source('places'), roster: source('roster'), choices: source('draft_choices') },
      config: { ...config, zoom_preview: 'table', tree_date_field: 'date', stop_fields: cfg.stop_fields, partition_field: 'draft', create_defaults: { draft: id } },
      fields: ['title', 'date', 'time', 'period', 'place', 'kind', 'duration_min', 'needs_booking', 'origin', 'destination', 'note', 'members', 'choice'].map(field_id => ({ field_id })),
      filter: { op: 'cmp', field_id: 'draft', operator: 'eq', value: id }, sorts: [{ field_id: 'date', direction: 'asc' }],
    } : { view: { type: 'html' }, title, bindings: origin.bindings, on: origin.on, def_ref: origin.def_ref,
      config: { ...origin.config, ...config, mode: type } }
    ops.push({ op: 'entity.create', type_id: 'buckyos.cell', parent_id: context.surface_id, entity_id, placement,
      order_key: 'z' + entity_id.split('-').at(-1) + 'h', payload })
  }
  return ops
}
function coordinates(input) {
  const match = String(input || '').trim().match(/^([+-]?(?:\d+(?:\.\d+)?|\.\d+))(?:\s*[,，]\s*|\s+)([+-]?(?:\d+(?:\.\d+)?|\.\d+))$/)
  if (match && Math.abs(+match[1]) <= 90 && Math.abs(+match[2]) <= 180) return { lat: +match[1], lon: +match[2] }
}
function pointForm() {
  const box = prepSection(tr('粘贴坐标添加地点', 'Add by coordinates'), 'point-form', Boolean(prepState.point.coords))
  const state = prepState.point
  box.append(el('p', tr('在 Google Maps 或常用地图里复制坐标，可先在右侧地图预览。', 'Copy coordinates from your map and preview the pin before saving.')))
  for (const [key, label] of [['coords', tr('纬度，经度', 'Latitude, longitude')], ['title', tr('标题', 'Title')], ['note', tr('简介', 'Description')]]) {
    const field = prepNode('label', 'prep-field', label)
    const input = el(key === 'note' ? 'textarea' : 'input', null, 'point-' + key)
    input.value = state[key] || ''
    input.oninput = () => { state[key] = input.value }
    field.append(input)
    box.append(field)
  }
  const choose = picker(tr('加入路线', 'Add to'), [['', tr('仅作候选', 'Candidate only')], ...data('outlines').map(r => [r.record_id, r.values.title])], state.outline || '', 'point-target')
  choose.onchange = () => { state.outline = choose.value }
  const point = () => {
    const p = coordinates(state.coords)
    if (!p) throw new Error(tr('请粘贴有效的纬度、经度', 'Enter a valid latitude and longitude'))
    return p
  }
  const close = async () => {
    prepState.point = {}
    box.open = false
    await aiws.params.reset(['preview_point'])
    await refresh()
  }
  box.append(choose, button(tr('预览落点', 'Preview pin'), async () => {
    const p = point()
    await aiws.params.set({ preview_point: [p.lat, p.lon].join(',') })
  }, 'preview-point'), prepPrimary(t('save'), async () => {
    if (!state.title?.trim()) throw new Error(tr('请填写标题', 'Add a title'))
    const id = newId()
    const ops = [insert('places', id, { ...point(), title: state.title.trim(), note: state.note || '', candidate: true })]
    if (state.outline) {
      const selected = data('outlines').find(r => r.record_id === state.outline)
      if (!selected) throw new Error(t('conflict'))
      ops.push(change('outlines', selected, { places: [...strings(selected.values.places), id] }))
    }
    await commit(state.title, ops)
    await close()
    await aiws.emit('place', { record: id })
  }, 'save-point', !can('places')), button(tr('取消', 'Cancel'), close, 'cancel-point'))
  box.addEventListener('toggle', () => {
    if (box.isConnected && !box.open && state.coords && state === prepState.point) close().catch(error)
  })
  return box
}
function research(params) {
  const routes = data('outlines')
  const focus = routes.find(r => r.record_id === params.selection) || routes[0]
  app.className = 'prep research'
  const top = prepNode('div', 'prep-head')
  top.append(el('strong', tr('想去哪几处？', 'Which places appeal?')),
    button(tr('新建大纲', 'New outline'), newOutline, 'new-outline', !can('outlines')))
  app.append(top)
  const filter = el('input', null, 'search-place')
  filter.placeholder = tr('查找地点、标签或分类', 'Find a place, tag or category')
  filter.value = prepState.search
  const head = prepNode('div', 'prep-actions')
  head.append(filter)
  if (focus) {
    const select = picker(tr('地图突出显示', 'Highlight on map'), routes.map(r => [r.record_id, r.values.title]), focus.record_id, 'focus-outline')
    select.onchange = () => aiws.params.set({ selection: select.value }).catch(error)
    head.append(el('span', tr('地图高亮', 'Highlight')), select)
  }
  app.append(head)
  const unlocated = data('places').filter(r => !prepLocated(r.values))
  if (unlocated.length) {
    const actions = prepNode('div', 'prep-actions')
    actions.append(el('small', tr(unlocated.length + ' 处待定位', unlocated.length + ' unlocated')))
    const places = unlocated.filter(r => r.values.lat == null && r.values.lon == null).slice(0, 20)
      .map(({ record_id: id, values: { title, address, url } }) => ({ id, title, address, url }))
    if (places.length && can('places') && can('prep_jobs')) {
      actions.append(button(tr('请 Jarvis 补全坐标', 'Ask Jarvis to locate') + ' · ' + places.length,
        () => requestPrep('locate', { places }), 'locate-places'))
    }
    app.append(actions)
  }
  app.append(pointForm())
  const categories = { sight: tr('游玩', 'Sights'), food: tr('美食', 'Food'), lodging: tr('住宿', 'Lodging'), transport: tr('交通', 'Transit'), shop: tr('购物', 'Shops'), other: tr('其他', 'Other') }
  const table = prepNode('table', 'place-matrix')
  const header = table.createTHead().insertRow()
  header.append(el('th', tr('点名称查看地图，勾选加入大纲', 'Click to locate, check to include')))
  for (const r of routes) {
    const col = el('th')
    col.append(button(r.values.title, () => jumpPrep('outline', r.record_id)))
    header.append(col)
  }
  const body = table.createTBody()
  const render = () => {
    body.replaceChildren()
    const term = prepState.search.toLocaleLowerCase().trim()
    for (const row of data('places')) {
      const v = row.values
      const tags = [categories[v.category], v.tags].filter(Boolean).join(' · ')
      if (![tags, v.title, v.category, v.note, v.reason].join(' ').toLocaleLowerCase().includes(term)) continue
      const line = body.insertRow(), cell = line.insertCell()
      const located = prepLocated(v)
      cell.append(button(v.title, () => aiws.emit('place', { record: row.record_id }), 'place-' + row.record_id),
        el('small', [tags, v.address, located ? '' : tr('待定位', 'Unlocated')].filter(Boolean).join(' · ')))
      if (v.note) cell.append(el('p', v.note))
      if (v.reason) cell.append(prepNode('p', 'reason', v.reason))
      placeMaterials(cell, row)
      for (const r of routes) {
        const cell = line.insertCell()
        const checkbox = el('input', null, 'pick-' + r.record_id + '-' + row.record_id)
        const selected = new Set(strings(r.values.places))
        checkbox.type = 'checkbox'
        checkbox.checked = selected.has(row.record_id)
        checkbox.disabled = !can('outlines')
        checkbox.setAttribute('aria-label', r.values.title + ' · ' + v.title)
        checkbox.onchange = async () => {
          checkbox.disabled = true
          if (checkbox.checked) selected.add(row.record_id)
          else selected.delete(row.record_id)
          try { await commit(r.values.title, [change('outlines', r, { places: [...selected] })]) }
          catch (e) { error(e); await refresh() }
        }
        cell.append(checkbox)
      }
    }
  }
  render()
  filter.oninput = () => { prepState.search = filter.value; render() }
  const wrap = prepNode('div', 'matrix-wrap')
  wrap.append(table)
  app.append(wrap)
}
function outlinePanel() {
  const row = data('outlines').find(r => r.record_id === cfg.branch)
  if (!row) throw new Error(t('unavailable'))
  app.className = 'prep outline'
  const snapshot = prepOutline(row)
  const byId = new Map(data('places').map(r => [r.record_id, r.values.title]))
  const title = prepNode('div', 'prep-head')
  title.append(el('strong', row.values.title), button(tr('查看选点', 'Show selection'), async () => {
    await aiws.params.set({ selection: row.record_id })
    await aiws.emit('research', {})
  }))
  app.append(title, el('p', snapshot.places.map(id => byId.get(id) || tr('地点已移除', 'Removed place')).join(' · ') || tr('先在地点表勾选想去的地方。', 'Check your places in Explore.')))
  const form = prepNode('div', 'prep-form')
  prepField(form, 'outlines', row, 'title', tr('大纲名称', 'Outline name'), 'outline-title')
  const field = prepField(form, 'outlines', row, 'lodging', tr('住宿偏好', 'Lodging preferences'), 'lodging', tr('住在哪个区域？为什么？', 'Area and priorities'))
  const presets = prepNode('div', 'prep-actions')
  for (const text of [tr('一直住一处', 'Stay put'), tr('有明显好处时可换', 'Move if worthwhile'), tr('可以换酒店', 'Flexible hotels')]) {
    presets.append(button(text, () => { field.value = text; field.oninput() }, null, field.disabled))
  }
  form.append(presets)
  prepField(form, 'outlines', row, 'notes', 'Plan Notes', 'plan-notes', tr('最想保留什么？每天怎样安排？住在何处方便？换酒店时请考虑行李与交通。', 'Priorities, pace, breaks, hotel area and luggage on transfer days…'), true)
  app.append(form)
  const save = () => savePrepFields('outlines', row, ['title', 'lodging', 'notes'])
  const run = async manual => {
    const values = await save()
    const latest = (await aiws.read(source('outlines').entity_id, { kind: 'table_record', record_id: row.record_id })).content
    if (['title', 'notes', 'lodging'].some(key => (latest.values[key] || '') !== (values[key] || ''))) throw new Error(t('conflict'))
    const input = prepOutline(latest)
    if (!input.places.length || input.places.some(id => !byId.has(id))) throw new Error(tr('请核对选择的地点', 'Review selected places'))
    if (!manual) return requestPrep('draft', input, row.record_id)
    const id = newId(), title = input.title + ' · ' + (data('drafts').filter(d => d.values.outline === row.record_id).length + 1)
    const records = input.places.map((place, i) => ({ record_id: newId(), values: { draft: id, title: byId.get(place), place: localRef('places', place),
      date: 'D0', sort_key: 'm' + String(i).padStart(5, '0') + 'h' } }))
    await commitBranches(title, [insert('drafts', id, { title, outline: row.record_id, snapshot: input }),
      { op: 'table.insert_records', source_id: source('draft_plan').entity_id, records }])
  }
  const buttons = prepNode('div', 'prep-actions')
  buttons.append(prepPrimary(tr('生成详细行程', 'Generate itinerary'), () => run(false), 'generate-draft', !can('prep_jobs') || !can('outlines')),
    button(t('save'), save, 'save-outline', !can('outlines')), button(tr('手动排程 · 先放 D0', 'Arrange manually · start on D0'), () => run(true), 'manual-draft', !can('drafts')))
  for (const d of openDrafts().filter(r => r.values.outline === row.record_id)) buttons.append(button(d.values.title, () => jumpPrep('draft', d.record_id)))
  app.append(buttons)
}
function draftMove(rows, command) {
  const roots = rows.filter(r => !r.values.parent)
  const byId = new Map(rows.map(r => [r.record_id, r]))
  const next = new Map()
  if (command.day) {
    if (command.day === command.to) return []
    for (const root of roots) {
      if (root.values.date === command.day) next.set(root.record_id, { date: command.to })
      if (root.values.date === command.to) next.set(root.record_id, { date: command.day })
    }
  } else {
    const moved = roots.find(r => r.record_id === command.id)
    if (!moved || command.id === command.before) return []
    const items = roots.filter(r => r.values.date === command.to && r !== moved)
    const at = command.before ? items.findIndex(r => r.record_id === command.before) : items.length
    if (at === -1) throw new Error(t('conflict'))
    items.splice(at, 0, moved)
    items.forEach((r, i) => next.set(r.record_id, { date: command.to, sort_key: 'm' + String(i).padStart(5, '0') + 'h' }))
  }
  const changes = []
  for (const row of rows) {
    let root = row
    const seen = new Set()
    while (root.values.parent) {
      if (seen.has(root)) throw new Error(t('conflict'))
      seen.add(root)
      root = byId.get(localId(root.values.parent, 'draft_plan'))
      if (!root) throw new Error(t('conflict'))
    }
    const values = next.get(root.record_id)
    if (!values) continue
    const update = root === row ? values : { date: values.date }
    if (Object.keys(update).some(k => row.values[k] !== update[k])) changes.push(change('draft_plan', row, update))
  }
  return changes
}
async function moveDraft(id, rows, command) {
  const target = source('draft_plan')
  const { content_rev } = await aiws.read(target.entity_id)
  const current = (await aiws.input('draft_plan').records({ dateField: 'date' })).filter(r => r.values.draft === id)
  if (JSON.stringify(adoptionRows(current)) !== JSON.stringify(adoptionRows(rows))) throw new Error(t('conflict'))
  const ops = draftMove(current, command)
  if (ops.length) await commit(tr('调整草案顺序', 'Reorder draft'), ops, [{ target, expect: { rev: content_rev } }])
}
function dayBoard(parent, id, rows, snapshot) {
  const board = prepNode('div', 'day-board')
  const dates = new Set(rows.map(r => r.values.date).filter(Boolean))
  const count = Math.min(999, Number(String(snapshot?.trip?.days).match(/\d+/)?.[0]) || 0)
  for (let i = 0; i < count; i++) dates.add('D' + i)
  if (dates.size < 2) dates.add(dates.has('D0') ? 'D1' : 'D0')
  let drag
  const editable = can('draft_plan')
  const draggable = (node, value) => {
    node.draggable = editable
    node.ondragstart = e => {
      drag = value
      e.dataTransfer.setData('text/plain', node.textContent)
      e.dataTransfer.effectAllowed = 'move'
    }
    node.ondragend = () => { drag = null }
  }
  const drop = (node, to, before) => {
    node.ondragover = e => {
      if (!drag) return
      e.preventDefault()
      e.stopPropagation()
      node.classList.add('drop-here')
    }
    node.ondragleave = () => node.classList.remove('drop-here')
    node.ondrop = e => {
      if (!drag) return
      e.preventDefault()
      e.stopPropagation()
      node.classList.remove('drop-here')
      moveDraft(id, rows, { ...drag, to, before }).catch(error)
      drag = null
    }
  }
  for (const date of [...dates].sort((a, b) => a.localeCompare(b, 'en', { numeric: true }))) {
    const column = prepNode('div', 'day-column', '', 'drop-' + date)
    const header = prepNode('b', 'day-grip', date, 'drag-' + date)
    draggable(header, { day: date })
    column.append(header)
    drop(column, date)
    for (const row of rows.filter(r => r.values.date === date && !r.values.parent)) {
      const item = prepNode('div', 'drag-stop', [row.values.time, row.values.title].filter(Boolean).join(' · '), 'drag-' + row.record_id)
      draggable(item, { id: row.record_id })
      drop(item, date, row.record_id)
      column.append(item)
    }
    board.append(column)
  }
  parent.append(board)
}
async function archiveDraft(row) {
  const count = data('budgets').filter(r => r.values.draft === row.record_id).length
  if (!await aiws.confirm([row.values.title, tr('从画布移除此草案？同时归档预算版本数', 'Remove this draft from the canvas? Budget versions to archive') + ' · ' + count,
    tr('共享地点、原始资料和正式行程保留。', 'Shared places, files and the adopted itinerary are retained.')].join('\n'))) return
  const ops = [change('drafts', row, { archived: true })]
  for (const type of ['table', 'draft']) {
    const entity_id = branchId(type, row.record_id)
    const block = await aiws.read(entity_id)
    if (block.parent_id !== context.surface_id || block.content.payload.config?.branch !== row.record_id) throw new Error(t('idConflict'))
    ops.push({ op: 'entity.delete', entity_id, expect: { rev: block.life_rev } })
  }
  await commit(tr('移除草案', 'Archive draft'), ops)
}
function draftPanel() {
  const id = cfg.branch
  const row = openDrafts().find(r => r.record_id === id)
  if (!row) throw new Error(t('unavailable'))
  app.className = 'prep draft'
  const v = row.values, snap = v.snapshot || {}
  const route = data('outlines').find(r => r.record_id === v.outline)
  const stops = data('draft_plan').filter(r => r.values.draft === id)
  const choices = data('draft_choices').filter(r => r.values.draft === id)
  const header = prepNode('div', 'prep-head')
  header.append(el('strong', [snap.title || route?.values.title, v.title].filter(Boolean).join(' / ')),
    button(tr('移除草案', 'Remove draft'), () => archiveDraft(row), 'archive', !can('drafts')))
  app.append(header)
  const places = new Map(data('places').map(r => [r.record_id, r.values.title]))
  const facts = prepSection(tr('生成依据', 'Source snapshot'), 'snapshot')
  facts.append(el('p', [snap.trip?.destination, snap.trip?.month, snap.trip?.days, snap.trip?.team_size, snap.trip?.team_type, snap.trip?.note].filter(Boolean).join(' · ')),
    el('p', strings(snap.places).map(id => places.get(id) || id).join(' · ')), el('p', snap.notes))
  app.append(el('p', [snap.lodging, v.notes].filter(Boolean).join(' · ')), facts)
  if (choices.length) {
    const options = prepSection(tr('活动备选', 'Alternatives'), 'draft-choices')
    for (const choice of choices) {
      const items = stops.filter(r => localId(r.values.choice, 'draft_choices') === choice.record_id)
      const select = picker(choice.values.title, [['', '—'], ...items.map(r => [r.record_id, r.values.title])], localId(choice.values.selected, 'draft_plan'))
      select.disabled = !can('draft_choices')
      select.onchange = () => commit(choice.values.title, [change('draft_choices', choice,
        { selected: select.value ? localRef('draft_plan', select.value) : null })]).catch(error)
      options.append(el('span', choice.values.title), select)
    }
    app.append(options)
  }
  app.append(el('small', tr('拖动日标题交换两天。拖动活动调整顺序或换日，固定时刻不变。', 'Drag day headings to swap days or activities to reorder. Fixed times stay unchanged.')))
  dayBoard(app, id, stops, snap)
  const warnings = checkPlan(stops, choices, data('places'), team.groups, summary().values, {}, data('roster'), 'draft_plan', 'draft_choices')
  if (warnings.length) {
    const review = prepSection(tr('检查衔接与预约', 'Check transfers & times') + ' · ' + warnings.length, 'issues')
    for (const w of warnings) review.append(el('p', [w.day, w.row.values.title, w.label].join(' · ')))
    app.append(review)
  }
  draftArt(app, row, stops)
  renderAdoption(app, row)
}
async function copyFormal() {
  const outline = newId(), id = newId()
  const title = tr('当前行程副本', 'Copy of current itinerary')
  const fields = (await read(source('draft_plan').entity_id)).fields.map(f => f.field_id)
  const stops = data('stops'), choices = data('choices')
  const map = new Map(stops.map(r => [r.record_id, newId()]))
  const groups = new Map(choices.map(r => [r.record_id, newId()]))
  const places = [...new Set(stops.flatMap(({ values: v }) => [v.place, v.origin, v.destination].map(ref => localId(ref, 'places')).filter(Boolean)))]
  const snapshot = { title, places, notes: '', lodging: '', trip: prepTrip() }
  const ops = [insert('outlines', outline, { title, places }), insert('drafts', id, { title, outline, snapshot, style: summary().values.style || {} })]
  for (const r of choices) ops.push(insert('draft_choices', groups.get(r.record_id), { title: r.values.title, draft: id, original: r.record_id }))
  const records = stops.map(r => {
    const values = Object.fromEntries(Object.entries(r.values).filter(([key]) => fields.includes(key) && !adoptionViewFields.has(key)))
    for (const [key, name, target, ids] of [['parent', 'stops', 'draft_plan', map], ['choice', 'choices', 'draft_choices', groups]]) {
      if (!values[key]) continue
      const keyId = ids.get(localId(values[key], name))
      if (!keyId) throw new Error(t('conflict'))
      values[key] = localRef(target, keyId)
    }
    return { record_id: map.get(r.record_id), values: { ...values, draft: id, original: r.record_id } }
  })
  ops.push({ op: 'table.insert_records', source_id: source('draft_plan').entity_id, records })
  for (const r of choices) {
    const selected = map.get(localId(r.values.selected, 'stops'))
    if (selected) ops.push(change('draft_choices', { record_id: groups.get(r.record_id), revs: {} }, { selected: localRef('draft_plan', selected) }))
  }
  await commitBranches(title, ops)
}
