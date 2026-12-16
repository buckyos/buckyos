type Entity = { entity_id: string }
export type Ref = { entity_id: string; selector: { kind: 'table_record'; record_id: string } }
export type PlaceDetailConfig = {
  presenter?: Entity
  actions?: string[]
  images?: string[]
  overview?: { description?: string; attachments?: string[]; links?: string[] }
  cover?: string
  album?: { page: Entity; cell: Entity }
}
export type PlaceContext = {
  mapId: string
  place: Ref
  records: Ref[]
  routes: Ref[]
  focus?: Ref
  number?: number
  canCommit?: boolean
}
const icons = ['flag', 'flag-off', 'clipboard', 'check', 'star', 'plus', 'send'] as const
type PlaceIcon = typeof icons[number]
export type PlaceAction = {
  id: string; icon: PlaceIcon; label: string; order?: number; disabled?: boolean
  targets?: { label: string; record: Ref }[]
}
export type PlaceRow = {
  title: string; subtitle?: string; time?: string; record?: Ref; route?: Ref; active?: boolean
}
export type PlacePresentation = {
  titleLines?: string[]
  badge?: { text: string; color: string }
  cornerImage?: { stamp: true; angle?: number } | { field: string; angle?: number }
  actions?: PlaceAction[]
  tabs?: { id: string; title: string; rows: PlaceRow[] }[]
  photos?: string[]
  onMore?: boolean
}
export type PlaceActionEvent = { mapId: string; place: Ref; action: string; target?: Ref }

const field = { type: 'string', minLength: 1 }
const fields = { type: 'array', items: field, uniqueItems: true }
const entity = { type: 'object', properties: { entity_id: field }, required: ['entity_id'], additionalProperties: false }
export const MAP_PLACE_DETAIL_SCHEMA = {
  type: 'object', additionalProperties: false,
  properties: {
    presenter: { ...entity, title: 'HTML instance on the same canvas supplying details' },
    actions: { ...fields, title: 'Action IDs the presenter can offer' },
    images: { ...fields, title: 'Place image fields allowed in the title' },
    overview: {
      type: 'object', additionalProperties: false,
      properties: { description: field, attachments: fields, links: fields },
    },
    cover: { ...field, title: 'Cover image field' },
    album: {
      type: 'object', required: ['page', 'cell'], additionalProperties: false,
      properties: { page: entity, cell: entity },
    },
  },
}

const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const text = (v: unknown): v is string => typeof v === 'string' && !!v.trim()
const strings = (v: unknown) => Array.isArray(v) ? [...new Set(v.filter(text))] : undefined
const reference = (v: unknown) => object(v) && text(v.entity_id) && Object.keys(v).length === 1 ? { entity_id: v.entity_id } : undefined

export function placeDetailConfig(value: unknown): PlaceDetailConfig {
  if (!object(value)) return {}
  const overview = value.overview
  const page = object(value.album) && reference(value.album.page)
  const cell = object(value.album) && reference(value.album.cell)
  return {
    presenter: reference(value.presenter),
    actions: strings(value.actions),
    images: strings(value.images),
    cover: text(value.cover) ? value.cover : undefined,
    album: page && cell ? { page, cell } : undefined,
    overview: object(overview) ? {
      description: text(overview.description) ? overview.description : undefined,
      attachments: strings(overview.attachments),
      links: strings(overview.links),
    } : undefined,
  }
}

function references(refs: Ref[]) {
  const key = (entity: string, record: string) => JSON.stringify([entity, record])
  const allowed = new Map(refs.map(r => [key(r.entity_id, r.selector.record_id), r]))
  return (v: unknown) => {
    if (!object(v) || v.workspace_id != null || !text(v.entity_id) || !object(v.selector) ||
      v.selector.kind !== 'table_record' || !text(v.selector.record_id) ||
      v.version != null && (!object(v.version) || v.version.mode !== 'live_head')) return
    return allowed.get(key(v.entity_id, v.selector.record_id))
  }
}

export function placePresentation(raw: unknown, context: PlaceContext, config: PlaceDetailConfig): PlacePresentation {
  if (!object(raw)) throw new Error('Invalid place presentation')
  const result: PlacePresentation = {}
  const record = references([context.place, ...context.records])
  const route = references(context.routes)
  if (Array.isArray(raw.titleLines)) result.titleLines = raw.titleLines.filter(text).slice(0, 4).map(s => s.slice(0, 256))
  const badge = raw.badge
  if (object(badge) && text(badge.text) && text(badge.color) && /^#[\da-f]{6}$/i.test(badge.color)) {
    result.badge = { text: badge.text.slice(0, 8), color: badge.color }
  }
  const image = raw.cornerImage
  if (object(image)) {
    const angle = typeof image.angle === 'number' && Number.isFinite(image.angle) ? Math.max(-45, Math.min(45, image.angle)) : 0
    if (image.stamp === true) result.cornerImage = { stamp: true, angle }
    else if (text(image.field) && config.images?.includes(image.field)) result.cornerImage = { field: image.field, angle }
  }
  if (Array.isArray(raw.actions)) {
    const ids = new Set(config.actions)
    const actions: PlaceAction[] = []
    for (const a of raw.actions) {
      if (!object(a) || !text(a.id) || !ids.has(a.id) || !text(a.label) || !icons.includes(a.icon as PlaceIcon)) continue
      if (a.disabled !== undefined && typeof a.disabled !== 'boolean') continue
      const action: PlaceAction = { id: a.id, icon: a.icon as PlaceIcon, label: a.label.slice(0, 128), disabled: a.disabled === true }
      if (typeof a.order === 'number' && Number.isFinite(a.order)) action.order = a.order
      if (a.targets != null) {
        if (!Array.isArray(a.targets) || !a.targets.length) continue
        const seen = new Set<Ref>()
        action.targets = a.targets.flatMap(target => {
          if (!object(target) || !text(target.label)) return []
          const ref = record(target.record)
          if (!ref || seen.has(ref)) return []
          seen.add(ref)
          return [{ label: target.label.slice(0, 256), record: ref }]
        })
        if (action.targets.length !== a.targets.length) continue
      }
      ids.delete(a.id)
      actions.push(action)
    }
    result.actions = actions
  }
  if (Array.isArray(raw.tabs)) {
    const seen = new Set(['overview'])
    const tabs: NonNullable<PlacePresentation['tabs']> = []
    for (const tab of raw.tabs) {
      if (!object(tab) || !text(tab.id) || seen.has(tab.id) || !text(tab.title) || !Array.isArray(tab.rows)) continue
      const rows: PlaceRow[] = []
      for (const row of tab.rows) {
        if (!object(row) || !text(row.title)) continue
        const ref = record(row.record)
        const leg = route(row.route)
        if ((row.record != null && !ref) || (row.route != null && !leg)) continue
        rows.push({
          title: row.title.slice(0, 512), subtitle: text(row.subtitle) ? row.subtitle.slice(0, 1024) : undefined,
          time: text(row.time) ? row.time.slice(0, 128) : undefined, record: ref, route: leg, active: row.active === true,
        })
      }
      if (!rows.length) continue
      seen.add(tab.id)
      tabs.push({ id: tab.id, title: tab.title.slice(0, 64), rows })
    }
    result.tabs = tabs
  }
  result.photos = strings(raw.photos)
  if (config.album && raw.onMore === true) result.onMore = true
  return result
}

export function placeAction(context: PlaceContext, data: PlacePresentation, id: string, target?: Ref): PlaceActionEvent | undefined {
  const action = data.actions?.find(a => a.id === id && !a.disabled)
  if (!action) return
  const event: PlaceActionEvent = { mapId: context.mapId, place: context.place, action: id }
  if (!action.targets) return target ? undefined : event
  const ref = references(action.targets.map(t => t.record))(target)
  if (ref) return { ...event, target: ref }
}
