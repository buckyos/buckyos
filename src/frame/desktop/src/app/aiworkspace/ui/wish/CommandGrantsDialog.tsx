import { useCallback, useId, useState } from 'react'
import { describeError } from '../../api/session'
import type { CommandGrant, DelegatedMacro, Json, ResourceSchema, WorkspaceCommands } from '../../api/types'
import { useLoad, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { callsRequested, commandKey, conflictingNodeGrants, deviceKind, deviceOptions, grantRows, isManagedNodeBinding, missingRepositories, newGrant, onlyRepositories, selectedDevice, setupGroups, setupRest } from './commandGrants'
import { AdvancedDeviceBinding, DeviceBinding, DeviceRoot, DeviceScope } from './DeviceBinding'
import { useDeviceDirectory } from './deviceDirectory'
import { WishDialog } from './confirm'
import { commandDialogsOf, effectText, macroChanged, openGrants, openPublish, valueText } from './commandRuns'
import './commandRuns.css'

function BindingField({ name, schema, required, value, change }: {
  name: string; schema: ResourceSchema; required: boolean; value?: Json; change: (value: Json | undefined) => void
}) {
  const { t } = useAiwsText()
  const label = schema.title || name
  const common = { required, 'aria-label': label, 'data-field': name }
  const number = schema.type === 'integer' || schema.type === 'number'
  const list = schema.type === 'array'
  const structured = schema.type === 'object' || (list && name === 'argv')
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
      ) : structured ? (
        <textarea {...common} rows={4} spellCheck={false}
          placeholder={list ? '[]' : '{}'} value={draft ?? (value === undefined ? '' : JSON.stringify(value, null, 2))}
          onChange={(e) => {
            const field = e.currentTarget
            setDraft(field.value)
            field.setCustomValidity('')
            if (!field.value) return change(undefined)
            let parsed: Json
            try {
              parsed = JSON.parse(field.value)
              if (!parsed || typeof parsed !== 'object' || Array.isArray(parsed) !== list) throw new Error()
            } catch {
              field.setCustomValidity(t('aiworkspace.data.value.invalidJson'))
              return change(undefined)
            }
            change(parsed)
          }} />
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

/** `focus`: the one macro this is opened for; the others stay as they are. */
function GrantsForm({ data, repos, focus }: { data: WorkspaceCommands; repos: string[]; focus?: DelegatedMacro }) {
  const store = useStore()
  const { t } = useAiwsText()
  const formId = useId()
  const workspace = store.session.info()
  const template = workspace.from_template
  const [selected, setSelected] = useState(() => new Map(data.grants.map((g) => [commandKey(g), g])))
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)
  const review = focus && onlyRepositories(data, focus)
  const requested = new Set(focus?.draft?.commands.map(commandKey))
  const rows = grantRows(data).filter(({ key }) => !focus || requested.has(key))
  const needsRepos = review && rows.some(({ key, definition }) => {
    const allowed = selected.get(key)?.binding.repos
    return deviceKind(definition) && missingRepositories(repos, Array.isArray(allowed) ? allowed.map(String) : []).length > 0
  })
  const nodeConflict = conflictingNodeGrants([...selected.values()], data.catalog)
  const disabled = busy || !rows.length || nodeConflict || !!needsRepos
  const close = () => { if (!busy) openGrants(store, false) }
  const save = async () => {
    setError(null)
    setBusy(true)
    try {
      if (!focus || data.grants.some((grant) => selected.get(commandKey(grant)) !== grant)) {
        await store.session.delegatedMacro('macro.grant', { revision: data.revision, grants: [...selected.values()] as unknown as Json })
        macroChanged(store)
      }
      openGrants(store, false)
      if (focus) openPublish(store, focus.wish_id)
    } catch (e) {
      setError(describeError(e))
      setBusy(false)
    }
  }
  const select = (key: string, grant?: CommandGrant) => {
    const next = new Map(selected)
    if (grant) {
      for (const [id, other] of next) {
        if (other.resource === grant.resource) next.set(id, { ...other, binding: grant.binding, agent: grant.agent })
      }
      next.set(key, grant)
    } else next.delete(key)
    setSelected(next)
  }
  return (
    <WishDialog title={focus && review ? t('aiworkspace.devicerun.binding.reviewRepos', { name: focus.title || focus.wish_id }) : t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={close} wide actions={<>
      <button type="button" disabled={busy} onClick={close}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" form={formId} className="is-primary" disabled={disabled} data-testid="aiws-grants-save">{t(focus ? 'aiworkspace.devicerun.binding.saveReview' : 'aiworkspace.devicerun.apply')}</button>
    </>}>
      <b>{template ? template.pkg_id + '#' + template.template_id + ' · ' + template.version : workspace.title}</b>
      <span className="aiws-muted">{t(review ? 'aiworkspace.devicerun.binding.sharedRepos' : 'aiworkspace.devicerun.grantHint')}</span>
      {!rows.length && <span>{t('aiworkspace.devicerun.noRequests')}</span>}
      {nodeConflict && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeConflict')}</span>}
      <form id={formId} className="aiws-dr-grants" onSubmit={(e) => { e.preventDefault(); if (!disabled) void save() }}>
        {rows.map(({ request, definition, key, macros }) => {
          const grant = selected.get(key)
          const schema = definition?.resource_schema
          const kind = deviceKind(definition)
          const external = definition?.resource_kind === 'external'
          const copy = definition?.resource_kind === 'transfer'
          const device = !!(kind || external || copy || definition?.device)
          const first = rows.find((r) => r.definition && r.request.resource === request.resource && selected.has(r.key))?.key === key
          const toggle = (checked: boolean) => {
            if (!checked) return select(key)
            const grant = newGrant(data, request, [...selected.values()])
            if (kind) grant.binding = { repos, isolated: false, ...grant.binding }
            if (external) grant.binding = { argv: [], env: {}, ...grant.binding }
            select(key, grant)
          }
          const limits = definition && t('aiworkspace.devicerun.commandLimits', { calls: definition.max_calls, seconds: definition.timeout_ms / 1000 })
          const current = Array.isArray(grant?.binding.repos) ? grant.binding.repos.map(String) : []
          const additions = missingRepositories(repos, current)
          const update = (patch: Partial<CommandGrant>) => { if (grant) select(key, { ...grant, ...patch }) }
          return (
            <fieldset key={key} disabled={busy} className="aiws-wd-section" data-testid="aiws-grant" data-command={request.id} data-resource={request.resource}>
              {definition && <legend data-execution={device ? 'device' : 'service'}>
                {device ? t('aiworkspace.devicerun.binding.device') : t('aiworkspace.devicerun.binding.service')}
              </legend>}
              <label className="aiws-dr-check">
                {!review && <input type="checkbox" checked={!!grant} disabled={!grant && (!definition || !macros.length)} onChange={(e) => toggle(e.target.checked)} />}
                <b>{request.id} v{request.version} · {request.resource}</b>
              </label>
              {definition ? (
                <div className="aiws-muted">{effectText(definition.effect)} · {definition.resource_kind} · {limits} · {definition.max_result_bytes} B</div>
              ) : <div className="aiws-warning">{t('aiworkspace.devicerun.unavailable')}</div>}
              {review && first && <div className="aiws-dr-value">
                <div>{data.grants.filter((g) => g.resource === request.resource && !requested.has(commandKey(g))).map((g) => g.id).join(', ')}</div>
                <div>{data.macros.filter((m) => m.release?.commands.some((c) => c.resource === request.resource)).map((m) => m.title || m.wish_id).join(', ')}</div>
              </div>}
              {!review && macros.map((macro) => (
                <span key={macro.wish_id} data-wish-id={macro.wish_id}>
                  {macro.title || macro.wish_id} × {callsRequested(macro, key)}
                  {macro.schedule?.state === 'on' && ' · ' + t('aiworkspace.devicerun.every.minutes', { minutes: Math.round(macro.schedule.every_secs / 60) })}
                  {macro.draft?.missing?.some((need) => commandKey(need) === key) && <span className="aiws-warning"> · {t('aiworkspace.devicerun.missing')}</span>}
                </span>
              ))}
              {grant && definition && (
                <>
                  {!review && <div className="aiws-dr-fields">
                    {first && <AgentSelect agents={data.agents} value={grant.agent} change={(agent) => update({ agent, ...(kind ? { binding: { repos: grant.binding.repos ?? repos, isolated: false } } : {}) })} />}
                    <label className="aiws-dr-param">
                      <span>{t('aiworkspace.devicerun.maxCalls', { calls: request.max_calls })}</span>
                      <input type="number" data-testid="aiws-grant-calls" required min={1} max={definition.max_calls} value={grant.max_calls || ''} onChange={(e) => update({ max_calls: Number(e.target.value) })} />
                    </label>
                    {first && !kind && Object.entries(schema?.properties ?? {}).map(([name, field]) => (
                      <BindingField key={name} name={name} schema={field} required={!!schema?.required?.includes(name)} value={grant.binding[name]} change={(value) => {
                        const binding = { ...grant.binding }
                        if (value === undefined) delete binding[name]
                        else binding[name] = value
                        update({ binding })
                      }} />
                    ))}
                  </div>}
                  {first && (external || copy) && <>
                    <div className="aiws-dr-value">
                      {copy && valueText(grant.binding.source) + ' → '}
                      {valueText(grant.binding.account)}{grant.binding.uid !== undefined && ' (' + valueText(grant.binding.uid) + ')'}
                      {' · '}{valueText(grant.binding.runtime_id)}{' · '}{valueText(grant.binding.root)}
                    </div>
                    {external && <div className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeShared')}</div>}
                    {!data.grants.includes(grant) && <label className="aiws-dr-check">
                      <input key={JSON.stringify(grant)} type="checkbox" required data-testid="aiws-confirm-device" />
                      {t('aiworkspace.devicerun.binding.confirmDevice')}
                    </label>}
                  </>}
                  {first && kind && !!additions.length && <div>
                    <button type="button" className="aiws-link" data-testid="aiws-add-repositories" disabled={current.length + additions.length > 50}
                      onClick={() => update({ binding: { ...grant.binding, repos: [...current, ...additions] } })}>
                      {t('aiworkspace.devicerun.binding.addRepos', { repos: additions.join(', ') })}
                    </button>
                  </div>}
                  {first && kind && <AdvancedDeviceBinding kind={kind} agent={grant.agent} did={data.agents.find((a) => a.agent_id === grant.agent)?.did ?? ''} binding={grant.binding} change={(binding) => update({ binding })} />}
                  {!review && definition.effect === 'read' && definition.triggers.includes('schedule') && (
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

export function CommandGrantsDialog({ repos, wishId }: { repos: string[]; wishId?: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const read = useLoad(useCallback(() => store.session.delegatedMacro('macro.commands', {}), [store]))
  const [advanced, setAdvanced] = useState(!!commandDialogsOf(store).publish)
  if (read.data) {
    const groups = setupGroups(read.data)
    const rest = setupRest(read.data, groups)
    const focus = read.data.macros.find((m) => m.wish_id === wishId && m.runner === 'owner')
    if (focus && (onlyRepositories(read.data, focus) || rest.includes(focus))) return <GrantsForm data={read.data} repos={repos} focus={focus} />
    if (!advanced && [...groups.keys()].some((key) => key !== 'workspace')) {
      return <DeviceSetup data={read.data} groups={groups} rest={rest} repos={repos} advanced={() => setAdvanced(true)} />
    }
    return <GrantsForm data={read.data} repos={repos} />
  }
  return (
    <WishDialog title={t('aiworkspace.devicerun.settings')} kind="command-grants" onClose={() => openGrants(store, false)}>
      {read.error ? <div className="aiws-error" role="alert">{read.error}</div> : t('aiworkspace.devicerun.preparing')}
    </WishDialog>
  )
}

function DeviceSetup({ data, groups, rest, repos, advanced }: {
  data: WorkspaceCommands; groups: ReturnType<typeof setupGroups>; rest: DelegatedMacro[]; repos: string[]; advanced: () => void
}) {
  const store = useStore()
  const { t, list } = useAiwsText()
  const form = useId()
  const [step, setStep] = useState(0)
  const [chosen, setChosen] = useState(new Set<string>())
  const [choice, setChoice] = useState(() => {
    if (data.agents.length === 1) return data.agents[0].agent_id
    const previous = data.agents.filter((a) => data.grants.some((g) => g.agent === a.agent_id && g.binding.runtime_id))
    return previous.length === 1 ? previous[0].agent_id : ''
  })
  const [bindings, setBindings] = useState(new Map<string, Record<string, Json>>())
  const [defaults, setDefaults] = useState<Record<string, Json>>({})
  const [overrideChoices, setOverrideChoices] = useState(new Map<string, boolean>())
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState('')
  const [partial, setPartial] = useState(false)
  const close = () => { if (!busy) openGrants(store, false) }
  const macros = data.macros.filter((m) => chosen.has(m.wish_id))
  const rows = grantRows({ ...data, grants: [], macros })
  const resources = new Map(rows.map(({ request, definition }) => [request.resource, deviceKind(definition)!]))
  const current = data.grants.filter((g) => resources.has(g.resource))
  const agent = current[0]?.agent ?? choice
  const conflict = current.some((g) => g.agent !== agent)
  const bound = new Map(current.map((g) => [g.resource, g.binding]))
  const fresh = [...resources.keys()].filter((id) => !bound.has(id))
  const did = data.agents.find((a) => a.agent_id === agent)?.did ?? ''
  const directory = useDeviceDirectory(step > 0 && resources.size ? agent : '', did)
  const known = data.grants.filter((g) => g.agent === agent && g.binding.runtime_id && !isManagedNodeBinding(g.binding) && typeof g.binding.account === 'string')
  const accounts = new Set(known.map((g) => String(g.binding.account)))
  const sharedRepos = Array.isArray(defaults.repos) ? defaults.repos.map(String) : repos
  const selectedDevices = fresh.map((id) => {
    const { options, recommended } = deviceOptions(directory.data?.choices ?? [], resources.get(id) === 'coding', sharedRepos)
    const draft = bindings.get(id)
    return draft?.runtime_id === undefined ? recommended : selectedDevice(options, draft)
  })
  const account = selectedDevices.find((d, i) => !d?.setup && d?.account && resources.get(fresh[i]) === 'github')?.account ??
    selectedDevices.find((d) => !d?.setup && d?.account)?.account ?? (accounts.size === 1 ? [...accounts][0] : '')
  const scope = { account: defaults.account ?? account, repos: sharedRepos }
  const shared = fresh.length > 1
  const overrides = new Set<string>()
  for (const [index, id] of fresh.entries()) {
    const draft = bindings.get(id)
    const choice = selectedDevices[index]
    if (shared && (overrideChoices.get(id) ?? (!choice?.setup && choice?.account && choice.account !== account))) overrides.add(id)
    const suggested = draft?.runtime_id === undefined ? choice?.fields : undefined
    const values = { ...scope, account: (overrides.has(id) && choice?.account) || scope.account, isolated: false, ...suggested, ...draft }
    if (shared && !overrides.has(id) && step === 1) Object.assign(values, scope)
    if (choice?.setup) Object.assign(values, { account: choice.account, isolated: choice.isolated })
    bound.set(id, values)
  }
  const bindingOf = (resource: string) => bound.get(resource)!
  const resetAgent = (id: string) => {
    setChoice(id)
    setDefaults({})
    setBindings(new Map())
    setOverrideChoices(new Map())
  }
  const editDefaults = (value: Record<string, Json>) => {
    setDefaults(value)
    const next = new Map(bindings)
    for (const [id, binding] of next) {
      if (!overrides.has(id)) next.set(id, { ...binding, ...value, isolated: false })
    }
    setBindings(next)
  }
  const toggleOverride = (resource: string, on: boolean) => {
    setOverrideChoices(new Map(overrideChoices).set(resource, on))
    const binding = bindingOf(resource)
    const device = directory.data?.choices.find((d) => d.fields.runtime_id === binding.runtime_id && d.fields.profile_id === binding.profile_id)
    const account = on && device?.account ? device.account : scope.account
    setBindings(new Map(bindings).set(resource, { ...binding, ...scope, account, isolated: false }))
  }
  const grants = new Map(data.grants.map((g) => [commandKey(g), g]))
  let changed = false
  for (const { request, key } of rows) {
    const prev = grants.get(key)
    if (prev && prev.max_calls >= request.max_calls) continue
    changed = true
    grants.set(key, { ...request, binding: bindingOf(request.resource), agent, schedule: prev?.schedule ?? false })
  }
  const select = (ids: string[], enabled: boolean) => {
    const next = new Set(chosen)
    for (const id of ids) {
      if (enabled) next.add(id)
      else next.delete(id)
    }
    setChosen(next)
  }
  const save = async () => {
    setBusy(true)
    setError('')
    let done = 0
    let approved = false
    try {
      const saved = changed ? await store.session.delegatedMacro('macro.grant', { revision: data.revision, grants: [...grants.values()] as unknown as Json }) : data
      approved = true
      for (const { wish_id, draft_digest } of macros) {
        const macro = saved.macros.find((m) => m.wish_id === wish_id)
        if (!draft_digest || macro?.draft_digest !== draft_digest || macro.release || macro.runners?.length) throw new Error(t('aiworkspace.devicerun.error.confirmationStale'))
        await store.session.delegatedMacro('macro.publish', { wish_id, draft_digest, revision: saved.revision, agent, open: true })
        done++
      }
      store.notify('info', t('aiworkspace.devicerun.setup.done', { n: done }))
      openGrants(store, false)
    } catch (e) {
      const failed = macros[done]
      setPartial(approved)
      setError((approved ? t('aiworkspace.devicerun.setup.partial', { done, total: macros.length, name: failed.title || failed.wish_id }) + ' ' : '') + describeError(e))
      setBusy(false)
    } finally {
      if (approved) macroChanged(store)
    }
  }
  const headings = [t('aiworkspace.devicerun.setup.choose'), t('aiworkspace.devicerun.setup.bind'), t('aiworkspace.devicerun.setup.review')]
  const title = (key: string) => key === 'workspace' ? t('aiworkspace.devicerun.setup.workspace')
    : key === 'read' ? t('aiworkspace.devicerun.setup.githubRead')
    : key === 'write' ? t('aiworkspace.devicerun.setup.githubWrite')
    : t('aiworkspace.devicerun.setup.coding', { resource: key.slice(7) })
  const summary = (resource: string) => {
    const binding: Record<string, Json> = bindingOf(resource)
    const missing = missingRepositories(repos, Array.isArray(binding.repos) ? binding.repos.map(String) : [])
    return <div className="aiws-dr-value">
      <strong>{valueText(binding.name || binding.runtime_id)}</strong>
      {resources.get(resource) === 'coding' && binding.isolated === false && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeShared')}</span>}
      <DeviceRoot device={selectedDevice(directory.data?.choices ?? [], binding)} />
      <div>{valueText(binding.repos)}</div>
      {!!missing.length && !fresh.includes(resource) && <span className="aiws-warning">
        {t('aiworkspace.devicerun.binding.outside')} {missing.join(', ')}{' '}
        <button type="button" className="aiws-link" onClick={advanced}>{t('aiworkspace.devicerun.setup.advanced')}</button>
      </span>}
      <div className="aiws-muted">{[binding.runtime_id, binding.executor_id || binding.node_did, binding.profile_id, binding.os, !isManagedNodeBinding(binding) && binding.account].filter(Boolean).join(' · ')}</div>
    </div>
  }
  const missingGrant = step === 1 && selectedDevices.some((d) => d?.missingGrant)
  const nodeConflict = step > 0 && !missingGrant && conflictingNodeGrants([...grants.values()], data.catalog)
  const disabled = busy || partial || missingGrant || !macros.length || conflict || nodeConflict || !data.agents.length || (step === 1 && directory.isLoading) || (step > 0 && !data.agents.some((a) => a.agent_id === agent))
  return (
    <WishDialog title={t('aiworkspace.devicerun.setup.start')} kind="device-setup" wide onClose={close} actions={<>
      {step === 0 && <button type="button" onClick={advanced} data-testid="aiws-setup-advanced">{t('aiworkspace.devicerun.setup.advanced')}</button>}
      {step > 0 && !partial && <button type="button" disabled={busy} onClick={() => { setError(''); setStep(step - 1) }}>{t('aiworkspace.devicerun.setup.back')}</button>}
      <button type="button" disabled={busy} onClick={close}>{t(partial ? 'aiworkspace.common.close' : 'aiworkspace.common.cancel')}</button>
      {!partial && <button type="submit" form={form} disabled={disabled} className="is-primary" data-testid="aiws-setup-next">
        {busy ? t('aiworkspace.devicerun.publishing') : step === 2 ? t('aiworkspace.devicerun.setup.submit', { n: macros.length }) : headings[step + 1]}
      </button>}
    </>}>
      <form key={step} id={form} className="aiws-dr-grants" onSubmit={(event) => {
        event.preventDefault()
        if (!disabled) {
          if (step === 2) void save()
          else {
            if (step === 0 && agent !== choice) resetAgent(agent)
            if (step === 1) {
              setBindings(new Map(fresh.map((id) => [id, bindingOf(id)])))
              setDefaults(scope)
            }
            setStep(step + 1)
          }
        }
      }}>
        <b>{step + 1} / 3 · {headings[step]} · {store.session.info().title}</b>
        {!data.agents.length && <span className="aiws-warning">{t('aiworkspace.devicerun.setup.noAgent')}</span>}
        {conflict && <span className="aiws-warning">{t('aiworkspace.devicerun.sameAgent')}</span>}
        {step === 0 && <>
          <span className="aiws-muted">{t('aiworkspace.devicerun.setup.hint')}</span>
          {[...groups].map(([key, group]) => {
            const available = group.filter((m) => !m.release && !m.runners?.length)
            const ids = available.map((m) => m.wish_id)
            return (
              <fieldset key={key} className="aiws-wd-section">
                <label className="aiws-dr-check">
                  <input type="checkbox" data-group={key} ref={(node) => { if (node) node.indeterminate = ids.some((id) => chosen.has(id)) && !ids.every((id) => chosen.has(id)) }} checked={!!ids.length && ids.every((id) => chosen.has(id))} disabled={!ids.length} onChange={(e) => select(ids, e.target.checked)} />
                  <b>{title(key)}</b>
                </label>
                <div className="aiws-dr-options">
                  {group.map((m) => (
                    <label key={m.wish_id} className="aiws-dr-check">
                      <input type="checkbox" data-wish-id={m.wish_id} checked={chosen.has(m.wish_id)} disabled={!available.includes(m)} onChange={(e) => select([m.wish_id], e.target.checked)} />
                      {m.title || m.wish_id}
                      {m.release ? <span className="aiws-muted">{t('aiworkspace.devicerun.setup.configured')}</span> : m.runners?.length ? t('aiworkspace.devicerun.setup.manage') : null}
                    </label>
                  ))}
                </div>
              </fieldset>
            )
          })}
          {rest.length > 0 && <fieldset className="aiws-wd-section" data-testid="aiws-setup-rest">
            <b>{t('aiworkspace.devicerun.setup.rest')}</b>
            <span>{list(rest.map((m) => m.title || m.wish_id))}</span>
            <span className="aiws-muted">{t('aiworkspace.devicerun.setup.restHint')}</span>
            <button type="button" className="aiws-link" onClick={advanced}>{t('aiworkspace.devicerun.setup.advanced')}</button>
          </fieldset>}
        </>}
        {step === 1 && <>
          {current.length ? <b>{t('aiworkspace.devicerun.byAgent', { agent })}</b> : <AgentSelect agents={data.agents} value={agent} change={resetAgent} />}
          {agent && shared && <fieldset className="aiws-wd-section">
            <b>{t('aiworkspace.devicerun.binding.defaults')}</b>
            <DeviceScope managed={selectedDevices.every((device) => device?.setup)} binding={scope} change={editDefaults} />
          </fieldset>}
          {agent && [...resources].map(([resource, kind]) => (
            <fieldset key={resource} className="aiws-wd-section" data-testid="aiws-setup-resource" data-resource={resource}>
              <b>{kind === 'github' ? (resource === 'github' ? 'GitHub' : 'GitHub · ' + resource) : t('aiworkspace.devicerun.setup.coding', { resource })}</b>
              {!fresh.includes(resource)
                ? <>{summary(resource)}<span className="aiws-muted">{t('aiworkspace.devicerun.setup.useExisting')}</span></>
                : <DeviceBinding directory={directory} kind={kind} binding={bindingOf(resource)}
                    change={(v) => setBindings(new Map(bindings).set(resource, v))}
                    shared={shared ? { override: overrides.has(resource), toggle: (on) => toggleOverride(resource, on) } : undefined} />}
            </fieldset>
          ))}
          {nodeConflict && <span className="aiws-warning">{t('aiworkspace.devicerun.binding.nodeConflict')}</span>}
        </>}
        {step === 2 && <>
          <span>{t('aiworkspace.devicerun.setup.reviewHint')}</span>
          <b>{t('aiworkspace.devicerun.byAgent', { agent })} · {t('aiworkspace.devicerun.openToNobody')}</b>
          <span>{list(macros.map((m) => m.title || m.wish_id))}</span>
          {[...resources.keys()].map((resource) => (
            <fieldset className="aiws-wd-section" key={resource}>
              <b>{resources.get(resource) === 'coding' ? t('aiworkspace.devicerun.setup.coding', { resource }) : resource}</b>
              {summary(resource)}
              {rows.filter((row) => row.request.resource === resource).map(({ key, request, definition }) => (
                <div key={key} data-command={request.id}>
                  {request.id} v{request.version} · {effectText(definition?.effect)} · {t('aiworkspace.devicerun.commandLimits', { calls: grants.get(key)!.max_calls, seconds: definition!.timeout_ms / 1000 })}
                </div>
              ))}
            </fieldset>
          ))}
        </>}
        {error && <div role="alert" className="aiws-error">{error}</div>}
      </form>
    </WishDialog>
  )
}
