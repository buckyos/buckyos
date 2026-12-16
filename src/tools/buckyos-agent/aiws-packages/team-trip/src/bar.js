;(() => {
  document.body.className = 'journey-bar'
  const app = document.getElementById('app')
  const { principal, phone, reading, fullscreen } = aiws.context
  const zh = /^zh/i.test(aiws.locale)
  const text = (cn, en) => zh ? cn : en
  const all = text('全部', 'All')
  const unscheduled = text('未安排', 'Unscheduled')
  const period = { morning: '上午', noon: '中午', afternoon: '下午', evening: '傍晚', night: '夜间' }
  const stamp = new Intl.DateTimeFormat(aiws.locale, { month: 'short', day: 'numeric', timeZone: 'UTC' })
  const dayMs = 86400000
  const strings = raw => (Array.isArray(raw) ? raw : [raw]).filter(s => typeof s === 'string' && !!s)
  const ref = (value, name) => value?.entity_id === aiws.bindings[name]?.entity_id && value.selector?.kind === 'table_record' ? value.selector.record_id : undefined
  const local = (ms, zone) => {
    const parts = new Intl.DateTimeFormat('en-CA', {
      timeZone: zone, year: 'numeric', month: '2-digit', day: '2-digit',
      hour: '2-digit', minute: '2-digit', second: '2-digit', hourCycle: 'h23',
    }).formatToParts(ms)
    const p = Object.fromEntries(parts.map(item => [item.type, item.value]))
    return Date.UTC(+p.year, +p.month - 1, +p.day, +p.hour, +p.minute, +p.second)
  }
  function instant(wall, zone) {
    let ms = wall
    try {
      for (let i = 0; i < 4; i++) {
        const diff = wall - local(ms, zone)
        if (!diff) return ms
        ms += diff
      }
    } catch { return null }
    return null
  }
  function status(rows, choices, number, base, zone, now) {
    let today = null
    if (Number.isFinite(base)) {
      try { today = Math.floor((local(now, zone) - base) / dayMs) } catch {}
    }
    const selected = new Map(choices.map(g => [g.record_id, ref(g.values.selected, 'stops')]))
    const mine = rows.flatMap(row => {
      const v = row.values
      if (v.choice && selected.get(ref(v.choice, 'choices')) !== row.record_id) return []
      if (!matchMember(v, context.did || principal, team.groups)) return []
      const n = number(v.date)
      if (n == null) return []
      const clock = /^([01]\d|2[0-3]):([0-5]\d)$/.exec(v.time)
      const time = clock && today != null ? instant(base + n * dayMs + (+clock[1] * 60 + +clock[2]) * 60000, v.start_tz || zone) : null
      return [{ row, n, time }]
    }).sort((a, b) => a.n - b.n || (a.time ?? Infinity) - (b.time ?? Infinity))
    const active = mine.filter(s => s.time != null && s.time <= now && now < s.time + Number(s.row.values.duration_min) * 60000)
    const scheduled = mine.filter(s => s.n === today)
    const next = scheduled.find(s => s.time != null && s.time > now)
    return {
      today,
      current: active,
      next: next ? scheduled.filter(s => s.time === next.time) : [],
      vague: scheduled.filter(s => s.time == null),
      recent: scheduled.filter(s => s.time != null && s.time <= now && !s.row.values.duration_min).at(-1),
      nearest: (mine.find(s => today == null || s.n > today) ?? mine.at(-1))?.n,
    }
  }
  const node = (type, value = '', test) => {
    const el = document.createElement(type)
    if (test) el.dataset.testid = 'aiws-schedule-' + test
    el.textContent = value
    return el
  }
  function failure(err) {
    if (details) aiws.placeDetail(cfg.map.entity_id, null).catch(() => {})
    if (outline) {
      aiws.outline.clear().catch(error)
      aiws.mapPresentation?.(cfg.map.entity_id, null).catch(error)
      publishMap = null
    }
    const el = node('div', err?.message || String(err))
    el.setAttribute('role', 'alert')
    el.append(button(text('重试', 'Retry'), 'retry', reload))
    app.replaceChildren(el)
  }
  const run = fn => () => Promise.resolve().then(fn).catch(failure)
  function button(label, id, action, pressed) {
    const b = node('button', label, id)
    b.type = 'button'
    b.onclick = run(action)
    if (pressed != null) b.setAttribute('aria-pressed', String(pressed))
    return b
  }
  function dropdown(key, label, choices, selected, fn) {
    const elem = node('select', '', key)
    elem.setAttribute('aria-label', label)
    for (const [value, title] of choices) elem.add(new Option(title, value))
    elem.value = selected
    elem.onchange = () => run(() => fn(elem.value))()
    return elem
  }
  const toMap = fullscreen === aiws.context.config.table?.entity_id
  const compact = phone && !reading
  const details = !!cfg.map?.entity_id && typeof aiws.placeDetail === 'function' && context.interactive
  let data, params, panel = '', publishMap, album, saving = false
  let outline = compact && !!aiws.outline?.set
  let generation = 0, paramRev = 0, noticeIndex = 0, paused = false
  async function placePhotos(active) {
    if (!bindings.photos?.capabilities.includes('read') || !details && (!outline || !active.places.some(r => !r.values.cover))) return
    const task = album ??= aiws.input('photos').listing().catch(() => null)
    const listing = await task
    if (data !== active || task !== album) return
    const previous = active.photos
    active.album = new Map()
    active.photos = planPlacePhotos(active.rows, listing?.members || {}, active.album)
    if (previous?.size || active.photos.size) {
      if (outline) active.showOutline?.()
      active.showDetails?.()
    }
  }
  async function reload() {
    const current = ++generation
    data = undefined
    ++paramRev
    app.replaceChildren()
    try {
      const optional = name => aiws.input(name).records().catch(() => [])
      const [rows, places, groups, summary, table, routes, currentRows, acl, published, roster] = await Promise.all([
        aiws.input('stops').records({ dateField: 'date' }), optional('places'), optional('choices'), optional('trip'),
        aiws.read(aiws.bindings.stops.entity_id), optional('routes'), optional('current'),
        aiws.groups().catch(() => ({ groups: [], complete: false })), optional('notices'), optional('roster'),
      ])
      const notices = (await Promise.all(orderedNotices(published).map(async row => {
        const id = row.values.note?.entity_id
        return row.values.enabled && id && await readableNote(id) ? row : null
      }))).filter(Boolean)
      if (generation !== current) return
      const base = table.content.base
      planFields = table.content.fields
      team = acl
      allRows.set(source('places').entity_id, places)
      allRows.set(source('roster').entity_id, roster)
      data = { rows, places, groups, routes, currentRows, notices, roster, summary: summary.find(r => r.record_id === 'summary')?.values || {}, base }
      await refresh()
      if (generation === current && data) placePhotos(data)
    } catch (error) {
      if (generation === current) { data = undefined; failure(error) }
    }
  }
  async function refresh() {
    const revision = ++paramRev
    try {
      const next = await aiws.params.get()
      if (revision !== paramRev) return
      params = next
      render()
    } catch (error) {
      if (revision === paramRev) { params = undefined; failure(error) }
    }
  }
  async function update(patch, close = false) {
    if (close) panel = ''
    const revision = ++paramRev
    const save = app.querySelector('[data-testid="aiws-schedule-save-route"]')
    if (save) save.disabled = true
    const next = patch ? await aiws.params.set(patch) : await aiws.params.reset()
    if (revision === paramRev) { params = next; render() }
  }
  const select = value => update({ day: value }, true)
  function resize() {
    const controls = app.querySelector('.bar')
    if (!controls) return
    const body = app.querySelector('section')
    const height = controls.offsetHeight + (app.querySelector('.notice')?.offsetHeight || 0)
    const expanded = reading || body || app.querySelector('.notice')
    aiws.expand(expanded ? height + Math.min(480, body?.scrollHeight || 0) : 0, compact && body ? 242 : undefined)
  }
  function present(days, day, rows) {
    const { places, routes, roster, currentRows, summary } = data
    const projection = planProjection(rows, params, routes, team.groups, planFields, places, roster, days)
    const { visits, numbers, all, visible, colors } = projection
    const records = new Map(all.map(r => [r.record_id, r]))
    const model = { days, summary, byDay: Map.groupBy(rows, r => days.key(r.values.date)), places: new Map(places.map(r => [r.record_id, r.values])) }
    const pointers = scopedCurrent(currentRows, team.groups, context.did)
    const ids = new Set(pointers.map(p => ref(p.values.item, 'stops')))
    const current = ids.size === 1 ? [...ids][0] : undefined
    const travel = summary.status === 'travel'
    const values = records.get(current)?.values
    const position = travel && (values?.kind !== 'transport' || ref(values.origin, 'places')) && numbers.get(current)?.[0]
    const currentLabel = text('当前', 'Now')
    const mine = currentRows.find(r => r.values.scope_type === 'member' && r.values.scope_id === context.did)
    const writable = context.did && can('current')
    const active = data
    const selection = params
    const live = () => data === active && params === selection
    const apply = async (action, record) => {
      if (!live() || !writable || saving || !['set', 'clear'].includes(action)) return
      if (action === 'set' ? !records.has(record) || ref(mine?.values.item, 'stops') === record : !mine?.values.item) return
      saving = true
      try {
        await setCurrent(mine, 'member', context.did, context.did, action === 'set' ? localRef('stops', record) : null)
        await reload()
      } catch (e) { error(e) } finally { saving = false }
    }
    if (details) {
      active.showDetails = () => {
        const offered = new Map()
        aiws.placeDetail(cfg.map.entity_id, request => {
          if (!live() || request.mapId !== cfg.map.entity_id) return {}
          const view = planPlaceDetail(request, model, projection, { groups: team.groups, writable, mine, album: active.album })
          offered.set(localId(request.place, 'places'), view.actions)
          return view
        }, ({ place, action, target }) => {
          if (!live()) return
          const item = offered.get(localId(place, 'places'))?.find(a => a.id === action)
          const id = localId(target, 'stops')
          if (!item || (item.targets ? !item.targets.some(t => localId(t.record, 'stops') === id) : !!target)) return
          return apply(action, id)
        }).catch(() => {})
      }
      active.showDetails()
    }
    if (!outline) return
    const targets = new Map()
    const children = new Map()
    const add = (key, item, target) => {
      if (!children.has(key)) children.set(key, [])
      children.get(key).push(item)
      targets.set(item.id, target)
    }
    for (const visit of visits) {
      const { record, number, place, day } = visit
      const v = records.get(record).values
      const title = model.places.get(place)?.title || v.title || v.location_text || place
      const when = v.time || (zh ? period[v.period] : v.period)
      const id = 'visit-' + record + '-' + (numbers.get(record)[0] === number ? 'start' : 'end')
      add(day, { id, title, badge: String(visit.dayNumber), color: colors[day],
        subtitle: [when, position === number && currentLabel].filter(Boolean).join(' · ') }, visit)
    }
    const unscheduledRows = all.filter(row => !row.values.date && !isSubactivity(row))
    for (const { record_id, values } of unscheduledRows) {
      if (!numbers.get(record_id)?.length) add('none', { id: 'row-' + record_id, title: values.title || unscheduled },
        { day: 'none', record: record_id })
    }
    const nodes = [
      { id: 'all', title: text('全程', 'Whole trip'), icon: 'route', selected: day === 'all',
        subtitle: text(days.keys.length + ' 天 · ' + visits.length + ' 个地点', days.keys.length + ' days · ' + visits.length + ' stops') },
      ...days.keys.map(key => {
        const { title, badge } = planDayInfo(model, key)
        return { id: key, title, badge, color: colors[key], selected: day === key, children: children.get(key) }
      }),
      { id: 'none', title: unscheduled, icon: 'calendar', subtitle: String(unscheduledRows.length), selected: day === 'none', children: children.get('none') },
    ]
    const publish = focus => aiws.mapPresentation?.(cfg.map.entity_id, {
      current, travel, colors, currentLabel, focus, records: visible.map(r => r.record_id),
      setLabel: writable ? text('设为我的当前活动', 'Set as my current activity') : undefined,
      clearLabel: writable && mine?.values.item ? text('清除', 'Clear') : undefined,
    }, (record, action) => records.has(record) && apply(action, record))
    publishMap = publish
    publish()?.catch(() => { if (publishMap === publish) publishMap = null })
    let tab
    const activate = async id => {
      if (data !== active || params !== selection) return
      const target = targets.get(id)
      try {
        if (id.startsWith('place-')) {
          const place = id.slice('place-'.length)
          if (!tab.nodes.some(node => node.id === id && !node.disabled)) return
          await publishMap?.({ place })
          return await aiws.emit('map', {})
        }
        if (!target) return await select(id)
        if (day !== 'all' && day !== target.day) await select(target.day)
        if (target.number) {
          await publishMap?.({ record: target.record, number: target.number })
        }
        await aiws.emit(target.number ? 'map' : 'table', { record: target.record })
      } catch (e) { error(e) }
    }
    active.showOutline = () => {
      tab = planPlacesTab(places, rows, days, projection, active.photos)
      aiws.outline.set({ title: text('行程大纲', 'Itinerary'), nodes, tabs: [tab] }, activate).catch(() => {
        if (data !== active || params !== selection) return
        outline = false
        aiws.outline.clear().catch(error)
        render()
      })
    }
    active.showOutline()
  }
  function render(keepScroll = true) {
    if (!data || !params) return
    const { rows, places, groups, summary, routes, currentRows, notices, roster } = data
    const zone = data.base?.tz || summary.timezone || 'UTC'
    const days = planDays(rows, summary, data.base?.date, params.day)
    const { base, number, date, end } = days
    const label = n => 'D' + n + (date(n) ? ' · ' + stamp.format(date(n)) : '')
    const selected = number(params.day)
    const dates = days.keys.map(key => [key, number(key) == null ? key : label(number(key))])
    const day = days.key(params.day || 'all')
    const ranges = [['all', text('全程', 'Whole trip')], ['none', unscheduled]]
    const controls = node('div', '', 'bar')
    controls.className = 'bar'
    const toggle = key => { panel = panel === key ? '' : key; render(false) }
    const nowButton = button(text('当前行程', 'Now'), 'now', () => toggle('now'), panel === 'now')
    const dayLabel = text('显示日期', 'Day')
    const travellers = text('同行者的当前活动', 'Travellers’ activities')
    const chosen = chosenRows(rows, groups)
    if ((outline || details) && data.presented !== params) {
      data.presented = params
      present(days, day, chosen)
    }
    const { members } = planMembers(roster, currentRows, team.groups, chosen)
    const people = button('', 'members', () => toggle('members'), panel === 'members')
    people.className = 'travellers'
    if (members.length) people.append(...members.slice(0, 4).map(memberFace))
    else people.append(planIcon('Users'))
    if (compact) {
      people.setAttribute('aria-expanded', String(panel === 'members'))
      const mode = button('', 'switch', () => aiws.emit(toMap ? 'map' : 'table', {}))
      mode.className = 'mode'
      mode.title = toMap ? text('地图', 'Map') : text('行程路线', 'Itinerary')
      mode.setAttribute('aria-label', mode.title)
      mode.append(planIcon(toMap ? 'MapFilled' : 'Route'))
      controls.append(people, mode)
    }
    if (!phone) {
      controls.append(dropdown('day', dayLabel, [ranges[0], ...dates, ranges[1]], day, select), nowButton, people)
    }
    const state = states().find(([key]) => key === summary.status)?.[1] || states()[0][1]
    if (!phone) controls.append(node('span', state, 'status'))
    const opt = field => optionsOf(planFields, field).map(o => [o.option_id, o.label])
    const route = routes.find(r => r.record_id === params.route)
    const invalid = params.route && (!route || routeIssue(route.values.filter, team.groups, planFields, places))
    const filters = [
      ['group', text('工作区组', 'Group'), team.groups.filter(g => opt('group_ids').some(([id]) => id === g.group_id)).map(g => [g.group_id, g.title])],
      ['member', text('成员', 'Member'), idsOf([...roster.map(r => r.values.did), ...rows.flatMap(r => strings(r.values.members)),
        ...team.groups.flatMap(g => g.members || []), context.did]).map(id => [id, id])],
      ['route', text('旅游路线', 'Route'), routes.filter(r => r.record_id !== 'all').map(r => [r.record_id, r.values.title])],
      ['kind', text('活动类型', 'Activity type'), opt('kind')],
      ['activity', text('活动标签', 'Activity tag'), opt('activity_tags')],
      ['tag', text('地点标签', 'Place tag'), idsOf(places.flatMap(r => placeTags(r.values.tags))).map(v => [v, v])],
    ]
    const active = filters.flatMap(([key, , options]) => params[key] ? [options.find(([id]) => id === params[key])?.[1] || params[key] + ' ?'] : [])
    if (invalid) active.unshift(text('请重选路线', 'Reselect route'))
    if (phone && day === 'none') active.unshift(unscheduled)
    const filterLabel = text('筛选', 'Filters')
    const filter = button(phone ? filterLabel : active.join(' · ') || filterLabel, 'filters', () => toggle('filters'), !!active.length || panel === 'filters')
    filter.title = [filterLabel, ...active].join(' · ')
    filter.setAttribute('aria-expanded', String(panel === 'filters'))
    if (phone && active.length) filter.append(node('small', active.join(' · ')))
    people.title = compact ? [travellers, filter.title].join(' · ') : travellers
    people.setAttribute('aria-label', people.title)
    if (compact) people.classList.toggle('filtered', !!active.length)
    else controls.append(filter)
    const allGroups = text('全部分组', 'All groups')
    const setGroup = group => update({ group }, true)
    const body = node('section', '', 'panel-' + panel)
    if (panel) {
      const head = node('header')
      head.append(node('strong', panel === 'filters' ? filterLabel : panel === 'members' ? travellers : nowButton.textContent),
        button(text('关闭', 'Close'), 'close', () => toggle(panel)))
      body.append(head)
    }
    if (panel === 'filters') {
      if (phone && !outline) body.append(dropdown('day', dayLabel, [ranges[0], ...dates, ranges[1]], day, select))
      if (phone) body.append(node('span', state, 'status'))
      if (invalid) body.append(node('b', text('路线条件不可用，请重新选择或在筹备中修复。', 'Unavailable filters. Choose another route or edit it in Prepare.')))
      else if (route?.values.description) body.append(node('small', route.values.description))
      for (const [key, name, list] of filters) {
        const values = new Map(list)
        if (params[key] && !values.has(params[key])) values.set(params[key], params[key] + ' ?')
        if (!values.size && key !== 'route') continue
        if (phone && key === 'group') {
          const group = node('div')
          group.className = 'choices'
          group.setAttribute('role', 'group')
          group.setAttribute('aria-label', name)
          for (const v of ['', ...values.keys()]) group.append(button(values.get(v) || allGroups, 'group-' + (v || 'all'), () => setGroup(v), (params.group || '') === v))
          body.append(group)
        } else {
          const label = node('label', name)
          label.append(dropdown(key, name, [['', key === 'route' ? allTitle() : all], ...values], params[key] || '', v => update({ [key]: v })))
          body.append(label)
        }
      }
      if (can('routes') && !invalid) body.append(button(text('另存为旅游路线', 'Save as route'), 'save-route', () => {
        const filter = { ...route?.values.filter }
        for (const key of routeKeys) if (params[key] && !(key === 'day' && params[key] === 'all')) {
          if (filter[key] && filter[key] !== params[key]) throw new Error(text('请先移除冲突的筛选条件', 'Remove conflicting filters first'))
          filter[key] = params[key]
        }
        editRoute(body, null, filter, async id => { await aiws.params.reset(); await update({ route: id }, true) })
        resize()
      }))
      body.append(button(text('清除筛选', 'Clear filters'), 'clear', () => update(outline
        ? Object.fromEntries(filters.map(([id]) => [id, ''])) : null, true)))
      if (phone) body.append(nowButton)
      if (phone && reading) body.append(people)
    }
    if (compact && panel === 'members') body.append(filter)
    if (panel === 'members') memberList(body, members, async row => {
      await update({ day: days.key(row.values.date), member: '', group: '', route: '', tag: '', kind: '', activity: '' }, true)
      await aiws.emit('table', { record: row.record_id })
    })
    if (panel === 'now') {
      const now = status(rows, groups, number, base, zone, Date.now())
      body.append(node('b', now.today == null ? text('出发日未定。', 'Departure date is undecided.') : label(now.today) + ' · ' + zone))
      const explicit = scopedCurrent(currentRows, team.groups, context.did)
      const describe = ({ row, n, scope }) => {
        const v = row.values
        const place = places.find(p => p.record_id === ref(v.origin || (v.kind !== 'transport' && v.place), 'places'))?.values
        const when = v.time || (zh ? period[v.period] : v.period)
        const b = button([scope, when, v.title].filter(Boolean).join(' · '), 'go-' + row.record_id, async () => {
          await update({ day: n == null ? 'all' : 'D' + n, member: '', group: '', route: '', tag: '', kind: '', activity: '' }, true)
          await aiws.emit(place?.lat != null && place.lon != null ? 'map' : 'table', { record: row.record_id })
        })
        if (place?.title || v.location_text) b.append(node('small', place?.title || v.location_text))
        body.append(b)
      }
      if (explicit.length) {
        const enabled = chosenRows(rows, groups)
        for (const pointer of explicit) {
          const v = pointer.values
          const scope = v.scope_type === 'group' ? groupLabel(team.groups, v.scope_id) : ''
          const row = enabled.find(r => r.record_id === ref(v.item, 'stops'))
          if (row) describe({ row, scope, n: number(row.values.date) })
          else body.append(node('p', scope + text(' 当前活动已失效，请重新设置。', ' Current activity unavailable. Select another.')))
        }
      } else {
        body.append(node('b', text('按计划推测', 'Based on schedule')))
      }
      const empty = !explicit.length && !now.current.length && !now.next.length && !now.vague.length
      if (empty && now.today != null) body.append(node('div', now.today < 0 ? text('旅行还未开始。', 'The trip has not started.') :
        now.today > end ? text('已过计划的最后一天。', 'The last planned day has passed.') : text('今天暂无后续安排。', 'Nothing else scheduled today.')))
      if (!explicit.length) now.current.forEach(describe)
      if (now.next.length) body.append(node('b', text('下一项', 'Next stop')))
      now.next.forEach(describe)
      if (empty && now.recent) { body.append(node('b', text('最近一项', 'Most recent'))); describe(now.recent) }
      if (!explicit.length && now.vague.length) body.append(node('b', text('未定具体时间', 'Time not specified')))
      if (!explicit.length) now.vague.forEach(describe)
      if (empty && now.nearest != null) body.append(button(label(now.nearest), 'nearest', () => select('D' + now.nearest)))
    }
    if (selected != null && selected >= 0 && (!phone || panel)) {
      const open = button(text('打开 Day ', 'Open Day ') + selected, 'open', () => openDay(selected))
      if (phone) body.append(open)
      else controls.append(open)
    }
    app.className = (reading ? 'reading' : '') + (phone ? ' phone' : '')
    const scroll = keepScroll && app.querySelector('section')?.scrollTop
    app.replaceChildren(controls, ...(panel ? [body] : []))
    if (notices.length && (!compact || toMap || panel)) {
      const banner = node('div', '', 'notices')
      banner.className = 'notice'
      const item = notices[noticeIndex % notices.length]
      banner.append(button(item.values.title, 'notice', () => aiws.openNote(item.values.note.entity_id)))
      if (notices.length > 1) banner.append(
        button(paused ? text('继续', 'Resume') : text('暂停', 'Pause'), 'pause', () => { paused = !paused; render() }),
        button(text('下一条', 'Next'), 'next-notice', () => { noticeIndex++; render() }))
      app.append(banner)
    }
    if (scroll) body.scrollTop = scroll
    resize()
  }
  setInterval(() => { if (panel === 'now' && !document.hidden) render() }, 60000)
  setInterval(() => {
    if ((!compact || toMap) && !panel && !paused && data?.notices.length > 1 && !document.hidden) { noticeIndex++; render() }
  }, 6000)
  aiws.params.watch(refresh)
  if (outline || details) aiws.watch('photos', () => {
    album = undefined
    if (data) placePhotos(data)
  })
  for (const name of ['stops', 'trip', 'places', 'choices', 'routes', 'current', 'notices', 'roster', '$notes']) aiws.watch(name, reload)
  addEventListener('keydown', event => { if (event.key === 'Escape') { panel = ''; render() } })
  new ResizeObserver(resize).observe(app)
  aiws.ready()
  reload()
})()
