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
