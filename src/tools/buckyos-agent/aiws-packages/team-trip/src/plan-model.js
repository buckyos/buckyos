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
  return { keys, end, key, date, number, base, style: summary.style }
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
const dayTitle = theme => typeof theme?.title === 'string' ? theme.title.trim() : ''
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
  const automatic = arrival ? tr('飞往', 'Flight to ') + arrival.replace(/\s[A-Z]{3}$/, '') :
    theme === 'night' ? tr('分组出游', 'Group outings') : highlight?.values.title || tr('当天没有安排', 'No activities')
  const title = key === 'all' ? model.route?.title || allTitle() : key === 'none' ? label :
    dayTitle(summary.style?.days?.[key]) || automatic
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
    const chosen = days.style?.days?.[key]?.color
    colors[key] = /^#[0-9a-f]{6}$/i.test(chosen) ? chosen : palette[(n % palette.length + palette.length) % palette.length]
  }
  return { all, visible, visits, numbers, colors }
}

function planPlacePhotos(rows, members, album) {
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
    const item = link?.item ? localId(link.item, 'stops') : file.item
    const direct = link?.place ? localId(link.place, 'places') : item ? undefined : file.place
    if (link?.place && !direct || link?.item && !item) continue
    const place = direct || byItem.get(item)
    if (!place) continue
    if (album) {
      if (!album.has(place)) album.set(place, [])
      album.get(place).push(name)
    }
    const common = /^image\/(jpe?g|png|webp)$/i.test(file.media_type) || /\.(jpe?g|png|webp)$/i.test(name)
    const score = Number(common) * 2 + Number(!!direct)
    if (score <= (scores.get(place) ?? -1)) continue
    photos.set(place, name)
    scores.set(place, score)
  }
  return photos
}

function planPlaceDetail(request, model, projection, { groups, writable, mine, album }) {
  const id = localId(request.place, 'places')
  const place = model.places.get(id)
  if (!id || !place) return {}
  const { days } = model
  const { colors, visits, visible, numbers } = projection
  const allowed = new Set(request.records.map(ref => localId(ref, 'stops')))
  const routes = new Set(request.routes.map(ref => localId(ref, 'stops')))
  const byId = new Map(visible.map(r => [r.record_id, r.values]))
  const included = key => allowed.has(key) && byId.has(key)
  const here = visits.filter(v => v.source === request.place.entity_id && v.place === id && v.records.some(included))
  const requested = localId(request.focus, 'stops')
  const focus = included(requested) ? requested : undefined
  const selected = here.find(v => v.number === request.number && (!focus || v.records.includes(focus))) ||
    here.find(v => v.records.includes(focus)) || here[0]
  let ext = place.ext
  if (typeof ext === 'string') {
    try { ext = JSON.parse(ext) } catch { ext = null }
  }
  const name = strings([place.local_name, ext?.local_name]).map(s => s.trim()).find(s => s && s !== place.title)
  const stamp = new Intl.DateTimeFormat(aiws.locale, { month: 'short', day: 'numeric', timeZone: 'UTC' })
  const dayLabel = key => {
    const date = days.date(days.number(key))
    return key === 'none' ? tr('日期未定', 'Date TBD') : key + (date ? ' · ' + stamp.format(date) : '')
  }
  const titleLines = [name, [...new Set(here.map(v => dayLabel(v.day)))].join(' / ')].filter(Boolean)
  const detail = { titleLines, photos: album?.get(id) || [], onMore: true }
  if (context.did) detail.cornerImage = { stamp: true, angle: -12 }
  if (!selected) return detail
  detail.badge = { text: String(selected.dayNumber), color: colors[selected.day] }
  const rows = []
  const targets = new Map()
  const canSet = writable && request.canCommit !== false
  const periods = { morning: tr('上午', 'AM'), noon: tr('中午', 'Noon'), afternoon: tr('下午', 'PM'), evening: tr('傍晚', 'Eve'), night: tr('夜间', 'Night') }
  const method = { walking: tr('步行', 'Walk'), driving: tr('驾车', 'Drive'), transit: tr('公交', 'Transit'), bicycling: tr('骑行', 'Cycle') }
  for (const visit of here) {
    const station = dayLabel(visit.day) + ' · ' + tr('第 ' + visit.dayNumber + ' 站', 'Stop ' + visit.dayNumber)
    rows.push({ title: station })
    const records = visit.records.filter(included)
    const activeKey = records.includes(focus) ? focus : records.includes(visit.record) ? visit.record : records[0]
    for (const key of records) {
      const v = byId.get(key)
      const transfer = v.kind === 'transport'
      const destination = localId(v.destination, 'places')
      const arrival = transfer && destination === id
      if (transfer && v.destination && !arrival && records.length > 1) continue
      const from = model.places.get(localId(v.origin, 'places'))?.title
      const to = model.places.get(destination)?.title
      const title = v.title || (transfer ? method[v.method] || v.method || tr('交通', 'Transfer') : place.title || tr('活动', 'Activity'))
      const subtitle = transfer ? [from, to].filter(Boolean).join(' → ') : v.note
      const time = v.time || periods[v.period]
      const record = localRef('stops', key)
      const active = selected === visit && activeKey === key
      if (arrival && ['walking', '步行'].includes(v.method)) {
        const origin = visits[numbers.get(key)[0] - 1]
        const previous = origin?.day === visit.day && origin.records.at(-1) === key && byId.get(origin.records.at(-2))
        if (previous?.kind === 'transport' && localId(previous.destination, 'places') === origin.place && from) {
          rows.push({ title: previous.title || previous.method || tr('交通', 'Transfer'), subtitle: from, time: previous.time || periods[previous.period] })
        }
      }
      rows.push({ title, subtitle, time, record, active, ...(arrival && routes.has(key) ? { route: record } : {}) })
      if (!canSet || transfer && v.destination && !arrival || !matchMember(v, context.did, groups)) continue
      const label = here.length > 1 ? [station, time, title].filter(Boolean).join(' · ') : title
      targets.set(key, { label, record })
    }
  }
  detail.tabs = [{ id: 'itinerary', title: tr('行程', 'Itinerary'), rows }]
  if (targets.size) {
    const priority = new Set(selected.records)
    const ordered = [...targets].sort(([a], [b]) => Number(priority.has(b)) - Number(priority.has(a))).map(([, item]) => item)
    detail.actions = [{ id: 'set', icon: 'flag', order: -20, label: tr('设为我的当前活动', 'Set as my current activity'), targets: ordered }]
    if (mine?.values.item) detail.actions.push({ id: 'clear', icon: 'flag-off', order: -10, label: tr('清除我的当前活动', 'Clear my current activity') })
  }
  return detail
}

function planPlacesTab(places, chosen, days, { all, visits, colors }, photos) {
  const scheduled = new Map()
  const add = (id, day, number) => {
    if (!id) return
    if (!scheduled.has(id)) scheduled.set(id, new Map())
    const byDay = scheduled.get(id)
    if (!byDay.has(day)) byDay.set(day, [])
    if (number) byDay.get(day).push(number)
  }
  if (all.length !== chosen.length) {
    for (const { source, place, day } of mapVisits(chosen, cfg.stop_fields, days.key).visits) {
      if (source === bindings.places.entity_id) add(place, day)
    }
  }
  for (const { source, place, day, dayNumber } of visits) if (source === bindings.places.entity_id) add(place, day, dayNumber)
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
  const kinds = new Set(), dates = new Set(), tagNames = new Set()
  const candidate = tr('候选', 'Candidate')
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
    const badges = [{ label: categories.get(kind), icon: kind }]
    if (!planned) badges.push(scheduled.has(id) ? { label: tr('子活动', 'Subactivity'), icon: 'branch' } :
      { label: candidate, icon: 'bookmark' })
    const tags = [planned ? 'status-planned' : 'status-unplanned', 'category-' + kind]
    const rawTags = typeof v.tags === 'string' ? v.tags.replaceAll('；', ';') : v.tags
    const names = idsOf(placeTags(rawTags).map(tag => tag.trim().replace(/^#/, '')))
    for (const name of names) {
      tagNames.add(name)
      tags.push('tag-' + name)
    }
    const marks = [...(scheduled.get(id) || [])].sort(([a], [b]) => order.get(a) - order.get(b)).flatMap(([day, numbers]) => {
      dates.add(day)
      tags.push('day-' + day)
      const label = dayLabel(day), color = colors[day]
      return numbers.length ? numbers.map(n => ({ label: label + '-' + n, color })) : [{ label, color }]
    })
    const area = v.area || v.region || v.ext?.area || v.ext?.region || v.ext?.locality
    const meta = [disabled && tr('暂无坐标', 'No coordinates'), area].map(clean)
    const lines = [...new Set(meta)].filter(s => s && s !== title).join(' · ')
    const detail = [v.address, v.note, v.ext?.intro, v.ext?.tips].flatMap(strings).map(clean).find(s => s && s !== title && !meta.includes(s))
    const subtitle = /^https?:\/\//i.test(v.url) && URL.canParse(v.url) ? new URL(v.url).hostname : ''
    const labels = names.map(name => '#' + name)
    const member = !v.cover && photos?.get(id)
    const image = member ? { binding: 'photos', member } : { binding: 'places', record: id, field: 'cover' }
    return { id: 'place-' + id, title, layout: 'media', lines: [lines, detail].filter(Boolean), subtitle, labels, tags, marks, badges, disabled, image }
  })
  const filters = [
    { title: tr('全部', 'All'), options: [
      { id: 'status-planned', title: tr('行程中', 'In itinerary') },
      { id: 'status-unplanned', title: candidate },
    ] },
    { title: tr('全部分类', 'All categories'), options: [
      ...[...categories].filter(([id]) => kinds.has(id)).map(([id, title]) => ({ id: 'category-' + id, title })),
      ...[...tagNames].map(name => ({ id: 'tag-' + name, title: '#' + name })),
    ] },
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
