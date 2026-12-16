/* What the Workspace takes when its user shares something with BuckyOS from another App: `config.share_targets` of the
 * root. The service reads the same entries (`aiworkspace-store` share_targets.rs) and passes over what is not one. */

import { PLACE_SCHEMA, type ContentSelector, type ShareItem } from 'buckyos/content'
import type { EntityEnvelope, FieldDef, Json, ShareTarget, WorkspaceSettings } from '../../api/types'
import { perWorkspace, Emitter } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'
import { inputOf } from '../table/model'
import { UNSET } from '../values'

export const MAX_SHARE_TARGETS = 8
export const MAX_SHARE_TITLE = 80
const FOOTPRINT_SCHEMA = 'buckyos.footprint@1'

/** The parts of a shared item a table's fields can be filled from. */
export const SHARE_PARTS = {
  title: '/title', url: '/url', note: '/text', text: '/text', name: '/data/value/name', address: '/data/value/address', lat: '/data/value/geo/lat', lon: '/data/value/geo/lon',
} as const
export type SharePart = keyof typeof SHARE_PARTS

/** The kinds of content a manager chooses from; an Agent or a template may write other selectors. */
export const SHARE_KINDS = {
  link: { to: 'table', selectors: [{ mime: 'text/uri-list' }], parts: ['title', 'url', 'note'] },
  place: { to: 'table', selectors: [{ schema: PLACE_SCHEMA }], parts: ['name', 'address', 'lat', 'lon', 'url'] },
  text: { to: 'table', selectors: [{ mime: 'text/plain' }], parts: ['text'] },
  media: { to: 'directory', selectors: [{ mime: ['image/*', 'video/*'] }], parts: [] },
  file: { to: 'directory', selectors: [{ objType: 'cyfile' }], parts: [] },
} as const satisfies Record<string, { to: ShareTarget['to']; selectors: ContentSelector[]; parts: readonly SharePart[] }>
export type ShareKind = keyof typeof SHARE_KINDS

export const kindOf = (target: ShareTarget): ShareKind | null =>
  (Object.keys(SHARE_KINDS) as ShareKind[]).find((kind) => SHARE_KINDS[kind].to === target.to && JSON.stringify(SHARE_KINDS[kind].selectors) === JSON.stringify(target.selectors)) ?? null

export function shareTargetsOf(settings: WorkspaceSettings): ShareTarget[] {
  const ids = new Set<string>()
  return (Array.isArray(settings.share_targets) ? settings.share_targets as unknown as ShareTarget[] : []).filter((target) => {
    if (!target || typeof target !== 'object' || typeof target.id !== 'string' || typeof target.title !== 'string' || !Array.isArray(target.selectors) || typeof target.target?.entity_id !== 'string') return false
    if ((target.to !== 'table' || !target.fields) && target.to !== 'directory') return false
    return !ids.has(target.id) && Boolean(ids.add(target.id))
  }).slice(0, MAX_SHARE_TARGETS)
}

/** Whether what is shared can be added to it at all; a table without rows of its own shows itself only when read. */
export function takesContent(entity: EntityEnvelope | undefined, to: ShareTarget['to']): entity is EntityEnvelope {
  if (!entity || entity.deleted || entity.source || entity.scope !== 'shared') return false
  return to === 'table' ? entity.type_id === 'buckyos.table-source' && entity.schema_id !== FOOTPRINT_SCHEMA : entity.type_id === 'buckyos.dir'
}

const NAMES: Record<SharePart, { id: RegExp; name: RegExp; type: FieldDef['type'] }> = {
  title: { id: /^title$/, name: /title|name|标题|名称/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  name: { id: /^title$/, name: /title|name|标题|名称/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  text: { id: /^(?:text|note|title)$/, name: /text|note|content|内容|正文|备注/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  url: { id: /^(?:url|link)$/, name: /url|link|链接|网址/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  note: { id: /^note$/, name: /note|comment|备注|说明/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  address: { id: /^address$/, name: /address|地址/i, type: 'text' }, // i18n-exempt: recognises the field names people write
  lat: { id: /^lat$/, name: /latitude|纬度/i, type: 'number' }, // i18n-exempt: recognises the field names people write
  lon: { id: /^lon$/, name: /longitude|经度/i, type: 'number' }, // i18n-exempt: recognises the field names people write
}

export const fieldsFor = (part: SharePart, fields: readonly FieldDef[]): FieldDef[] => fields.filter((field) => field.type === NAMES[part].type && !field.submitter)

/** The field each part goes to, as the table's own names say (a standard table's all do); the title takes the table's
 * title field. */
export function guessFields(kind: ShareKind, fields: readonly FieldDef[], titleField: string | undefined): Partial<Record<SharePart, string>> {
  const out: Partial<Record<SharePart, string>> = {}
  const used = new Set<string>()
  for (const part of SHARE_KINDS[kind].parts) {
    const free = fieldsFor(part, fields).filter((field) => !used.has(field.field_id))
    const found = free.find((field) => NAMES[part].id.test(field.field_id)) ?? free.find((field) => NAMES[part].name.test(field.name))
      ?? (part === 'title' || part === 'name' || part === 'text' ? free.find((field) => field.field_id === titleField) : undefined)
    if (found) { out[part] = found.field_id; used.add(found.field_id) }
  }
  return out
}

function valueAt(item: ShareItem, pointer: string): unknown {
  let at: unknown = item
  for (const step of pointer.split('/').slice(1)) {
    const key = step.replace(/~1/g, '/').replace(/~0/g, '~')
    if (!at || typeof at !== 'object' || !Object.hasOwn(at, key)) return undefined
    at = (at as Record<string, unknown>)[key]
  }
  return typeof at === 'function' ? undefined : at
}

function valueFor(field: FieldDef, value: unknown): Json | undefined {
  if (value === undefined || value === null || value === '') return undefined
  if (field.type === 'json') return value as Json
  if (typeof value === 'object') return undefined
  if (field.type === 'text') return String(value)
  if (typeof value !== 'string') return value as Json
  if (field.type === 'multi_select') return [value]
  if (field.type === 'object_ref' || field.type === 'person') return undefined
  const parsed = inputOf(field, value)
  return parsed.ok && parsed.value !== UNSET ? parsed.value : undefined
}

/** The values the entry gives a row for `item`; a part the item has not is left out. */
export function sharedValues(target: ShareTarget, item: ShareItem, fields: readonly FieldDef[]): Record<string, Json> {
  const values: Record<string, Json> = {}
  for (const [id, from] of Object.entries(target.fields ?? {})) {
    const field = fields.find((f) => f.field_id === id)
    const value = field && !field.submitter ? valueFor(field, typeof from === 'string' ? valueAt(item, from) : from.const) : undefined
    if (value !== undefined) values[id] = value
  }
  return values
}

export const fieldOfPart = (target: ShareTarget, part: SharePart): string | undefined =>
  Object.entries(target.fields ?? {}).find(([, from]) => from === SHARE_PARTS[part])?.[0]

// ---- "工作区 ▸ 接收分享…" asks the shell's host to open the dialog

const requests = perWorkspace(() => new Emitter())

export function requestShareTargets(store: WorkspaceStore): void {
  requests(store).emit()
}

export function onShareTargets(store: WorkspaceStore, listener: () => void): () => void {
  return requests(store).subscribe(listener)
}
