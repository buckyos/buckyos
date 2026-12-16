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
  const excluded = new Set(orders.filter(row => ['summary', 'included'].includes(row.values.billing)).map(row => row.record_id))
  for (const rows of [orders, expenses]) for (const row of rows) {
    const v = row.values
    const order = rows === orders ? row.record_id : recordAt(v.booking, trip.bookings.entity_id)
    if (excluded.has(order)) continue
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
  for (const [unit, group] of groups) {
    if (!/^[A-Z]{3}$/.test(unit)) continue
    const digits = new Intl.NumberFormat('en', { style: 'currency', currency: unit }).resolvedOptions().maximumFractionDigits
    for (const key of ['paid', 'quote', 'budget']) group[key] = Number(group[key].toFixed(digits))
  }
  return groups
}

function reviewTask(order, existing, linked) {
  const id = order.record_id
  const record_id = 'review-' + id
  const fields = linked ? { booking: localRef('bookings', id), category: 'booking' } : {}
  if (!existing) {
    const values = { title: t('reviewOrder') + ' · ' + order.values.title, status: 'todo', assignee: order.values.assignee ?? [], ...fields }
    return { op: 'table.insert_records', source_id: source('todos').entity_id, records: [{ record_id, values }] }
  }
  if (linked && existing.values.booking && localId(existing.values.booking, 'bookings') !== id) throw new Error(t('conflict'))
  const updates = {}
  if (linked && !existing.values.booking) updates.booking = fields.booking
  if (linked && !existing.values.category) updates.category = fields.category
  if (['done', 'skipped'].includes(existing.values.status)) Object.assign(updates, { status: 'todo', done_at: null })
  return Object.keys(updates).length ? change('todos', existing, updates) : null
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
  const visit = { places: source('places'), stops: source('stops'), roster: source('roster'), photos: source('photos'), stamps: source('stamps') }
  const summary = (await aiws.input('trip').records()).find(r => r.record_id === 'summary')
  const album = { layout: 'photos', group: 'day', accept: 'media', tz: summary?.values.timezone, item_fields: cfg.item_fields,
    base_date: { ...source('trip'), record_id: 'summary', field_id: 'start_date' } }
  const config = { interactive: true, context_actions: cfg.actions }
  if (memory) {
    cell('highlights', 'directory', 'photos', { ...media, title: t('highlights'),
      config: { ...album, mode: 'wall', wall: true, curated: true, wall_group: 'place', target: 5, picks: [] } },
      box(0, 144, 1000, 590, 'primary'))
    cell('passport', 'table', 'footprints', { title: t('passport'), bindings: visit,
      config: { layout: 'cards', item_style: 'footprint.passport', visit_fields: cfg.visit_fields } }, box(1020, 0, 420, 470))
    text('story', box(1020, 490, 420, 244))
  } else {
    const value = 'D' + day
    config.toolbar = structuredClone(cfg.toolbar)
    config.toolbar.zones.quick.selection.value = value
    config.theme = { creators: true }
    cell('plan', 'table', 'stops', { title, sorts: [{ field_id: 'date', direction: 'asc' }], bindings: { ...visit, footprints: source('footprints'), choices: source('choices') },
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
    const fields = affected.size ? (await read(source('todos').entity_id)).fields : []
    const linked = fields.some(f => f.field_id === 'booking' && f.ref_table === source('bookings').entity_id) &&
      fields.some(f => f.field_id === 'category' && f.type === 'text')
    for (const [id, order] of affected) {
      const task = reviewTask(order, data('todos').find(r => r.record_id === 'review-' + id), linked)
      if (task) ops.push(task)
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

const dayArt = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-90 0 572 132" preserveAspectRatio="none" aria-hidden="true">
  <circle cx="386" cy="60" r="40" fill="#ffad24"/>
  <path fill="#fff9df" d="M320 21h32a6 6 0 0 0-8-5 10 10 0 0 0-18 1q-6-1-6 4m109 15h49a10 10 0 0 0-14-6 12 12 0 0 0-23 1q-10-2-12 5"/>
  <path fill="#efb286" d="m124 123 83-44 28 7 59-43 70 45 70-30 48 24v50H124z"/>
  <path fill="#d88960" d="m294 43 70 45-47-13zM434 58l48 24v13z"/>
  <path fill="#fff4cf" d="m266 63 28-20 31 20-19-4-6 4-10-5-7 6-4-4z"/>
  <path fill="#8bad88" d="m104 132 103-43 49 13 37-18 62 30 55-21 72-24v63z"/>
  <path fill="#407d68" d="M122 132c55-15 70-37 110-35 53 2 86 26 136 14 49-12 87-29 114-21v42Z"/>
  <g transform="translate(19 0)"><g fill="none" stroke="#163e37" stroke-width="2.4">
    <path d="M74-192Q112-41 166-3Q235 46 367-5Q436-32 505-192"/>
    <path d="M231 18v14"/>
    <path stroke-width="4" stroke-linecap="round" d="m225 17.5 12 .7"/>
  </g>
  <rect x="213" y="30" width="36" height="27" rx="7" fill="#133e38"/>
  <path fill="#ffeaab" d="M217 45V37q0-3 3-3h9v11zm16 0V34h9q3 0 3 3v8z"/>
  <path fill="#e8a333" d="M216 49h30a5 5 0 0 1-5 5h-20q-5 0-5-5"/>
  </g><g stroke="#234d45" stroke-width="1.6" stroke-linecap="round" fill="none">
    <path d="M346 39q5 0 7 4 2-5 7-6m-32-6q4 0 5.5 3 1-4 5-4m102-14q4 0 6 3 2-4 6-4"/>
  </g>
  <path fill="#963d2d" d="M345 60h24v10h13v10h13v10h14v10h15v10h16v13h-93z"/>
  <path fill="#a7442e" d="M322 49h36v11h-36z"/>
  <path fill="#cc542d" d="M308 49h34v11h16l34 62H214v-12h16v-10h15V90h16V80h15V70h15V60h17z"/>
  <path fill="#a5422c" d="M291 69h74l1 2h-75zM276 79h94l1 2h-95zm-15 10h115l1 2H261zm-16 10h136l1 2H245zm-15 10h157l1 2H230z"/>
  <path fill="#f7a24a" d="M307 49h35v3h-35zm0 9h35v2h-35z"/>
  <path fill="#863623" d="M321 53h8v7h-8z"/>
  <path fill="#ffd884" d="M317 60h18l29 62h-81z"/>
  <path fill="none" stroke="#bd532a" stroke-width="2.7" d="M315 67h22m-26 7h29m-33 7h36m-40 7h44m-48 8h52m-56 8h60m-65 9h69"/>
  <path fill="#863a28" d="M358 60h11l37 62h-14z"/>
  <g fill="none" stroke="#153f35" stroke-width="10" stroke-linecap="round">
    <path d="M207 120V77m0 23q-16 0-16-13v-4m16 26q14 0 14-10v-5M448 111V57m0 25q16 0 16-13V55m-16 41q-18 0-18-13V73"/>
  </g>
  <path fill="#143e34" d="M-90 132Q-45 132 0 123q33-13 91-3c61 10 84-15 126-8 40 7 49 17 116 13 68-3 98-23 149-26v33H-90z"/>
  <path fill="#143e34" d="M173 124q-9-13-15-14 10 1 18 7l-5-13q8 5 10 13l8-15-3 15 14-8q-9 10-9 15M391 125q-5-11-15-14 9-1 18 7l-3-19q7 8 8 17 6-13 13-15l-8 17 16-5-11 12"/>
</svg>`
const nightArt = `<svg xmlns="http://www.w3.org/2000/svg" viewBox="-90 0 572 132" preserveAspectRatio="none" aria-hidden="true">
  <circle cx="407" cy="39" r="24" fill="#ffe09b"/>
  <circle cx="416" cy="30" r="22" fill="#42315e"/>
  <g fill="#ffedb1">
   <path d="m225 73 2 7 6 2-6 2-2 7-2-7-6-2 6-2zm215-59 1.8 5.4L447 21l-5.2 1.6L440 28l-1.8-5.4L433 21l5.2-1.6zm-70 17 1.5 4.5L376 37l-4.5 1.5L370 43l-1.5-4.5L364 37l4.5-1.5zM279 50l1 4 4 1-4 1-1 4-1-4-4-1 4-1z"/>
   <circle cx="214" cy="46" r="1.5"/><circle cx="266" cy="72" r="1.25"/><circle cx="246" cy="58" r="1.35"/><circle cx="362" cy="12" r="1.6"/><circle cx="386" cy="11" r="1"/><circle cx="458" cy="44" r="1.6"/><circle cx="432" cy="59" r="1.25"/><circle cx="328" cy="25" r="1.3"/><circle cx="305" cy="34" r="1.15"/><circle cx="354" cy="49" r="1"/><circle cx="471" cy="10" r="1.4"/><circle cx="207" cy="63" r="1"/>
  </g>
  <g transform="translate(85 -4) scale(.79 1)"><path d="M17-192Q82-37 145-2Q242 52 334-3Q398-41 474-192" fill="none" stroke="#ffe5ab" stroke-width="1.5"/>
  <g stroke="#fff0c9" stroke-width="1.25">
   <path fill="#ee7064" d="m166 8 18 7-6 14-3-4-5 1-3-4-6 1Z"/>
   <path fill="#51b8a7" d="m192 17 19 4-3 15-4-4-5 2-4-4-6 2Z"/>
   <path fill="#ffba47" d="m220 22 19 2-1 15-5-4-5 3-4-3-6 2Z"/>
   <path fill="#e97188" d="m248 24 19-2 2 15-5-2-5 4-5-3-5 3Z"/>
   <path fill="#53bcac" d="m276 20 19-5 4 15-6-1-4 4-6-2-4 4Z"/>
   <path fill="#ffba47" d="m302 12 17-8 7 14-6-1-3 5-5-1-4 5Z"/>
  </g>
  </g><path fill="#9d698c" d="m125 132 116-52 42 16 60-38 41 23 46-20 52 16v55z"/>
  <path fill="#694875" d="m147 132 72-29 48-7 25-13 45 14 84-10 61-28v73z"/>
  <path fill="#ca6b60" d="M186 111h18v-10h20v9h17V99h26v-8h20v-5h26v42H186zm172-22h41v8h18V83h29v7h12v-7h24v48H358z"/>
  <path fill="#ee9162" d="M205 102h19v28h-19zm46-4h17v30h-17zm167-15h18v37h-18z"/>
  <g fill="#ffdd8c">
    <path d="M210 107h4v5h-4zm7 0h4v5h-4zm30-3h3v6h-3zm8 0h4v6h-4zm7 0h3v6h-3zm160-16h4v5h-4zm7 0h4v5h-4zm14 8h4v5h-4z"/>
    <path d="M279 96h4v6h-4zm27-7h4v5h-4zm158-2h5v5h-5z"/>
  </g>
  <g fill="#e99962"><path d="M322 100V78a23 23 0 0 1 46 0v22z"/><path d="M340 59V48h10v11Z"/></g>
  <path d="M326 80q2-21 19-24-9 9-9 24zm20 0V56q10 7 11 24z" fill="#ffe197"/>
  <path d="M346 56q23 4 22 25h-9q-1-19-13-25" fill="#be5252"/>
  <path d="M338 50q0-8 7-8t7 8z" fill="#ffc151"/>
  <path d="M345 43V35m-3 3h6" fill="none" stroke="#ffdc8c" stroke-width="1.8"/>
  <path fill="#b94f51" d="M300 79h89v45h-89z"/>
  <path fill="#f7af6b" d="M323 97l21-17 23 17v31h-44z"/>
  <path fill="#713a59" d="M337 125v-15a8 8 0 0 1 16 0v15z"/>
  <circle cx="345" cy="94" r="4" fill="#fff0aa"/>
  ${[298,370].map((x,i)=>`<g transform="translate(${x} ${i?0:2})">
    <path fill="#da6850" d="M0 121V70h4V57h13v13h5v51z"/><path fill="#ffb666" d="M0 121V71h4V57h10v64z"/>
    <path d="M2 58q0-8 8-11 8 3 8 11z" fill="#ffcd69"/>
    <path fill="#fff2ac" d="M6 69v-6a3 3 0 1 1 6 0v6zm-2 18v-9a3.5 3.5 0 0 1 7 0v9zm0 17v-8a3.5 3.5 0 0 1 7 0v8z"/>
    <path d="M-1 71h24M-1 90h24m-24 17h24" stroke="#9d4649" stroke-width="3"/>
    <path d="M10 49v-7m-3 3h6" stroke="#ffe599" stroke-width="1.5"/>
  </g>`).join('')}
  <path d="M-90 132Q-45 132 0 119q84-11 133-3c36 7 58-10 90 0l36 5 4-14h17v-7h9v11h26v11h49v-10h30V97h14v8h14v10l60-21v38H-90z" fill="#302747"/>
  <path d="M204 125V88m0 13q-12 0-12-12v-4m12 27q12 0 12-12v-5M452 106V64m0 23q13 0 13-10V67m-13 32q-14 0-14-12v-8" fill="none" stroke="#302747" stroke-width="8" stroke-linecap="round"/>
  <path d="M-90 132Q-45 132 0 125q84-9 166-2t136 2q128-6 180-22v29H-90z" fill="#211e39"/>
  <path d="M233 120h4v5h-4zm37-8h4v5h-4zm8 0h4v5h-4zm8 4h4v4h-4zm113-14h5v6h-5zm7 6h4v5h-4z" fill="#fbc36c"/>
</svg>`
const townArt=nightArt
  .replace(/<circle cx="407"[\s\S]*?<g transform="translate\(85/, '<circle cx="417" cy="58" r="40" fill="#ffac38"/><g transform="translate(85')
  .replaceAll('#9d698c','#e7a280').replaceAll('#694875','#c47755').replaceAll('#302747','#19483e').replaceAll('#211e39','#123b35')
  .replaceAll('#fff0c9','#b86533').replaceAll('#ffe5ab','#824f37').replaceAll('#ffe599','#764136').replaceAll('#ffdc8c','#784833')
const airArt=`<svg viewBox="-90 0 572 132" preserveAspectRatio="none" aria-hidden="true">
<circle fill="#ffb331" cx="408" cy="60" r="39"/>
<path fill="#fff" d="M210 45h58a10 10 0 0 0-12-6q-14-24-28 0-9-7-18 6M382 21h66q-5-10-16-5-13-19-29 0-14-4-21 5"/>
<path fill="#91bfc9" d="M86 132 237 76l45 18 49-33 48 27 57-30 46 12v62Z"/>
<path fill="#518cad" d="m151 132 112-50 47 14 32-16 54 11 86-29v70Z"/>
<path d="M243 78q44-7 96-42" fill="none" stroke="#fff" stroke-width="3"/>
<path fill="#1c5072" d="M306 38l8-4 15 3 16-9-29-9 10-5 39 4 17-8q14-5 15 0t-11 11l-19 9-19 26-10 4 10-23-23 9z"/>
<path fill="#ffd480" d="M245 95h19v-9h19v11h13V77h8V65h6v12h12v37h33V84h34v43H245Z"/>
<path d="M230 127v-25h29v-7h30v22h33v-16h15V77h23v16h16V76h8V57h16v17h7v22h21V81h32v37z" fill="#267585"/>
<path d="M341 82h4v6h-4zm9 0h4v6h-4zm38-18h8v4h-8zm0 9h8v4h-8zm-5 12h4v5h-4zm10 0h4v5h-4zM439 86h6v5h-6zm11 0h6v5h-6zM265 99h4v6h-4z" fill="#f9dea1"/>
<path fill="none" stroke-linecap="round" stroke="#153f47" stroke-width="9" d="M211 120V77m0 24q-16 0-16-18m16 26q14 0 14-16m229 12V53m0 25q-14 0-14-16m14 26q16 0 16-21"/>
<path d="M-90 132Q-45 132 0 127q96-15 153-5c47 6 66-26 123-6 50 16 113-19 206-21v37H-90z" fill="#153f47"/>
</svg>`

const planPaths = {
  ChevronUp: 'm6 15 6-6 6 6', ChevronDown: 'm6 9 6 6 6-6', ChevronRight: 'm9 6 6 6-6 6', Check: 'm4 13 5 5L20 6',
  X: 'M6 6l12 12M18 6 6 18', ArrowRight: 'M3 12h18m-7-7 7 7-7 7',
  Utensils: 'M3 3v5a4 4 0 0 0 8 0V3M7 3v18M20 21V3q-5 3-5 11h5',
  ShoppingBag: 'M4 6h16l1 15H3ZM9 9V5a3 3 0 0 1 6 0v4', Flag: 'M5 21V4q4-3 8-1t7 0v10q-4 2-7 0t-8 1',
  BedDouble: 'M3 20V6a2 2 0 0 1 2-2h14a2 2 0 0 1 2 2v14M3 17h18M3 11h18M12 5v6',
  Landmark: 'm12 3 10 5H2zM5 11v7m5-7v7m4-7v7m5-7v7M2 21h20',
  Plane: 'm3 7 10 2 5-5q3-3 4 0 0 1-2 3l-5 5 2 10-3-1-4-7-4 4v3l-4-4h3l4-5-7-3z',
  Bus: 'M3 16V7q0-3 3-3h12q3 0 3 3v9q0 3-3 3H6q-3 0-3-3M3 12h18M6 19v2m12-2v2M7 15h1m8 0h1',
  TrainFront: 'M5 14V6q0-4 7-4t7 4v8q0 4-4 4H9q-4 0-4-4M5 11h14M12 3v8M9 18l-3 4m9-4 3 4M8 14h1m6 0h1',
  Footprints: 'M4 13q-3-7 1-10 5-2 5 6v4zM5 16h5a2.5 2.5 0 0 1-5 0M14 16v-4q0-8 5-6 4 3 1 10zM14 19h5a2.5 2.5 0 0 1-5 0',
  Car: 'M4 10l2-5h12l2 5m-17 0h18v8H3ZM6 14h1m10 0h1M5 18v2m14-2v2',
  Bike: 'M9 16a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0m13 0a3.5 3.5 0 1 1-7 0 3.5 3.5 0 1 1 7 0M5 16l5-8 3 8-6 0m6 0 3-8H8m11 8-4-12h-3',
  Route: 'M7 18h10a3 3 0 0 0 0-6H7a3 3 0 0 1 0-6h10M7 18a2.5 2.5 0 1 0 0 .1M22 6a2.5 2.5 0 1 0 0 .1',
  Map: 'm3 5 6-2 6 2 6-2v16l-6 2-6-2-6 2zm6-2v16m6-14v16',
  MapFilled: 'M2 5 8.5 2l7 3L22 2v17l-6.5 3-7-3L2 22ZM8.5 2v17m7-14v17',
  MapPin: 'M12 22S4 14 4 10a8 8 0 1 1 16 0c0 4-8 12-8 12m3-12a3 3 0 1 1-6 0 3 3 0 1 1 6 0',
  ImagePlus: 'M20 12v8H4V4h8m4 2h6m-3-3v6M4 18l6-6 4 4 2-2 4 4M9 8h.1',
  FileText: 'M5 2h9l5 5v15H5ZM14 2v6h5M9 12h6m-6 4h4',
  Ellipsis: 'M5 12h.5m6.5 0h.5m6.5 0h.5', List: 'M4 6h.1M8 6h13M4 12h.1M8 12h13M4 18h.1M8 18h13',
  Users: 'M14 8a4 4 0 1 0-8 0 4 4 0 1 0 8 0M2 21v-2q0-4 8-4t8 4v2m0-16a4 4 0 0 1 0 7m2 4q2 1 2 5',
}
function planIcon(name) {
  const svg = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  svg.setAttribute('viewBox', '0 0 24 24')
  svg.setAttribute('width', '18')
  svg.setAttribute('height', '18')
  svg.setAttribute('aria-hidden', 'true')
  svg.setAttribute('fill', name === 'MapFilled' ? 'currentColor' : 'none')
  svg.setAttribute('stroke', name === 'MapFilled' ? 'white' : 'currentColor')
  svg.setAttribute('stroke-width', name === 'Ellipsis' ? '3' : '1.9')
  svg.setAttribute('stroke-linejoin', 'round')
  svg.setAttribute('stroke-linecap', 'round')
  const path = document.createElementNS(svg.namespaceURI, 'path')
  path.setAttribute('d', planPaths[name])
  svg.append(path)
  return svg
}

function isSubactivity(row) {
  const parent = row.values.parent;
  return (row.tree?.depth ?? 0) > 0 || parent?.selector?.kind === 'table_record' && !!parent.selector.record_id;
}
function mapVisits(rows, fields, key) {
  const visits = [];
  const numbers = new Map();
  const links = [];
  const ref = (value)=>{
    const r = value;
    if (r?.entity_id && r.selector?.kind === 'table_record' && r.selector.record_id) {
      return {
        source: r.entity_id,
        place: r.selector.record_id
      };
    }
  };
  const scopeOf = (values)=>{
    const audience = values[fields.audience];
    if (!fields.audience || fields.all_value && audience === fields.all_value) return null;
    const ids = [
      fields.group_ids,
      fields.members
    ].flatMap((field)=>{
      const v = values[field];
      return (Array.isArray(v) ? v : [
        v
      ]).filter(Boolean).map((id)=>field + '/' + id);
    });
    return !audience && !ids.length ? null : ids;
  };
  const adjacent = (a, b)=>{
    if (a === b) return true;
    if (a.startsWith('D') && b.startsWith('D')) return Number(b.slice(1)) === Number(a.slice(1)) + 1;
    if (!/^\d{4}-\d\d-\d\d$/.test(a) || !/^\d{4}-\d\d-\d\d$/.test(b)) return false;
    return Date.parse(b) - Date.parse(a) === 86400000;
  };
  let previous;
  for (const row of rows){
    const { record_id: record, values, tree } = row;
    if (tree?.context || isSubactivity(row) || numbers.has(record)) continue;
    const day = key(String(values[fields.date] ?? ''));
    const segment = !!fields.segment_kind && values[fields.kind] === fields.segment_kind;
    const first = values[fields.origin] ?? (segment ? undefined : values[fields.place]);
    const origin = ref(first);
    const destination = ref(values[fields.destination] ?? (segment ? undefined : first));
    const scope = scopeOf(values);
    const prior = previous?.scope;
    const connected = previous && adjacent(previous.end.day, day) && prior?.length !== 0 && scope?.length !== 0 && (!scope || !prior || scope.some((id)=>prior.includes(id))) ? previous.end : undefined;
    const add = (at)=>{
      const visit = {
        ...at,
        day,
        number: visits.length + 1,
        dayNumber: 0,
        record,
        records: [
          record
        ]
      };
      visits.push(visit);
      return visit;
    };
    let start;
    if (origin) {
      if (connected && (segment || previous?.segment) && connected.source === origin.source && connected.place === origin.place) {
        start = connected;
        start.records.push(record);
        if (!segment) {
          start.record = record;
          start.day = day;
        }
      } else {
        start = add(origin);
        if (connected && day !== 'none') links.push({
          from: connected,
          to: start
        });
      }
    }
    let end = start;
    if (!destination) end = undefined;
    else if (segment || destination.source !== start?.source || destination.place !== start?.place) {
      end = add(destination);
      if (start && (segment || day !== 'none')) links.push({
        from: start,
        to: end,
        record: segment ? record : undefined
      });
    }
    const stops = start ? [
      start.number
    ] : [];
    if (end && end !== start) stops.push(end.number);
    numbers.set(record, stops);
    previous = end ? {
      end,
      segment,
      scope
    } : undefined;
  }
  const counts = new Map();
  for (const visit of visits){
    visit.dayNumber = (counts.get(visit.day) ?? 0) + 1;
    counts.set(visit.day, visit.dayNumber);
  }
  return {
    visits,
    numbers,
    links
  };
}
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

function planRoute(rows, { open, groups, places, base, zone, people, visited, toggle, members, detail, icon, visits, colors }) {
  const part = (tag, cls, ...content) => {
    const node = document.createElement(tag)
    node.className = cls
    node.append(...content)
    return node
  }
  const span = (cls, ...content) => part('span', cls, ...content)
  const join = (...parts) => parts.filter(Boolean).join(' · ')
  const place = ref => places.get(localId(ref, 'places'))
  const periods = { morning: tr('上午', 'AM'), noon: tr('中午', 'Noon'), afternoon: tr('下午', 'PM'), evening: tr('傍晚', 'Eve'), night: tr('夜间', 'Night') }
  const symbols = { meal: 'Utensils', shop: 'ShoppingBag', meeting: 'Flag', lodging: 'BedDouble', visit: 'Landmark', plane: 'Plane', bus: 'Bus', metro: 'TrainFront' }
  const kinds = { meal: tr('用餐', 'Meal'), shop: tr('购物', 'Shop'), lodging: tr('住宿', 'Stay') }
  const moves = { walking: ['Footprints', tr('步行', 'Walk')], driving: ['Car', tr('驾车', 'Drive')], bicycling: ['Bike', tr('骑行', 'Cycle')] }
  const minutes = n => n + tr(' 分钟', ' min')
  function duration(n) {
    if (!Number.isFinite(n) || n <= 0) return ''
    if (n < 120 && n !== 60) return minutes(n)
    return Math.floor(n / 60) + tr(' 小时', ' h') + (n % 60 ? ' ' + minutes(n % 60) : '')
  }
  function category(v) {
    if (v.kind !== 'transport') {
      const shop = (v.place_category || place(v.effective_place || v.origin || v.place)?.category) === 'shop'
      return shop && v.kind === 'visit' ? 'shop' : v.kind || 'visit'
    }
    const method = (v.method || '').toLowerCase()
    if (['飞机', '航班', 'flight', 'plane', 'air'].includes(method)) return 'plane'
    if (['地铁', 'metro', 'subway', 'train', '火车'].includes(method)) return 'metro'
    if (['公交', 'transit', 'bus'].includes(method)) return /^(地铁|metro\b)/i.test(v.title) ? 'metro' : 'bus'
    if (method === '步行') return 'walking'
    if (method === '驾车') return 'driving'
    if (method === '骑行') return 'bicycling'
    return Object.hasOwn(moves, method) ? method : 'transport'
  }
  function journeyClock(v) {
    try {
      const start = plannedTime(v, base, zone)
      if (start == null || !Number.isFinite(v.duration_min) || v.duration_min <= 0) return { start }
      const end = start + v.duration_min
      const fmt = new Intl.DateTimeFormat('en-GB', {
        timeZone: v.end_tz || v.start_tz || zone, year: 'numeric', month: '2-digit', day: '2-digit',
        hour: '2-digit', minute: '2-digit', hourCycle: 'h23',
      })
      const p = Object.fromEntries(fmt.formatToParts(end * 60000).map(t => [t.type, t.value]))
      const delta = (Date.UTC(+p.year, +p.month - 1, +p.day) - Date.parse(resolveRelDate(v.date, { base: { date: base } }))) / 86400000
      return { start, end, arrival: p.hour + ':' + p.minute + (delta ? (delta > 0 ? ' +' : ' ') + delta + tr('天', 'd') : '') }
    } catch { return {} }
  }
  function transport(v, type, expanded, chevron, arrival) {
    const origin = place(v.origin)?.title || tr('起点待补', 'Start TBD')
    const dest = place(v.destination)?.title || tr('终点待补', 'End TBD')
    const metres = v.walk?.metres
    const distance = type === 'walking' && Number.isFinite(metres) && metres >= 0
      ? metres >= 1000 ? +(metres / 1000).toFixed(2) + tr(' 公里', ' km') : metres + tr(' 米', ' m') : v.transfer
    const meta = join(duration(v.duration_min), distance)
    if (moves[type]) {
      const [symbol, name] = moves[type]
      const move = span('short-move', span('move-label', icon(symbol), join(name, meta || v.title), chevron))
      if (expanded) {
        if (meta) move.append(span('move-title', v.title))
        move.append(span('path', origin, icon('ArrowRight'), dest))
      }
      return move
    }
    if (type === 'plane') {
      const endpoint = (name, time) => {
        const match = name.match(/^(.+)\s([A-Z]{3})(?:\s(.+))?$/)
        const label = match ? span('', match[2], part('small', '', [match[1], match[3]].filter(Boolean).join(' '))) : span('', name)
        return span('airport', part('strong', '', time || '—'), label)
      }
      const ticket = span('ticket',
        span('topline', part('b', '', tr('航班 ', 'Flight ') + v.title), span('', tr('当地时间', 'Local time')), chevron),
        span('flight', endpoint(origin, v.time), span('sky', icon('Plane')), endpoint(dest, arrival)))
      if (meta) ticket.append(span('flight-meta', meta))
      return ticket
    }
    const title = type === 'transport' ? join(v.method, v.title) : v.title
    return span('service', span('topline', part('b', '', title), span('', meta), chevron),
      span('path', origin, icon('ArrowRight'), dest))
  }
  const transit = type => type === 'bus' || type === 'metro'
  function stations(v, via, arrival) {
    const stops = part('div', 'all-stops')
    const stop = (label, name, time) => stops.append(part('div', '', span('', label), name, part('time', '', time || '')))
    stop(tr('上车', 'Board'), place(v.origin)?.title || '—', v.time)
    for (const name of via) stop(tr('途经', 'Via'), name)
    stop(tr('下车', 'Exit'), place(v.destination)?.title || '—', arrival)
    return stops
  }
  function marker(at, symbol, checked) {
    if (at.size) {
      const here = [...at].sort((a, b) => Number(b.me) - Number(a.me))
      const faces = span('marker people')
      for (const member of here.slice(0, 2)) {
        const face = memberFace(member)
        face.classList.add('face')
        if (member.me) face.classList.add('mine')
        faces.append(face)
      }
      if (here.length > 2) faces.append(part('small', '', '+' + (here.length - 2)))
      const button = part('button', 'avatars', faces)
      button.title = here.map(p => p.name + (p.me ? tr('（我）', ' (me)') : '')).join('、')
      button.setAttribute('aria-label', tr('查看成员位置', 'Member positions') + ' · ' + button.title)
      button.onclick = () => members()
      return button
    }
    if (checked) {
      const check = span('marker symbol checked', icon('Check'))
      check.title = tr('已打卡', 'Checked in')
      return check
    }
    return symbol ? span('marker symbol', icon(symbol)) : span('marker')
  }
  const roots = [], tree = new Map()
  for (const row of rows) {
    const parent = tree.get(localId(row.values.parent, 'stops'))
    const here = parent?.collapsed || new Set()
    const entry = { row, children: [], here, collapsed: parent?.collapsed || (!open.has(row.record_id) && here) }
    for (const person of people.get(row.record_id) || []) here.add(person)
    tree.set(row.record_id, entry)
    if (parent) parent.children.push(entry)
    else roots.push(entry)
  }
  const branch = v => v.audience === 'members' && v.group_ids?.length === 1 ? v.group_ids[0] : ''
  const branches = idsOf(roots.map(({ row }) => branch(row.values)))
  const split = branches.length === 2
  function list(entries, depth = 0) {
    const ol = part('ol', depth ? 'subway' : 'entries')
    let previous
    const activeBranches = new Set()
    for (const { row, children, here } of entries) {
      const { record_id: id, values: v } = row
      const expanded = open.has(id)
      const current = [...here].some(p => p.me)
      const type = category(v)
      const travel = v.kind === 'transport'
      const clock = type === 'plane' || transit(type) ? journeyClock(v) : {}
      const lane = !depth && split ? branches.indexOf(branch(v)) : -1
      const merge = entire(v) && activeBranches.size === 2
      if (lane >= 0) activeBranches.add(lane)
      else activeBranches.clear()
      const item = part('li', ['item', type, depth ? 'child' : 'main-item', current && 'current', merge && 'join',
        moves[type] && 'compact', expanded && 'expanded'].filter(Boolean).join(' '))
      item.dataset.id = id
      item.dataset.recordId = id
      item.dataset.lane = lane
      if (depth) item.style.setProperty('--depth', Math.min(depth, 3))
      if (previous && transit(type) && previous.to && previous.to === localId(v.origin, 'places') && branch(v) === previous.group) {
        const change = part('div', 'change', icon('Route'), join(place(v.origin)?.title, tr('换乘', 'Transfer')))
        if (clock.start != null && previous.end != null && clock.start >= previous.end) change.append(span('', minutes(clock.start - previous.end)))
        item.append(change)
      }
      previous = transit(type) && { to: localId(v.destination, 'places'), group: branch(v), end: clock.end }
      const button = part('button', 'main-button')
      button.setAttribute('aria-expanded', String(expanded))
      if (current) button.setAttribute('aria-current', 'step')
      button.onclick = () => toggle(id)
      const chevron = icon(expanded ? 'ChevronUp' : 'ChevronDown')
      const copy = span('copy')
      const markers = (visits?.get(id) || []).map(visit => {
        const badge = span('visit-number', String(visit.dayNumber))
        badge.style.background = colors[visit.day]
        return badge
      })
      const count = children.filter(c => c.row.values.kind !== 'transport').length
      if (travel) {
        if (moves[type]) button.setAttribute('aria-label', join(v.title, duration(v.duration_min)))
        const service = transport(v, type, expanded, chevron, clock.arrival)
        service.firstElementChild.prepend(...markers)
        copy.append(service)
      } else {
        const first = span('first-line', ...markers, part('strong', '', v.title))
        if (current && !depth) first.append(span('now', tr('当前', 'Now')))
        if (kinds[type] && !depth) first.append(span('kind', kinds[type]))
        if (v.needs_booking) first.append(span('tag', tr('需预订', 'Book ahead')))
        if (!count && duration(v.duration_min)) first.append(span('length', duration(v.duration_min)))
        copy.append(first)
      }
      const location = place(v.effective_place || v.origin || v.place)?.title || v.location_text
      const label = merge ? tr('两组会合', 'Meet up') : entire(v) ? '' : v.audience === 'pending' ? tr('待核对', 'Verify') :
        [...strings(v.group_ids).map(g => groupLabel(groups, g)), v.member_names].filter(Boolean).join('、') || tr('指定成员', 'Selected members')
      const sub = count ? join(tr('子行程 · ' + count + ' 站', count + ' stops'), duration(v.duration_min)) :
        !travel && !depth && location !== v.title ? location : ''
      const brief = !travel && !depth && v.note && v.note.length <= 6
      if (sub || label || brief || (travel || depth) && current) {
        const caption = span('secondary')
        if ((travel || depth) && current) caption.append(span('now', tr('当前活动', 'Now')))
        if (label) caption.append(part('strong', '', label))
        if (sub || brief) caption.append((label ? ' · ' : '') + join(sub, brief && v.note))
        copy.append(caption)
      }
      button.append(copy)
      if (!travel) button.append(span('toggle', chevron))
      const summary = part('div', 'summary')
      if (!depth && type !== 'plane') summary.append(span(v.time ? 'when appointed' : 'when', v.time || periods[v.period] || ''))
      const symbol = !depth && !merge && (type !== 'visit' || children.length) && symbols[type]
      summary.append(marker(here, symbol, visited.has(id)), button)
      item.append(summary)
      if (expanded) {
        if (children.length) item.append(list(children, depth + 1))
        const via = transit(type) && v.note?.match(/^途经[：:\s]*(.+)$/)?.[1].split(/[、，,]/).filter(Boolean)
        const info = detail(row, !!(brief || via?.length))
        info.classList.add('route-detail')
        if (transit(type)) info.prepend(stations(v, via || [], clock.arrival))
        item.append(info)
      }
      ol.append(item)
    }
    return ol
  }
  const tracks = document.createElementNS('http://www.w3.org/2000/svg', 'svg')
  tracks.classList.add('tracks')
  tracks.setAttribute('aria-hidden', 'true')
  return part('section', split ? 'plan-route split' : 'plan-route', tracks, list(roots))
}

function drawPlanTracks(section) {
  const tracks = section.querySelector('.tracks')
  const origin = tracks.getBoundingClientRect()
  if (!origin.width) return
  const x = parseFloat(getComputedStyle(section).getPropertyValue('--rail'))
  const points = Array.from(section.querySelectorAll('.main-item'), item => {
    const box = item.querySelector('.marker').getBoundingClientRect()
    return { x: box.left + box.width / 2 - origin.left, y: box.top + box.height / 2 - origin.top,
      lane: Number(item.dataset.lane), color: getComputedStyle(item).getPropertyValue('--track'), current: item.classList.contains('current') }
  })
  const paths = document.createDocumentFragment()
  const add = (d, color = 'var(--track)', dashed = false) => {
    const path = document.createElementNS(tracks.namespaceURI, 'path')
    path.setAttribute('d', d)
    path.setAttribute('stroke', color)
    if (dashed) path.setAttribute('stroke-dasharray', '4 7')
    paths.append(path)
  }
  let y = 0
  for (let i = 0; i < points.length;) {
    const point = points[i]
    if (point.lane < 0) {
      const start = point.current ? Math.max(y, point.y - 30) : point.y
      add(`M${x} ${y}V${start}`)
      y = point.y
      if (point.current) {
        y += 22
        add(`M${x} ${start}V${y}`, point.color, true)
      }
      i++
      continue
    }
    const first = i
    while (i < points.length && points[i].lane >= 0) i++
    const branch = points.slice(first, i)
    const fork = Math.max(y, point.y - 40)
    const end = points[i] ? points[i].y - 15 : null
    if (fork > y) add(`M${x} ${y}V${fork}`)
    for (const lane of [0, 1]) {
      const line = branch.filter(p => p.lane === lane)
      if (!line.length) continue
      const dx = line[0].x - x
      const curve = `M${x} ${fork}c0 10 ${dx} 10 ${dx} 20`
      const tail = end == null ? `V${line.at(-1).y}` : `V${end - 20}c0 10 ${-dx} 10 ${-dx} 20`
      add(curve + tail, line[0].color)
    }
    y = end
  }
  tracks.replaceChildren(paths)
}

function PlanController() {
  document.body.className = 'plan-controller'
  app.dataset.testid = 'trip-plan'
  const header = el('header')
  const scroll = el('div', null, 'itinerary')
  scroll.className = 'itinerary'
  const dialog = el('dialog')
  app.append(header, scroll, dialog)
  const observer = new ResizeObserver(entries => {
    for (const { target } of entries) if (target.isConnected) drawPlanTracks(target)
  })
  const expanded = new Set()
  const saved = aiws.userState.get('itinerary').catch(() => null)
  let model, params, signature, pending, timer, sequence = 0, revision = 0
  const save = () => {
    if (context.mode !== 'print' && signature) aiws.userState.set('itinerary', {
      signature, top: scroll.scrollTop, expanded: [...expanded],
    }).catch(error)
  }
  scroll.onscroll = () => { clearTimeout(timer); timer = setTimeout(save, 120) }
  function action(label, icon, onClick, id) {
    const b = button(label, onClick, id)
    b.prepend(planIcon(icon))
    return b
  }
  function popup(title, content, dropdown = false) {
    const heading = el('div')
    const close = action('', 'X', () => dialog.close())
    close.setAttribute('aria-label', tr('关闭', 'Close'))
    heading.append(el('b', title), close)
    dialog.setAttribute('aria-label', title)
    dialog.className = dropdown ? 'picker' : ''
    dialog.replaceChildren(heading, content)
    dialog.showModal()
  }
  dialog.onclick = e => {
    if (e.target === dialog) dialog.close()
  }
  dialog.onclose = () => header.querySelector('button')?.setAttribute('aria-expanded', 'false')

  function chooseDay() {
    const list = el('div')
    list.className = 'day-list'
    for (const key of ['all', ...model.days.keys, 'none']) {
      const { when, title, theme } = planDayInfo(model, key)
      const b = button('', async () => {
        dialog.close()
        await aiws.params.set({ day: key })
      }, 'day-' + key)
      b.className = theme
      b.append(el('time', when), el('span', when === title ? '' : title))
      b.setAttribute('aria-pressed', String(key === model.day))
      if (key === model.day) b.append(planIcon('Check'))
      list.append(b)
    }
    popup(tr('选择日期', 'Choose a day'), list, true)
    header.querySelector('button').setAttribute('aria-expanded', 'true')
    list.querySelector('[aria-pressed=true]')?.scrollIntoView({ block: 'nearest' })
  }
  function banner() {
    const { when, title, caption, theme } = planDayInfo(model, model.day)
    header.className = theme
    const scene = el('div')
    scene.className = 'scene'
    scene.innerHTML = { sun: dayArt, air: airArt, night: nightArt, town: townArt }[theme]
    const day = button('', chooseDay, 'choose-day')
    day.setAttribute('aria-haspopup', 'dialog')
    day.setAttribute('aria-expanded', 'false')
    const small = el('small')
    small.append(el('time', when === title ? tr('行程', 'Itinerary') : when))
    if (caption) small.append(el('span', caption))
    const b = el('b')
    b.append(el('span', title), planIcon('ChevronDown'))
    day.append(small, b)
    day.title = [when, title].join(' · ')
    header.replaceChildren(scene, day)
  }

  function showMembers() {
    const list = el('div')
    memberList(list, model.members, async row => {
      dialog.close()
      if (model.visible.has(row.record_id)) return reveal(row.record_id)
      pending = row.record_id
      await aiws.params.set({ day: model.days.key(row.values.date), group: '', member: '', route: '', tag: '', kind: '', activity: '' })
    })
    popup(tr('同行者的当前活动', 'Travellers’ activities'), list)
  }
  function options(row) {
    const list = el('div')
    list.className = 'options'
    if (can('current')) currentActions(row.record_id, list, () => { dialog.close(); return reload() })
    if (can('stops')) list.append(button(tr('在筹备中编辑', 'Edit in Prepare'), () => aiws.emit('edit', { record: row.record_id }), 'edit'))
    if (bindings.footprints?.capabilities.includes('read')) list.append(button(tr('我的足迹', 'My visits'), () => {
      dialog.close()
      return aiws.openVisit()
    }, 'my-visits'))
    popup(row.values.title, list)
  }
  async function documents(info, id) {
    try {
      const dir = await aiws.read(id)
      if (dir.type_id !== 'buckyos.dir' || !info.isConnected) return
      const files = Object.entries(dir.content.payload.members || {}).filter(([, m]) => m.kind === 'file')
      for (const [name, file] of files) {
        const b = action('', 'FileText', () => aiws.previewFiles(id, files.map(f => f[0]), name))
        b.className = 'document'
        b.append(el('b', name), el('small', file.size ? Math.ceil(file.size / 1024) + ' KB' : ''), planIcon('ChevronRight'))
        info.append(b)
      }
    } catch {}
  }
  function album(photos) {
    const gallery = el('div')
    gallery.className = 'recent'
    const preview = name => aiws.previewFiles(source('photos').entity_id, photos, name)
    const heading = action(tr('最近上传', 'Recent photos'), 'ImagePlus', () => preview(photos[0]))
    heading.append(el('small', photos.length + tr(' 张', '')), planIcon('ChevronRight'))
    gallery.append(heading)
    for (const name of photos.slice(0, 3)) {
      const b = button(name, () => preview(name))
      b.setAttribute('aria-label', name)
      aiws.input('photos').thumbnail(name, 140, 140).then(url => {
        if (!url || !b.isConnected) return
        const img = el('img')
        img.alt = name
        img.src = url
        b.replaceChildren(img)
      }).catch(() => {})
      gallery.append(b)
    }
    return gallery
  }
  function detail(row, noteShown) {
    const info = el('div')
    const { record_id: id, values: v } = row
    if (!noteShown && v.note) info.append(el('p', v.note))
    if (v.place_address) info.append(el('p', v.place_address))
    if (v.materials?.entity_id) {
      const docs = el('div')
      info.append(docs)
      documents(docs, v.materials.entity_id)
    }
    const photos = model.photos.get(id)
    if (photos?.length) info.append(album(photos))
    const actions = el('div')
    actions.className = 'station-actions'
    if (v.effective_place || v.origin || v.place || v.destination) actions.append(
      action(tr('地图', 'Map'), 'MapPin', () => { save(); return aiws.emit('map', { record: id }) }, 'map'))
    if (bindings.footprints?.capabilities.includes('append')) actions.append(
      action(model.visited.has(id) ? tr('已打卡', 'Visited') : tr('打卡', 'Check in'), 'Footprints', () => aiws.openVisit(id), 'checkin'))
    if (bindings.photos?.capabilities.includes('append')) actions.append(
      action(tr('照片', 'Photos'), 'ImagePlus', () => aiws.addPhotos(id), 'add-photos'))
    const more = action('', 'Ellipsis', () => options(row), 'more')
    more.setAttribute('aria-label', tr('更多活动操作', 'More actions'))
    actions.append(more)
    info.append(actions)
    return info
  }
  const target = id => scroll.querySelector('[data-id="' + CSS.escape(id) + '"] > .summary .main-button')
  function toggle(id) {
    if (expanded.has(id)) expanded.delete(id)
    else expanded.add(id)
    render()
    target(id)?.focus({ preventScroll: true })
    save()
  }
  function reveal(id) {
    if (!model?.visible.has(id)) { pending = id; return }
    pending = ''
    let row = model.visible.get(id)
    const ancestors = new Set()
    while (row && !ancestors.has(row.record_id)) {
      ancestors.add(row.record_id)
      expanded.add(row.record_id)
      row = model.visible.get(localId(row.values.parent, 'stops'))
    }
    render()
    const b = target(id)
    b?.scrollIntoView({ block: 'center' })
    if (b && !matchMedia('(prefers-reduced-motion: reduce)').matches) {
      b.animate([{ backgroundColor: '#e4f1eb' }, { backgroundColor: 'transparent' }], 1200)
    }
    save()
  }
  function render(top = scroll.scrollTop) {
    observer.disconnect()
    banner()
    const content = document.createDocumentFragment()
    for (const [day, items] of model.sections) {
      const { when, theme } = planDayInfo(model, day)
      if (model.day === 'all') {
        const date = el('h3', when + (model.days.number(day) != null && when !== day ? ' · ' + day : ''))
        date.className = theme
        content.append(date)
      }
      const route = planRoute(items, { ...model, icon: planIcon, open: expanded, detail, toggle, members: showMembers })
      route.classList.add(theme)
      content.append(route)
      observer.observe(route)
    }
    if (!model.visible.size) {
      const empty = el('div')
      empty.className = 'empty'
      empty.append(planIcon('Route'), el('b', tr('当天没有安排', 'No activities')))
      if (Object.entries(params).some(([k, v]) => k !== 'day' && v)) empty.append(
        button(tr('清除筛选', 'Clear filters'), () => aiws.params.reset(['group', 'member', 'route', 'tag', 'kind', 'activity'])))
      content.append(empty)
    }
    scroll.replaceChildren(content)
    scroll.scrollTop = top
  }
  function project(next, restore) {
    const { days, rows, routes, groups, fields, locations, roster } = model
    params = next
    model.day = days.key(params.day || 'all')
    model.route = routes.find(r => r.record_id === params.route)?.values
    const { visible, visits, colors } = planProjection(rows, params, routes, groups, fields, locations, roster, days)
    model.visits = context.phone && !context.reading ? Map.groupBy(visits, visit => visit.record) : undefined
    model.colors = colors
    model.visible = new Map(visible.map(r => [r.record_id, r]))
    model.sections = Map.groupBy(visible, r => days.key(r.values.date))
    const key = JSON.stringify(params)
    if (restore && restore.signature === key) for (const id of restore.expanded ?? []) expanded.add(id)
    const top = signature === key ? scroll.scrollTop : restore?.signature === key ? restore.top : 0
    signature = key
    if (pending && model.visible.has(pending)) reveal(pending)
    else render(top)
  }
  async function refresh() {
    if (!model) return
    const ticket = ++revision
    const [next, restore] = await Promise.all([aiws.params.get(), saved])
    if (ticket === revision) project(next, !signature && restore)
  }
  async function reload() {
    const ticket = ++sequence
    const optional = name => aiws.input(name).records().catch(() => [])
    try {
      const [table, stops, trip, choices, locations, roster, pointers, routes, acl, footprints, listing] = await Promise.all([
        read(source('stops').entity_id), aiws.input('stops').records({ dateField: 'date' }), optional('trip'), optional('choices'),
        optional('places'), optional('roster'), optional('current'), optional('routes'), aiws.groups().catch(() => ({ groups: [] })),
        optional('footprints'), aiws.input('photos').listing().catch(() => null),
      ])
      if (ticket !== sequence) return
      const summary = trip.find(r => r.record_id === 'summary')?.values || {}
      const rows = chosenRows(stops, choices)
      const days = planDays(stops, summary, table.base?.date, params?.day)
      const photos = new Map()
      for (const [name, file] of Object.entries(listing?.members || {}).sort((a, b) => Date.parse(b[1].added_at) - Date.parse(a[1].added_at))) {
        const id = localId(file.link?.item, 'stops')
        if (!id || file.kind !== 'file' || !/^(image|video)(\/|$)/.test(file.media || file.media_type || '')) continue
        if (!photos.has(id)) photos.set(id, [])
        photos.get(id).push(name)
      }
      const visited = new Set(footprints.filter(r => context.did && r.values.actor === context.did &&
        ['self', 'signed'].includes(r.values.attribution)).map(r => localId(r.values.item, 'stops')))
      team = acl
      allRows.set(source('current').entity_id, pointers)
      allRows.set(source('stops').entity_id, stops)
      allRows.set(source('roster').entity_id, roster)
      model = {
        rows, days, summary, routes, roster, locations, photos, visited, groups: acl.groups, fields: table.fields,
        base: table.base?.date || summary.start_date, zone: table.base?.tz || summary.timezone || 'UTC',
        byDay: Map.groupBy(rows, r => days.key(r.values.date)), places: new Map(locations.map(r => [r.record_id, r.values])),
        ...planMembers(roster, pointers, acl.groups, rows),
      }
      await refresh()
    } catch (e) {
      if (ticket !== sequence) return
      header.replaceChildren()
      scroll.replaceChildren(el('p', e.message), button(tr('重试', 'Retry'), reload))
    }
  }
  aiws.on('record', ({ record }) => reveal(record))
  aiws.params.watch(() => refresh().catch(error))
  for (const name of ['stops', 'trip', 'places', 'choices', 'routes', 'current', 'roster', 'footprints', 'photos']) aiws.watch(name, reload)
  reload().finally(() => aiws.ready())
}

if (cfg.mode === "plan" && !context.action) PlanController(); else if (aiws.context.config.mode === "bar" && !aiws.context.action) { (function(openDay){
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

})(openDay); } else { mount(); }