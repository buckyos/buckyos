import { useCallback, useState } from 'react'
import type { DelegatedMacroParam, Json, MachineChoice, MacroCommand, QueryPage } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { lineOf } from './commandGrants'
import { machineText, paramLabel, problemText, valueText } from './commandRuns'
import type { Preparation } from './usePreparation'
import './commandRuns.css'

export function Commands({ commands }: { commands: MacroCommand[] }) {
  if (!commands.length) return null
  return (
    <ul className="aiws-dr-commands" data-testid="aiws-device-commands">
      {commands.map((command) => <li key={command.name} data-command={command.name}><CommandName command={command} /></li>)}
    </ul>
  )
}

/** A command by its name, and what is really started when that is something else. */
export function CommandName({ command }: { command: MacroCommand }) {
  const line = lineOf(command)
  return <span className="aiws-dr-command"><code>{command.name}</code>{line && <code className="aiws-muted" data-testid="aiws-command-line">{line}</code>}</span>
}

const RECORDS_SHOWN = 200

function RecordPick({ param, value, disabled, onChange }: { param: DelegatedMacroParam; value: string; disabled: boolean; onChange: (value: Json) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const load = useCallback(async (): Promise<{ id: string; label: string }[]> => {
    if (!param.input_id) return []
    const shown = Array.isArray(param.show) ? param.show : []
    const names = shown.map((entry) => typeof entry === 'string' ? entry : (entry as { name: string }).name)
    const wanted = names.map((name) => param.field_ids?.[name]).filter((id): id is string => Boolean(id))
    const page: QueryPage = await store.session.query({ source_id: param.input_id, limit: RECORDS_SHOWN })
    return page.rows.map((row) => ({ id: row.record_id, label: (wanted.length ? wanted.map((id) => row.values[id]) : Object.values(row.values)).slice(0, 3).map((v) => valueText(v)).filter(Boolean).join(' · ') || row.record_id }))
  }, [store, param])
  const rows = useLoad(load).data ?? []
  return (
    <select value={value} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.value)}>
      <option value="">{t('aiworkspace.devicerun.choose')}</option>
      {value && !rows.some((row) => row.id === value) && <option value={value}>{value}</option>}
      {rows.map((row) => <option key={row.id} value={row.id}>{row.label}</option>)}
    </select>
  )
}

function MachinePick({ label, choices, value, optional = false, disabled, onChange }: { label: string; choices: MachineChoice[]; value: string; optional?: boolean; disabled: boolean; onChange: (value: string) => void }) {
  const { t } = useAiwsText()
  const known = choices.some((c) => c.value === value)
  return (
    <select value={known ? value : ''} disabled={disabled || choices.length === 0} aria-label={label} onChange={(event) => onChange(event.target.value)}>
      {(optional || !known) && <option value="">{t(!choices.length ? 'aiworkspace.devicerun.noMachine' : optional ? 'aiworkspace.data.value.notSet' : 'aiworkspace.devicerun.choose')}</option>}
      {choices.map((c) => <option key={c.value} value={c.value}>{machineText(c)}</option>)}
    </select>
  )
}

function ParamInput({ param, disabled, onChange }: { param: DelegatedMacroParam; disabled: boolean; onChange: (value: Json) => void }) {
  const { t } = useAiwsText()
  const value = valueText(param.value)
  const [draft, setDraft] = useState<string | null>(null)
  const save = () => {
    if (draft !== null && draft !== value) onChange(param.type === 'integer' && draft.trim() ? Number(draft) : draft)
    setDraft(null)
  }
  if (param.type === 'record') return <RecordPick param={param} value={value} disabled={disabled} onChange={onChange} />
  if (param.type === 'boolean') return <input type="checkbox" checked={param.value === true} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.checked)} />
  if (param.type === 'runtime') return <MachinePick label={paramLabel(param)} choices={param.choices ?? []} value={value} optional={param.optional} disabled={disabled} onChange={onChange} />
  if (param.values?.length) {
    return (
      <select value={value} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.value)}>
        {!value && <option value="">{t('aiworkspace.devicerun.choose')}</option>}
        {param.values.map((v) => <option key={valueText(v)} value={valueText(v)}>{valueText(v)}</option>)}
      </select>
    )
  }
  const common = { value: draft ?? value, disabled, 'aria-label': paramLabel(param), onBlur: save }
  if (param.type === 'text') return <textarea rows={6} {...common} onChange={(event) => setDraft(event.target.value)} />
  return <input type={param.type === 'integer' ? 'number' : 'text'} {...common} onChange={(event) => setDraft(event.target.value)} />
}

function ParamRow({ param, given, disabled, onChange }: { param: DelegatedMacroParam; given: boolean; disabled: boolean; onChange: (value: Json) => void }) {
  const editable = !given || param.editable === true
  const rows = Array.isArray(param.show) ? param.show.filter((row): row is { name: string; value: Json } => typeof row === 'object' && !!row && 'name' in row && 'value' in row) : []
  return (
    <div className="aiws-dr-param" data-testid="aiws-device-param" data-param={param.name} data-editable={editable}>
      <span className="aiws-props-label">{paramLabel(param)}</span>
      {editable ? <ParamInput key={valueText(param.value)} param={param} disabled={disabled} onChange={onChange} /> : rows.length === 0 && <span className="aiws-dr-value">{param.type === 'runtime' ? machineText(param.choices?.find((c) => c.value === param.value) ?? { value: valueText(param.value) }) : valueText(param.value)}</span>}
      {rows.length > 0 && <dl className="aiws-wd-props">{rows.map((row) => <div key={row.name}><dt>{row.name}</dt><dd>{valueText(row.value)}</dd></div>)}</dl>}
      {param.description && <span className="aiws-muted">{param.description}</span>}
    </div>
  )
}

/** The parameters of a run and, when it has to be asked, the machine it runs on. `given`: what came with the request. */
export function RunInputs({ preparation, given = {}, disabled }: { preparation: Preparation; given?: Record<string, Json>; disabled: boolean }) {
  const { t } = useAiwsText()
  const { prepared, runtime, setParam, setRuntime } = preparation
  return (
    <>
      {(prepared?.params ?? []).map((param) => (
        <ParamRow key={param.name} param={param} given={Object.hasOwn(given, param.name) || (param.from !== undefined && param.value !== undefined)} disabled={disabled} onChange={(value) => setParam(param.name, value)} />
      ))}
      {prepared?.runtimes && (
        <div className="aiws-dr-param" data-testid="aiws-device-runtime">
          <span className="aiws-props-label">{t('aiworkspace.devicerun.machine')}</span>
          <MachinePick label={t('aiworkspace.devicerun.machine')} choices={prepared.runtimes} value={runtime ?? prepared.runtime?.runtime_id ?? ''} disabled={disabled} onChange={setRuntime} />
        </div>
      )}
    </>
  )
}

export function RunProblems({ preparation }: { preparation: Preparation }) {
  const problems = preparation.prepared?.problems ?? []
  if (!problems.length) return null
  const label = (name: string) => paramLabel(preparation.prepared?.params.find((p) => p.name === name) ?? { name })
  return (
    <ul className="aiws-wd-list aiws-error" data-testid="aiws-device-problems">
      {problems.map((problem, i) => <li key={i} data-code={problem.code}>{problemText({ ...problem, ...(problem.param ? { param: label(problem.param) } : {}) })}</li>)}
    </ul>
  )
}
