import { useCallback, useState } from 'react'
import { X } from 'lucide-react'
import { describeError } from '../../api/session'
import type { DeviceMacro, DeviceMacroTarget, Json, OwnedDevice, OwnedDevices } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { subjectProblem } from '../permissions/logic'
import { SubjectPicker } from '../permissions/SubjectPicker'
import { WishDialog } from './confirm'
import { Commands } from './DeviceRunDialog'
import { osText } from '../../api/deviceText'
import { deviceLine, macroChanged, openPublish, problemText, toolsText, tryOnDevices } from './deviceRuns'
import './deviceRuns.css'

type Bindings = Record<string, Record<string, { root?: string }>>

function DeviceBind({ target, device, bound, confirmed, onBind, onRoot, onConfirm }: {
  target: DeviceMacroTarget
  device: OwnedDevice
  bound: { root?: string } | undefined
  confirmed: boolean
  onBind: (on: boolean) => void
  onRoot: (root: string) => void
  onConfirm: (on: boolean) => void
}) {
  const { t } = useAiwsText()
  const fits = target.os.length === 0 || target.os.includes(device.os ?? '')
  const said = !device.online ? t('aiworkspace.devicerun.offline') : !fits ? t('aiworkspace.devicerun.osUnsupported', { os: target.os.map(osText).join(', ') }) : device.error ? problemText(device.error) : device.exec === false ? problemText({ code: 'EXEC_NOT_GRANTED' }) : ''
  const tools = toolsText(device.tools && Object.fromEntries(Object.entries(device.tools).filter(([name]) => target.commands.includes(name))))
  return (
    <div className="aiws-dr-bind" data-testid="aiws-device-bind" data-runtime-id={device.runtime_id} data-bound={Boolean(bound)}>
      <label className="aiws-dr-device">
        <input type="checkbox" checked={Boolean(bound)} disabled={Boolean(said) && !bound} onChange={(event) => onBind(event.target.checked)} />
        <span className="aiws-dr-device-body">
          <span className="aiws-dr-device-name"><b>{device.name || device.runtime_id}</b><span className="aiws-muted">{[deviceLine(device), device.account].filter(Boolean).join(' · ')}</span></span>
          {tools && <span className="aiws-muted">{tools}</span>}
          {said && <span className="aiws-error">{said}</span>}
        </span>
      </label>
      {bound && (device.roots ?? []).length > 1 && (
        <label className="aiws-dr-root">
          <span>{t('aiworkspace.devicerun.root')}</span>
          <select value={bound.root ?? device.root ?? ''} onChange={(event) => onRoot(event.target.value)}>{(device.roots ?? []).map((root) => <option key={root} value={root}>{root}</option>)}</select>
        </label>
      )}
      {bound && (device.roots ?? []).length <= 1 && device.root && <span className="aiws-muted aiws-dr-root">{t('aiworkspace.devicerun.rootIs', { root: device.root })}</span>}
      {bound && device.hosts_buckyos && (
        <label className="aiws-warning aiws-dr-host" data-testid="aiws-device-host-confirm">
          <input type="checkbox" checked={confirmed} onChange={(event) => onConfirm(event.target.checked)} />
          <span>{t('aiworkspace.devicerun.hostWarning', { account: device.account ?? '' })}</span>
        </label>
      )}
    </div>
  )
}

function PublishForm({ wishId, macro, others }: { wishId: string; macro: DeviceMacro; others: DeviceMacro[] }) {
  const store = useStore()
  const { t } = useAiwsText()
  const labels = useLabels()
  const contract = macro.draft
  const old = macro.release
  const like = old ? [macro] : others.filter((one) => one.release && one.wish_id !== wishId).sort((a, b) => (b.release?.opened_at ?? '').localeCompare(a.release?.opened_at ?? ''))
  const [agent, setAgent] = useState<string | undefined>(like[0]?.release?.agent_id)
  const [bindings, setBindings] = useState<Bindings>(() => Object.fromEntries((contract?.targets ?? []).map((target) => [target.alias, Object.fromEntries((like.flatMap((one) => one.release?.targets ?? []).find((x) => x.alias === target.alias)?.candidates ?? []).filter((b) => target.os.length === 0 || target.os.includes(b.os ?? '')).map((b) => [b.runtime_id, b.root ? { root: b.root } : {}]))])))
  const [confirmed, setConfirmed] = useState<ReadonlySet<string>>(new Set())
  const [runners, setRunners] = useState<string[]>(macro.runners?.length ? macro.runners : like[0]?.runners ?? [])
  const [adding, setAdding] = useState('')
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const commands = [...new Set((contract?.targets ?? []).flatMap((target) => target.commands))].join(' ')
  const load = useCallback((): Promise<OwnedDevices> => store.session.deviceMacro('macro.devices', { ...(agent ? { agent } : {}), commands: commands.split(' ').filter(Boolean) }), [store, agent, commands])
  const owned = useLoad(load)
  const targets = contract?.targets ?? []
  const devices = [...(owned.data?.devices ?? [])].sort((a, b) => Number(b.online) - Number(a.online) || (a.name || a.runtime_id).localeCompare(b.name || b.runtime_id))
  const chosen = Object.fromEntries(targets.map((target) => [target.alias, Object.entries(bindings[target.alias] ?? {}).filter(([id]) => devices.some((d) => d.runtime_id === id)).map(([runtime_id, b]) => ({ runtime_id, ...b }))]))
  const hosts = devices.filter((d) => d.hosts_buckyos && Object.values(chosen).some((list) => list.some((b) => b.runtime_id === d.runtime_id)))
  const ready = targets.every((target) => chosen[target.alias].length > 0) && hosts.every((d) => confirmed.has(d.runtime_id))
  const body = { bindings: chosen, ...(owned.data?.agent_id ? { agent: owned.data.agent_id } : {}), confirm_buckyos: hosts.map((d) => d.runtime_id), draft_digest: macro.draft_digest ?? null }
  const bind = (alias: string, id: string, value: { root?: string } | null) => setBindings((before) => {
    const list = { ...before[alias] }
    if (value) list[id] = value
    else delete list[id]
    return { ...before, [alias]: list }
  })
  const publish = async () => {
    setBusy(true)
    setError(null)
    try {
      await store.session.deviceMacro('macro.publish', { wish_id: wishId, ...body, open: true, subjects: runners } as unknown as Record<string, Json>)
      macroChanged(store)
      openPublish(store, null)
    } catch (e) {
      setError(describeError(e))
    } finally {
      setBusy(false)
    }
  }
  const add = (subject: string) => { setRunners((before) => (before.includes(subject) ? before : [...before, subject])); setAdding('') }
  const problem = adding ? subjectProblem(adding, labels.groups) : null
  return (
    <WishDialog title={t('aiworkspace.devicerun.publishTitle', { name: macro.title ?? '' })} kind="device-publish" onClose={() => openPublish(store, null)} wide actions={<>
      <button type="button" onClick={() => openPublish(store, null)}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" data-testid="aiws-device-trial" disabled={busy || !ready} onClick={() => tryOnDevices(store, wishId, body)}>{t('aiworkspace.devicerun.tryOut')}</button>
      <button type="button" className="is-primary" data-testid="aiws-device-publish" disabled={busy || !ready} onClick={() => { void publish() }}>{t(busy ? 'aiworkspace.devicerun.publishing' : 'aiworkspace.devicerun.publish')}</button>
    </>}>
      <div className="aiws-muted">{t('aiworkspace.devicerun.publishHint')}</div>
      {(owned.data?.agents.length ?? 0) > 1 && (
        <label className="aiws-inline-form">
          <span>{t('aiworkspace.devicerun.agent')}</span>
          <select data-testid="aiws-device-agent" value={owned.data?.agent_id ?? agent ?? ''} onChange={(event) => setAgent(event.target.value)}>
            <option value="" disabled>{t('aiworkspace.devicerun.choose')}</option>
            {owned.data?.agents.map((a) => <option key={a.agent_id} value={a.agent_id}>{labels.member(a.did)}</option>)}
          </select>
        </label>
      )}
      {owned.loading && <div className="aiws-muted">{t('aiworkspace.devicerun.loadingDevices')}</div>}
      {owned.error && <div className="aiws-error" role="alert">{owned.error} <button type="button" className="aiws-link" onClick={owned.reload}>{t('aiworkspace.devicerun.refresh')}</button></div>}
      {owned.data?.agent_id && devices.length === 0 && <div className="aiws-warning">{t('aiworkspace.devicerun.noDevices')}</div>}
      {targets.map((target) => (
        <div key={target.alias} className="aiws-wd-section" data-testid="aiws-device-bind-target" data-target={target.alias}>
          <b>{target.title || target.alias}</b>
          {devices.map((device) => (
            <DeviceBind key={device.runtime_id} target={target} device={device} bound={bindings[target.alias]?.[device.runtime_id]} confirmed={confirmed.has(device.runtime_id)}
              onBind={(on) => bind(target.alias, device.runtime_id, on ? {} : null)} onRoot={(root) => bind(target.alias, device.runtime_id, { root })}
              onConfirm={(on) => setConfirmed((before) => { const next = new Set(before); if (on) next.add(device.runtime_id); else next.delete(device.runtime_id); return next })} />
          ))}
          <details>
            <summary>{t('aiworkspace.devicerun.commands', { n: target.actions.length })}</summary>
            <Commands actions={target.actions} />
          </details>
        </div>
      ))}
      <div className="aiws-wd-section">
        <b>{t('aiworkspace.devicerun.whoRuns')}</b>
        <div className="aiws-muted">{t('aiworkspace.devicerun.whoRunsHint')}</div>
        {runners.length > 0 && (
          <ul className="aiws-dr-people">
            {runners.map((subject) => (
              <li key={subject} className="aiws-chip" data-testid="aiws-device-runner" data-subject={subject}>
                {labels.subject(subject)}
                <button type="button" className="aiws-tool aiws-tool-small" aria-label={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} title={t('aiworkspace.devicerun.removeRunner', { name: labels.subject(subject) })} onClick={() => setRunners((before) => before.filter((x) => x !== subject))}><X size={14} /></button>
              </li>
            ))}
          </ul>
        )}
        <div className="aiws-inline-form">
          <SubjectPicker value={adding} onChange={setAdding} labels={labels} fixed={false} testId="aiws-device-add-runner" />
          <button type="button" data-testid="aiws-device-add-runner-ok" disabled={!adding || Boolean(problem)} onClick={() => add(adding)}>{t('aiworkspace.devicerun.addRunner')}</button>
        </div>
      </div>
      {error && <div className="aiws-error" role="alert" data-testid="aiws-device-publish-error">{error}</div>}
    </WishDialog>
  )
}

export function DevicePublishDialog({ wishId }: { wishId: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const load = useCallback(async () => {
    const [macro, { macros }] = await Promise.all([store.session.deviceMacro('macro.get', { wish_id: wishId }), store.session.deviceMacro('macro.list', {})])
    return { macro, others: macros }
  }, [store, wishId])
  const read = useLoad(load)
  if (read.data) return <PublishForm wishId={wishId} {...read.data} />
  return (
    <WishDialog title={t('aiworkspace.devicerun.publishTitle', { name: store.outline.get(wishId)?.title ?? '' })} kind="device-publish" onClose={() => openPublish(store, null)}>
      {read.error ? <div className="aiws-error" role="alert">{read.error}</div> : <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
    </WishDialog>
  )
}
