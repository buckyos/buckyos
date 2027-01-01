/* What the background macros of a workspace may do, for its owner: how far they reach, their commands, the Agent that runs
 * them. “Allow” saves that and publishes the macros; the custom commands have their own page. */

import { useCallback, useEffect, useState, useSyncExternalStore } from 'react'
import { ServiceFailure } from '../../api/client'
import { describeError } from '../../api/session'
import type { DelegatedMacro, Json, WorkspaceCommand, WorkspaceCommands } from '../../api/types'
import { openSettings } from '../../../settings/launch'
import { onWorkspaceHost, zoneOrigin } from '../../links'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { useLabels } from '../permissions/labels'
import { useConfirm, WishDialog } from './confirm'
import { CommandTable } from './CommandTable'
import { CommandName } from './RunInputs'
import { approvalOf } from './commandGrants'
import { commandDialogsOf, macroChanged, openGrants, publishMacros, type Failures } from './commandRuns'
import './commandRuns.css'

const DEV_MODE_POLL_MS = 5000
const LEVEL = {
  1: { name: 'aiworkspace.devicerun.grants.level1', means: 'aiworkspace.devicerun.grants.level1Means' },
  2: { name: 'aiworkspace.devicerun.grants.level2', means: 'aiworkspace.devicerun.grants.level2Means' },
  3: { name: 'aiworkspace.devicerun.grants.level3', means: 'aiworkspace.devicerun.grants.level3Means' },
}

function openDevMode() {
  if (onWorkspaceHost()) window.open(`${zoneOrigin()}/?settings=developer`, '_blank', 'noopener')
  else void openSettings('developer')
}

const isStale = (error: unknown) => error instanceof ServiceFailure && error.subCode === 'GRANTS_CHANGED'

function useMacroNames() {
  const { t, list } = useAiwsText()
  return (macros: { title?: string | null }[]) => list(macros.map((m) => m.title || t('aiworkspace.wish.blockTitle')))
}

function Need({ command, asks }: { command: WorkspaceCommand; asks: boolean }) {
  const { t } = useAiwsText()
  const names = useMacroNames()
  return (
    <li data-testid="aiws-grant" data-command={command.name} data-allowed={command.allowed}>
      <CommandName command={command} />
      <span className="aiws-muted">{names(command.macros)}</span>
      {asks && !command.allowed && <span className="aiws-chip" data-testid="aiws-grant-new">{t(command.changed ? 'aiworkspace.devicerun.grants.lineChanged' : 'aiworkspace.devicerun.grants.new')}</span>}
    </li>
  )
}

function AgentLine({ data, value, onChange }: { data: WorkspaceCommands; value: string; onChange: (agent: string) => void }) {
  const { t } = useAiwsText()
  const { directory } = useLabels()
  const nameOf = (agent: { agent_id: string; did: string }) => directory.userName(agent.did) ?? agent.agent_id
  if (!data.agents.length) return <div className="aiws-warning" data-testid="aiws-grants-no-agent">{t('aiworkspace.devicerun.grants.noAgent')}</div>
  const machines = data.commands.some((c) => c.custom || c.name === 'file.copy')
  const [before, after] = t(machines ? 'aiworkspace.devicerun.grants.agentMachines' : 'aiworkspace.devicerun.byAgent', { agent: '\n' }).split('\n')
  return (
    <div className="aiws-dr-agent" data-testid="aiws-grants-agent">
      {before}
      {data.agents.length === 1 ? <b>{nameOf(data.agents[0])}</b> : (
        <select data-testid="aiws-device-agent" aria-label={t('aiworkspace.devicerun.agent')} value={value} onChange={(e) => onChange(e.target.value)}>
          {!value && <option value="">{t('aiworkspace.devicerun.choose')}</option>}
          {data.agents.map((agent) => <option key={agent.agent_id} value={agent.agent_id}>{nameOf(agent)}</option>)}
        </select>
      )}
      {after}
    </div>
  )
}

function DevModeLine({ mode }: { mode: WorkspaceCommands['dev_mode'] }) {
  const { t } = useAiwsText()
  if (mode.enabled) return <div className="aiws-muted" data-testid="aiws-dev-mode" data-state="on">{t('aiworkspace.devicerun.grants.devModeOn')}</div>
  return (
    <div className="aiws-warning aiws-dr-devmode" data-testid="aiws-dev-mode" data-state="off">
      <span>{t(mode.can_enable ? 'aiworkspace.devicerun.grants.devModeOff' : 'aiworkspace.devicerun.grants.devModeAdmin')}</span>
      {mode.can_enable && <button type="button" data-testid="aiws-dev-mode-open" onClick={openDevMode}>{t('aiworkspace.devicerun.grants.devModeOpen')}</button>}
    </div>
  )
}

/** Changed macros the owner publishes with one press, and why one could not be. */
function Waiting({ macros, failures, busy, onPublish }: { macros: DelegatedMacro[]; failures: Failures; busy: boolean; onPublish: () => void }) {
  const { t } = useAiwsText()
  if (!macros.length) return null
  return (
    <div className="aiws-wd-section" data-testid="aiws-grants-waiting">
      <div className="aiws-dr-target-head">
        <b>{t('aiworkspace.devicerun.grants.waiting')}</b>
        <button type="button" data-testid="aiws-grants-publish" disabled={busy} onClick={onPublish}>{t('aiworkspace.devicerun.publish')}</button>
      </div>
      <ul className="aiws-wd-list">
        {macros.map((macro) => (
          <li key={macro.wish_id} data-wish-id={macro.wish_id}>
            {macro.title}
            {failures[macro.wish_id] && <div className="aiws-error" role="alert" data-testid="aiws-grants-failed">{failures[macro.wish_id]}</div>}
          </li>
        ))}
      </ul>
    </div>
  )
}

function Approve({ data, reload, onTable }: { data: WorkspaceCommands; reload: () => void; onTable: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const names = useMacroNames()
  const { node, confirm } = useConfirm()
  const [agentId, setAgentId] = useState(data.agent?.agent_id ?? (data.agents.length === 1 ? data.agents[0].agent_id : ''))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const [failures, setFailures] = useState<Failures>({})
  const { agent, asks, publishes, waiting, readOnly } = approvalOf(data, agentId)
  const without = data.macros.filter((m) => !(m.draft ?? m.release)?.commands.length)
  const allowed = data.agent !== null && data.commands.some((c) => c.allowed)
  const close = () => openGrants(store, false)

  const work = async (doing: () => Promise<boolean>) => {
    setBusy(true)
    setError(null)
    try {
      if (await doing()) close()
    } catch (e) {
      setError(describeError(e))
      if (isStale(e)) reload()
    } finally {
      setBusy(false)
    }
  }
  const allow = () => work(async () => {
    const result = await store.session.delegatedMacro('macro.grant', {
      revision: data.revision, agent: agentId, commands: data.commands.map(({ name, line }) => ({ name, line })),
      macros: publishes.map((m) => ({ wish_id: m.wish_id, draft_digest: m.draft_digest ?? null, open: true })),
    } as Record<string, Json>)
    setFailures(Object.fromEntries(result.failed.map(({ wish_id, error: refused }) => [wish_id, describeError(new ServiceFailure(refused))])))
    macroChanged(store)
    return !result.failed.length && !waiting.length && (result.level < 3 || result.dev_mode.enabled)
  })
  const publish = () => work(async () => {
    const failed = await publishMacros(store, waiting)
    setFailures(failed)
    return !asks && !Object.keys(failed).length
  })
  const revoke = async () => {
    if (!await confirm({ title: t('aiworkspace.devicerun.grants.revoke'), body: t('aiworkspace.devicerun.grants.revokeBody'), ok: t('aiworkspace.devicerun.grants.revoke'), cancel: t('aiworkspace.common.cancel'), testId: 'aiws-grants-revoke' })) return
    await work(async () => {
      await store.session.delegatedMacro('macro.grant', { revision: data.revision, agent: agentId, commands: [] })
      macroChanged(store)
      return false
    })
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={() => { if (!busy) close() }} actions={<>
      {allowed && !asks && <button type="button" className="aiws-link aiws-dr-revoke" data-testid="aiws-grants-revoke-button" disabled={busy} onClick={() => { void revoke() }}>{t('aiworkspace.devicerun.grants.revoke')}</button>}
      <button type="button" data-testid="aiws-grants-close" disabled={busy} onClick={close}>{t(asks ? 'aiworkspace.common.cancel' : 'aiworkspace.common.close')}</button>
      {asks && <button type="button" className="is-primary" data-testid="aiws-grants-allow" disabled={busy || !agent || readOnly} onClick={() => { void allow() }}>{t(busy ? 'aiworkspace.devicerun.grants.allowing' : 'aiworkspace.devicerun.grants.allow')}</button>}
    </>}>
      <div className="aiws-dr-level" data-testid="aiws-grants-level" data-level={data.level}>
        {data.level > 1 && <span className="aiws-muted">{t('aiworkspace.devicerun.grants.needs')}</span>}
        <b>{t(LEVEL[data.level].name)}</b>
        <span className={data.level === 3 ? 'aiws-warning' : 'aiws-muted'}>{t(LEVEL[data.level].means)}</span>
      </div>
      {(data.commands.length > 0 || without.length > 0) && (
        <ul className="aiws-dr-needs">
          {data.commands.map((command) => <Need key={command.name} command={command} asks={asks} />)}
          {without.length > 0 && <li data-testid="aiws-grant-none"><span className="aiws-dr-command">{t('aiworkspace.devicerun.grants.noCommands')}</span><span className="aiws-muted">{names(without)}</span></li>}
        </ul>
      )}
      <div><button type="button" className="aiws-link" data-testid="aiws-open-table" disabled={busy} onClick={onTable}>{t('aiworkspace.devicerun.table.open')}</button></div>
      {data.level > 1 && <AgentLine data={data} value={agentId} onChange={setAgentId} />}
      {readOnly && <div className="aiws-error" role="alert" data-testid="aiws-grants-read-only">{t('aiworkspace.devicerun.grants.readOnly')}</div>}
      {data.level === 3 && <DevModeLine mode={data.dev_mode} />}
      {!asks && data.level > 1 && <div className="aiws-muted" data-testid="aiws-grants-allowed">{t('aiworkspace.devicerun.grants.allowed')}</div>}
      {asks && publishes.length > 0 && <div className="aiws-muted" data-testid="aiws-grants-publishes">{t('aiworkspace.devicerun.grants.publishes', { names: names(publishes) })}</div>}
      <Waiting macros={waiting} failures={failures} busy={busy} onPublish={() => { void publish() }} />
      {error && <div className="aiws-error" role="alert" data-testid="aiws-grants-error">{error}</div>}
      {node}
    </WishDialog>
  )
}

export function CommandGrantsDialog() {
  const store = useStore()
  const { t } = useAiwsText()
  const dialogs = commandDialogsOf(store)
  const changes = useSyncExternalStore(dialogs.emitter.subscribe, () => dialogs.changes)
  const load = useCallback(() => store.session.delegatedMacro('macro.commands', {}), [store])
  const { data, error, reload } = useLoad(load, changes)
  const [table, setTable] = useState(false)
  // developer mode is switched on in the settings, in another window
  const waits = data?.level === 3 && !data.dev_mode.enabled
  useEffect(() => {
    if (!waits) return
    const timer = window.setInterval(() => { if (document.visibilityState === 'visible') reload() }, DEV_MODE_POLL_MS)
    return () => window.clearInterval(timer)
  }, [waits, reload])
  if (data && table) return <CommandTable data={data} onBack={() => setTable(false)} />
  if (data) return <Approve data={data} reload={reload} onTable={() => setTable(true)} />
  return (
    <WishDialog title={t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={() => openGrants(store, false)}>
      {error ? <div className="aiws-error" role="alert">{error}</div> : <div className="aiws-muted">{t('aiworkspace.devicerun.preparing')}</div>}
    </WishDialog>
  )
}
