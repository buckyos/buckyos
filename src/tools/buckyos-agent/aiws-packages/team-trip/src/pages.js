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
