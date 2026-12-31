/* Front-end macros: a macro whose source exports a `contract`. It runs in the page of the person who clicks a button,
 * reads the Blocks the button binds, asks with the host's dialogs, makes pages and writes rows with that person's
 * rights, and hands declared values to one published background macro. The contract names what the script may use; the
 * button binds each name to an object (`on.click.ui`). The core checks both shapes (`aiworkspace_core::uimacro`). */

import type { EventHandler, Json, UiBinding, UiContract, UiField, WishProgram } from '../../api/types'
import { recordRefId } from 'buckyos'
import { aiwsT } from '../../i18n'

/** The program API of a macro with a `ui` contract: a host that does not know it refuses to run it. */
export const UI_API_VERSION = 5

export type UiPart = 'blocks' | 'dialogs' | 'backends' | 'samples' | 'tables' | 'config'

export function uiOf(program: WishProgram | null | undefined): UiContract | null {
  const ui = (program?.manifest as { ui?: UiContract } | null | undefined)?.ui
  return ui && typeof ui === 'object' ? ui : null
}

/** The wish handler of an event, when it runs a front-end macro (it carries a binding). */
export function uiBindingOf(handler: EventHandler | null | undefined): UiBinding | null {
  return handler?.kind === 'wish' ? handler.ui ?? null : null
}

/** What is wrong with a call, naming the block, dialog, macro, preset or parameter it is about. */
export class UiMacroError extends Error {
  readonly code: string
  readonly at?: string
  constructor(code: string, message: string, at?: string) {
    super(message)
    this.name = 'UiMacroError'
    this.code = code
    this.at = at
  }
}

export const entryTitle = (name: string, spec: { title?: string } | undefined) => spec?.title || name

/** The names a button still has to bind: required Blocks, samples and tables and every background macro (a dialog has the
 * standard form). */
export function unboundNames(contract: UiContract, binding: UiBinding | null, exists: (id: string) => boolean): { part: UiPart; name: string; title: string; gone: boolean }[] {
  const out: { part: UiPart; name: string; title: string; gone: boolean }[] = []
  for (const [name, spec] of Object.entries(contract.blocks ?? {})) {
    const id = binding?.blocks?.[name]?.cell_id
    if (id ? !exists(id) : !spec.optional) out.push({ part: 'blocks', name, title: entryTitle(name, spec), gone: Boolean(id) })
  }
  for (const [name, spec] of Object.entries(contract.dialogs ?? {})) {
    const id = binding?.dialogs?.[name]?.cell_id
    if (id && !exists(id)) out.push({ part: 'dialogs', name, title: entryTitle(name, spec), gone: true })
  }
  for (const [name, spec] of Object.entries(contract.backends ?? {})) {
    const id = binding?.backends?.[name]?.wish_id
    if (!id || !exists(id)) out.push({ part: 'backends', name, title: entryTitle(name, spec), gone: Boolean(id) })
  }
  for (const part of ['samples', 'tables'] as const) {
    for (const [name, spec] of Object.entries(contract[part] ?? {})) {
      const id = binding?.[part]?.[name]?.entity_id
      if (id ? !exists(id) : !spec.optional) out.push({ part, name, title: entryTitle(name, spec), gone: Boolean(id) })
    }
  }
  return out
}

/** The presets of this button: the values it stores, else the contract's defaults; a value the contract no longer
 * allows is an error, never replaced by the default. */
export function presetsOf(contract: UiContract, binding: UiBinding | null): Record<string, Json> {
  const out: Record<string, Json> = {}
  for (const [name, spec] of Object.entries(contract.config ?? {})) {
    const own = binding?.config?.[name]
    if (own === undefined) { out[name] = spec.default ?? null; continue }
    const problem = valueProblem({ ...spec, optional: true }, own)
    if (problem) throw new UiMacroError('CONFIG_INVALID', aiwsT('aiworkspace.uimacro.error.preset', { name: entryTitle(name, spec), reason: problem }), name)
    out[name] = own
  }
  return out
}

/** A copied Block's payload whose buttons follow what was copied with them: the Blocks they read, their dialog Blocks, the
 * macros they call and the tables they write; anything else stays as it is (the macro itself is shared). `ids`: original → copy. */
export function followCopies<P extends Record<string, Json>>(payload: P, ids: ReadonlyMap<string, string>): P {
  if (!payload.on || typeof payload.on !== 'object') return payload
  const follow = <T extends Record<string, string>>(targets: Record<string, T> | undefined, key: keyof T) =>
    targets && Object.fromEntries(Object.entries(targets).map(([name, target]) => [name, { ...target, [key]: ids.get(target[key]) ?? target[key] }]))
  const handler = (h: EventHandler): EventHandler => h?.kind !== 'wish' || !h.ui ? h : { ...h, ui: { ...h.ui,
    ...(h.ui.blocks ? { blocks: follow(h.ui.blocks, 'cell_id') } : {}), ...(h.ui.dialogs ? { dialogs: follow(h.ui.dialogs, 'cell_id') } : {}), ...(h.ui.backends ? { backends: follow(h.ui.backends, 'wish_id') } : {}),
    ...(h.ui.samples ? { samples: follow(h.ui.samples, 'entity_id') } : {}), ...(h.ui.tables ? { tables: follow(h.ui.tables, 'entity_id') } : {}) } }
  const on = Object.fromEntries(Object.entries(payload.on as unknown as Record<string, EventHandler | EventHandler[]>).map(([event, bound]) => [event, Array.isArray(bound) ? bound.map(handler) : handler(bound)]))
  return { ...payload, on: on as unknown as Json }
}

type ValueSpec = { type: string; optional?: boolean; values?: Json[]; min?: number; max?: number }

/** Why `value` does not fit a field or a parameter, or null. Absent and empty are told apart by the caller. */
export function valueProblem(spec: ValueSpec, value: Json): string | null {
  const text = (max?: number) => typeof value !== 'string' ? aiwsT('aiworkspace.uimacro.value.text')
    : max !== undefined && value.length > max ? aiwsT('aiworkspace.uimacro.value.long', { max }) : null
  switch (spec.type) {
    case 'boolean': return typeof value === 'boolean' ? null : aiwsT('aiworkspace.uimacro.value.boolean')
    case 'integer':
      if (typeof value !== 'number' || !Number.isSafeInteger(value)) return aiwsT('aiworkspace.uimacro.value.integer')
      if (spec.min !== undefined && value < spec.min) return aiwsT('aiworkspace.uimacro.value.min', { min: spec.min })
      return spec.max !== undefined && value > spec.max ? aiwsT('aiworkspace.uimacro.value.max', { max: spec.max }) : null
    case 'enum': return (spec.values ?? []).some((v) => v === value) ? null : aiwsT('aiworkspace.uimacro.value.enum', { values: (spec.values ?? []).join(' / ') })
    case 'time': return typeof value === 'string' && !Number.isNaN(Date.parse(value)) ? null : aiwsT('aiworkspace.uimacro.value.time')
    case 'record': return typeof value === 'string' && value ? null : aiwsT('aiworkspace.uimacro.value.record')
    case 'line': return typeof value === 'string' && /[\r\n]/.test(value) ? aiwsT('aiworkspace.uimacro.value.line') : text(spec.max)
    default: return text(spec.max)
  }
}

/** A record, or a cell that refers to one, as its id, where an id is what counts. */
export function recordId(type: string, value: Json): Json {
  return type === 'record' && value && typeof value === 'object' && !Array.isArray(value) ? value.record_id ?? recordRefId(value) ?? '' : value
}

/** The answer of a form, by the fields its dialog declares: null is "left empty". `problems` names the fields to correct. */
export function answerOf(fields: readonly UiField[], given: Record<string, Json | undefined>, needed: string): { values: Record<string, Json>; problems: Record<string, string> } {
  const values: Record<string, Json> = {}
  const problems: Record<string, string> = {}
  for (const field of fields) {
    const raw = given[field.name]
    const empty = raw === undefined || raw === null || raw === ''
    if (empty) {
      values[field.name] = null
      if (!field.optional && !field.readonly) problems[field.name] = needed
      continue
    }
    values[field.name] = raw
    if (field.readonly) continue
    const problem = valueProblem(field, recordId(field.type, raw))
    if (problem) problems[field.name] = problem
  }
  return { values, problems }
}

export type UiStarter = 'ask' | 'backend'

/** The examples a new front-end macro starts from: one asks a question and shows the answer, which runs as it is; the
 * other reads the selected record, asks for a note and starts the background macro the button binds. */
export function uiMacroStarter(t: (key: string) => string, kind: UiStarter): string {
  const q = (key: string) => JSON.stringify(t(key))
  if (kind === 'ask') return `export const contract = {
  dialogs: {
    ask: {
      title: ${q('aiworkspace.uimacro.starter.ask')},
      fields: [
        { name: 'hint', type: 'text', title: ${q('aiworkspace.uimacro.starter.hint')}, max: 2000 },
      ],
    },
  },
}

export default async function main(ui) {
  const answer = await ui.dialog('ask', { hint: '' })
  if (answer.cancelled) return
  return ui.notice(${q('aiworkspace.uimacro.starter.answered')} + answer.values.hint)
}
`
  return `export const contract = {
  blocks: {
    list: { kind: 'record', title: ${q('aiworkspace.uimacro.starter.list')} },
  },
  dialogs: {
    ask: {
      title: ${q('aiworkspace.uimacro.starter.ask')},
      fields: [
        { name: 'item', type: 'record', title: ${q('aiworkspace.uimacro.starter.item')}, readonly: true },
        { name: 'hint', type: 'text', title: ${q('aiworkspace.uimacro.starter.hint')}, optional: true, max: 2000 },
      ],
    },
  },
  backends: {
    run: { title: ${q('aiworkspace.uimacro.starter.run')} },
  },
}

export default async function main(ui) {
  const item = await ui.block('list').selectedRecord()
  if (!item) return ui.notice(${q('aiworkspace.uimacro.starter.none')})

  const answer = await ui.dialog('ask', { item, hint: '' })
  if (answer.cancelled) return

  // ${t('aiworkspace.uimacro.starter.params')}
  return ui.callBackend('run', { todo: item.record_id, hint: answer.values.hint })
}
`
}
