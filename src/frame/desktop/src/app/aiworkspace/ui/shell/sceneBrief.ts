import type { Json, SceneProblem, SceneWizardStep, TemplateSchemaInfo } from '../../api/types'
import { getAt, isObject, schemaAt, setAt, type JsonObject } from './sceneData'

export interface BriefField {
  pointer: string
  title: string
  placeholder: string
  input: string
  required: boolean
  initial?: string
  choices: { value: string; title: string; description: string }[]
  when?: string
  equals?: Json
  from?: string
  aliases?: JsonObject
}

export function sceneBrief(info: TemplateSchemaInfo | null, steps: SceneWizardStep[], locale: string) {
  const root = info?.schema?.dereferenced
  const spec = root?.['x-buckyos:creation']
  if (!root || !isObject(spec) || !isObject(spec.fields) || !Array.isArray(spec.steps) || !steps.length) return null
  const string = (v?: Json) => typeof v === 'string' ? v : ''
  const local = (v?: Json) => isObject(v) ? string(v[locale] ?? v[locale.split('-')[0]] ?? v.en) : string(v)
  const fields: BriefField[][] = []
  const pages = []
  for (const [index, step] of steps.entries()) {
    const page = spec.steps[index]
    if (!isObject(page)) return null
    pages.push({ title: local(page.title) || step.title, description: local(page.description) || step.description })
    const group: BriefField[] = []
    for (const entry of step.fields) {
      const pointer = typeof entry === 'string' ? entry : entry.field
      const item = spec.fields[pointer]
      if (!isObject(item) || !schemaAt(root, pointer) || !local(item.title)) return null
      const choices = Object.entries(isObject(item.choices) ? item.choices : {}).flatMap(([value, c]) =>
        isObject(c) ? [{ value, title: local(c.title), description: local(c.description) }] : [])
      group.push({ pointer, title: local(item.title), placeholder: local(item.placeholder), input: string(item.input) || 'text',
        required: item.optional !== true, initial: string(item.initial), choices, when: string(item.when), equals: item.equals,
        from: string(item.from), aliases: isObject(item.aliases) ? item.aliases : undefined })
    }
    fields.push(group)
  }
  const prompt = local(spec.prompt)
  if (!prompt) return null
  const job = spec.agent_request
  const agentRequest = isObject(job) && string(job.table) && string(job.kind) && local(job.title)
    ? { table: string(job.table), kind: string(job.kind), title: local(job.title) } : undefined
  return { pages, fields, prompt, agentRequest, summary: local(spec.summary), titleFrom: string(spec.title_from), suffix: local(spec.title_suffix) }
}

export type SceneBrief = NonNullable<ReturnType<typeof sceneBrief>>

export const visibleField = (f: BriefField, data: Json) => !f.when || getAt(data, f.when) === f.equals

export function fieldText(field: BriefField, data: Json) {
  const value = getAt(data, field.pointer)
  const text = field.input === 'name' && isObject(value) ? value.name : value
  return typeof text === 'string' ? text : ''
}

const normalize = (name: string) => name.normalize('NFKC').trim().toLowerCase()

export function currencyFor(aliases: JsonObject, location: string) {
  const query = normalize(location)
  if (!query) return ''
  const matches: { code: string; start: number; end: number }[] = []
  for (const [code, names] of Object.entries(aliases)) {
    if (!Array.isArray(names) || !/^[A-Z]{3}$/.test(code)) continue
    for (const name of names) {
      if (typeof name !== 'string') continue
      const token = normalize(name)
      if (!token) continue
      for (let start = query.indexOf(token); start !== -1; start = query.indexOf(token, start + token.length)) {
        const end = start + token.length
        if (/\p{Script=Latin}/u.test(token) && (/\p{Script=Latin}/u.test(query[start - 1] ?? '') || /\p{Script=Latin}/u.test(query[end] ?? ''))) continue
        matches.push({ code, start, end })
      }
    }
  }
  const codes = new Set(matches.filter(a => !matches.some(b => b !== a && b.start <= a.start && b.end >= a.end)).map(m => m.code))
  return codes.size === 1 ? [...codes][0] : ''
}

export function briefValues(brief: SceneBrief, entered: Json): Json {
  let data = entered
  for (const f of brief.fields.flat()) {
    if (!visibleField(f, data)) {
      data = setAt(data, f.pointer, undefined)
      continue
    }
    if (getAt(data, f.pointer) !== undefined) continue
    if (f.initial) data = setAt(data, f.pointer, f.initial)
    if (f.input === 'currency' && f.from && f.aliases) {
      const currency = currencyFor(f.aliases, String(getAt(data, f.from) ?? ''))
      if (currency) data = setAt(data, f.pointer, currency)
    }
  }
  return data
}

export function briefProblems(fields: BriefField[], data: Json): SceneProblem[] {
  return fields.filter(f => f.required && visibleField(f, data) && !fieldText(f, data).trim())
    .map(({ pointer }) => ({ pointer, keyword: 'required', message: 'Required' }))
}
