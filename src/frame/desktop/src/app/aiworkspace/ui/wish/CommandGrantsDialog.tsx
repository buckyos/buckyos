import { useCallback, useId, useState } from 'react'
import { describeError } from '../../api/session'
import type { CommandGrant, Json, ResourceSchema, WorkspaceCommands } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { callsRequested, commandKey, grantRows, newGrant } from './commandGrants'
import { WishDialog } from './confirm'
import { effectText, macroChanged, openGrants, valueText } from './commandRuns'
import './commandRuns.css'

function BindingField({ name, schema, required, value, change }: {
  name: string; schema: ResourceSchema; required: boolean; value?: Json; change: (value: Json | undefined) => void
}) {
  const { t } = useAiwsText()
  const label = schema.title || name
  const common = { required, 'aria-label': label, 'data-field': name }
  const number = schema.type === 'integer' || schema.type === 'number'
  const list = schema.type === 'array'
  const [draft, setDraft] = useState<string | null>(null)
  return (
    <label className="aiws-dr-param">
      <span>{label}{required && ' *'}</span>
      {schema.type === 'boolean' ? (
        <select {...common} value={valueText(value)} onChange={(e) => change(e.target.value ? e.target.value === 'true' : undefined)}>
          <option value="">{t('aiworkspace.devicerun.choose')}</option>
          <option value="true">{t('aiworkspace.common.yes')}</option>
          <option value="false">{t('aiworkspace.common.no')}</option>
        </select>
      ) : schema.enum ? (
        <select {...common} value={valueText(value)} onChange={(e) => change(schema.enum?.find((v) => valueText(v) === e.target.value))}>
          <option value="">{t('aiworkspace.devicerun.choose')}</option>
          {schema.enum.map((item) => <option key={valueText(item)}>{valueText(item)}</option>)}
        </select>
      ) : list ? (
        <textarea {...common} rows={3} placeholder={t('aiworkspace.devicerun.perLine')} value={draft ?? (Array.isArray(value) ? value.join('\n') : '')}
          onChange={(e) => {
            setDraft(e.target.value)
            const entries = e.target.value.split('\n').map((s) => s.trim()).filter(Boolean)
            change(entries.length ? entries : undefined)
          }} />
      ) : (
        <input {...common} type={number ? 'number' : 'text'} min={schema.minimum} max={schema.maximum}
          minLength={schema.minLength} maxLength={schema.maxLength} value={valueText(value)}
          onChange={(e) => change(e.target.value === '' ? undefined : number ? e.target.valueAsNumber : e.target.value)} />
      )}
      {schema.description && <span className="aiws-muted">{schema.description}</span>}
    </label>
  )
}

export function AgentSelect({ agents, value, change }: { agents: WorkspaceCommands['agents']; value: string; change: (agent: string) => void }) {
  const { t } = useAiwsText()
  return (
    <label className="aiws-dr-param">
      <span>{t('aiworkspace.devicerun.agent')}</span>
      <select required data-testid="aiws-device-agent" value={value} onChange={(e) => change(e.target.value)}>
        <option value="">{t('aiworkspace.devicerun.choose')}</option>
        {agents.map(({ agent_id, did }) => <option key={agent_id} value={agent_id}>{agent_id} · {did}</option>)}
      </select>
      {!agents.length && <span className="aiws-warning">{t('aiworkspace.devicerun.error.agentUnavailable')}</span>}
    </label>
  )
}

function GrantsForm({ data }: { data: WorkspaceCommands }) {
  const store = useStore()
  const { t } = useAiwsText()
  const formId = useId()
  const workspace = store.session.info()
  const template = workspace.from_template
  const [selected, setSelected] = useState(() => new Map(data.grants.map((g) => [commandKey(g), g])))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const rows = grantRows(data)
  const close = () => { if (!busy) openGrants(store, false) }
  const save = async () => {
    setError(null)
    setBusy(true)
    try {
      await store.session.delegatedMacro('macro.grant', { revision: data.revision, grants: [...selected.values()] as unknown as Json })
      macroChanged(store)
      openGrants(store, false)
    } catch (e) {
      setError(describeError(e))
      setBusy(false)
    }
  }
  const select = (key: string, grant?: CommandGrant) => {
    const next = new Map(selected)
    if (grant) next.set(key, grant)
    else next.delete(key)
    setSelected(next)
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={close} wide actions={<>
      <button type="button" disabled={busy} onClick={close}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" form={formId} className="is-primary" disabled={busy || !rows.length} data-testid="aiws-grants-save">{t('aiworkspace.devicerun.apply')}</button>
    </>}>
      <b>{template ? template.pkg_id + '#' + template.template_id + ' · ' + template.version : workspace.title}</b>
      <span className="aiws-muted">{t('aiworkspace.devicerun.grantHint')}</span>
      {!rows.length && <span>{t('aiworkspace.devicerun.noRequests')}</span>}
      <form id={formId} className="aiws-dr-grants" onSubmit={(e) => { e.preventDefault(); if (!busy) void save() }}>
        {rows.map(({ request, definition, key, macros }) => {
          const grant = selected.get(key)
          const schema = definition?.resource_schema
          const limits = definition && t('aiworkspace.devicerun.commandLimits', { calls: definition.max_calls, seconds: definition.timeout_ms / 1000 })
          const update = (patch: Partial<CommandGrant>) => { if (grant) select(key, { ...grant, ...patch }) }
          return (
            <fieldset key={key} disabled={busy} className="aiws-wd-section" data-testid="aiws-grant" data-command={request.id} data-resource={request.resource}>
              <label className="aiws-dr-check">
                <input type="checkbox" checked={!!grant} disabled={!grant && (!definition || !macros.length)} onChange={(e) => select(key, e.target.checked ? newGrant(data, request, [...selected.values()]) : undefined)} />
                <b>{request.id} v{request.version} · {request.resource}</b>
              </label>
              {definition ? (
                <div className="aiws-muted">{effectText(definition.effect)} · {definition.resource_kind} · {limits} · {definition.max_result_bytes} B</div>
              ) : <div className="aiws-warning">{t('aiworkspace.devicerun.unavailable')}</div>}
              {macros.map((macro) => (
                <span key={macro.wish_id} data-wish-id={macro.wish_id}>
                  {macro.title || macro.wish_id} × {callsRequested(macro, key)}
                  {macro.schedule?.state === 'on' && ' · ' + t('aiworkspace.devicerun.every.minutes', { minutes: Math.round(macro.schedule.every_secs / 60) })}
                  {macro.draft?.missing?.some((need) => commandKey(need) === key) && <span className="aiws-warning"> · {t('aiworkspace.devicerun.missing')}</span>}
                </span>
              ))}
              {grant && definition && (
                <>
                  <div className="aiws-dr-fields">
                    <AgentSelect agents={data.agents} value={grant.agent} change={(agent) => update({ agent })} />
                    <label className="aiws-dr-param">
                      <span>{t('aiworkspace.devicerun.maxCalls', { calls: request.max_calls })}</span>
                      <input type="number" data-testid="aiws-grant-calls" required min={1} max={definition.max_calls} value={grant.max_calls || ''} onChange={(e) => update({ max_calls: Number(e.target.value) })} />
                    </label>
                    {Object.entries(schema?.properties ?? {}).map(([name, field]) => (
                      <BindingField key={name} name={name} schema={field} required={!!schema?.required?.includes(name)} value={grant.binding[name]} change={(value) => {
                        const binding = { ...grant.binding }
                        if (value === undefined) delete binding[name]
                        else binding[name] = value
                        update({ binding })
                      }} />
                    ))}
                  </div>
                  {definition.effect === 'read' && definition.triggers.includes('schedule') && (
                    <label className="aiws-dr-check">
                      <input type="checkbox" data-testid="aiws-grant-schedule" checked={grant.schedule} onChange={(e) => update({ schedule: e.target.checked })} />
                      {t('aiworkspace.devicerun.allowSchedule')}
                    </label>
                  )}
                </>
              )}
            </fieldset>
          )
        })}
      </form>
      {error && <div className="aiws-error" role="alert">{error}</div>}
    </WishDialog>
  )
}

export function CommandGrantsDialog() {
  const store = useStore()
  const { t } = useAiwsText()
  const read = useLoad(useCallback(() => store.session.delegatedMacro('macro.commands', {}), [store]))
  if (read.data) return <GrantsForm data={read.data} />
  return (
    <WishDialog title={t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={() => openGrants(store, false)}>
      {read.error ? <div className="aiws-error" role="alert">{read.error}</div> : t('aiworkspace.devicerun.preparing')}
    </WishDialog>
  )
}
