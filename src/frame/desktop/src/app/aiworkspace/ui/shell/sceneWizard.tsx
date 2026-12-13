/* The wizard of a scene template (notepads/aiws-scene-template-schema-todo.md §3.7, S13): a template that declares the
 * data a Workspace is made from (`data.schema`) is filled in step by step instead of a flat form. The steps come from
 * the template's `wizard` (else one per top-level property of the schema); the controls from the schema — a person
 * picker for `party`, two dates for `date-range`, name and address for `place`, plain inputs for text, numbers, choices
 * and switches, lists that grow and shrink. Each step is checked on the spot with the template's own schema documents
 * (`buckyos/aiws_scene`, the same answers as the service), and the service checks the whole again when it creates. */

import { useEffect, useMemo, useState, type ReactNode } from 'react'
import { SceneValidator } from 'buckyos/aiws_scene'
import { ServiceFailure, unwrap, type AiwsClient } from '../../api/client'
import { describeError } from '../../api/session'
import type { Json, LibraryTemplate, SceneProblem, SceneWizardStep, Subject, TemplateParam, TemplateSchemaInfo } from '../../api/types'
import { fetchUserList } from '../../../../api/user_mgr'
import { useNetworkResource } from '../../../../components/network/hooks'
import { useAiwsText } from '../../useAiwsText'
import { usePhone } from './shellContext'
import { escapeToken, isObject, kindOf, norm, orderedProperties, schemaAt, setAt, setObjectField, getAt, stepsOf, tokens, type JsonObject, type Schema } from './sceneData'
import './sceneWizard.css'

const fieldPointer = (f: SceneWizardStep['fields'][number]) => (typeof f === 'string' ? f : f.field)
const testIdOf = (pointer: string) => tokens(pointer).join('.') || 'root'
const within = (p: SceneProblem, pointer: string) => p.pointer === pointer || p.pointer.startsWith(`${pointer}/`)

// ---- the people a person picker offers

interface Candidate { name: string; user_id?: string; did?: string }

function usePeople(client: AiwsClient): Candidate[] {
  const [zone, setZone] = useState<Candidate[]>([])
  const contacts = useNetworkResource('contacts')
  useEffect(() => {
    let live = true
    void Promise.all([
      client.zoneSubjects().then((r) => (r.ok ? r.subjects : []), () => [] as Subject[]),
      fetchUserList().then(({ data }) => new Map((data?.users ?? []).map((u) => [u.user_id, u.show_name || u.user_id])), () => new Map<string, string>()),
    ]).then(([subjects, names]) => {
      if (!live) return
      setZone(subjects.filter((s) => s.kind === 'user' && !s.subject.includes(':')).map((s) => ({ name: names.get(s.subject) ?? s.name ?? s.subject, user_id: s.subject })))
    })
    return () => { live = false }
  }, [client])
  return useMemo(() => {
    const fromContacts = (contacts.status === 'ready' ? contacts.data ?? [] : []).filter((c) => c.did).map((c) => ({ name: c.name || c.did, did: c.did }))
    return [...zone, ...fromContacts]
  }, [zone, contacts])
}

/** A person from what was typed: a DID, an account of this Zone, or just a name (listed, not invited). */
function personFromText(text: string, people: Candidate[]): JsonObject {
  const typed = text.trim()
  const known = people.find((p) => p.user_id === typed || p.did === typed || p.name.toLowerCase() === typed.toLowerCase())
  if (known) return { ...known }
  if (/^did:[a-z0-9]+:\S+$/.test(typed)) return { name: typed.split(':').slice(2).join(':') || typed, did: typed }
  return { name: typed }
}

// ---- the wizard

export function SceneWizard({ client, pkgId, template, onBack, onOpen }: {
  client: AiwsClient
  pkgId: string
  template: LibraryTemplate
  onBack: () => void
  onOpen: (workspaceId: string) => void
}) {
  const { t } = useAiwsText()
  const phone = usePhone()
  const [info, setInfo] = useState<TemplateSchemaInfo | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [data, setData] = useState<Json>({})
  const [step, setStep] = useState(0)
  const [shown, setShown] = useState<SceneProblem[]>([])
  const [title, setTitle] = useState('')
  const [params, setParams] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState(false)
  const [failure, setFailure] = useState<string | null>(null)
  const people = usePeople(client)

  useEffect(() => {
    let live = true
    void client.extTemplateSchema(pkgId, template.id).then((r) => {
      if (!live) return
      try { setInfo(unwrap(r)) } catch (error) { setLoadError(describeError(error)) }
    }, (error) => { if (live) setLoadError(describeError(error)) })
    return () => { live = false }
  }, [client, pkgId, template.id])

  const validator = useMemo(() => {
    if (!info?.schema) return null
    try { return new SceneValidator(info.schema.documents) } catch { return null }
  }, [info])
  const steps = useMemo(() => (info ? stepsOf(info) : []), [info])
  const url = info?.schema?.url ?? ''
  const root = (info?.schema?.dereferenced ?? {}) as Schema
  const last = step >= steps.length // the final page: name, parameters, create

  if (loadError) {
    return (
      <div className="aiws-form" data-testid="aiws-scene-wizard">
        <div className="aiws-error" role="alert">{t('aiworkspace.scene.loadFailed', { error: loadError })}</div>
        <div className="aiws-dialog-actions"><button type="button" onClick={onBack}>{t('aiworkspace.scene.back')}</button></div>
      </div>
    )
  }
  if (!info || !validator) return <div className="aiws-muted" data-testid="aiws-scene-wizard" data-state="loading">{t('aiworkspace.scene.loading')}</div>

  const stepFields = (i: number) => (steps[i]?.fields ?? []).map(fieldPointer)
  const problemsOf = (i: number) => validator.problemsAt(url, data, stepFields(i))
  const next = () => {
    const problems = problemsOf(step)
    setShown(problems)
    if (problems.length === 0) { setStep(step + 1); setFailure(null) }
  }
  /** Back to the first step with one of these problems, marked. */
  const showProblems = (problems: SceneProblem[]) => {
    const at = steps.findIndex((_, i) => problems.some((p) => stepFields(i).some((f) => within(p, f))))
    setShown(problems)
    if (at >= 0) setStep(at)
    setFailure(t('aiworkspace.scene.fixAll', { fields: problems.map((p) => p.pointer || '/').join(', ') }))
  }
  const create = async () => {
    const problems = validator.problems(url, data)
    if (problems.length > 0) { showProblems(problems); return }
    setBusy(true)
    setFailure(null)
    const declared = info.params ?? {}
    const typed = Object.fromEntries(Object.entries(declared).map(([k, p]) => [k, paramValue(params[k], p)]))
    try {
      const made = unwrap(await client.extCreateFromTemplate(pkgId, template.id, title.trim() || template.title, Object.keys(typed).length ? typed : undefined, data))
      onOpen(made.workspace_id)
    } catch (error) {
      setBusy(false)
      const listed = error instanceof ServiceFailure && Array.isArray(error.data?.problems) ? (error.data?.problems as SceneProblem[]) : null
      if (listed?.length) showProblems(listed)
      else setFailure(t('aiworkspace.shell.new.createFailed', { error: describeError(error) }))
    }
  }

  const progress = t('aiworkspace.scene.step', { n: Math.min(step + 1, steps.length + 1), total: steps.length + 1 })
  const current = steps[step]
  return (
    <form className={`aiws-form aiws-scene${phone ? ' is-phone' : ''}`} data-testid="aiws-scene-wizard" data-step={step} data-state="ready"
      noValidate onSubmit={(event) => { event.preventDefault(); if (last) void create(); else next() }}>
      <div className="aiws-scene-head">
        <span className="aiws-muted" data-testid="aiws-scene-progress">{progress}</span>
        <b>{last ? t('aiworkspace.scene.finishStep') : current.title}</b>
        {!last && current.description && <span className="aiws-muted">{current.description}</span>}
      </div>
      <ol className="aiws-scene-dots" aria-hidden="true">
        {[...steps, null].map((_, i) => <li key={i} className={i === step ? 'is-active' : i < step ? 'is-done' : ''} />)}
      </ol>
      {!last && current.fields.map((f) => {
        const pointer = fieldPointer(f)
        const s = schemaAt(root, pointer)
        if (!s) return null
        const label = typeof f === 'string' ? undefined : f.title
        const hint = typeof f === 'string' ? undefined : f.description
        return (
          <Field key={pointer} schema={s} pointer={pointer} label={label} hint={hint} value={getAt(data, pointer)} problems={shown}
            people={people} required={isRequired(root, pointer)} onChange={(v) => { setData((d) => setAt(d, pointer, v)); setShown((list) => list.filter((p) => !within(p, pointer))) }} />
        )
      })}
      {last && (
        <>
          {Object.entries(info.params ?? {}).map(([key, p]) => (
            <label key={key} className="aiws-field">{p.title ?? key}
              {p.type === 'boolean'
                ? <input type="checkbox" data-testid={`aiws-template-param-${key}`} checked={(params[key] ?? String(p.default ?? false)) === 'true'} onChange={(event) => setParams({ ...params, [key]: String(event.target.checked) })} />
                : <input type={p.type === 'number' ? 'number' : 'text'} data-testid={`aiws-template-param-${key}`} value={params[key] ?? (p.default === undefined ? '' : String(p.default))} onChange={(event) => setParams({ ...params, [key]: event.target.value })} />}
            </label>
          ))}
          <label className="aiws-field">{t('aiworkspace.shell.new.template.name')}
            <input data-testid="aiws-template-workspace-title" placeholder={template.title} value={title} onChange={(event) => setTitle(event.target.value)} />
          </label>
          <div className="aiws-muted">{t('aiworkspace.scene.note')}</div>
        </>
      )}
      {failure && <div className="aiws-error" role="alert" data-testid="aiws-scene-failure">{failure}</div>}
      <div className="aiws-dialog-actions aiws-scene-actions">
        <button type="button" data-testid="aiws-scene-back" disabled={busy} onClick={() => { setShown([]); setFailure(null); if (step === 0) onBack(); else setStep(step - 1) }}>{t('aiworkspace.scene.back')}</button>
        {last
          ? <button type="submit" className="is-primary" data-testid="aiws-scene-create" disabled={busy}>{busy ? t('aiworkspace.shell.new.template.creating') : t('aiworkspace.shell.new.template.create')}</button>
          : <button type="submit" className="is-primary" data-testid="aiws-scene-next">{t('aiworkspace.scene.next')}</button>}
      </div>
    </form>
  )
}

function paramValue(typed: string | undefined, p: TemplateParam): Json {
  const text = typed ?? (p.default === undefined ? '' : String(p.default))
  if (p.type === 'number') { const n = Number(text); return Number.isFinite(n) ? n : text }
  if (p.type === 'boolean') return text === 'true'
  return text
}

/** Is the property at `pointer` required by its parent? */
function isRequired(root: Schema, pointer: string): boolean {
  const path = tokens(pointer)
  if (path.length === 0) return false
  const parent = schemaAt(root, path.length > 1 ? `/${path.slice(0, -1).map(escapeToken).join('/')}` : '')
  return Array.isArray(parent?.required) && (parent?.required as Json[]).includes(path[path.length - 1])
}

// ---- fields

interface FieldProps {
  schema: Schema
  pointer: string
  value: Json | undefined
  onChange: (value: Json | undefined) => void
  problems: SceneProblem[]
  people: Candidate[]
  label?: string
  hint?: string
  required?: boolean
}

function ProblemText({ problems, pointer }: { problems: SceneProblem[]; pointer: string }) {
  const { t } = useAiwsText()
  const mine = problems.filter((p) => within(p, pointer))
  if (mine.length === 0) return null
  const p = mine[0]
  const text = p.keyword === 'dateOrder' ? t('aiworkspace.scene.problem.dateOrder')
    : p.keyword === 'required' ? t('aiworkspace.scene.problem.required')
    : p.keyword === 'minItems' ? t('aiworkspace.scene.problem.minItems')
      : p.keyword === 'format' ? t('aiworkspace.scene.problem.format')
        : p.keyword === 'maxLength' || p.keyword === 'maxItems' ? t('aiworkspace.scene.problem.tooLong')
          : t('aiworkspace.scene.problem.invalid')
  const where = p.pointer !== pointer ? ` (${p.pointer.slice(pointer.length + 1).split('/').join(' › ')})` : ''
  return <span className="aiws-scene-problem" role="alert" data-testid={`aiws-scene-problem-${testIdOf(pointer)}`} data-keyword={p.keyword}>{text}{where}</span>
}

function Labelled({ label, hint, required, pointer, problems, children, group }: { label: string; hint?: string; required?: boolean; pointer: string; problems: SceneProblem[]; children: ReactNode; group?: boolean }) {
  const invalid = problems.some((p) => within(p, pointer))
  const head = <span className="aiws-scene-label">{label}{required && <span className="aiws-scene-required" aria-hidden="true"> *</span>}</span>
  const body = (
    <>
      {hint && <span className="aiws-muted">{hint}</span>}
      {children}
      <ProblemText problems={problems} pointer={pointer} />
    </>
  )
  return group
    ? <fieldset className={`aiws-field aiws-scene-field${invalid ? ' is-invalid' : ''}`} data-testid={`aiws-scene-field-${testIdOf(pointer)}`}><legend>{head}</legend>{body}</fieldset>
    : <label className={`aiws-field aiws-scene-field${invalid ? ' is-invalid' : ''}`} data-testid={`aiws-scene-field-${testIdOf(pointer)}`}>{head}{body}</label>
}

function Field(props: FieldProps) {
  const { t } = useAiwsText()
  const { pointer, value, onChange, problems, people } = props
  const schema = norm(props.schema)
  const label = props.label ?? (typeof schema.title === 'string' ? schema.title : tokens(pointer).at(-1) ?? '')
  const kind = kindOf(schema)
  // a person, a date range and a place have controls of their own: their schemas' descriptions are for developers
  const own = kind !== 'party' && kind !== 'date-range' && kind !== 'place' && !(kind === 'array' && kindOf((schema.items ?? {}) as Schema) === 'party')
  const hint = props.hint ?? (own && typeof schema.description === 'string' ? schema.description : undefined)
  const id = testIdOf(pointer)
  const common = { label, hint, required: props.required, pointer, problems }
  switch (kind) {
    case 'party':
      return <Labelled {...common} group><PeoplePicker pointer={pointer} value={isObject(value) ? [value] : []} single people={people} onChange={(list) => onChange(list[0])} /></Labelled>
    case 'date-range': {
      const v = isObject(value) ? value : {}
      const set = (key: string, d: string) => onChange(setObjectField(v, key, d))
      return (
        <Labelled {...common} group>
          <div className="aiws-scene-row">
            <label className="aiws-field">{t('aiworkspace.scene.dates.from')}<input type="date" data-testid={`aiws-scene-date-from-${id}`} value={typeof v.start_date === 'string' ? v.start_date : ''} onChange={(e) => set('start_date', e.target.value)} /></label>
            <label className="aiws-field">{t('aiworkspace.scene.dates.to')}<input type="date" data-testid={`aiws-scene-date-to-${id}`} min={typeof v.start_date === 'string' ? v.start_date : undefined} value={typeof v.end_date === 'string' ? v.end_date : ''} onChange={(e) => set('end_date', e.target.value)} /></label>
          </div>
        </Labelled>
      )
    }
    case 'place': {
      const v = isObject(value) ? value : {}
      const set = (key: string, text: string) => onChange(setObjectField(v, key, text))
      return (
        <Labelled {...common} group>
          <input aria-label={t('aiworkspace.scene.place.name')} placeholder={t('aiworkspace.scene.place.name')} data-testid={`aiws-scene-place-name-${id}`} value={typeof v.name === 'string' ? v.name : ''} onChange={(e) => set('name', e.target.value)} />
          <input aria-label={t('aiworkspace.scene.place.address')} placeholder={t('aiworkspace.scene.place.address')} data-testid={`aiws-scene-place-address-${id}`} value={typeof v.address === 'string' ? v.address : ''} onChange={(e) => set('address', e.target.value)} />
        </Labelled>
      )
    }
    case 'array': {
      const items = (schema.items ?? {}) as Schema
      const list = Array.isArray(value) ? value : []
      if (kindOf(items) === 'party') {
        return <Labelled {...common} group><PeoplePicker pointer={pointer} value={list.filter(isObject)} people={people} onChange={(next) => onChange(next)} /></Labelled>
      }
      return (
        <Labelled {...common} group>
          {list.map((item, i) => (
            <div key={i} className="aiws-scene-item" data-testid={`aiws-scene-item-${id}-${i}`}>
              <Field schema={items} pointer={`${pointer}/${i}`} value={item} problems={problems} people={people} label={t('aiworkspace.scene.item', { n: i + 1 })}
                onChange={(v) => onChange(list.map((x, j) => (j === i ? (v ?? null) : x)))} />
              <button type="button" className="aiws-scene-remove" data-testid={`aiws-scene-remove-${id}-${i}`} onClick={() => onChange(list.filter((_, j) => j !== i))}>{t('aiworkspace.scene.remove')}</button>
            </div>
          ))}
          <button type="button" className="aiws-scene-add" data-testid={`aiws-scene-add-${id}`} onClick={() => onChange([...list, kindOf(items) === 'text' || kindOf(items) === 'longtext' ? '' : kindOf(items) === 'number' ? 0 : {}])}>{t('aiworkspace.scene.add')}</button>
        </Labelled>
      )
    }
    case 'object': {
      const v = isObject(value) ? value : {}
      const required = Array.isArray(schema.required) ? schema.required : []
      return (
        <Labelled {...common} group>
          {orderedProperties(schema).map(([key, s]) => (
            <Field key={key} schema={s} pointer={`${pointer}/${escapeToken(key)}`} value={v[key]} problems={problems} people={people} required={required.includes(key)}
              onChange={(next) => { const merged = setAt(v, `/${escapeToken(key)}`, next) as JsonObject; onChange(Object.keys(merged).length ? merged : undefined) }} />
          ))}
        </Labelled>
      )
    }
    case 'enum': {
      const options = (schema.enum as Json[]).filter((o) => typeof o === 'string' || typeof o === 'number')
      return (
        <Labelled {...common}>
          <select data-testid={`aiws-scene-input-${id}`} value={value === undefined || value === null ? '' : String(value)} onChange={(e) => { const o = options.find((x) => String(x) === e.target.value); onChange(o === undefined ? undefined : o) }}>
            <option value="">{t('aiworkspace.scene.choose')}</option>
            {options.map((o) => <option key={String(o)} value={String(o)}>{String(o)}</option>)}
          </select>
        </Labelled>
      )
    }
    case 'boolean':
      return <Labelled {...common}><input type="checkbox" data-testid={`aiws-scene-input-${id}`} checked={value === true} onChange={(e) => onChange(e.target.checked)} /></Labelled>
    case 'number':
      return <Labelled {...common}><input type="number" inputMode="decimal" data-testid={`aiws-scene-input-${id}`} value={typeof value === 'number' ? value : ''} onChange={(e) => onChange(e.target.value === '' ? undefined : Number(e.target.value))} /></Labelled>
    case 'date':
      return <Labelled {...common}><input type="date" data-testid={`aiws-scene-input-${id}`} value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value || undefined)} /></Labelled>
    case 'longtext':
      return <Labelled {...common}><textarea rows={3} data-testid={`aiws-scene-input-${id}`} value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value)} /></Labelled>
    default:
      return <Labelled {...common}><input data-testid={`aiws-scene-input-${id}`} value={typeof value === 'string' ? value : ''} onChange={(e) => onChange(e.target.value)} /></Labelled>
  }
}

/** People: the chosen ones (removable), and a field that finds a Zone account or a contact, or takes a DID or a name. */
function PeoplePicker({ pointer, value, people, single, onChange }: { pointer: string; value: JsonObject[]; people: Candidate[]; single?: boolean; onChange: (next: JsonObject[]) => void }) {
  const { t } = useAiwsText()
  const [text, setText] = useState('')
  const id = testIdOf(pointer)
  const chosen = (c: Candidate) => value.some((v) => (c.user_id && v.user_id === c.user_id) || (c.did && v.did === c.did))
  const query = text.trim().toLowerCase()
  const suggestions = query ? people.filter((c) => !chosen(c) && [c.name, c.user_id ?? '', c.did ?? ''].some((s) => s.toLowerCase().includes(query))).slice(0, 6) : []
  const add = (person: JsonObject) => {
    onChange(single ? [person] : [...value, person])
    setText('')
  }
  return (
    <div className="aiws-scene-people">
      {value.length > 0 && (
        <ul className="aiws-scene-chosen">
          {value.map((p, i) => (
            <li key={i} data-testid={`aiws-scene-person-${id}-${i}`}>
              <span className="aiws-scene-person">
                <b>{String(p.name ?? '')}</b>
                <span className="aiws-muted">{typeof p.user_id === 'string' ? t('aiworkspace.scene.people.account', { id: p.user_id }) : typeof p.did === 'string' ? p.did : t('aiworkspace.scene.people.noAccount')}</span>
              </span>
              <button type="button" aria-label={t('aiworkspace.scene.remove')} data-testid={`aiws-scene-person-remove-${id}-${i}`} onClick={() => onChange(value.filter((_, j) => j !== i))}>{t('aiworkspace.scene.remove')}</button>
            </li>
          ))}
        </ul>
      )}
      {(!single || value.length === 0) && (
        <div className="aiws-scene-row">
          <input aria-label={t('aiworkspace.scene.people.placeholder')} placeholder={t('aiworkspace.scene.people.placeholder')} data-testid={`aiws-scene-people-input-${id}`} value={text}
            onChange={(e) => setText(e.target.value)} onKeyDown={(e) => { if (e.key === 'Enter') { e.preventDefault(); if (text.trim()) add(personFromText(text, people)) } }} />
          <button type="button" data-testid={`aiws-scene-people-add-${id}`} disabled={!text.trim()} onClick={() => add(personFromText(text, people))}>{t('aiworkspace.scene.add')}</button>
        </div>
      )}
      {suggestions.length > 0 && (
        <div className="aiws-scene-suggestions" role="listbox">
          {suggestions.map((c) => (
            <button key={c.user_id ?? c.did} type="button" role="option" aria-selected="false" data-testid={`aiws-scene-suggest-${id}-${c.user_id ?? c.did}`}
              onClick={() => add({ name: c.name, ...(c.user_id ? { user_id: c.user_id } : {}), ...(c.did ? { did: c.did } : {}) })}>
              <b>{c.name}</b> <span className="aiws-muted">{c.user_id ?? c.did}</span>
            </button>
          ))}
        </div>
      )}
    </div>
  )
}
