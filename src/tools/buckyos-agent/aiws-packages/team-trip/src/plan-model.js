function planDays(rows, summary, baseDate, selection) {
  const ms = 86400000
  const base = Date.parse((baseDate || summary.start_date || '') + 'T00:00:00Z')
  const number = value => {
    const n = /^D-?\d+$/.test(value) ? +value.slice(1) : (Date.parse(value + 'T00:00:00Z') - base) / ms
    return Number.isSafeInteger(n) ? n : null
  }
  const date = n => {
    const d = new Date(base + n * ms)
    return n != null && Number.isFinite(+d) ? d : null
  }
  const key = value => {
    const n = number(value)
    return n == null ? value || 'none' : 'D' + n
  }
  const end = Math.min(999, rows.reduce((n, r) => Math.max(n, number(r.values.date) ?? 0),
    Math.max(number(summary.end_date) ?? 0, number(selection) ?? 0, /^\d+$/.test(summary.days) ? +summary.days - 1 : 0)))
  const days = new Set(Array.from({ length: end + 1 }, (_, i) => 'D' + i))
  for (const r of rows) if (r.values.date) days.add(key(r.values.date))
  const keys = [...days].sort((a, b) => (number(a) ?? Infinity) - (number(b) ?? Infinity) || a.localeCompare(b))
  return { keys, end, key, date, number, base }
}

function planSelection(rows, params, routes, groups, fields, places, roster, days) {
  const route = routes.find(row => row.record_id === params.route)?.values
  const filters = [params, ...(params.route ? [route?.filter] : [])]
  if (filters.some(query => !query || query !== params && routeIssue(query, groups, fields, places) ||
    ['kind', 'activity', 'group'].some((k, i) => query[k] && !optionsOf(fields, ['kind', 'activity_tags', 'group_ids'][i]).some(o => o.option_id === query[k])) ||
    query.group && !groups.some(g => g.group_id === query.group))) return []
  const aliases = identityMap(roster)
  const locations = new Map(places.map(p => [p.record_id, placeTags(p.values.tags)]))
  return rows.filter(({ values: v }) => filters.every(q =>
    (!q.day || q.day === 'all' || days.key(v.date) === days.key(q.day)) &&
    (!q.kind || v.kind === q.kind) && (!q.activity || v.activity_tags?.includes(q.activity)) &&
    (!q.tag || locations.get(localId(v.effective_place, 'places'))?.includes(q.tag)) &&
    (!q.legacy_route || v.route === q.legacy_route) &&
    (!q.group || v.audience === 'all' || v.audience === 'members' && v.group_ids?.includes(q.group)) &&
    (!q.member || matchMember(v, q.member, groups, aliases))))
}

const planStamp = new Intl.DateTimeFormat(aiws.locale, { month: 'numeric', day: 'numeric', timeZone: 'UTC' })
const planWeekday = new Intl.DateTimeFormat(aiws.locale, { weekday: 'short', timeZone: 'UTC' })
function planDayInfo(model, key) {
  const { days, byDay, summary } = model
  const items = byDay.get(key) || []
  const date = days.date(days.number(key)) || (/^\d{4}-\d\d-\d\d$/.test(key) && Number.isFinite(Date.parse(key)) && new Date(key))
  const label = key === 'all' ? allTitle() : key === 'none' ? tr('未安排', 'Unscheduled') : key
  const highlight = items.find(({ values: v }) => ['visit', 'meeting'].includes(v.kind)) || items[0]
  const flight = items.find(r => r.values.kind === 'transport' && /^(flight|air|plane|飞机|航班)$/i.test(r.values.method))
  const arrival = model.places.get(localId(flight?.values.destination, 'places'))?.title
  const theme = flight ? 'air' :
    new Set(items.flatMap(r => strings(r.values.group_ids))).size > 1 ? 'night' :
    items.some(r => r.values.kind === 'meal' || r.values.place_category === 'shop') ? 'town' : 'sun'
  const title = key === 'all' ? model.route?.title || allTitle() : key === 'none' ? label :
    arrival ? tr('飞往', 'Flight to ') + arrival.replace(/\s[A-Z]{3}$/, '') :
    theme === 'night' ? tr('分组出游', 'Group outings') : highlight?.values.title || tr('当天没有安排', 'No activities')
  const when = date ? planStamp.format(date) + ' ' + planWeekday.format(date) : label
  return { when, badge: date ? planStamp.format(date) : label, title, theme, caption: [date && key.startsWith('D') ? key : '', summary.destination].filter(Boolean).join(' · ') }
}

function planProjection(rows, params, routes, groups, fields, locations, roster, days) {
  const all = planSelection(rows, { ...params, day: 'all' }, routes, groups, fields, locations, roster, days)
  const day = days.key(params.day || 'all')
  const visible = day === 'all' ? all : all.filter(row => days.key(row.values.date) === day)
  const { visits, numbers } = mapVisits(all, cfg.stop_fields, days.key)
  const palette = ['#149d89', '#eb8a39', '#4f80dc', '#bc5682', '#8758cb', '#2680a0', '#ab7824']
  const colors = { none: '#697783' }
  for (const key of days.keys) {
    const n = days.number(key) ?? Math.floor(Date.parse(key) / 86400000)
    colors[key] = palette[(n % palette.length + palette.length) % palette.length]
  }
  return { all, visible, visits, numbers, colors }
}

function planPlacesTab(places, chosen, days) {
  const scheduled = new Map()
  const children = new Set()
  const { visits } = mapVisits(chosen, cfg.stop_fields, days.key)
  for (const { source, place, day } of visits) {
    if (source !== bindings.places.entity_id) continue
    if (!scheduled.has(place)) scheduled.set(place, new Set())
    const date = days.date(days.number(day))
    scheduled.get(place).add(date ? planStamp.format(date) : day === 'none' ? tr('日期未定', 'Date TBD') : day)
  }
  for (const row of chosen) {
    if (!isSubactivity(row)) continue
    const v = row.values
    for (const ref of [v.origin || (v.kind !== 'transport' && v.place), v.destination]) {
      const id = localId(ref, 'places')
      if (id) children.add(id)
    }
  }
  const categories = new Map([
    ['sight', tr('景点', 'Sight')], ['food', tr('餐饮', 'Food')], ['lodging', tr('住宿', 'Lodging')],
    ['transport', tr('交通', 'Transport')], ['shop', tr('购物', 'Shopping')], ['other', tr('其他', 'Other')],
  ])
  const clean = s => typeof s === 'string' ? s.replace(/\s+/g, ' ').trim() : ''
  const nodes = places.map(({ record_id: id, values: v }) => {
    const title = clean(v.title) || tr('未命名地点', 'Untitled place')
    const status = scheduled.has(id) ? [...scheduled.get(id)].join(' · ') :
      children.has(id) ? tr('子活动', 'Subactivity') : v.candidate ? tr('候选', 'Candidate') : tr('未列入行程', 'Not in itinerary')
    const seen = new Set([title])
    const unique = value => {
      const s = clean(value)
      if (!s || seen.has(s)) return ''
      seen.add(s)
      return s
    }
    const area = v.area || v.region || v.ext?.area || v.ext?.region || v.ext?.locality
    const meta = [categories.get(v.category) || v.category, area, status].map(unique).filter(Boolean).join(' · ')
    const address = unique(v.address)
    const notes = [v.note, v.ext?.intro, v.ext?.tips].flatMap(strings).flatMap(s => s.split('\n')).map(unique)
    const tags = placeTags(v.tags).map(unique).filter(Boolean).join(' · ')
    const point = Number.isFinite(v.lat) && Number.isFinite(v.lon) ? v.lat.toFixed(5) + ', ' + v.lon.toFixed(5) : ''
    return { id: 'place-' + id, title, lines: [meta, address, ...notes, tags, point].filter(Boolean).slice(0, 3) }
  })
  return { id: 'places', title: tr('地点列表', 'Places'), empty: tr('暂无地点', 'No places yet'), nodes }
}

function planMembers(roster, pointers, groups, rows) {
  const activities = new Map(rows.map(r => [r.record_id, r]))
  const members = new Map()
  const people = new Map()
  const add = (did, user, title) => {
    const me = did ? did === context.did : !!user && user === context.principal
    if (me) did = context.did
    const id = did || user || title
    if (!id || members.has(id)) return
    const name = title || (me ? tr('我', 'Me') : did || user)
    const member = { name, me, stops: [] }
    members.set(id, member)
    const myGroups = groups.map(g => ({ ...g, member: me ? g.member : g.members?.some(m => m === user || m === did) }))
    const ids = new Set(scopedCurrent(pointers, myGroups, did).map(r => localId(r.values.item, 'stops')))
    for (const stop of ids) {
      const row = activities.get(stop)
      if (!row) continue
      member.stops.push(row)
      if (!people.has(stop)) people.set(stop, [])
      people.get(stop).push(member)
    }
  }
  for (const { values: v } of roster) add(v.did, v.user_id, v.title)
  if (context.did) add(context.did, context.principal)
  for (const { values: v } of pointers) if (v.scope_type === 'member' && v.item) add(v.scope_id)
  return { people, members: [...members.values()].sort((a, b) => Number(b.me) - Number(a.me)) }
}

function memberFace(member) {
  const initial = Array.from(member.name.trim())[0] || '?'
  const face = el('span', initial)
  face.setAttribute('aria-hidden', 'true')
  face.className = 'member-face'
  face.style.setProperty('--hue', initial.codePointAt(0) * 137 % 360)
  return face
}

function memberList(parent, members, go) {
  if (!members.length) parent.append(el('p', tr('暂无同行者', 'No travellers yet')))
  for (const member of members) {
    const name = member.name + (member.me ? tr('（我）', ' (me)') : '')
    for (const row of member.stops.length ? member.stops : [null]) {
      const line = button('', () => go(row), null, !row)
      line.className = 'member-stop'
      line.append(memberFace(member), el('b', name), el('span', row
        ? [row.values.date, row.values.title].filter(Boolean).join(' · ') : tr('未设置当前活动', 'No current activity')))
      if (row) line.append(planIcon('ChevronRight'))
      parent.append(line)
    }
  }
}
