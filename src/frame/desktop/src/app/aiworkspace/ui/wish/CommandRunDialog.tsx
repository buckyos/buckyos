import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { RefreshCw } from 'lucide-react'
import { ServiceFailure } from '../../api/client'
import { describeError } from '../../api/session'
import type { MacroCommand, DelegatedMacroParam, Json, PreparedCommandRun, QueryPage } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useWorkspaceCaps } from '../permissions/aclData'
import { commandKey } from './commandGrants'
import { DeviceRoot } from './DeviceBinding'
import { useDeviceRoots } from './deviceDirectory'
import { WishDialog } from './confirm'
import { CommandRunProgress } from './CommandRunProgress'
import { closeRun, effectText, macroChanged, openPublish, paramLabel, prepareRun, problemText, valueText, type CommandRunRequest } from './commandRuns'
import './commandRuns.css'

export function Commands({ commands, missing, agent }: { commands: MacroCommand[]; missing?: Set<string>; agent?: string }) {
  const { t } = useAiwsText()
  const executors = commands.some((c) => c.binding?.executor_id)
  const roots = useDeviceRoots(executors || commands.some((c) => c.binding?.node_did) ? agent : undefined, executors)
  if (!commands.length) return null
  return (
    <ul className="aiws-dr-commands" data-testid="aiws-device-commands">
      {commands.map((command) => (
        <li key={commandKey(command)} data-command={command.id} data-resource={command.resource}>
          <b>{command.execution && (command.execution === 'krpc' ? t('aiworkspace.devicerun.binding.service') : t('aiworkspace.devicerun.binding.device'))} {command.id} v{command.version} · {command.resource}</b>
          {typeof command.binding?.account === 'string' && <span>{[command.binding.name || command.binding.runtime_id, command.binding.account, command.binding.profile_id, command.binding.root].filter(Boolean).join(' · ')}</span>}
          {command.execution === 'external' && command.binding && <code>{valueText(command.binding.program)} {JSON.stringify(command.binding.argv)}</code>}
          <span className="aiws-muted">{[effectText(command.effect), command.timeout_ms ? t('aiworkspace.devicerun.commandLimits', { calls: command.max_calls, seconds: command.timeout_ms / 1000 }) : '× ' + command.max_calls].filter(Boolean).join(' · ')}</span>
          {command.binding && Object.keys(command.binding).length > 0 && <code>{valueText(command.binding)}</code>}
          {command.binding && commands.find((c) => c.resource === command.resource) === command && <DeviceRoot device={roots.data?.find((r) =>
            r.runtime_id === command.binding?.runtime_id && r.node_did === command.binding?.node_did &&
            r.executor_id === command.binding?.executor_id && r.profile_id === command.binding?.profile_id)} />}
          {missing?.has(commandKey(command)) && <span className="aiws-warning">{t('aiworkspace.devicerun.missing')}</span>}
        </li>
      ))}
    </ul>
  )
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
      {editable ? <ParamInput key={valueText(param.value)} param={param} disabled={disabled} onChange={onChange} /> : rows.length === 0 && <span className="aiws-dr-value">{valueText(param.value)}</span>}
      {rows.length > 0 && <dl className="aiws-wd-props">{rows.map((row) => <div key={row.name}><dt>{row.name}</dt><dd>{valueText(row.value)}</dd></div>)}</dl>}
      {param.description && <span className="aiws-muted">{param.description}</span>}
    </div>
  )
}

export function CommandRunDialog({ request }: { request: CommandRunRequest }) {
  const store = useStore()
  const { t } = useAiwsText()
  useSyncExternalStore(store.wish.subscribe, store.wish.snapshot)
  const [prepared, setPrepared] = useState<PreparedCommandRun | null>(request.prepared)
  const [params, setParams] = useState<Record<string, Json>>(request.params)
  const [busy, setBusy] = useState<'preparing' | 'starting' | null>(request.prepared ? null : 'preparing')
  const [error, setError] = useState<string | null>(null)
  const [publishAction, setPublishAction] = useState<'NOT_PUBLISHED' | 'GRANT_REVOKED' | null>(null)
  const { owner } = useWorkspaceCaps()
  const [runId, setRunId] = useState<string | null>(null)
  const asked = useRef(0)
  const { wishId, trial } = request
  const wish = store.outline.get(wishId)
  const name = wish?.title ?? wish?.name ?? ''

  const ask = useCallback(async (nextParams: Record<string, Json>) => {
    const turn = ++asked.current
    try {
      const next = await prepareRun(store, request, nextParams)
      if (asked.current === turn) {
        setPublishAction(null)
        setPrepared(next)
      }
    } catch (e) {
      if (asked.current === turn) {
        const code = e instanceof ServiceFailure ? e.subCode : undefined
        setError(describeError(e))
        setPublishAction(code === 'NOT_PUBLISHED' || code === 'GRANT_REVOKED' ? code : null)
        setPrepared((old) => (old && code !== 'GRANT_REVOKED' ? { ...old, confirm_token: undefined } : null))
      }
    } finally {
      if (asked.current === turn) setBusy(null)
    }
  }, [store, request])
  const prepare = (nextParams: Record<string, Json>) => {
    setBusy('preparing')
    setError(null)
    return ask(nextParams)
  }

  const first = useRef(true)
  useEffect(() => {
    if (!first.current) return
    first.current = false
    queueMicrotask(() => {
      if (!request.prepared) void ask(request.params)
    })
  }, [request, ask])

  const run = runId ? store.wish.run(wishId) : undefined
  if (run && run.run_id === runId) {
    return (
      <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={() => closeRun(store)} wide
        actions={<button type="button" className="is-primary" data-testid="aiws-device-run-done" onClick={() => closeRun(store)}>{t('aiworkspace.common.close')}</button>}>
        <CommandRunProgress run={run} />
        {trial && run.state === 'succeeded' && (
          <div className="aiws-wd-section" data-testid="aiws-device-trial-results">
            <b>{t('aiworkspace.devicerun.trialResults')}</b>
            <pre className="aiws-wd-json">{JSON.stringify(run.trial_results ?? {}, null, 2)}</pre>
          </div>
        )}
      </WishDialog>
    )
  }

  const changeParam = (param: string, value: Json) => {
    const next = { ...params }
    if (value === '' || value === null) delete next[param]
    else next[param] = value
    setParams(next)
    void prepare(next)
  }
  const start = async () => {
    if (busy || !prepared?.ready || !prepared.confirm_token) return
    setBusy('starting')
    setError(null)
    try {
      const started = await store.wish.beginDelegated(wishId, prepared.confirm_token, request.options.idempotencyKey)
      setRunId(started.run_id)
      request.started(started)
      macroChanged(store)
    } catch (e) {
      const said = describeError(e)
      await prepare(params)
      setError(said)
    } finally {
      setBusy(null)
    }
  }
  const release = prepared?.release
  const problems = prepared?.problems ?? []
  const open = prepared?.running
  return (
    <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={() => closeRun(store)} wide actions={<>
      <button type="button" data-testid="aiws-device-cancel" onClick={() => closeRun(store)}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-device-confirm" disabled={busy !== null || !prepared?.ready || !prepared.confirm_token || Boolean(open)} onClick={() => { void start() }}>
        {t(busy === 'starting' ? 'aiworkspace.devicerun.starting' : trial ? 'aiworkspace.devicerun.tryNow' : 'aiworkspace.devicerun.confirm')}
      </button>
    </>}>
      {release && (
        <div className="aiws-dr-release">
          <span data-testid="aiws-device-release">{trial ? t('aiworkspace.devicerun.trialNote') : t('aiworkspace.devicerun.version', { version: release.version })}</span>
          <span className="aiws-muted">{t('aiworkspace.devicerun.byAgent', { agent: release.agent_id ?? '' })}</span>
        </div>
      )}
      {!prepared && !error && <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
      {(prepared?.params ?? []).map((param) => (
        <ParamRow key={param.name} param={param} given={Object.hasOwn(request.params, param.name) || (param.from !== undefined && param.value !== undefined)} disabled={busy === 'starting'} onChange={(value) => changeParam(param.name, value)} />
      ))}
      <div className="aiws-dr-target-head">
        <b>{release && t('aiworkspace.devicerun.commands', { n: release.commands.length })}</b>
        <button type="button" className="aiws-link" data-testid="aiws-device-refresh" disabled={busy !== null} onClick={() => { void prepare(params) }}><RefreshCw size={14} aria-hidden="true" /> {t('aiworkspace.devicerun.refresh')}</button>
      </div>
      <Commands commands={release?.commands ?? []} agent={release?.agent_id} />
      {problems.length > 0 && <ul className="aiws-wd-list aiws-error" data-testid="aiws-device-problems">{problems.map((problem, i) => <li key={i} data-code={problem.code}>{problemText(problem)}</li>)}</ul>}
      {open && <div className="aiws-warning" data-testid="aiws-device-already">{t(open.state === 'interrupted' ? 'aiworkspace.devicerun.alreadyInterrupted' : 'aiworkspace.devicerun.alreadyRunning')} <button type="button" className="aiws-link" onClick={() => { void store.wish.follow(open.run_id, wishId).catch((e: unknown) => setError(describeError(e))); setRunId(open.run_id) }}>{t('aiworkspace.devicerun.viewRun')}</button></div>}
      {error && <div className="aiws-error" role="alert" data-testid="aiws-device-error">{owner && publishAction === 'GRANT_REVOKED' ? t('aiworkspace.devicerun.error.republishOwner') : error}</div>}
      {publishAction && owner && !trial && <div className="aiws-inline-form"><button type="button" disabled={busy !== null} data-testid="aiws-device-to-publish" onClick={() => { closeRun(store); openPublish(store, wishId) }}>{t(publishAction === 'GRANT_REVOKED' ? 'aiworkspace.devicerun.publishAgain' : 'aiworkspace.devicerun.publishOpen')}</button></div>}
    </WishDialog>
  )
}
