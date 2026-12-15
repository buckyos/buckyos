const labels = {
  "en": {
    "conflict": "Check the latest values and retry. Your draft is preserved.",
    "missing": "Missing",
    "pending": "Pending",
    "review": "Review",
    "cancelled": "Cancelled",
    "partial": "Partial",
    "booked": "Booked",
    "reviewTitle": "Booking review",
    "privacy": "Keep identity documents, tickets and confirmation codes private.",
    "markBooking": "Mark items that need booking in Plan.",
    "remaining": "Remaining",
    "confirmPlan": "Confirm plan",
    "quote": "Quote",
    "budget": "Budget",
    "paid": "Paid",
    "orders": "Orders",
    "dates": "Check dates",
    "shift": "Shift plans only. Booked services and visits stay unchanged.",
    "affectedOrders": "Order review",
    "deadlines": "Relative deadlines",
    "reviewOrder": "Review order",
    "suggestPrompt": "Read current sources and permissions. Use date and manual tree order, durations, appointment times only, group IDs and DIDs. Keep saved queries separate from transfers with explicit endpoints. Suggest three routes, two lunch alternatives and a meeting point. Await confirmation before writing.",
    "publishPrompt": "Publish a live page per day in the confirmed range. Reuse pages, discussions and photos. Preserve edits, verify IDs and return links and outstanding items.",
    "assignmentPrompt": "List booking gaps by assignee. Preserve coverage and dates. Suggestions only, no private vouchers.",
    "end": "End",
    "timezone": "Time zone",
    "save": "Save",
    "keepDraft": "Keep draft after review",
    "open": "Create or open",
    "retry": "Retry",
    "selectStop": "Select stop",
    "allStops": "All stops",
    "suggest": "Suggest only",
    "askAgent": "Ask Agent",
    "checkOrders": "Check orders",
    "copyPrompt": "Copy prompt",
    "copyAndOpen": "Copy and open Agent",
    "publishConfirm": "Use Memories as the home page for everyone?",
    "verify": "Check home settings",
    "published": "Home updated",
    "memories": "Memories",
    "resume": "Create or resume memories",
    "chooseCover": "Choose shared cover",
    "makeHome": "Make home",
    "bookings": "Bookings",
    "photos": "Photos",
    "unscheduled": "Unscheduled",
    "createDay": "Create live itinerary",
    "datePending": "Date pending",
    "moved": "Rescheduled",
    "incomplete": "Cannot load the complete album",
    "noPlace": "No place",
    "addHighlights": "Add highlights",
    "reviewPicks": "Reopen to review the latest picks",
    "suggestHighlights": "Suggest highlights",
    "reviewAdditions": "Review additions",
    "confirmAdditions": "Confirm additions",
    "pickHelp": "Visited places are preselected. Add up to five per place by team score, keeping existing picks and order.",
    "adopted": "Plan updated. Review existing bookings.",
    "notAdopted": "Selection was not saved. Review the latest plan.",
    "adopt": "Apply to plan",
    "map": "Map",
    "upload": "Add photo or video",
    "linkStop": "Link a stop (optional)",
    "tag": "Tag",
    "memoryPage": "Trip memories",
    "highlights": "Highlights",
    "passport": "Passport",
    "story": "Our story",
    "updates": "Updates",
    "idConflict": "Canvas ID conflict",
    "unavailable": "Page unavailable"
  },
  "zh": {
    "conflict": "请核对最新值后重试，已保留输入",
    "missing": "未预订",
    "pending": "办理中",
    "review": "待复核",
    "cancelled": "已取消",
    "partial": "部分办理",
    "booked": "已订齐",
    "reviewTitle": "预订核对",
    "privacy": "证件、票据和确认码请私下保管。",
    "markBooking": "在 Plan 勾选需要预订的行程。",
    "remaining": "待办",
    "confirmPlan": "核对当前方案",
    "quote": "报价",
    "budget": "预算",
    "paid": "实付",
    "orders": "查看订单",
    "dates": "请检查起止日期",
    "shift": "仅调整计划，已订服务和实际足迹不变。",
    "affectedOrders": "订单复核",
    "deadlines": "相对期限",
    "reviewOrder": "复核订单",
    "suggestPrompt": "先读取当前工作区和权限，核对行程、地点、团队偏好与候选组。按日期和 sort_key 手排活动，填写预计时长，预约才填时刻。参与范围用工作区组 ID 及个人 DID。路线活动写起终点和移动方式，旅游路线仅保存查询。只生成建议，分三条路线，保留两个午餐备选和全团会合点。未经确认不写入、不改签。",
    "publishPrompt": "请在确认范围内生成日页，按路线展示实时 Plan。复用现有页面、讨论和照片引用，保留手写内容。按 ID 增量写入并回读，返回链接和未完成项。",
    "assignmentPrompt": "按经办人列出订单缺口，保留已办范围和票面日期。仅给建议，不包含私密凭证。",
    "end": "结束",
    "timezone": "参考时区",
    "save": "保存",
    "keepDraft": "对比后沿用输入",
    "open": "创建或打开",
    "retry": "重试",
    "selectStop": "选定行程",
    "allStops": "全部行程",
    "suggest": "只提建议",
    "askAgent": "请 Agent 生成",
    "checkOrders": "查缺口",
    "copyPrompt": "复制提示词",
    "copyAndOpen": "复制并打开 Agent",
    "publishConfirm": "将回忆页设为所有成员的首页？",
    "verify": "请复核首页设置",
    "published": "已设为首页",
    "memories": "旅行回忆",
    "resume": "创建或继续回忆页",
    "chooseCover": "选择共享封面",
    "makeHome": "确认设为首页",
    "bookings": "预订",
    "photos": "照片",
    "unscheduled": "待安排",
    "createDay": "创建实时行程页",
    "datePending": "日期待定",
    "moved": "关联行程已改日",
    "incomplete": "无法读取完整相册",
    "noPlace": "未标地点",
    "addHighlights": "添加精选",
    "reviewPicks": "精选已变化，请重新核对",
    "suggestHighlights": "选片建议",
    "reviewAdditions": "核对新增精选",
    "confirmAdditions": "确认新增",
    "pickHelp": "默认选中有足迹的地点。按团队总分每处补到 5 张，保留原顺序和手选。",
    "adopted": "已采用，请复核原订单。",
    "notAdopted": "选择未保存，请核对最新方案。",
    "adopt": "采用到计划",
    "map": "地图",
    "upload": "上传照片或视频",
    "linkStop": "关联行程（可选）",
    "tag": "标签",
    "memoryPage": "旅行回忆 · Memories",
    "highlights": "精选 · Highlights",
    "passport": "足迹 · Passport",
    "story": "我们的故事 · Our story",
    "updates": "现场补充 · Updates",
    "idConflict": "画布身份冲突",
    "unavailable": "尚未创建或无权访问"
  }
};
const t = key => labels[aiws.locale.startsWith("zh") ? "zh" : "en"][key] || key;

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
function chosenRows(rows, alternatives) {
  const selected = new Map(alternatives.map(r => [r.record_id, localId(r.values.selected, 'stops')]))
  const seen = new Set()
  return rows.filter(r => {
    if (seen.has(r.record_id) || r.tree?.context || r.values.choice && selected.get(localId(r.values.choice, 'choices')) !== r.record_id) return false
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
function checkPlan(rows, alternatives, locations, groups, summary, query = {}, roster = []) {
  const aliases = identityMap(roster)
  const places = new Map(locations.map(p => [p.record_id, p.values]))
  const days = new Map()
  for (const r of chosenRows(rows, alternatives)) {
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

function totals(orders, expenses, trip, defaultCurrency) {
  const groups = new Map()
  const counted = new Set()
  for (const rows of [orders, expenses]) for (const row of rows) {
    const v = row.values
    const order = rows === orders ? row.record_id : recordAt(v.booking, trip.bookings.entity_id)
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
  return groups
}

const names = (value) => typeof value === 'string' ? value.split(/[,，、\n]+/).map(n => n.trim()).filter(Boolean) : []
const people = (v) => [...strings(v.members), ...names(v.member_names)]
function bookingNeeds(trip, rows, start) {
  const orders = new Map(rows(trip.bookings.entity_id).map(r => [r.record_id, r]))
  const aliases = identityMap(rows(trip.roster.entity_id))
  const roster = rows(trip.roster.entity_id).map(r => ({ id: String(r.values.did || r.values.user_id || r.values.title), name: String(r.values.title) }))
  const links = rows(trip.coverage.entity_id)
  return rows(trip.stops.entity_id).filter(r => r.values.needs_booking).map(stop => {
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

const { context, bindings } = aiws
const cfg = context.config
const source = name => ({ entity_id: bindings[name].entity_id })
const pageId = day => day == null ? 'page-memory' : 'trip-day-' + day
const recordAt = (ref, id) => ref?.entity_id === id && ref.selector?.kind === 'table_record' ? ref.selector.record_id : ''
const strings = value => (Array.isArray(value) ? value : [value]).filter(v => typeof v === 'string' && v)
function resolveRelDate(date, { base }) {
  if (/^\d{4}-\d\d-\d\d$/.test(date)) return date
  if (!base?.date || !/^D-?\d+$/.test(date)) return null
  return new Date(Date.parse(base.date) + Number(date.slice(1)) * 86400000).toISOString().slice(0, 10)
}
async function linkedNotes() {
  const rows = (await aiws.outline('root', 32)).filter(e => e.type_id === 'buckyos.annotation' && e.target_id === source('stops').entity_id)
  const result = []
  for (const e of rows) {
    const { content } = await aiws.read(e.entity_id)
    const id = recordAt(content.payload.target, source('stops').entity_id)
    if (id && content.payload.kind === 'note') result.push({ entity_id: e.entity_id, id })
  }
  return result
}
async function pageSpec(day) {
  const memory = day == null
  const seed = pageId(day)
  const title = memory ? t('memoryPage') : 'Day ' + day
  const blocks = []
  const box = (x, y, w, h, fill = 'alternate') => ({ x, y, w, h, viewport: { anchor: 'top-left', device: 'phone', fill, w, h } })
  const cell = (id, type, name, extra, placement) => blocks.push({ id, placement, payload: {
    view: { type, ...(type === 'note' ? { version: 2 } : {}) }, ...(name ? { source_ref: source(name) } : {}), ...extra,
  } })
  const text = (id, placement) => blocks.push({ id, placement, text: t(id), payload: { view: { type: 'richtext' } } })
  cell('nav', 'html', null, { title, config: { ...cfg, day, mode: memory ? 'publish' : 'day' } }, memory ? box(0, 0, 1000, 128) : undefined)
  const media = { bindings: { places: source('places'), items: source('stops'), footprints: source('footprints') } }
  const summary = (await aiws.input('trip').records()).find(r => r.record_id === 'summary')
  const album = { layout: 'photos', group: 'day', accept: 'media', tz: summary?.values.timezone, item_fields: cfg.item_fields,
    base_date: { ...source('trip'), record_id: 'summary', field_id: 'start_date' } }
  const config = { interactive: true, context_actions: cfg.actions }
  if (memory) {
    cell('highlights', 'directory', 'photos', { ...media, title: t('highlights'),
      config: { ...album, mode: 'wall', wall: true, curated: true, wall_group: 'place', target: 5, picks: [] } },
      box(0, 144, 1000, 590, 'primary'))
    cell('passport', 'table', 'footprints', { title: t('passport'), bindings: { photos: source('photos'), stamps: source('stamps') },
      config: { layout: 'cards', item_style: 'footprint.passport' } }, box(1020, 0, 420, 470))
    text('story', box(1020, 490, 420, 244))
  } else {
    const value = 'D' + day
    config.toolbar = structuredClone(cfg.toolbar)
    config.toolbar.zones.quick.selection.value = value
    config.theme = { creators: true }
    cell('plan', 'table', 'stops', { title, sorts: [{ field_id: 'date', direction: 'asc' }], bindings: { stamps: source('stamps'), footprints: source('footprints'), choices: source('choices'), photos: source('photos'), places: source('places') },
      config: { layout: 'cards', tree_date_field: 'date', fixed_day: day, stop_fields: cfg.stop_fields, item_fields: cfg.visit_fields,
        card: { mode: 'timeline', style: 'cover', title: 'title', time: 'time', period: 'period', place: 'effective_place', location: 'location_text', summary: 'note', action: 'open', status: 'kind',
          thumbnail: 'place_cover',
          appearance: { accent: { field_id: 'period' }, heading: { field_id: 'period', cases: { evening: 'serif', night: 'serif' }, default: 'sans' }, radius: 14 } } },
      fields: ['title', 'date', 'time', 'period', 'duration_min', 'kind', 'place', 'effective_place', 'origin', 'destination', 'place_cover', 'location_text', 'members', 'choice', 'note', 'group_ids'].map(field_id => ({ field_id })),
      filter: { op: 'and', args: [cfg.active, { op: 'cmp', field_id: 'date', operator: 'eq', value }] } })
    const records = new Set((await aiws.input('stops').records()).filter(r => r.values.date === value).map(r => r.record_id))
    for (const note of await linkedNotes()) {
      if (records.has(note.id)) cell('note-' + blocks.length, 'note', null, { source_ref: { entity_id: note.entity_id } })
    }
    text('updates')
    cell('photos', 'directory', 'photos', { ...media, title, config: { ...album, fixed_day: day } })
  }
  return { seed, title, layout: memory ? 'free' : 'flow', config, blocks }
}
async function openDay(day) {
  if (!Number.isInteger(day) || day < 0 || day > 999) throw new RangeError('Day ' + day)
  if (await aiws.openPage(pageId(day))) return
  if (!context.create) throw new Error(t('unavailable'))
  if (await aiws.confirm(t('createDay') + ' · Day ' + day + '?')) await aiws.page(await pageSpec(day))
}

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
function currentActions(id) {
  const stop = data('stops').find(r => r.record_id === id)
  if (!stop) return
  const ids = new Set([context.did, ...data('roster').map(r => r.values.did), ...data('stops').flatMap(r => strings(r.values.members))].filter(v => /^did:/.test(v)))
  const scopes = [['all', 'all', tr('全团', 'Everyone')], ...team.groups.map(g => ['group', g.group_id, g.title]),
    ...[...ids].map(did => ['member', did, did])]
  const title = tr('设为当前活动', 'Set current activity')
  const choose = picker(title, scopes.map((s, i) => [String(i), s[2]]), '0', 'scope')
  const actions = el('span')
  function update() {
    const [scope_type, scope_id, label] = scopes[+choose.value]
    const existing = data('current').find(r => r.values.scope_type === scope_type && r.values.scope_id === scope_id)
    const set = async item => {
      const values = { title: label, scope_type, scope_id, item }
      const op = existing ? change('current', existing, values) : insert('current', keyFor('current', scope_type, scope_id), values)
      await commit(title, [op])
      await refresh()
    }
    const linked = localId(existing?.values.item, 'stops')
    actions.replaceChildren(button(title, () => set(localRef('stops', id)), 'set-current', !can('current') || linked === id))
    if (linked) actions.append(button(tr('清除', 'Clear'), () => set(null), 'clear-current', !can('current')))
  }
  choose.onchange = update
  app.append(choose, actions)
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
  const notes = (await aiws.outline('root', 32)).filter(e => e.type_id === 'buckyos.annotation')
  const options = []
  for (const { entity_id } of notes) {
    const note = await readableNote(entity_id)
    if (note) options.push([entity_id, String(note.body || entity_id).slice(0, 70)])
    if (ticket !== generation) return
  }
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

const app = document.getElementById('app')
const allRows = new Map()
const rows = id => allRows.get(id) || []
const data = name => rows(source(name).entity_id)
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
  if (!['accepted', 'saved_locally'].includes(outcome.status)) throw new Error(outcome.detail || outcome.status + ' · ' + t('conflict'))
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
    for (const [id, order] of affected) {
      const record_id = 'review-' + id
      const existing = data('todos').find(r => r.record_id === record_id)
      const values = { title: t('reviewOrder') + ' · ' + order.values.title, status: 'todo', assignee: order.values.assignee ?? [] }
      if (!existing) ops.push({ op: 'table.insert_records', source_id: source('todos').entity_id, records: [{ record_id, values }] })
      else if (['done', 'skipped'].includes(existing.values.status)) ops.push(change('todos', existing, { ...values, done_at: null }))
    }
  }
  if (zone !== current.values.timezone) {
    for (const name of ['stops', 'todos', 'events']) {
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
function prepare() {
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
      Promise.all(dependencies.map(name => aiws.input(name).records(name === 'stops' ? { dateField: 'date' } : undefined))),
      aiws.groups().catch(() => ({ complete: false, groups: [] })),
      cfg.mode === 'planning' ? read(source('stops').entity_id) : null,
    ])
    if (generation !== ticket) return
    team = groups
    planFields = table?.fields || []
    dependencies.forEach((name, i) => allRows.set(source(name).entity_id, values[i]))
    app.replaceChildren()
    if (context.action) await action(context.action)
    else if (cfg.mode === 'planning') await planning(ticket)
    else if (cfg.mode === 'prepare') prepare()
    else if (cfg.mode === 'orders') orders()
    else if (cfg.mode === 'day') await dayPage()
    else await finish(cfg.mode === 'publish')
  } catch (e) {
    if (generation === ticket) app.replaceChildren(el('p', e.message))
  }
}
function mount() {
  document.body.className = 'panel'
  app.dataset.testid = 'trip-' + cfg.mode
  if (context.action) app.className = 'compact'
  else if (cfg.mode === 'day') new ResizeObserver(() => aiws.expand(app.offsetHeight)).observe(app)
  const orderInputs = ['trip', 'stops', 'bookings', 'coverage', 'roster']
  dependencies = {
    calendar: ['trip'], record: context.action?.source === source('stops').entity_id ? ['current', 'roster', 'stops'] : ['todos'],
    planning: ['trip', 'stops', 'places', 'choices', 'routes', 'notices', 'roster'], discussion: ['stops', 'choices'], day: ['stops', 'trip'],
    finish: ['todos'], publish: ['todos', 'footprints', 'trip'],
    orders: cfg.accounting === 'off' ? orderInputs : [...orderInputs, 'expenses'],
  }[context.action?.kind || cfg.mode] || [...orderInputs, 'todos']
  for (const name of dependencies) aiws.watch(name, refresh)
  if (cfg.mode === 'planning') aiws.watch('$notes', () => { if (tab === 'notices') refresh() })
  if (cfg.mode === 'publish') aiws.watch('$root', refresh)
  aiws.ready()
  return refresh()
}

if (aiws.context.config.mode === "bar" && !aiws.context.action) { (function(openDay){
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
  const tags = raw => Array.isArray(raw) ? strings(raw) : strings(raw).flatMap(s => s.split(/[\s,;，、]+/))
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
  let data, params, panel = ''
  let generation = 0, paramRev = 0, noticeIndex = 0, paused = false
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
    aiws.expand(reading || body || data?.notices.length ? height + Math.min(480, body?.scrollHeight || 0) : 0)
    const strip = app.querySelector('.dates')
    if (!strip) return
    const count = Math.max(1, Math.floor(strip.clientWidth / 46))
    const width = strip.clientWidth / count
    strip.style.setProperty('--day-width', width + 'px')
    const active = strip.querySelector('[aria-pressed=true]')
    if (active) strip.scrollLeft = active.offsetLeft - Math.floor(count / 2) * width
  }
  function render(keepScroll = true) {
    if (!data || !params) return
    const { rows, places, groups, summary, routes, currentRows, notices, roster } = data
    const zone = data.base?.tz || summary.timezone || 'UTC'
    const base = Date.parse((data.base?.date || summary.start_date || '') + 'T00:00:00Z')
    const number = value => {
      if (/^D-?\d+$/.test(value)) return Number(value.slice(1))
      const offset = (Date.parse(value + 'T00:00:00Z') - base) / dayMs
      return Number.isInteger(offset) ? offset : null
    }
    const date = n => Number.isFinite(base) ? new Date(base + n * dayMs) : null
    const label = n => 'D' + n + (date(n) ? ' · ' + stamp.format(date(n)) : '')
    const selected = number(params.day)
    const end = Math.min(999, rows.reduce((n, row) => Math.max(n, number(row.values.date) ?? 0),
      Math.max(0, selected ?? 0, number(summary.end_date) ?? 0)))
    const dates = Array.from({ length: end + 1 }, (_, n) => ['D' + n, label(n)])
    const day = selected != null ? 'D' + selected : params.day || 'all'
    const ranges = [['all', text('全程', 'Whole trip')], ['none', unscheduled]]
    const controls = node('div', '', 'bar')
    controls.className = 'bar'
    const toggle = key => { panel = panel === key ? '' : key; render(false) }
    const nowButton = button(text('当前行程', 'Now'), 'now', () => toggle('now'), panel === 'now')
    const dayLabel = text('显示日期', 'Day')
    if (phone) {
      const strip = node('div', '', 'dates')
      strip.className = 'dates'
      strip.setAttribute('role', 'group')
      strip.setAttribute('aria-label', dayLabel)
      dates.forEach(([value, title], n) => {
        const d = date(n)
        const short = d ? (d.getUTCMonth() + 1) + '/' + d.getUTCDate() : value
        const b = button(short, 'day-' + value, () => select(value), day === value)
        b.title = title
        b.setAttribute('aria-label', title)
        strip.append(b)
      })
      controls.append(strip)
    } else {
      controls.append(dropdown('day', dayLabel, [ranges[0], ...dates, ranges[1]], day, select), nowButton)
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
      ['tag', text('地点标签', 'Place tag'), idsOf(places.flatMap(r => tags(r.values.tags))).map(v => [v, v])],
    ]
    const active = filters.flatMap(([key, , options]) => params[key] ? [options.find(([id]) => id === params[key])?.[1] || params[key] + ' ?'] : [])
    if (invalid) active.unshift(text('请重选路线', 'Reselect route'))
    if (phone && day === 'none') active.unshift(unscheduled)
    const filterLabel = text('筛选', 'Filters')
    const filter = button(phone ? filterLabel : active.join(' · ') || filterLabel, 'filters', () => toggle('filters'), !!active.length || panel === 'filters')
    filter.title = [filterLabel, ...active].join(' · ')
    filter.setAttribute('aria-expanded', String(panel === 'filters'))
    if (phone && active.length) filter.append(node('small', active.join(' · ')))
    controls.append(filter)
    const allGroups = text('全部分组', 'All groups')
    const setGroup = group => update({ group }, true)
    if (phone && params.group && panel !== 'filters') {
      const restore = button('×', 'group-all', () => setGroup(''))
      restore.title = allGroups
      restore.setAttribute('aria-label', allGroups)
      restore.className = 'restore'
      controls.append(restore)
    }
    if (phone && !reading) {
      const mode = button(toMap ? text('地图', 'Map') : text('行程', 'Plan'), 'switch', () => aiws.emit(toMap ? 'map' : 'table', {}))
      mode.className = 'mode'
      controls.append(mode)
    }
    const body = node('section', '', 'panel-' + panel)
    if (panel) {
      const head = node('header')
      head.append(node('strong', panel === 'filters' ? filterLabel : nowButton.textContent),
        button(text('关闭', 'Close'), 'close', () => toggle(panel)))
      body.append(head)
    }
    if (panel === 'filters') {
      if (phone) {
        const range = node('div')
        range.className = 'choices'
        for (const [value, title] of ranges) range.append(button(title, 'day-' + value, () => select(value), day === value))
        body.append(range)
      }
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
      body.append(button(text('清除筛选', 'Clear filters'), 'clear', () => update(null, true)))
      if (phone) body.append(nowButton)
    }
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
    if (notices.length) {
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
    if (!panel && !paused && data?.notices.length > 1 && !document.hidden) { noticeIndex++; render() }
  }, 6000)
  aiws.params.watch(refresh)
  for (const name of ['stops', 'trip', 'places', 'choices', 'routes', 'current', 'notices', 'roster', '$notes']) aiws.watch(name, reload)
  addEventListener('keydown', event => { if (event.key === 'Escape') { panel = ''; render() } })
  new ResizeObserver(resize).observe(app)
  aiws.ready()
  reload()
})()

})(openDay); } else { mount(); }