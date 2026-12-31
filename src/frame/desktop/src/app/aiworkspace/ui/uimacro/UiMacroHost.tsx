/* The window of a front-end macro's call: one frame for its questions, what changed meanwhile, and why it stopped; the
 * confirmation of the background run is the one every delegated run has (CommandRunDialog). */

import { useCallback, useEffect, useMemo, useSyncExternalStore } from 'react'
import type { Json, UiField } from '../../api/types'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { DraftRecordForm, useDraftRecord, type DraftFieldDef } from '../table/RecordForm'
import type { ValueDef } from '../values'
import { CommandRunDialog } from '../wish/CommandRunDialog'
import { CommandRunProgress } from '../wish/CommandRunProgress'
import { paramLabel, valueText } from '../wish/commandRuns'
import { WishDialog } from '../wish/confirm'
import { endUiCalls, uiCallsOf, type UiCall, type UiFormPhase } from './calls'
import { BlockDialog } from './BlockDialog'
import { answerOf, entryTitle, recordId } from './contract'
import { readRecords, type UiRecord } from './reader'
import './uimacro.css'

export function UiMacroHost() {
  const store = useStore()
  const { emitter } = uiCallsOf(store)
  const call = useSyncExternalStore(emitter.subscribe, () => uiCallsOf(store).shown)
  const phase = useSyncExternalStore(emitter.subscribe, () => uiCallsOf(store).shown?.phase ?? null)
  const working = useSyncExternalStore(emitter.subscribe, () => uiCallsOf(store).shown?.working ?? false)
  useEffect(() => () => endUiCalls(store), [store])
  useMobileBackHandler(call ? call.close : null)
  if (!call || !phase) return null
  switch (phase.kind) {
    case 'form': return <FormWindow key={phase.round} call={call} phase={phase} working={working} />
    case 'confirm': return <CommandRunDialog key={phase.request.id} request={phase.request} />
    case 'run': return <RunWindow call={call} runId={phase.runId} />
    case 'changed': return <ChangedWindow call={call} titles={phase.titles} />
    case 'failed': return <FailedWindow call={call} error={phase.error} at={phase.at} />
  }
}

function ChangedWindow({ call, titles }: { call: UiCall; titles: string[] }) {
  const { t } = useAiwsText()
  return (
    <WishDialog title={call.title} kind="ui-changed" onClose={call.close} wide actions={<>
      <button type="button" onClick={call.close}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" autoFocus data-testid="aiws-ui-again" onClick={call.again}>{t('aiworkspace.uimacro.changed.look')}</button>
    </>}>
      <p>{t('aiworkspace.uimacro.changed.text')}</p>
      <ul className="aiws-wd-list" data-testid="aiws-ui-changed">{titles.map((title) => <li key={title}>{title}</li>)}</ul>
    </WishDialog>
  )
}

/** A run by its id, as the service knows it now: what it was given, each step with its device and output, how it ended. */
function RunWindow({ call, runId }: { call: UiCall; runId: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const run = useSyncExternalStore(store.wish.subscribe, () => store.wish.runById(runId))
  const wish = store.outline.get(run?.wish_id ?? '')
  const asked = JSON.stringify(run?.params.params ?? {})
  const wishId = run?.wish_id
  const load = useCallback(async () => {
    const { release } = await store.session.delegatedMacro('macro.get', { wish_id: wishId ?? '' })
    return Promise.all(Object.entries(JSON.parse(asked) as Record<string, Json>).filter(([, value]) => value !== null && value !== '').map(async ([name, value]) => {
      const spec = release?.params.find((p) => p.name === name)
      const [found] = spec?.type === 'record' && spec.input_id ? await readRecords(store, spec.input_id, [String(value)]) : []
      return { name, label: spec ? paramLabel(spec) : name, value: found?.record.title ?? valueText(value) }
    }))
  }, [store, wishId, asked])
  const given = useLoad(load).data ?? []
  return (
    <WishDialog title={wish?.title ?? wish?.name ?? call.title} kind="ui-run" onClose={call.close} wide actions={<button type="button" className="is-primary" autoFocus data-testid="aiws-ui-run-close" onClick={call.close}>{t('aiworkspace.common.close')}</button>}>
      {given.length > 0 && <dl className="aiws-wd-props" data-testid="aiws-ui-run-given">{given.map((one) => <div key={one.name}><dt>{one.label}</dt><dd>{one.value}</dd></div>)}</dl>}
      {run && <CommandRunProgress run={run} />}
    </WishDialog>
  )
}

function FailedWindow({ call, error, at }: { call: UiCall; error: string; at?: string }) {
  const { t } = useAiwsText()
  return (
    <WishDialog title={call.title} kind="ui-failed" onClose={call.close} wide actions={<>
      <button type="button" onClick={call.close}>{t('aiworkspace.common.close')}</button>
      <button type="button" className="is-primary" autoFocus data-testid="aiws-ui-back" onClick={call.again}>{t('aiworkspace.uimacro.back')}</button>
    </>}>
      <div className="aiws-error" role="alert" data-testid="aiws-ui-error" data-at={at}>{error}</div>
    </WishDialog>
  )
}

function defOf(field: UiField, choices: UiRecord[] | undefined): ValueDef {
  const required = !field.optional
  if (choices) return { type: 'select', required, options: choices.map((one) => ({ option_id: one.record_id, label: one.title })) }
  switch (field.type) {
    case 'enum': return { type: 'select', required, options: (field.values ?? []).map((value) => ({ option_id: value, label: value })) }
    case 'integer': return { type: 'number', required }
    case 'boolean': return { type: 'boolean', required }
    case 'time': return { type: 'datetime', required }
    default: return { type: 'text', required }
  }
}

/** A value that is only shown: a record with its fields, else the value. */
function ShownValue({ value }: { value: Json | undefined }) {
  const { t } = useAiwsText()
  if (value && typeof value === 'object' && !Array.isArray(value) && typeof value.record_id === 'string') {
    const record = value as unknown as UiRecord
    const rows = Object.entries(record.fields ?? {}).filter(([, v]) => v !== null && v !== '' && !(Array.isArray(v) && v.length === 0))
    return (
      <div className="aiws-ui-record" data-testid="aiws-ui-record" data-record-id={record.record_id}>
        <b>{record.title}</b>
        {rows.length > 0 && <dl className="aiws-wd-props">{rows.map(([name, v]) => <div key={name}><dt>{name}</dt><dd>{valueText(v)}</dd></div>)}</dl>}
      </div>
    )
  }
  if (typeof value === 'boolean') return <span className="aiws-ui-text">{t(value ? 'aiworkspace.common.yes' : 'aiworkspace.common.no')}</span>
  return <span className="aiws-ui-text">{valueText(value) || <span className="aiws-muted">{t('aiworkspace.data.value.notSet')}</span>}</span>
}

function FormWindow({ call, phase, working }: { call: UiCall; phase: UiFormPhase; working: boolean }) {
  const { t } = useAiwsText()
  const { spec, initial, choices, cellId } = phase
  const title = spec.title ?? call.title
  if (cellId) {
    return (
      <WishDialog title={title} kind="ui-form" onClose={call.close} wide>
        {spec.description && <p className="aiws-muted">{spec.description}</p>}
        <BlockDialog cellId={cellId} name={phase.name} spec={spec} initial={initial} choices={choices} working={working} onAnswer={(values) => call.submitForm(values)} onCancel={call.close} />
      </WishDialog>
    )
  }
  return <StandardForm title={title} call={call} phase={phase} working={working} submitText={spec.submit ?? t('aiworkspace.uimacro.next')} />
}

function StandardForm({ title, call, phase, working, submitText }: { title: string; call: UiCall; phase: UiFormPhase; working: boolean; submitText: string }) {
  const { t } = useAiwsText()
  const { spec, initial, choices } = phase
  const byName = useMemo(() => new Map(spec.fields.map((field) => [field.name, field])), [spec])
  const fields = useMemo(() => spec.fields.map((field): DraftFieldDef => ({
    id: field.name, name: entryTitle(field.name, field), def: defOf(field, choices[field.name]), testId: `aiws-ui-field-${field.name}`,
    start: initial[field.name] === '' ? undefined : choices[field.name] ? recordId('record', initial[field.name]) : initial[field.name],
  })), [spec, initial, choices])
  const draft = useDraftRecord(fields)
  const shown = (field: UiField) => field.readonly || (field.type === 'record' && !choices[field.name])
  const submit = () => {
    if (working) return
    const given: Record<string, Json | undefined> = { ...draft.values }
    for (const field of spec.fields) {
      if (shown(field)) given[field.name] = initial[field.name]
      else if (field.type === 'record') given[field.name] = choices[field.name].find((one) => one.record_id === given[field.name]) as Json | undefined
    }
    const { values, problems } = answerOf(spec.fields, given, t('aiworkspace.uimacro.value.empty'))
    const wrong = { ...problems, ...draft.invalid }
    draft.setErrors(wrong)
    if (Object.keys(wrong).length === 0) call.submitForm(values)
  }
  return (
    <WishDialog title={title} kind="ui-form" onClose={call.close} wide actions={<>
      <button type="button" data-testid="aiws-ui-cancel" onClick={call.close}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-ui-submit" disabled={working} aria-busy={working} onClick={submit}>{working ? t('aiworkspace.devicerun.preparing') : submitText}</button>
    </>}>
      <form className="aiws-ui-form" data-testid="aiws-ui-form" data-dialog={phase.name} inert={working} onSubmit={(event) => { event.preventDefault(); submit() }}>
        {spec.description && <p className="aiws-muted">{spec.description}</p>}
        <DraftRecordForm fields={fields} draft={draft} ariaLabel={(name) => name} autoFocusFirst={false} parts={{
          replace: (item) => {
            const field = byName.get(item.id)
            if (!field) return undefined
            const error = draft.errors[item.id]
            if (!shown(field) && field.type !== 'text' && !field.description && !field.placeholder) return undefined
            const id = `aiws-ui-${phase.name}-${field.name}`
            const raw = draft.rawFor(item)
            return (
              <div className="aiws-record-row" data-testid={item.testId} data-type={field.type} data-invalid={error ? 'true' : undefined}>
                <label className="aiws-record-label" htmlFor={shown(field) ? undefined : id}>{item.name}{!field.optional && !shown(field) && <span className="aiws-required" aria-hidden="true"> *</span>}</label>
                <div className="aiws-record-control">
                  {shown(field) ? <ShownValue value={initial[field.name]} />
                    : field.type === 'text' ? <textarea id={id} className="aiws-field-input" rows={4} value={String(raw)} placeholder={field.placeholder} aria-invalid={error ? true : undefined} onChange={(event) => draft.set(item.id, event.target.value)} />
                      : item.def.type === 'select' ? <select id={id} className="aiws-field-input" value={String(raw)} aria-invalid={error ? true : undefined} onChange={(event) => draft.set(item.id, event.target.value)}>
                        <option value="">{t('aiworkspace.data.value.notSet')}</option>
                        {(item.def.options ?? []).map((one) => <option key={one.option_id} value={one.option_id}>{one.label}</option>)}
                      </select>
                        : field.type === 'boolean' ? <input id={id} type="checkbox" checked={raw === 'true'} onChange={(event) => draft.set(item.id, event.target.checked ? 'true' : 'false')} />
                          : <input id={id} className="aiws-field-input" type={field.type === 'time' ? 'datetime-local' : 'text'} inputMode={field.type === 'integer' ? 'numeric' : undefined} value={String(raw)} placeholder={field.placeholder} aria-invalid={error ? true : undefined} onChange={(event) => draft.set(item.id, event.target.value)} />}
                </div>
                {field.description && <div className="aiws-muted aiws-record-error">{field.description}</div>}
                {error && <div className="aiws-error aiws-record-error" role="alert" data-testid="aiws-ui-field-error">{error}</div>}
              </div>
            )
          },
        }} />
      </form>
    </WishDialog>
  )
}
