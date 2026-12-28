import { useCallback, useEffect, useRef, useState, useSyncExternalStore } from 'react'
import { RefreshCw } from 'lucide-react'
import { ServiceFailure } from '../../api/client'
import { osText } from '../../api/deviceText'
import { describeError } from '../../api/session'
import type { CandidateDevice, DeviceMacroAction, DeviceMacroParam, Json, PreparedDeviceRun, QueryPage, WishPayloadRead } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useWorkspaceCaps } from '../permissions/aclData'
import { WishDialog } from './confirm'
import { DeviceRunProgress } from './DeviceRunProgress'
import { argvText, closeRun, deviceLine, macroChanged, openPublish, paramLabel, prepareRun, problemText, toolsText, valueText, type DeviceRunRequest } from './deviceRuns'
import './deviceRuns.css'

type Shown = Partial<CandidateDevice> & { runtime_id: string; name?: string }

function DeviceChoice({ alias, devices, chosen, disabled, onChoose }: { alias: string; devices: Shown[]; chosen: string; disabled: boolean; onChoose: (id: string) => void }) {
  const { t, dateTime } = useAiwsText()
  return (
    <div role="radiogroup" className="aiws-dr-devices">
      {devices.map((device) => {
        const known = device.usable !== undefined
        const said = known && !device.usable ? problemText(device.error ?? { code: 'EXEC_NOT_GRANTED' }) : ''
        const tools = toolsText(said && device.error?.code === 'TOOL_MISSING' ? Object.fromEntries(Object.entries(device.tools ?? {}).filter(([, tool]) => tool.present)) : device.tools)
        return (
          <label key={device.runtime_id} className="aiws-dr-device" data-testid="aiws-device-choice" data-runtime-id={device.runtime_id} data-usable={known ? String(device.usable) : ''} data-chosen={chosen === device.runtime_id}>
            <input type="radio" name={`aiws-device-${alias}`} checked={chosen === device.runtime_id} disabled={disabled} onChange={() => onChoose(device.runtime_id)} />
            <span className="aiws-dr-device-body">
              <span className="aiws-dr-device-name">
                <b>{device.name || device.runtime_id}</b>
                <span className="aiws-muted">{deviceLine(device)}</span>
                {known && <span className={`aiws-dr-online${device.online ? ' is-on' : ''}`}>{t(device.online ? 'aiworkspace.devicerun.online' : 'aiworkspace.devicerun.offline')}</span>}
              </span>
              {tools && <span className="aiws-muted" data-testid="aiws-device-tools">{tools}</span>}
              {said && <span className="aiws-error">{said}</span>}
              {device.checked_at && <span className="aiws-muted">{t('aiworkspace.devicerun.checkedAt', { at: dateTime(device.checked_at) })}</span>}
            </span>
          </label>
        )
      })}
    </div>
  )
}

export function Commands({ actions, os }: { actions: DeviceMacroAction[]; os?: string }) {
  const { t } = useAiwsText()
  return (
    <ul className="aiws-dr-commands" data-testid="aiws-device-commands">
      {actions.map((action) => (
        <li key={action.action}>
          <span>{action.title || action.action}</span>
          <code>{argvText(action, os)}</code>
          <span className="aiws-muted">{t('aiworkspace.devicerun.commandLimits', { calls: action.max_calls ?? 1, seconds: action.timeout_secs ?? 120 })}</span>
        </li>
      ))}
    </ul>
  )
}

const RECORDS_SHOWN = 200

function RecordPick({ wishId, param, value, disabled, onChange }: { wishId: string; param: DeviceMacroParam; value: string; disabled: boolean; onChange: (value: Json) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const load = useCallback(async (): Promise<{ id: string; label: string }[]> => {
    const payload = (await store.session.read<WishPayloadRead>(wishId)).content.payload
    const input = (payload.program?.manifest as { inputs?: Record<string, { entity_id?: string; fields?: { field_id?: string; name?: string }[] }> } | undefined)?.inputs?.[param.input ?? '']
    if (!input?.entity_id) return []
    const wanted = ((payload.program?.manifest as { params?: Record<string, { show?: string[] }> }).params?.[param.name]?.show ?? []).map((name) => input.fields?.find((f) => f.name === name)?.field_id).filter((id): id is string => Boolean(id))
    const page: QueryPage = await store.session.query({ source_id: input.entity_id, limit: RECORDS_SHOWN })
    return page.rows.map((row) => ({ id: row.record_id, label: (wanted.length ? wanted.map((id) => row.values[id]) : Object.values(row.values)).slice(0, 3).map((v) => valueText(v)).filter(Boolean).join(' · ') || row.record_id }))
  }, [store, wishId, param.input, param.name])
  const rows = useLoad(load).data ?? []
  return (
    <select value={value} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.value)}>
      <option value="">{t('aiworkspace.devicerun.choose')}</option>
      {value && !rows.some((row) => row.id === value) && <option value={value}>{value}</option>}
      {rows.map((row) => <option key={row.id} value={row.id}>{row.label}</option>)}
    </select>
  )
}

function ParamInput({ wishId, param, disabled, onChange }: { wishId: string; param: DeviceMacroParam; disabled: boolean; onChange: (value: Json) => void }) {
  const { t } = useAiwsText()
  const value = valueText(param.value)
  const [draft, setDraft] = useState<string | null>(null)
  const save = () => {
    if (draft !== null && draft !== value) onChange(param.type === 'integer' && draft.trim() ? Number(draft) : draft)
    setDraft(null)
  }
  if (param.type === 'record') return <RecordPick wishId={wishId} param={param} value={value} disabled={disabled} onChange={onChange} />
  if (param.type === 'boolean') return <input type="checkbox" checked={param.value === true} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.checked)} />
  if (param.type === 'system') {
    return (
      <select value={value} disabled={disabled} aria-label={paramLabel(param)} onChange={(event) => onChange(event.target.value)}>
        {!value && <option value="">{t('aiworkspace.devicerun.choose')}</option>}
        {['linux', 'macos', 'windows'].map((os) => <option key={os} value={os}>{osText(os)}</option>)}
      </select>
    )
  }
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

function ParamRow({ wishId, param, given, disabled, onChange }: { wishId: string; param: DeviceMacroParam; given: boolean; disabled: boolean; onChange: (value: Json) => void }) {
  const editable = !given || param.editable === true || param.type === 'command'
  const rows = Array.isArray(param.show) ? param.show as unknown as { name: string; value: Json }[] : []
  return (
    <div className="aiws-dr-param" data-testid="aiws-device-param" data-param={param.name} data-editable={editable}>
      <span className="aiws-props-label">{paramLabel(param)}</span>
      {editable ? <ParamInput key={valueText(param.value)} wishId={wishId} param={param} disabled={disabled} onChange={onChange} /> : rows.length === 0 && <span className="aiws-dr-value">{param.type === 'system' ? osText(valueText(param.value)) : valueText(param.value)}</span>}
      {rows.length > 0 && <dl className="aiws-wd-props">{rows.map((row) => <div key={row.name}><dt>{row.name}</dt><dd>{valueText(row.value)}</dd></div>)}</dl>}
      {param.description && <span className="aiws-muted">{param.description}</span>}
    </div>
  )
}

export function DeviceRunDialog({ request }: { request: DeviceRunRequest }) {
  const store = useStore()
  const { t } = useAiwsText()
  useSyncExternalStore(store.wish.subscribe, store.wish.snapshot)
  const [prepared, setPrepared] = useState<PreparedDeviceRun | null>(request.prepared)
  const [params, setParams] = useState<Record<string, Json>>(request.params)
  const [targets, setTargets] = useState<Record<string, string>>({})
  const [busy, setBusy] = useState<'preparing' | 'starting' | null>(request.prepared ? null : 'preparing')
  const [error, setError] = useState<string | null>(null)
  const [unpublished, setUnpublished] = useState(false)
  const { owner } = useWorkspaceCaps()
  const [runId, setRunId] = useState<string | null>(null)
  const [known, setKnown] = useState<Record<string, CandidateDevice[]>>({})
  const asked = useRef(0)
  const { wishId, trial } = request
  const wish = store.outline.get(wishId)
  const name = wish?.title ?? wish?.name ?? ''

  const ask = useCallback(async (nextParams: Record<string, Json>, nextTargets: Record<string, string>, refresh: boolean) => {
    const turn = ++asked.current
    try {
      const next = await prepareRun(store, request, nextParams, nextTargets, refresh)
      if (asked.current === turn) setPrepared(next)
    } catch (e) {
      if (asked.current === turn) { setError(describeError(e)); setUnpublished(e instanceof ServiceFailure && e.subCode === 'NOT_PUBLISHED'); setPrepared((old) => (old ? { ...old, confirm_token: undefined } : old)) }
    } finally {
      if (asked.current === turn) setBusy(null)
    }
  }, [store, request])
  const prepare = (nextParams: Record<string, Json>, nextTargets: Record<string, string>, refresh = false) => {
    setBusy('preparing')
    setError(null)
    return ask(nextParams, nextTargets, refresh)
  }

  const loadDevices = useCallback(async (refresh: boolean) => {
    if (trial) return
    try {
      const answer = await store.session.deviceMacro('macro.targets', { wish_id: wishId, ...(refresh ? { refresh: true } : {}) })
      setKnown(Object.fromEntries(answer.targets.map((target) => [target.alias, target.devices])))
    } catch { setKnown({}) }
  }, [store, wishId, trial])

  const first = useRef(true)
  useEffect(() => {
    if (!first.current) return
    first.current = false
    queueMicrotask(() => {
      if (!request.prepared) void ask(request.params, {}, false)
      void loadDevices(false)
    })
  }, [request, ask, loadDevices])

  const run = runId ? store.wish.run(wishId) : undefined
  if (run && run.run_id === runId) {
    return (
      <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={() => closeRun(store)} wide
        actions={<button type="button" className="is-primary" data-testid="aiws-device-run-done" onClick={() => closeRun(store)}>{t('aiworkspace.common.close')}</button>}>
        <DeviceRunProgress run={run} />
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
    void prepare(next, targets)
  }
  const chooseDevice = (alias: string, id: string) => {
    const next = { ...targets, [alias]: id }
    setTargets(next)
    void prepare(params, next)
  }
  const shown = () => {
    const next = { ...Object.fromEntries((prepared?.targets ?? []).filter((x) => x.device.usable).map((x) => [x.alias, x.device.runtime_id])), ...targets }
    setTargets(next)
    return next
  }
  const refresh = () => { void Promise.all([loadDevices(true), prepare(params, shown(), true)]) }
  const start = async () => {
    if (!prepared?.confirm_token) return
    setBusy('starting')
    setError(null)
    try {
      const started = await store.wish.beginOnDevices(wishId, prepared.confirm_token, request.options.idempotencyKey)
      setRunId(started.run_id)
      request.started(started)
      macroChanged(store)
    } catch (e) {
      const said = describeError(e)
      await prepare(params, shown())
      setError(said)
    } finally {
      setBusy(null)
    }
  }
  const release = prepared?.release
  const loose = (prepared?.problems ?? []).filter((problem) => !problem.runtime_id)
  const open = prepared?.running
  return (
    <WishDialog title={t(trial ? 'aiworkspace.devicerun.trialTitle' : 'aiworkspace.devicerun.title', { name })} kind="device-run" onClose={() => closeRun(store)} wide actions={<>
      <button type="button" data-testid="aiws-device-cancel" onClick={() => closeRun(store)}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" data-testid="aiws-device-confirm" disabled={busy !== null || !prepared?.confirm_token || Boolean(open)} onClick={() => { void start() }}>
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
        <ParamRow key={param.name} wishId={wishId} param={param} given={Object.hasOwn(request.params, param.name) || (param.from !== undefined && param.value !== undefined)} disabled={busy === 'starting'} onChange={(value) => changeParam(param.name, value)} />
      ))}
      {(release?.targets ?? []).map((target) => {
        const pick = prepared?.targets.find((x) => x.alias === target.alias)
        const system = prepared?.params.find((param) => param.type === 'system' && param.target === target.alias)?.value
        const devices: Shown[] = (target.candidates ?? []).filter((bound) => !system || bound.os === system).map((bound) => (pick?.device.runtime_id === bound.runtime_id ? pick.device : known[target.alias]?.find((d) => d.runtime_id === bound.runtime_id)) ?? bound)
        const asking = busy === 'preparing' && devices.some((d) => d.runtime_id === targets[target.alias])
        return (
          <div key={target.alias} className="aiws-wd-section" data-testid="aiws-device-target" data-target={target.alias}>
            <div className="aiws-dr-target-head">
              <b>{target.title || target.alias}</b>
              <button type="button" className="aiws-link" data-testid="aiws-device-refresh" disabled={busy !== null} onClick={refresh}><RefreshCw size={14} aria-hidden="true" /> {t('aiworkspace.devicerun.refresh')}</button>
            </div>
            <DeviceChoice alias={target.alias} devices={devices} chosen={(asking ? targets[target.alias] : pick?.device.runtime_id) ?? ''} disabled={busy === 'starting'} onChoose={(id) => chooseDevice(target.alias, id)} />
            <details open={target.actions.length <= 3}>
              <summary>{t('aiworkspace.devicerun.commands', { n: target.actions.length })}</summary>
              <Commands actions={target.actions} os={pick?.device.os} />
            </details>
          </div>
        )
      })}
      {loose.length > 0 && <ul className="aiws-wd-list aiws-error" data-testid="aiws-device-problems">{loose.map((problem, i) => <li key={i} data-code={problem.code}>{problemText(problem)}</li>)}</ul>}
      {open && <div className="aiws-warning" data-testid="aiws-device-already">{t(open.state === 'interrupted' ? 'aiworkspace.devicerun.alreadyInterrupted' : 'aiworkspace.devicerun.alreadyRunning')} <button type="button" className="aiws-link" onClick={() => { void store.wish.follow(open.run_id, wishId).catch((e: unknown) => setError(describeError(e))); setRunId(open.run_id) }}>{t('aiworkspace.devicerun.viewRun')}</button></div>}
      {error && <div className="aiws-error" role="alert" data-testid="aiws-device-error">{error}</div>}
      {unpublished && owner && <div className="aiws-inline-form"><button type="button" data-testid="aiws-device-to-publish" onClick={() => { closeRun(store); openPublish(store, wishId) }}>{t('aiworkspace.devicerun.publishOpen')}</button></div>}
    </WishDialog>
  )
}
