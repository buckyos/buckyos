/* The data side of the scene-template wizard (sceneWizard.tsx): JSON Pointers over the entered data, the part of the
 * template's schema a pointer names, what a schema is shown as, and the wizard's steps. No React here, so the wizard
 * module exports only its component. */

import type { Json, SceneWizardStep, TemplateSchemaInfo } from '../../api/types'

export type Schema = Record<string, Json>
export type JsonObject = { [key: string]: Json }
const OFFICIAL = 'https://ndn.buckyos.org/schemas/'

// ---- JSON Pointers over the data

export const tokens = (pointer: string) => pointer.split('/').slice(1).map((t) => t.replace(/~1/g, '/').replace(/~0/g, '~'))
export const escapeToken = (t: string) => t.replace(/~/g, '~0').replace(/\//g, '~1')
export const isObject = (v: Json | undefined): v is JsonObject => !!v && typeof v === 'object' && !Array.isArray(v)

export function getAt(data: Json | undefined, pointer: string): Json | undefined {
  let cur = data
  for (const t of tokens(pointer)) {
    if (Array.isArray(cur)) cur = cur[Number(t)]
    else if (isObject(cur)) cur = cur[t]
    else return undefined
  }
  return cur
}

/** `data` with `value` at `pointer` (created on the way); an empty text or `undefined` removes the property, so a
 * cleared field reads as missing rather than as an empty text. */
export function setAt(data: Json | undefined, pointer: string, value: Json | undefined): Json {
  const path = tokens(pointer)
  if (path.length === 0) return value ?? {}
  const [head, ...rest] = path
  const restPointer = rest.length ? `/${rest.map(escapeToken).join('/')}` : ''
  if (Array.isArray(data)) {
    const next = [...data]
    const i = Number(head)
    next[i] = rest.length ? setAt(next[i], restPointer, value) : (value ?? null)
    return next
  }
  const obj: JsonObject = isObject(data) ? { ...data } : {}
  const inner = rest.length ? setAt(obj[head], restPointer, value) : value
  if (inner === undefined || inner === '') delete obj[head]
  else obj[head] = inner
  return obj
}

export function setObjectField(data: JsonObject, key: string, value: string): JsonObject | undefined {
  const next = setAt(data, `/${escapeToken(key)}`, value) as JsonObject
  return Object.keys(next).length ? next : undefined
}

/** `{ allOf: [one], title }` (a `$ref` with annotations beside it) read as `one` with the annotations over it; the
 * service answers it folded already. */
export function norm(s: Schema): Schema {
  const all = s.allOf
  if (!Array.isArray(all) || all.length !== 1 || !isObject(all[0])) return s
  const rest: Schema = { ...s }
  delete rest.allOf
  return { ...norm(all[0] as Schema), ...rest }
}

/** The part of the (dereferenced) schema that describes `pointer`. */
export function schemaAt(schema: Schema, pointer: string): Schema | null {
  let cur: Schema | null = norm(schema)
  for (const t of tokens(pointer)) {
    if (!cur) return null
    const props = cur.properties as Record<string, Schema> | undefined
    if (props && isObject(props as Json) && props[t]) cur = norm(props[t])
    else if (cur.items && /^\d+$/.test(t)) cur = norm(cur.items as Schema)
    else return null
  }
  return cur
}

// ---- what a schema is shown as

export type Kind = 'party' | 'date-range' | 'place' | 'object' | 'array' | 'enum' | 'date' | 'number' | 'boolean' | 'longtext' | 'text'

const hasProps = (s: Schema, ...names: string[]) => isObject(s.properties) && names.every((n) => n in (s.properties as JsonObject))

/** An object's properties in a reading order: the required ones as `required` lists them, then the others (the service
 * answers a schema with its keys sorted). */
export function orderedProperties(s: Schema): [string, Schema][] {
  const props = (isObject(s.properties) ? s.properties : {}) as Record<string, Schema>
  const required = (Array.isArray(s.required) ? s.required : []).filter((k): k is string => typeof k === 'string' && k in props)
  return [...required.map((k) => [k, props[k]] as [string, Schema]), ...Object.entries(props).filter(([k]) => !required.includes(k))]
}

export function kindOf(schema: Schema): Kind {
  const s = norm(schema)
  const id = typeof s.$id === 'string' ? s.$id : ''
  if (id.startsWith(`${OFFICIAL}party/`) || hasProps(s, 'name', 'did', 'user_id')) return 'party'
  if (id.startsWith(`${OFFICIAL}date-range/`) || hasProps(s, 'start_date', 'end_date')) return 'date-range'
  if (id.startsWith(`${OFFICIAL}place/`) || hasProps(s, 'name', 'address', 'geo')) return 'place'
  if (Array.isArray(s.enum)) return 'enum'
  const type = Array.isArray(s.type) ? s.type.find((t) => t !== 'null') : s.type
  if (type === 'array') return 'array'
  if (type === 'object' || isObject(s.properties)) return 'object'
  if (type === 'number' || type === 'integer') return 'number'
  if (type === 'boolean') return 'boolean'
  if (s.format === 'date') return 'date'
  if (typeof s.maxLength === 'number' && s.maxLength > 300) return 'longtext'
  return 'text'
}

/** The steps: the template's own, else one per top-level property. */
export function stepsOf(info: TemplateSchemaInfo): SceneWizardStep[] {
  const own = info.data?.wizard?.steps
  if (own?.length) return own
  return orderedProperties((info.schema?.dereferenced ?? {}) as Schema).map(([key, s]) => ({ title: typeof s.title === 'string' ? s.title : key, fields: [`/${escapeToken(key)}`] }))
}
