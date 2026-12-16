import { cardRoles, type CardFields } from './cards.ts'
import { bindRoles, type FieldLike, type RoleSpec } from './tabledefs.ts'

export const CARD_TAGS: readonly string[] = [
  'article', 'section', 'header', 'footer', 'div', 'span', 'p', 'h2', 'h3', 'h4', 'strong', 'b', 'em', 'i', 'small', 'time', 'ul', 'ol', 'li', 'br', 'hr',
]
export const CARD_ACTIONS: readonly string[] = ['more', 'fold', 'open']
export const MAX_CARD_SOURCE = 32768
export type CardInput = { row: Record<string, unknown>; isChild: boolean; depth: number; hasChildren: boolean; folded: boolean }
export type CardNode = string | { tag: string; className?: string; name?: string; prefix?: string; children?: CardNode[] }
export type CardArtifact = { version: 1; sourceHash: string; ops: unknown }
export type CardProgram = { artifact?: CardArtifact; roles: Record<string, RoleSpec>; source: string; css: string }

const object = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const roleName = /^[a-zA-Z][a-zA-Z0-9_]{0,47}$/
const strings = (v: unknown): v is string[] => Array.isArray(v) && v.every(t => typeof t === 'string')

export function cardManifest(text: string): Record<string, unknown> | null {
  if (!text.trimStart().startsWith('{')) return null
  try {
    const manifest: unknown = JSON.parse(text)
    return object(manifest) && Object.hasOwn(manifest, 'card_renderer') ? manifest : null
  } catch { return null }
}

export function cardProgram(def: { kind: string; trusted?: unknown; html?: { html: string; api_version?: number; js?: string; css?: string } }): CardProgram {
  const manifest = def.html && cardManifest(def.html.html)
  if (def.kind !== 'html' || !def.html || !manifest) throw new Error('card.json · missing card_renderer')
  if (def.trusted !== true && !(object(def.trusted) && typeof def.trusted.by === 'string' && typeof def.trusted.rev === 'number')) throw new Error('Untrusted definition')
  if (manifest.card_renderer !== 1 || def.html.api_version !== 8) throw new Error('card.json · unsupported version')
  const roles = manifest.roles ?? {}
  if (!object(roles) || Object.keys(roles).length > 16) throw new Error('card.json · roles')
  for (const [key, spec] of Object.entries(roles)) {
    if (!roleName.test(key) || key in Object.prototype || (cardRoles as string[]).includes(key) ||
      !object(spec) || !strings(spec.types) || !spec.types.length ||
      (spec.options !== undefined && !strings(spec.options)) ||
      (spec.required !== undefined && typeof spec.required !== 'boolean') ||
      (spec.ref_purpose !== undefined && typeof spec.ref_purpose !== 'string')) throw new Error('card.json · roles.' + key)
  }
  const source = def.html.js
  if (!source || source.length > MAX_CARD_SOURCE) throw new Error('render.jsx · missing or too large')
  const program: CardProgram = { roles: roles as Record<string, RoleSpec>, source, css: def.html.css ?? '' }
  const artifact = manifest.program
  if (artifact !== undefined) {
    if (!object(artifact) || artifact.version !== 1 || typeof artifact.sourceHash !== 'string' ||
        !/^[0-9a-f]{64}$/.test(artifact.sourceHash) || !Object.hasOwn(artifact, 'ops')) throw new Error('card.json · invalid program')
    program.artifact = { version: 1, sourceHash: artifact.sourceHash, ops: artifact.ops }
  }
  return program
}

export function rendererRoles<F extends FieldLike>(fields: CardFields<F>, visible: readonly F[], specs: CardProgram['roles']) {
  const roles: Record<string, F> = Object.create(null)
  for (const name of cardRoles) {
    const field = fields[name]
    if (field && visible.some(f => f.field_id === field.field_id && f.type === field.type)) roles[name] = field
  }
  const mapped = fields.renderer?.fields ?? {}
  const extra = bindRoles(specs, visible, Object.fromEntries(Object.keys(specs).map(k => [k, mapped[k] ?? ''])))
  if (!extra.ok) throw new Error(extra.problems.map(p => p.role + ' · ' + p.reason).join(', '))
  for (const [key, id] of Object.entries(extra.fields)) roles[key] = visible.find(f => f.field_id === id)!
  return roles
}

export function cardInput(roles: Record<string, FieldLike>, record: { values: Record<string, unknown>; tree?: { depth: number; has_children: boolean } }, folded: boolean): CardInput {
  const row: Record<string, unknown> = Object.create(null)
  for (const [name, field] of Object.entries(roles)) {
    if (!Object.hasOwn(record.values, field.field_id)) continue
    const value = record.values[field.field_id]
    row[name] = field.type === 'object_ref' ? (value ? true : null) : value
  }
  const depth = record.tree?.depth ?? 0
  return { row, isChild: depth > 0, depth, hasChildren: !!record.tree?.has_children, folded }
}

export function cardClass(className?: string): string | undefined {
  return className?.split(/ +/).map(c => 'aiws-r-' + c).join(' ')
}

export function validateCardNode(value: unknown, roles: readonly string[]): CardNode {
  let remaining = 128
  let text = 8192
  const walk = (node: unknown, depth: number): void => {
    if (--remaining < 0 || depth > 12) throw new Error('render.jsx · too many nodes or levels')
    if (typeof node === 'string') {
      if ((text -= node.length) < 0) throw new Error('render.jsx · too much text')
      return
    }
    if (!object(node) || typeof node.tag !== 'string') throw new Error('render.jsx · invalid node')
    const { tag, name, prefix, className, children } = node
    const only = (...keys: string[]) => Object.keys(node).every(k => k === 'tag' || keys.includes(k))
    if (tag === 'Field' && only('name') && typeof name === 'string' && roles.includes(name)) return
    if (tag === 'Action' && only('name') && typeof name === 'string' && CARD_ACTIONS.includes(name)) return
    if (tag === 'Amount' && only('prefix') && (prefix === undefined || (typeof prefix === 'string' && prefix.length <= 64))) return
    if (tag === 'DefaultCard' && depth === 0 && only()) return
    if (!CARD_TAGS.includes(tag) || !only('className', 'children')) throw new Error('render.jsx · invalid ' + tag + (typeof name === 'string' ? ' ' + name : ''))
    if (className !== undefined && (typeof className !== 'string' || className.length > 128 ||
        !className.split(/ +/).every(c => /^[a-zA-Z][a-zA-Z0-9_-]*$/.test(c)))) throw new Error('render.jsx · invalid className')
    if (children === undefined) return
    if (!Array.isArray(children) || (children.length && (tag === 'br' || tag === 'hr'))) throw new Error('render.jsx · invalid children')
    for (const item of children) walk(item, depth + 1)
  }
  walk(value, 0)
  return value as CardNode
}
