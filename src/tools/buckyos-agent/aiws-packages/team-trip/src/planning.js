const tr = (cn, en) => /^zh/i.test(aiws.locale) ? cn : en
const states = () => [['preparing', tr('筹备中', 'Preparing')], ['ready', tr('筹备完成', 'Ready')], ['travel', tr('在路上', 'Travelling')], ['ended', tr('结束', 'Finished')]]
const allTitle = () => tr('全部行程', 'Whole trip')
const entire = v => v.audience === 'all' || !v.audience && !v.group_ids?.length && !v.members?.length
const idsOf = v => [...new Set(strings(v))]
function identityMap(roster) {
  const pairs = new Map()
  for (const { values: { user_id, did } } of roster) {
    if (!user_id || user_id.startsWith('did:') || !did?.startsWith('did:')) continue
    for (const [a, b] of [[user_id, did], [did, user_id]]) {
      if (!pairs.has(a)) pairs.set(a, new Set())
      pairs.get(a).add(b)
    }
  }
  const aliases = new Map()
  for (const [a, ids] of pairs) for (const b of ids) if (ids.size === 1 && pairs.get(b)?.size === 1) aliases.set(a, b)
  return aliases
}
function matchMember(v, who, groups, aliases) {
  if (entire(v)) return true
  if (v.audience !== 'members') return false
  const me = who === context.did || who === context.principal
  const ids = me ? [context.did, context.principal] : [who, aliases?.get(who)]
  return ids.some(id => id && (strings(v.members).includes(id) || groups.some(g => strings(v.group_ids).includes(g.group_id) &&
    (g.members?.includes(id) || g.member && me))))
}
const optionsOf = (fields, key) => fields.find(f => f.field_id === key)?.options ?? []
const groupLabel = (groups, id) => groups.find(g => g.group_id === id)?.title || id + tr('（待核对）', ' (verify)')
const routeKeys = ['group', 'member', 'day', 'kind', 'activity', 'tag', 'legacy_route']
const routeIssue = (query, groups, fields, places) => {
  if (!query || typeof query !== 'object' || Array.isArray(query) || Object.entries(query).some(([key, v]) =>
    !routeKeys.includes(key) || typeof v !== 'string' || !v)) return true
  const known = (key, id) => !id || optionsOf(fields, key).some(o => o.option_id === id)
  return !!(query.group && !groups.some(g => g.group_id === query.group) || !known('group_ids', query.group) ||
    !known('kind', query.kind) || !known('activity_tags', query.activity) ||
    query.tag && !places.some(p => placeTags(p.values.tags).includes(query.tag)) ||
    query.day && !/^(none|D-?\d+|\d{4}-\d\d-\d\d)$/.test(query.day))
}
const placeTags = value => Array.isArray(value) ? strings(value) : strings(value).flatMap(s => s.split(/[\s,;，、]+/)).filter(Boolean)
const localId = (value, table) => recordAt(value, bindings[table]?.entity_id)
const localRef = (table, id) => ({ ...source(table), version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: id } })
function chosenRows(rows, alternatives, table = 'stops', groups = 'choices') {
  const selected = new Map(alternatives.map(r => [r.record_id, localId(r.values.selected, table)]))
  const seen = new Set()
  return rows.filter(r => {
    if (seen.has(r.record_id) || r.tree?.context || r.values.choice && selected.get(localId(r.values.choice, groups)) !== r.record_id) return false
    seen.add(r.record_id)
    return true
  })
}
function scopedCurrent(rows, groups, did) {
  const present = rows.filter(r => r.values.item)
  const mine = did ? present.filter(r => r.values.scope_type === 'member' && r.values.scope_id === did) : []
  if (mine.length) return mine
  const team = present.filter(r => r.values.scope_type === 'group' && groups.some(g => g.member && g.group_id === r.values.scope_id))
  return team.length ? team : present.filter(r => r.values.scope_type === 'all' && r.values.scope_id === 'all')
}
function endpoint(v, end, places) {
  const route = v.kind === 'transport'
  const start = v.origin || (!route && v.place)
  const id = localId(end ? v.destination || (!route && start) : start, 'places')
  const place = places.get(id)
  const exit = end !== route
  const point = exit && place?.end_lat != null && place.end_lon != null ? [place.end_lat, place.end_lon] : [place?.lat, place?.lon]
  return { id, place, point: point.every(Number.isFinite) ? point : null }
}
function plannedTime(v, base, zone) {
  if (!/^([01]\d|2[0-3]):[0-5]\d$/.test(v.time)) return null
  const date = resolveRelDate(v.date, { base: { date: base } })
  if (!date) return null
  const wall = Date.parse(date + 'T' + v.time + ':00Z')
  let guess = wall
  try {
    const local = new Intl.DateTimeFormat('en-CA', { timeZone: v.start_tz || zone, year: 'numeric', month: '2-digit', day: '2-digit',
      hour: '2-digit', minute: '2-digit', hourCycle: 'h23' })
    for (let i = 0; i < 4; i++) {
      const p = Object.fromEntries(local.formatToParts(guess).map(x => [x.type, +x.value]))
      const delta = wall - Date.UTC(p.year, p.month - 1, p.day, p.hour, p.minute)
      if (delta === 0) return guess / 60000
      guess += delta
    }
  } catch {}
  return null
}
function checkPlan(rows, alternatives, locations, groups, summary, query = {}, roster = [], table = 'stops', choiceTable = 'choices') {
  const aliases = identityMap(roster)
  const places = new Map(locations.map(p => [p.record_id, p.values]))
  const days = new Map()
  for (const r of chosenRows(rows, alternatives, table, choiceTable)) {
    const v = r.values
    const day = resolveRelDate(v.date, { base: { date: summary.start_date } }) || v.date
    if (!day || query.day && day !== (resolveRelDate(query.day, { base: { date: summary.start_date } }) || query.day)) continue
    if (query.legacy_route && v.route !== query.legacy_route) continue
    if (!days.has(day)) days.set(day, [])
    days.get(day).push(r)
  }
  const results = []
  const visited = new Set()
  for (const [day, list] of days) {
    const branches = new Map()
    for (const row of list) {
      const v = row.values
      if (v.audience !== 'members') continue
      for (const id of strings(v.group_ids)) branches.set('group:' + id, { group: id })
      for (const id of strings(v.members)) branches.set('member:' + id, { member: id })
    }
    if (query.group || query.member) {
      branches.clear()
      branches.set('selected', { group: query.group, member: query.member })
    } else if (!branches.size) branches.set('all', {})
    for (const scope of branches.values()) {
      const seq = list.filter(({ values: v }) => entire(v) || v.audience === 'members' &&
        (!scope.group || strings(v.group_ids).includes(scope.group)) && (!scope.member || matchMember(v, scope.member, groups, aliases)))
      const relativeClock = !summary.start_date && /^D-?\d+$/.test(day) &&
        new Set(seq.filter(r => r.values.time).map(r => r.values.start_tz || summary.timezone)).size < 2
      let previous, booked, available, unknown
      for (const [index, row] of seq.entries()) {
        const v = row.values
        const start = endpoint(v, false, places), end = endpoint(v, true, places)
        const warn = (kind, label, related) => {
          const key = [kind, row.record_id, related?.record_id, scope.group, scope.member].join('/')
          if (visited.has(key)) return
          visited.add(key)
          results.push({ key, kind, label, day, row, related, scope })
        }
        if (!index && (v.kind !== 'wake' || start.place?.category !== 'lodging')) warn('wake', tr('建议在驻地补起床', 'Consider starting at your lodging'))
        if (index === seq.length - 1 && (v.kind !== 'sleep' || end.place?.category !== 'lodging')) warn('sleep', tr('建议在驻地补睡觉', 'Consider ending at your lodging'))
        if (!start.place || !end.place) warn('place', tr('待补地点', 'Missing place'))
        else if (!start.point || !end.point) warn('point', tr('待定位', 'Missing coordinates'))
        else if (v.kind === 'transport' && ['walking', '步行'].includes(v.method)) {
          const path = v.path?.points ?? v.path ?? []
          const input = Array.isArray(path) && JSON.stringify([row.record_id, 'walking', source('places').entity_id, start.id,
            source('places').entity_id, end.id, [start.point, ...path.map(p => [p?.lat, p?.lon]), end.point]])
          if (!input || v.walk?.input !== input || !Number.isFinite(v.walk?.metres) || !Number.isFinite(v.walk?.seconds)) warn('walk', tr('待算路', 'Walking route needed'))
        }
        if (previous) {
          const from = endpoint(previous.values, true, places)
          const different = from.id && start.id && (from.id !== start.id ||
            from.point && start.point && from.point.some((x, i) => x !== start.point[i]))
          if (different) {
            if ([v, previous.values].some(x => x.kind === 'transport')) warn('ends', tr('核对路线起终点', 'Check route endpoints'), previous)
            else warn('gap', tr('补一段路线', 'Insert transfer'), previous)
          }
        }
        if (v.time) {
          const instant = relativeClock && /^([01]\d|2[0-3]):[0-5]\d$/.test(v.time)
            ? Number(v.time.slice(0, 2)) * 60 + Number(v.time.slice(3)) : plannedTime(v, summary.start_date, summary.timezone)
          if (instant == null) warn('time', tr('预约时间信息不足', 'Incomplete appointment time'))
          else {
            if (booked && instant < available) warn('conflict', tr('预约冲突，差 ', 'Overlap by ') + (available - instant) + ' min', booked)
            else if (booked && unknown) warn('duration', tr('时长信息不足', 'Duration unknown'), booked)
            if (!booked || instant >= available) {
              booked = row
              available = instant
              unknown = false
            }
          }
        }
        if (booked) {
          if (Number.isFinite(v.duration_min) && v.duration_min >= 0) available += v.duration_min
          else unknown = true
        }
        previous = row
      }
    }
  }
  return results
}
