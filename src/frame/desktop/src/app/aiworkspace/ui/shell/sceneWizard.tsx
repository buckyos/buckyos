/* The wizard of a scene template (notepads/aiws-scene-template-schema-todo.md §3.7, S13): a template that declares the
 * data a Workspace is made from (`data.schema`) is filled in step by step instead of a flat form. The steps come from
 * the template's `wizard` (else one per top-level property of the schema); the controls from the schema — a person
 * picker for `party`, two dates for `date-range`, name and address for `place`, plain inputs for text, numbers, choices
 * and switches, lists that grow and shrink. Each step is checked on the spot with the template's own schema documents
 * (`buckyos/aiws_scene`, the same answers as the service), and the service checks the whole again when it creates. */

import { useEffect, useLayoutEffect, useMemo, useRef, useState, type ReactNode } from 'react'
import { SceneValidator } from 'buckyos/aiws_scene'
import { Sparkles } from 'lucide-react'
import { ServiceFailure, unwrap, type AiwsClient } from '../../api/client'
import { describeError } from '../../api/session'
import { randomId } from '../../api/ids'
import { PROTOCOL_VERSION, type Operation, type QueryRow } from '../../api/types'
import type { Json, WorkspaceSummary, SceneProblem, SceneWizardStep, Subject, TemplateParam, TemplateSchemaInfo } from '../../api/types'
import { createDemoWorkspace, TemplateFailure } from '../../api/demos'
import { createSampleWorkspace } from '../../api/sample'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { templateValues, type WorkspaceTemplate } from './workspaceTemplates'
import { fetchUserList } from '../../../../api/user_mgr'
import { useNetworkResource } from '../../../../components/network/hooks'
import { useAiwsText } from '../../useAiwsText'
import { usePhone } from './shellContext'
import { CONTEXT_HEADER, objectUrl } from '../jarvis/context'
import { panelAgent, panelSession, sendToPanelSession, type PanelAgent } from '../jarvis/session'
import { briefProblems, briefValues, fieldText, sceneBrief, visibleField, type BriefField, type SceneBrief } from './sceneBrief'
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

export function TemplateParams({ params, values, onChange }: { params?: Record<string, TemplateParam>; values: Record<string, string>; onChange: (next: Record<string, string>) => void }) {
  return (
    <>
      {Object.entries(params ?? {}).map(([key, p]) => (
        <label key={key} className="aiws-field">{p.title ?? key}
          {p.type === 'boolean'
            ? <input type="checkbox" data-testid={`aiws-template-param-${key}`} checked={(values[key] ?? String(p.default ?? false)) === 'true'} onChange={(event) => onChange({ ...values, [key]: String(event.target.checked) })} />
            : <input type={p.type === 'number' ? 'number' : 'text'} data-testid={`aiws-template-param-${key}`} value={values[key] ?? (p.default === undefined ? '' : String(p.default))} onChange={(event) => onChange({ ...values, [key]: event.target.value })} />}
        </label>
      ))}
    </>
  )
}

type SceneDelivery = {
  id: string
  epoch: string
  agent: PanelAgent
  message: string
  job?: { table: string; id: string; values: Record<string, string> }
}

async function deliverScene(client: AiwsClient, request: SceneDelivery) {
  const { agent, message, job, id, epoch } = request
  if (!job) return sendToPanelSession(agent, message)
  const ws = { workspace_id: id }
  const { id: record_id, table: source_id, values } = job
  const commit = async (step: string, operation: Operation) => {
    const result = await client.commit({
      ...ws, epoch, protocol_version: PROTOCOL_VERSION, idempotency_key: record_id + '/' + step,
      session_id: 'wizard', origin: 'human', message: values.title, operations: [operation],
    })
    if (result.status !== 'accepted') throw new Error(result.code)
  }
  await commit('request', { op: 'table.insert_records', source_id, records: [{ record_id, values }] })
  const read = async () => unwrap(await client.read<QueryRow>(ws, source_id, { kind: 'table_record', record_id })).content
  const before = await read()
  if (!['sending', 'failed'].includes(String(before.values.state))) return
  const update = async (state: string) => {
    const row = await read()
    if (row.rev !== before.rev) return
    await commit(state + '-' + row.rev, { op: 'table.set_values', source_id, values: [
      { record_id, field_id: 'state', value: state, expect: { rev: row.revs.state } },
    ] })
  }
  try {
    await sendToPanelSession(agent, message, { workspace: id, requestId: record_id })
  } catch (error) {
    await update('failed')
    throw error
  }
  await update('sent')
}

export function TemplateWizard({ client, item, cover, onBack, onOpen }: {
  client: AiwsClient
  item: WorkspaceTemplate
  cover: ReactNode
  onBack: () => void
  onOpen: (workspaceId: string, conversation?: boolean) => void
}) {
  const { t, tNode, locale } = useAiwsText()
  const { template, pkgId } = item
  const name = template.title || template.id
  const scene = !!template.data
  const phone = usePhone()
  const [info, setInfo] = useState<TemplateSchemaInfo | null>(null)
  const [loadError, setLoadError] = useState<string | null>(null)
  const [attempt, setAttempt] = useState(0)
  const [entered, setData] = useState<Json>({})
  const [index, setStep] = useState(-1)
  const [shown, setShown] = useState<SceneProblem[]>([])
  const [title, setTitle] = useState('')
  const [params, setParams] = useState<Record<string, string>>({})
  const [creating, setCreating] = useState<'agent' | 'direct' | null>(null)
  const busy = creating !== null
  const [pending, setPending] = useState<SceneDelivery | null>(null)
  const [failure, setFailure] = useState<{ text: string; workspace?: WorkspaceSummary } | null>(null)
  const heading = useRef<HTMLHeadingElement>(null)

  useEffect(() => {
    if (!scene || !pkgId) return
    let live = true
    void client.extTemplateSchema(pkgId, template.id).then(unwrap).then((result) => {
      if (!live) return
      if (!result.schema) throw new Error('INVALID_SCHEMA')
      setInfo(result)
    }).catch((error) => { if (live) setLoadError(describeError(error)) })
    return () => { live = false }
  }, [client, scene, pkgId, template.id, attempt])

  const validator = useMemo(() => {
    if (!info?.schema) return null
    try { return new SceneValidator(info.schema.documents) } catch { return null }
  }, [info])
  const steps = useMemo(() => (info ? stepsOf(info) : []), [info])
  const brief = useMemo(() => validator ? sceneBrief(info, steps, locale) : null, [info, steps, locale, validator])
  const data = useMemo(() => brief ? briefValues(brief, entered) : entered, [brief, entered])
  const step = brief ? Math.max(0, index) : index
  useLayoutEffect(() => { heading.current?.focus({ preventScroll: true }) }, [step])
  const url = info?.schema?.url ?? ''
  const detail = step === -1
  const last = !scene || step >= steps.length - (brief ? 1 : 0)
  const current = steps[step]
  const declared = info?.params ?? template.params
  const base = brief?.titleFrom ? getAt(data, brief.titleFrom) : null
  const suggested = brief && typeof base === 'string' && base.trim() ? base.trim() + brief.suffix : name
  const workspaceTitle = title.trim() || suggested
  const seed = brief ? [brief.prompt, JSON.stringify({ title: workspaceTitle, template: template.id, data }, null, 2)].join('\n\n') : ''
  const stepFields = (i: number) => (steps[i]?.fields ?? []).map(fieldPointer)
  const back = () => {
    if (busy) return
    if (pending) { onOpen(pending.id); return }
    if (detail || (brief && step === 0)) { onBack(); return }
    setShown([])
    setFailure(null)
    setStep(step - 1)
  }
  useMobileBackHandler(phone ? back : null)

  const next = () => {
    if (!validator) return
    const problems = detail ? [] : validator.problemsAt(url, data, stepFields(step))
    if (brief) problems.unshift(...briefProblems(brief.fields[step], data))
    setShown(problems)
    if (!problems.length) { setStep(step + 1); setFailure(null) }
  }
  const showProblems = (problems: SceneProblem[]) => {
    const at = steps.findIndex((_, i) => problems.some((p) => stepFields(i).some((f) => within(p, f))))
    setShown(problems)
    if (at >= 0) setStep(at)
    setFailure({ text: t('aiworkspace.scene.fixAll', { fields: problems.map((p) => p.pointer || '/').join(', ') }) })
  }
  const change = (pointer: string, value: Json | undefined) => {
    setData(d => setAt(d, pointer, value))
    setShown(list => list.filter(p => !within(p, pointer)))
    setFailure(null)
  }
  const deliver = async (request: NonNullable<typeof pending>) => {
    setCreating('agent')
    try {
      await deliverScene(client, request)
    } catch {
      setPending(request)
      setCreating(null)
      return
    }
    onOpen(request.id, true)
  }
  const create = async (withAgent = false) => {
    if (busy || (scene && !validator)) return
    const problems = validator?.problems(url, data) ?? []
    if (brief) problems.unshift(...briefProblems(brief.fields.flat(), data))
    if (problems.length) { showProblems(problems); return }
    setCreating(withAgent ? 'agent' : 'direct')
    setFailure(null)
    const typed = templateValues(declared, params)
    try {
      let agent: PanelAgent | null = null
      if (withAgent && brief) {
        if (!await client.transport.isGuest() && !await client.transport.restricted()) agent = await panelAgent()
        if (!agent) {
          setCreating(null)
          setFailure({ text: t('aiworkspace.jarvis.none') + ' ' + t('aiworkspace.jarvis.noneHint') })
          return
        }
        await panelSession(agent)
      }
      const made = item.builtin === 'sample' ? await createSampleWorkspace(client, workspaceTitle)
        : item.builtin ? await createDemoWorkspace(client, item.builtin, workspaceTitle)
          : unwrap(await client.extCreateFromTemplate(item.pkgId, template.id, workspaceTitle, Object.keys(typed).length ? typed : undefined, scene ? data : undefined))
      if (agent) {
        const task = brief?.agentRequest
        const job = task && { table: task.table, id: randomId('r-'), values: {
          kind: task.kind, title: task.title, snapshot: JSON.stringify(data), state: 'sending',
          author: client.transport.principalHint || '', created_at: new Date().toISOString(),
        } }
        const lines = [seed, '', CONTEXT_HEADER, 'workspace: ' + workspaceTitle + ' ' + objectUrl(made.workspace_id)]
        if (job) lines.push('request: ' + job.id)
        await deliver({ id: made.workspace_id, epoch: made.epoch, agent, message: lines.join('\n'), job })
      } else onOpen(made.workspace_id)
    } catch (error) {
      setCreating(null)
      const listed = error instanceof ServiceFailure && Array.isArray(error.data?.problems) ? (error.data.problems as SceneProblem[]) : null
      if (scene && listed?.length) showProblems(listed)
      else if (error instanceof TemplateFailure) setFailure({ text: t('aiworkspace.shell.new.template.incomplete', { error: error.message }), workspace: error.workspace })
      else setFailure({ text: t('aiworkspace.shell.new.createFailed', { error: describeError(error) }) })
    }
  }
  const removePartial = async (workspace: WorkspaceSummary) => {
    try {
      unwrap(await client.wsDelete({ workspace_id: workspace.workspace_id }))
      setFailure({ text: t('aiworkspace.shell.new.template.partialDeleted', { name: workspace.title }) })
    } catch (error) {
      setFailure({ text: t('aiworkspace.shell.new.template.deleteFailed', { error: describeError(error) }), workspace })
    }
  }

  const partial = failure?.workspace
  const total = brief ? steps.length : scene ? steps.length + 3 : 2
  const page = brief ? step + 1 : step + 3
  const progress = t('aiworkspace.scene.step', { n: page, total })
  const schemaError = loadError || (info && !validator ? 'INVALID_SCHEMA' : null)
  return (
    <form className={`aiws-form aiws-scene${phone ? ' is-phone' : ''}${brief ? ' aiws-brief' : ''}`} data-testid={detail ? 'aiws-template-detail' : 'aiws-scene-wizard'} data-step={step}
      data-state={schemaError ? 'error' : scene && !validator ? 'loading' : 'ready'}
      onKeyDown={(event) => { if (phone && event.key === 'Escape') { event.stopPropagation(); back() } }}
      noValidate={scene} onSubmit={(event) => { event.preventDefault(); if (!last) next(); else if (!brief) void create() }}>
      <div className="aiws-scene-head">
        <h2 ref={heading} tabIndex={-1}>{brief ? brief.pages[step].title : detail ? t('aiworkspace.shell.new.template.details') : last ? t('aiworkspace.scene.finishStep') : current.title}</h2>
        {(!scene || validator) && <span className="aiws-muted" data-testid="aiws-scene-progress">{progress}</span>}
      </div>
      {(!scene || validator) && <ol className="aiws-scene-dots" aria-hidden="true">
        {Array.from({ length: total }, (_, i) => <li key={i} className={i + 1 === page ? 'is-active' : i + 1 < page ? 'is-done' : ''} />)}
      </ol>}
      <div key={step} className="aiws-scene-body">
        {detail && <>
          <div className="aiws-template-summary">
            {cover}
            <div>
              <h3>{name}</h3>
              <div className="aiws-muted">{pkgId ? `${t('aiworkspace.shell.new.template.fromLibrary')} · ${pkgId}` : t('aiworkspace.shell.new.template.builtIn')}</div>
            </div>
          </div>
          {template.description && <p className="aiws-template-description">{template.description}</p>}
          {item.preview && <p className="aiws-muted">{item.preview}</p>}
          {schemaError ? <div role="alert" className="aiws-error">
            {t('aiworkspace.scene.loadFailed', { error: schemaError })}{' '}
            <button type="button" onClick={() => { setLoadError(null); setAttempt(attempt + 1) }}>{t('aiworkspace.common.retry')}</button>
          </div> : scene && !info ? <div role="status" className="aiws-muted">{t('aiworkspace.scene.loading')}</div> : null}
          {info && <ol className="aiws-template-steps" start={3}>
            {steps.map((s, i) => <li key={i}>{s.title}</li>)}
            <li>{t('aiworkspace.scene.finishStep')}</li>
          </ol>}
        </>}
        {brief && !pending && <fieldset className="aiws-brief-fields" disabled={busy}>
          {brief.pages[step].description && <p className="aiws-muted">{brief.pages[step].description}</p>}
          {last && <BriefSummary brief={brief} data={data} />}
          <BriefInputs fields={brief.fields[step]} data={data} entered={entered} problems={shown} onChange={change} />
        </fieldset>}
        {!brief && !detail && !last && info?.schema && <>
          {current.description && <p className="aiws-muted">{current.description}</p>}
          <SceneFields client={client} current={current} root={info.schema.dereferenced} data={data} problems={shown} onChange={change} />
        </>}
        {pending && <div role="alert" className="aiws-error" data-testid="aiws-scene-pending">{t('aiworkspace.scene.handoffFailed')}</div>}
        {last && !pending && <>
          <TemplateParams params={declared} values={params} onChange={setParams} />
          <label className="aiws-field">{t('aiworkspace.shell.new.template.name')}
            <input aria-label={t('aiworkspace.shell.new.workspace.titleInput')} data-testid="aiws-template-workspace-title" disabled={busy} placeholder={suggested} value={title} onChange={(event) => setTitle(event.target.value)} />
          </label>
          {brief ? <div className="aiws-brief-agent">
            <p>{brief.summary}</p>
            <details><summary>{t('aiworkspace.scene.agentTask')}</summary><pre data-testid="aiws-scene-seed">{seed}</pre></details>
          </div> : <div className="aiws-muted">{scene ? t('aiworkspace.scene.note') : tNode('aiworkspace.shell.new.template.note', { workspace: <b>{t('aiworkspace.shell.new.template.noteWorkspace')}</b> })}</div>}
        </>}
        {failure && <div className="aiws-error" role="alert" data-testid={scene ? 'aiws-scene-failure' : 'aiws-template-failure'}>
          {failure.text}
          {partial && <>
            <button type="button" onClick={() => onOpen(partial.workspace_id)}>{t('aiworkspace.shell.new.template.openPartial')}</button>
            <button type="button" onClick={() => void removePartial(partial)}>{t('aiworkspace.shell.new.template.deletePartial')}</button>
          </>}
        </div>}
      </div>
      <div className="aiws-dialog-actions aiws-scene-actions">
        <button type="button" data-testid={detail ? 'aiws-template-back' : 'aiws-scene-back'} disabled={busy} onClick={back}>{t(pending ? 'aiworkspace.scene.openCreated' : 'aiworkspace.scene.back')}</button>
        {pending ? <button type="button" className="is-primary" disabled={busy} onClick={() => void deliver(pending)}>{t('aiworkspace.scene.sendAgain')}</button>
          : brief && last ? <div className="aiws-brief-create">
            <button type="button" disabled={busy} data-testid="aiws-scene-create" onClick={() => void create()}>
              {creating === 'direct' ? t('aiworkspace.shell.new.template.creating') : t('aiworkspace.scene.direct')}
            </button>
            <button type="button" className="is-primary" disabled={busy} data-testid="aiws-scene-agent" onClick={() => void create(true)}>
              <Sparkles size={16} aria-hidden="true" />{creating === 'agent' ? t('aiworkspace.shell.new.template.creating') : t('aiworkspace.scene.withAgent')}
            </button>
          </div> : <button type="submit" className="is-primary" data-testid={detail ? 'aiws-create-template' : last ? 'aiws-scene-create' : 'aiws-scene-next'} disabled={busy || (scene && !validator)}>
          {busy ? t('aiworkspace.shell.new.template.creating') : last ? t('aiworkspace.shell.new.template.create') : detail ? t('aiworkspace.scene.continue') : t('aiworkspace.scene.next')}
        </button>}
      </div>
    </form>
  )
}

function BriefSummary({ brief, data }: { brief: SceneBrief; data: Json }) {
  return <dl className="aiws-brief-summary" data-testid="aiws-scene-review">
    {brief.fields.slice(0, -1).flat().filter(f => visibleField(f, data)).map(f => {
      const value = fieldText(f, data)
      const label = f.choices.find(c => c.value === value)?.title ?? value
      return <div key={f.pointer}><dt>{f.title}</dt><dd>{label || '—'}</dd></div>
    })}
  </dl>
}

function BriefInputs({ fields, data, entered, problems, onChange }: {
  fields: BriefField[]
  data: Json
  entered: Json
  problems: SceneProblem[]
  onChange: (pointer: string, value: Json | undefined) => void
}) {
  const { t, intl } = useAiwsText()
  return fields.filter(f => visibleField(f, data)).map(f => {
    const { pointer, input, title, placeholder, required } = f
    const value = fieldText(f, data)
    const id = testIdOf(pointer)
    const props = { label: title, pointer, problems, required }
    const change = (v: string) => onChange(pointer, input === 'name' && v ? { name: v } : v)
    const attrs = { placeholder, value, required, 'data-testid': 'aiws-scene-input-' + id }
    if (input === 'choice') return <Labelled key={pointer} {...props} group>
      <div className="aiws-brief-choices">
        {f.choices.map(option => <label key={option.value}>
          <input type="radio" name={id} value={option.value} checked={value === option.value} onChange={() => change(option.value)}
            data-testid={attrs['data-testid'] + '-' + option.value} />
          <span><b>{option.title}</b><span className="aiws-muted">{option.description}</span></span>
        </label>)}
      </div>
    </Labelled>
    if (input === 'currency') {
      const currencies = Intl.supportedValuesOf('currency')
      const names = new Intl.DisplayNames(intl, { type: 'currency' })
      const hint = !value ? t('aiworkspace.scene.currencyUnknown') : !getAt(entered, pointer) ? t('aiworkspace.scene.currencyAuto') : undefined
      return <Labelled key={pointer} {...props} hint={hint}>
        <select {...attrs} onChange={e => change(e.target.value)}>
          <option value="">{t('aiworkspace.scene.choose')}</option>
          {currencies.map(code => <option key={code} value={code}>{code} · {names.of(code)}</option>)}
        </select>
      </Labelled>
    }
    return <Labelled key={pointer} {...props}>
      {input === 'textarea' ? <textarea {...attrs} rows={3} onChange={e => change(e.target.value)} />
        : <input {...attrs} type={input === 'month' ? 'month' : input === 'number' ? 'number' : 'text'}
          {...(input === 'number' ? { min: 1, step: 1, inputMode: 'numeric' } : {})} onChange={e => change(e.target.value)} />}
    </Labelled>
  })
}

function SceneFields({ client, current, root, data, problems, onChange }: {
  client: AiwsClient
  current: SceneWizardStep
  root: Schema
  data: Json
  problems: SceneProblem[]
  onChange: (pointer: string, value: Json | undefined) => void
}) {
  return current.fields.map((f) => {
    const pointer = fieldPointer(f)
    const s = schemaAt(root, pointer)
    if (!s) return null
    const label = typeof f === 'string' ? undefined : f.title
    const hint = typeof f === 'string' ? undefined : f.description
    return (
      <Field key={pointer} schema={s} pointer={pointer} label={label} hint={hint} value={getAt(data, pointer)} problems={problems}
        client={client} required={isRequired(root, pointer)} onChange={(v) => onChange(pointer, v)} />
    )
  })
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
  client: AiwsClient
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
  const { pointer, value, onChange, problems, client } = props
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
      return <Labelled {...common} group><PeoplePicker pointer={pointer} value={isObject(value) ? [value] : []} single client={client} onChange={(list) => onChange(list[0])} /></Labelled>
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
        return <Labelled {...common} group><PeoplePicker pointer={pointer} value={list.filter(isObject)} client={client} onChange={(next) => onChange(next)} /></Labelled>
      }
      return (
        <Labelled {...common} group>
          {list.map((item, i) => (
            <div key={i} className="aiws-scene-item" data-testid={`aiws-scene-item-${id}-${i}`}>
              <Field schema={items} pointer={`${pointer}/${i}`} value={item} problems={problems} client={client} label={t('aiworkspace.scene.item', { n: i + 1 })}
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
            <Field key={key} schema={s} pointer={`${pointer}/${escapeToken(key)}`} value={v[key]} problems={problems} client={client} required={required.includes(key)}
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
function PeoplePicker({ pointer, value, client, single, onChange }: { pointer: string; value: JsonObject[]; client: AiwsClient; single?: boolean; onChange: (next: JsonObject[]) => void }) {
  const { t } = useAiwsText()
  const people = usePeople(client)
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
