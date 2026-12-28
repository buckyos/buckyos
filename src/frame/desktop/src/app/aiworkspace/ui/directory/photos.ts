import type { Json } from '../../api/types'
import type { Entry, FileMember, PhotoRow, Rating } from './model'

export type Photo = Extract<Entry, { kind: 'file' }>
export type Layout = 'list' | 'grid' | 'photos'
export type Preset = {
  id: string; name: string; filter?: Json; layout?: Layout; sort?: 'name' | 'captured' | 'added' | 'rating'
  desc?: boolean; group?: 'none' | 'day' | 'place' | 'added_by'; size?: 's' | 'm' | 'l'
}
export type Picked = { object_id: string; group: string; manual: boolean; note?: string; frame?: string }
export type MobileAlbumConfig = { hero?: string; title_field?: string; end_field?: string; wall?: { entity_id: string } }
export type PhotoConfig = Partial<Preset> & {
  mobile_album?: MobileAlbumConfig
  wall_excluded?: string[]
  accept?: 'media' | 'any'; mode?: 'wall' | 'all'; preset?: string; presets?: Preset[]
  wall_groups?: Record<string, 'day' | 'place'>
  wall?: boolean; curated?: boolean; wall_group?: 'day' | 'place'; target?: number; wall_sort?: 'total' | 'avg' | 'mine'; wall_filter?: Json
  caption?: 'day_place' | 'place' | 'date' | 'none'; background?: string; frame?: string; picks?: Picked[]
  tz?: string; fixed_day?: number | { $param: string }
  item_fields?: Record<string, string>; place_fields?: Record<string, string>; footprint_fields?: Record<string, string>
  base_date?: Json; params?: Json; source?: { cell_id: string }; titles?: Record<string,string>
}
export function targetOf(config: PhotoConfig) {
  return Math.min(1000, Math.max(1, Math.trunc(Number(config.target) || 8)))
}
export function groupOf(m: FileMember, config: PhotoConfig) {
  return (config.wall_group === 'day' ? m.captured_date : m.place) ?? ''
}
export function keep(picks: Picked[], item: Picked, target: number) {
  const existing = picks.find((p) => p.object_id === item.object_id)
  if (existing) return picks.map((p) => p === existing ? { ...p, ...item, manual: true } : p)
  const group = picks.filter((p) => p.group === item.group)
  const last = group.length >= target ? group.filter((p) => !p.manual).at(-1) : undefined
  return [...picks.filter((p) => p !== last), { ...item, manual: true }]
}
export function fill(picks: Picked[], ranked: { object_id: string; group: string }[], target: number, excluded?: string[]) {
  const out = picks.filter((p) => p.manual || p.note)
  const seen = new Set(out.map((p) => p.object_id))
  if (Array.isArray(excluded)) for (const id of excluded) seen.add(id)
  const counts = new Map<string,number>()
  const count = (key: string) => counts.get(key) ?? 0
  for (const p of out) counts.set(p.group, count(p.group) + 1)
  const frames = new Map(picks.map((p) => [p.object_id,p.frame]))
  for (const p of ranked) {
    if (seen.has(p.object_id) || count(p.group) >= target) continue
    seen.add(p.object_id)
    counts.set(p.group, count(p.group) + 1)
    const frame = frames.get(p.object_id)
    out.push({ object_id: p.object_id, group: p.group, manual: false, ...(frame ? { frame } : {}) })
  }
  return out
}
export function tilt(id: string) {
  let h = 0
  for (const c of id) h = (Math.imul(h,31) + c.charCodeAt(0)) | 0
  return (Math.abs(h) % 81) / 10 - 4
}
export function summary(rating: Rating, who: string, value: number | null): Rating {
  const by = { ...rating.by }
  const total = rating.total + (value ?? 3) - (by[who] ?? 3)
  if (value === null) delete by[who]
  else by[who] = value
  const scores = Object.values(by)
  return { by, total, mine: value, count: scores.length, avg: scores.length ? scores.reduce((a,b) => a+b,0) / scores.length : null }
}
export function album(entries: Entry[], config: PhotoConfig, wall: boolean, places: PhotoRow[]) {
  const files = entries.filter((e): e is Photo => e.kind === 'file')
  const photos = config.layout === 'photos'
  const sort = config.sort ?? (photos ? 'captured' : 'name')
  const group = config.group ?? (photos ? 'day' : 'none')
  const value = (e: Photo) => sort === 'rating' ? e.member.rating?.total : sort === 'captured' ? e.member.captured_local : e.member.added_at
  if (sort !== 'name') files.sort((a,b) => {
    const x = value(a), y = value(b)
    if (x == null || y == null) return x == null ? y == null ? 0 : 1 : -1
    return (x < y ? -1 : x > y ? 1 : 0) * (config.desc ? -1 : 1)
  })
  else if (config.desc) files.reverse()
  const groups = new Map<string,Photo[]>()
  for (const file of files) {
    const key = wall ? groupOf(file.member,config) : group === 'added_by' ? file.member.added_by : group === 'day' ? file.member.captured_date : group === 'place' ? file.member.place : ''
    const items = groups.get(key ?? '') ?? []
    items.push(file)
    groups.set(key ?? '',items)
  }
  const ordered = [...groups]
  const index = new Map(places.map(p => [p.record_id, p.values]))
  ordered.sort(([a],[b]) => {
    if (!a || !b) return a ? -1 : b ? 1 : 0
    if (wall ? config.wall_group !== 'day' : group === 'place') {
      const x = index.get(a), y = index.get(b)
      return (x?.day ?? Infinity) - (y?.day ?? Infinity) || String(x?.order ?? '').localeCompare(String(y?.order ?? '')) || a.localeCompare(b)
    }
    return a.localeCompare(b) * (config.desc && group === 'day' ? -1 : 1)
  })
  return ordered
}

export type AlbumPreferences = {
  group?: 'place' | 'day'
  mode?: 'wall' | 'all'
  uploader?: string
  favorites?: boolean
  banner?: boolean
  background?: string
}

export function albumPhotos(photos: Photo[], view: AlbumPreferences, favorites: ReadonlySet<string>, station?: string) {
  return photos.filter(({ member: m }) => (station === undefined || (m.place ?? '') === station)
    && (!view.uploader || m.added_by === view.uploader) && (!view.favorites || favorites.has(m.object_id)))
}

export function wallPicks(photos: Photo[], config: PhotoConfig, matches?: ReadonlySet<string>) {
  const byId = new Map(photos.map(p => [p.member.object_id, p]))
  const stored = (Array.isArray(config.picks) ? config.picks : []).flatMap(p => {
    const file = byId.get(p?.object_id)
    return file ? [{ ...p, group: file.member.place ?? '' }] : []
  })
  const score = (p: Photo) => p.member.rating?.[config.wall_sort ?? 'total'] ?? 0
  const ranked = photos.filter(p => !matches || matches.has(p.key))
    .sort((a,b) => score(b) - score(a) || a.member.object_id.localeCompare(b.member.object_id))
    .map(p => ({ object_id: p.member.object_id, group: p.member.place ?? '' }))
  return fill(stored, ranked, targetOf({ target: config.target ?? 3 }), config.wall_excluded)
}

export const photoLabels: Record<string, string> = {
  mobile_album: 'aiworkspace.directory.album.config',
  wall: 'aiworkspace.directory.photo.wall',
  all: 'aiworkspace.directory.photo.all',
  list: 'aiworkspace.directory.photo.list',
  grid: 'aiworkspace.directory.photo.grid',
  photos: 'aiworkspace.directory.photo.photos',
  day: 'aiworkspace.directory.photo.day',
  added_by: 'aiworkspace.directory.photo.added_by',
  mine: 'aiworkspace.directory.photo.mine',
  none: 'aiworkspace.directory.photo.none',
  noDate: 'aiworkspace.directory.photo.noDate',
  other: 'aiworkspace.directory.photo.other',
  rating: 'aiworkspace.directory.photo.rating',
  everyone: 'aiworkspace.directory.photo.everyone',
  camera: 'aiworkspace.directory.photo.camera',
  library: 'aiworkspace.directory.photo.library',
  upload: 'aiworkspace.directory.photo.upload',
  added: 'aiworkspace.directory.photo.added',
  inferred: 'aiworkspace.directory.photo.inferred',
  captured: 'aiworkspace.directory.photo.captured',
  name: 'aiworkspace.directory.photo.name',
  layout: 'aiworkspace.directory.photo.layout',
  sort: 'aiworkspace.directory.photo.sort',
  group: 'aiworkspace.directory.photo.group',
  desc: 'aiworkspace.directory.photo.desc',
  size: 'aiworkspace.directory.photo.size',
  s: 'aiworkspace.directory.photo.s',
  m: 'aiworkspace.directory.photo.m',
  l: 'aiworkspace.directory.photo.l',
  media: 'aiworkspace.directory.photo.media',
  any: 'aiworkspace.directory.photo.any',
  accept: 'aiworkspace.directory.photo.accept',
  reset: 'aiworkspace.directory.photo.reset',
  presets: 'aiworkspace.directory.photo.presets',
  preset: 'aiworkspace.directory.photo.preset',
  mode: 'aiworkspace.directory.photo.mode',
  wall_group: 'aiworkspace.directory.photo.wall_group',
  target: 'aiworkspace.directory.photo.target',
  wall_sort: 'aiworkspace.directory.photo.wall_sort',
  wall_filter: 'aiworkspace.directory.photo.wall_filter',
  total: 'aiworkspace.directory.photo.total',
  avg: 'aiworkspace.directory.photo.avg',
  personal: 'aiworkspace.directory.photo.personal',
  place: 'aiworkspace.directory.photo.place',
  item: 'aiworkspace.directory.photo.item',
  time: 'aiworkspace.directory.photo.time',
  shift: 'aiworkspace.directory.photo.shift',
  date: 'aiworkspace.directory.photo.date',
  sameCamera: 'aiworkspace.directory.photo.sameCamera',
  sameUploader: 'aiworkspace.directory.photo.sameUploader',
  selection: 'aiworkspace.directory.photo.selection',
  bind: 'aiworkspace.directory.photo.bind',
  source: 'aiworkspace.directory.photo.source',
  pin: 'aiworkspace.directory.photo.pin',
  pinned: 'aiworkspace.directory.photo.pinned',
  unpinned: 'aiworkspace.directory.photo.unpinned',
  unpin: 'aiworkspace.directory.photo.unpin',
  manual: 'aiworkspace.directory.photo.manual',
  auto: 'aiworkspace.directory.photo.auto',
  keep: 'aiworkspace.directory.photo.keep',
  fill: 'aiworkspace.directory.photo.fill',
  add: 'aiworkspace.directory.photo.add',
  note: 'aiworkspace.directory.photo.note',
  style: 'aiworkspace.directory.photo.style',
  background: 'aiworkspace.directory.photo.background',
  frame: 'aiworkspace.directory.photo.frame',
  default: 'aiworkspace.directory.photo.default',
  cork: 'aiworkspace.directory.photo.cork',
  linen: 'aiworkspace.directory.photo.linen',
  slate: 'aiworkspace.directory.photo.slate',
  instant: 'aiworkspace.directory.photo.instant',
  dark: 'aiworkspace.directory.photo.dark',
  plain: 'aiworkspace.directory.photo.plain',
  caption: 'aiworkspace.directory.photo.caption',
  day_place: 'aiworkspace.directory.photo.day_place',
  noMatch: 'aiworkspace.directory.photo.noMatch',
  copy: 'aiworkspace.directory.photo.copy',
  canvas: 'aiworkspace.directory.photo.canvas',
  location: 'aiworkspace.directory.photo.location',
  save: 'aiworkspace.directory.photo.save',
  confirm: 'aiworkspace.directory.photo.confirm',
  places: 'aiworkspace.directory.photo.places',
  items: 'aiworkspace.directory.photo.items',
}

export type PhotoFilters = Partial<Record<'place' | 'camera' | 'added_by' | 'captured_date' | 'rating.mine' | 'rating.avg', string>>

export function photoFilter(preset: Json | undefined, values: PhotoFilters, day?: number | null, items?: string[]) {
  const terms: Json[] = preset ? [preset] : []
  for (const [field_id, value] of Object.entries(values)) {
    if (!value) continue
    const rating = field_id === 'rating.mine' || field_id === 'rating.avg'
    terms.push({ op: 'cmp', field_id, operator: rating ? 'gt' : 'eq', value: rating ? Number(value) : value })
  }
  if (day !== undefined) {
    const capture = day === null ? { op: 'cmp', field_id: 'day', operator: 'is_empty' }
      : { op: 'cmp', field_id: 'day', operator: 'eq', value: { $param: 'day' } }
    terms.push(items ? { op: 'or', args: [
      { op: 'cmp', field_id: 'item', operator: 'in', value: items },
      { op: 'and', args: [{ op: 'cmp', field_id: 'item', operator: 'is_empty' }, capture] },
    ] } as Json : capture as Json)
  }
  return terms.length > 1 ? { op: 'and', args: terms } : terms[0]
}

/** Explicit visits win over inferred places and capture dates. */
export function linkedPhotos(members: Record<string, import('./model').DirectoryMember>, targets: ReadonlyMap<string, string>,
  places: string | null, limit: number, day = 'all', counts?: Map<string, number>) {
  type File = { key: string; name: string; member: FileMember }
  const groups = new Map<string, File[]>()
  for (const [key, member] of Object.entries(members)) {
    if (member.kind !== 'file') continue
    const byDate = day === 'all' || (day === 'none' ? member.day == null : day === 'D' + member.day)
    const group = member.item ? targets.get(member.item) : byDate && places && member.place ? places + '/' + member.place : null
    if (!group) continue
    if (counts) counts.set(group, (counts.get(group) ?? 0) + 1)
    const list = groups.get(group) ?? []
    list.push({ key, name: key.split('/').at(-1) ?? key, member })
    list.sort((a, b) => Number(!!b.member.link?.item) - Number(!!a.member.link?.item) || (b.member.rating?.total ?? 0) - (a.member.rating?.total ?? 0) || a.key.localeCompare(b.key))
    if (list.length > limit) list.pop()
    groups.set(group, list)
  }
  return groups
}
