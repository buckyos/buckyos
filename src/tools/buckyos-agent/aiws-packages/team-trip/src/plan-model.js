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

function planPlacePhotos(rows, members) {
  const byItem = new Map()
  for (const { record_id: id, values: v } of rows) {
    const start = localId(v.origin || (v.kind !== 'transport' && v.place), 'places')
    const end = localId(v.destination, 'places')
    if (!start || (v.destination || v.kind === 'transport') && start !== end) continue
    byItem.set(id, start)
  }
  const photos = new Map()
  const scores = new Map()
  for (const [name, file] of Object.entries(members)) {
    if (file.kind !== 'file') continue
    const media = file.media || file.media_type
    if (media ? !/^image(\/|$)/i.test(media) : !/\.(jpe?g|png|webp|gif|heic|heif|avif)$/i.test(name)) continue
    const link = file.link
    const direct = link?.place ? localId(link.place, 'places') : file.place
    const item = link?.item ? localId(link.item, 'stops') : file.item
    if (link?.place && !direct || link?.item && !item) continue
    const place = direct || byItem.get(item)
    if (!place) continue
    const common = /^image\/(jpe?g|png|webp)$/i.test(file.media_type) || /\.(jpe?g|png|webp)$/i.test(name)
    const score = Number(common) * 2 + Number(!!direct)
    if (score <= (scores.get(place) ?? -1)) continue
    photos.set(place, name)
    scores.set(place, score)
  }
  return photos
}

function planPlacesTab(places, chosen, days, colors, photos) {
  const scheduled = new Map()
  const add = (id, day) => {
    if (!id) return
    if (!scheduled.has(id)) scheduled.set(id, new Set())
    scheduled.get(id).add(day)
  }
  const { visits } = mapVisits(chosen, cfg.stop_fields, days.key)
  for (const { source, place, day } of visits) if (source === bindings.places.entity_id) add(place, day)
  const outlined = new Set(scheduled.keys())
  for (const row of chosen) {
    if (!isSubactivity(row)) continue
    const v = row.values
    const day = days.key(v.date)
    add(localId(v.origin || (v.kind !== 'transport' && v.place), 'places'), day)
    add(localId(v.destination, 'places'), day)
  }
  const categories = new Map([
    ['sight', tr('景点', 'Sight')], ['food', tr('餐饮', 'Food')], ['lodging', tr('住宿', 'Lodging')],
    ['transport', tr('交通', 'Transport')], ['shop', tr('购物', 'Shopping')], ['other', tr('其他', 'Other')],
    ['none', tr('未分类', 'Uncategorized')],
  ])
  const kinds = new Set(), dates = new Set()
  const order = new Map([...days.keys, 'none'].map((day, i) => [day, i]))
  const dayLabel = day => day === 'none' ? tr('日期未定', 'Date TBD') : day
  const clean = s => typeof s === 'string' ? s.replace(/\s+/g, ' ').trim() : ''
  const nodes = places.map(({ record_id: id, values: v }) => {
    const title = clean(v.title) || tr('未命名地点', 'Untitled place')
    const disabled = !Number.isFinite(v.lat) || Math.abs(v.lat) > 90 || !Number.isFinite(v.lon) || Math.abs(v.lon) > 180
    const kind = clean(v.category) || 'none'
    if (!categories.has(kind)) categories.set(kind, kind)
    kinds.add(kind)
    const planned = outlined.has(id)
    const status = planned ? '' : scheduled.has(id) ? tr('子活动', 'Subactivity') :
      v.candidate ? tr('候选', 'Candidate') : tr('未列入行程', 'Not in itinerary')
    const tags = [planned ? 'status-planned' : 'status-unplanned', 'category-' + kind]
    const marks = [...(scheduled.get(id) || [])].sort((a, b) => order.get(a) - order.get(b)).map(day => {
      dates.add(day)
      tags.push('day-' + day)
      return { label: dayLabel(day), color: colors[day] }
    })
    const area = v.area || v.region || v.ext?.area || v.ext?.region || v.ext?.locality
    const meta = [disabled && tr('暂无坐标', 'No coordinates'), status, categories.get(kind), area].map(clean)
    const lines = [...new Set(meta)].filter(s => s && s !== title).join(' · ')
    const detail = [v.address, v.note, v.ext?.intro, v.ext?.tips, v.tags].flatMap(strings).map(clean).find(s => s && s !== title && !meta.includes(s))
    const member = !v.cover && photos?.get(id)
    const image = member ? { binding: 'photos', member } : { binding: 'places', record: id, field: 'cover' }
    return { id: 'place-' + id, title, lines: [lines, detail].filter(Boolean), tags, marks, disabled, image }
  })
  const filters = [
    { title: tr('全部', 'All'), options: [
      { id: 'status-planned', title: tr('大纲内', 'In outline') },
      { id: 'status-unplanned', title: tr('大纲外', 'Other') },
    ] },
    { title: tr('全部分类', 'All categories'), options: [...categories].filter(([id]) => kinds.has(id)).map(([id, title]) => ({ id: 'category-' + id, title })) },
    { title: tr('全部日期', 'All dates'), options: [...order.keys()].filter(day => dates.has(day)).map(day => {
      const date = days.date(days.number(day))
      return { id: 'day-' + day, title: date ? day + ' · ' + planStamp.format(date) : dayLabel(day) }
    }) },
  ]
  return { id: 'places', title: tr('地点列表', 'Places'), empty: tr('暂无地点', 'No places yet'), filters, nodes }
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
