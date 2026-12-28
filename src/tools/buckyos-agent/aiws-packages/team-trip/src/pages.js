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
    const note = await aiws.read(e.entity_id).catch(() => null)
    if (!note || note.scope === 'personal') continue
    const { content } = note
    const id = recordAt(content.payload.target, source('stops').entity_id)
    if (id && content.payload.kind === 'note') result.push({ entity_id: e.entity_id, id })
  }
  return result
}
const handbookRevision = (rows, day, date) => keyFor('guide', rows.filter(r =>
  r.values.date === day || date && r.values.date === date).map(r => [r.record_id, r.rev, r.values.chosen]))
function handbookBody(day, trip, rows, alternatives, locations, roster = []) {
  const date = resolveRelDate(day, { base: { date: trip.start_date } })
  const template = guideTemplate(trip.handbook)
  const selected = chosenRows(rows, alternatives).filter(r => r.values.date === day || date && r.values.date === date)
  const places = new Map(locations.map(r => [r.record_id, r.values]))
  const travellers = new Map(roster.flatMap(({ values: v }) => [v.did, v.user_id].filter(Boolean).map(id => [id, v.title])))
  const ids = new Set()
  const period = { morning: tr('上午', 'Morning'), noon: tr('中午', 'Noon'), afternoon: tr('下午', 'Afternoon'),
    evening: tr('傍晚', 'Evening'), night: tr('夜间', 'Night') }
  const activities = selected.map(({ values: v }) => {
    const here = localId(v.origin || v.place || v.effective_place, 'places')
    const there = localId(v.destination, 'places')
    for (const id of [here, there]) if (places.has(id)) ids.add(id)
    const start = places.get(here)
    const finish = places.get(there)
    const when = v.time ? [v.time, v.start_tz].filter(Boolean).join(' ') : period[v.period]
    const route = [start?.title, finish?.title].filter(Boolean).join(' → ')
    const who = v.audience === 'members' ? [...strings(v.group_ids).map(id => groupLabel(team.groups, id)),
      v.member_names || strings(v.members).map(id => travellers.get(id) || id).join(', ')].filter(Boolean).join(' · ') :
      v.audience === 'pending' ? tr('参与人待定', 'Participants TBD') : ''
    const heading = [...new Set([when, v.title, route, v.location_text, who].filter(Boolean))].join(' · ')
    const detail = [start?.address || v.place_address, v.method, v.note].filter(Boolean).join(' · ')
    return { title: v.title, priority: ['wake', 'meeting'].includes(v.kind), text: [heading, detail].filter(Boolean).join('\n') }
  })
  const blocks = []
  const paragraph = (id, text, size = 'm', color) => {
    if (text) blocks.push({ id, text, payload: { view: { type: 'richtext' },
      config: { text_size: size, ...(color ? { text_color: color } : {}) } } })
  }
  const priority = activities.filter(a => a.priority).map(a => a.text)
  paragraph('reminder', [tr('请先看', 'Before you go'), ...priority, template.reminder].filter(Boolean).join('\n'), 'l', '#aa451a')
  const summary = () => paragraph('overview', activities.length
    ? tr('今日安排　', 'Today · ') + activities.map(a => a.title).join(' → ') : tr('今天尚未安排行程。', 'No scheduled activities.'))
  if (template.order !== 'timeline') summary()
  activities.forEach((a, i) => paragraph('activity-' + i, a.text, 'l'))
  if (template.order === 'timeline') summary()
  if (template.checklist) paragraph('checklist', tr('出门前再看一眼　', 'Final check · ') + template.checklist, 'm', '#126855')
  return { blocks, locations: [...ids], records: new Set(selected.map(r => r.record_id)),
    snapshot: { date, version: handbookRevision(rows, day, date), template } }
}
async function pageSpec(day) {
  const memory = day == null
  const seed = pageId(day)
  const title = memory ? t('memoryPage') : 'Day ' + day + tr(' · 每日手册', ' · Handbook')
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
    const [stops, alternatives, locations, roster] = await Promise.all([aiws.input('stops').records({ dateField: 'date' }),
      aiws.input('choices').records(), aiws.input('places').records(),
      bindings.roster?.capabilities?.includes('read') ? aiws.input('roster').records() : []])
    const guide = handbookBody(value, summary?.values || {}, stops, alternatives, locations, roster)
    blocks[0].payload.config.handbook = guide.snapshot
    blocks.push(...guide.blocks)
    cell('guide', 'html', null, { title: tr('插图与地点资料', 'Pictures & place guides'), config: {
      mode: 'handbook', locations: guide.locations, notes: guide.snapshot.template.notes, images: guide.snapshot.template.images,
    } })
    config.toolbar = structuredClone(cfg.toolbar)
    config.toolbar.zones.quick.selection.value = value
    cell('plan', 'table', 'stops', { title, sorts: [{ field_id: 'date', direction: 'asc' }], bindings: { ...visit, footprints: source('footprints'), choices: source('choices') },
      config: { layout: 'cards', tree_date_field: 'date', fixed_day: day, stop_fields: cfg.stop_fields, item_fields: cfg.visit_fields,
        card: { mode: 'timeline', style: 'cover', title: 'title', time: 'time', period: 'period', place: 'effective_place', location: 'location_text', summary: 'note', action: 'open', status: 'kind',
          thumbnail: 'place_cover',
          appearance: { accent: { field_id: 'period' }, heading: { field_id: 'period', cases: { evening: 'serif', night: 'serif' }, default: 'sans' }, radius: 14 } } },
      fields: ['title', 'date', 'time', 'period', 'duration_min', 'kind', 'place', 'effective_place', 'origin', 'destination', 'place_cover', 'location_text', 'members', 'choice', 'note', 'group_ids'].map(field_id => ({ field_id })),
      filter: { op: 'and', args: [cfg.active, { op: 'cmp', field_id: 'date', operator: 'eq', value }] } })
    const records = guide.records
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
