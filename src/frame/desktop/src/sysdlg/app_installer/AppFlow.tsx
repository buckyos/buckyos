import { useEffect, useRef, useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { useWindowDialog } from '../../desktop/windows/dialogs'
import { useMobileBackHandler } from '../../desktop/windows/MobileNavContext'
import { NOTIFY_PERMISSION } from '@buckyos/desktop-shared/permissions'
import { FolderList } from './FolderList'
import { pickZoneFolder, readableZoneFolder } from './pick'
import { useBucketTexts, useServiceReach } from './reach'
import { listNodes, recomputePlan, submit, toInstallerError, type InstallerCallError, type PlanInput } from './rpc'
import { isSatisfied, newIdempotencyKey, packageBlockers, type InspectedPackage } from './session'
import { Busy, Button, CallError, Footer, formatBytes, localized, Notice, Row, Section } from './ui'
import { useApproval } from './useApproval'
import type { InstallNode, WireEndpointTip, WireInstallPlan, WireExposeRoute, WireInspection, WireInstallParams, WireMountPoint, WirePermission, WireServiceSetting, WireSubmitResult, WireTarget } from './wire'

const SHARE_DIRECTED = 'sso/share/directed'
const SHARE_OPEN = 'sso/share/open'
const SECRET_ENV = /KEY|SECRET|TOKEN|PASSWORD|PASSWD/i
const READY_INSTALLS = new Set(['OFFLINE_READY', 'CONTENT_DOWNLOAD_REQUIRED'])

const clone = <T,>(value: T): T => structuredClone(value)
const samePermission = (a: WirePermission, b: WirePermission) => a.scope_path === b.scope_path

function defaultService(tip: WireEndpointTip): WireServiceSetting {
  const route: WireExposeRoute = tip.expose?.route.type === 'port'
    ? { type: 'port', expose_port: tip.expose.route.preferred_port ?? tip.inner_port }
    : { type: 'web', sub_hostname: [] }
  return { enabled: true, expose: { route, scope: tip.expose?.scope ?? '', allow_guest: tip.expose?.allow_guest ?? false } }
}

interface Edit {
  params: WireInstallParams
  target: WireTarget | null
  offline: boolean
}

/**
 * `web` and `dapp`: the check page, the plan page and the approval (§3.6, row 1). What the person changes goes to the
 * server as `target`/`install_params`; the server recomputes the plan and validates it, the browser does not.
 */
export interface AppPlanOps {
  recompute: (plan: WireInstallPlan, input: PlanInput) => Promise<WireInspection>
  apply: (plan: WireInstallPlan, input: PlanInput, idempotencyKey: string, sudoToken: string) => Promise<WireSubmitResult>
  /** The sudo audience of the approval. */
  aud: string
}

export function AppFlow({ pkg, mayInstall, onInspection, onSubmitted, onOpenApp, ops, reconfigure = false }: {
  pkg: InspectedPackage
  mayInstall: boolean
  onInspection: (next: WireInspection) => void
  onSubmitted: (result: WireSubmitResult) => void
  onOpenApp: (appInstanceId: string) => void
  /** How the plan is recomputed and applied; a package's by default (`apps.plan.recompute`, `apps.submit`). */
  ops?: AppPlanOps
  /** M3: the plan page of an installed App, with no check page before it. */
  reconfigure?: boolean
}) {
  const { t, locale } = useI18n()
  const approve = useApproval()
  const windowDialog = useWindowDialog()
  const { inspection } = pkg
  const plan = inspection.plan
  const doc = plan.app_doc
  const tips = doc.service_config_tips ?? {}
  const [step, setStep] = useState<'check' | 'configure'>(reconfigure ? 'configure' : 'check')
  const planOps: AppPlanOps = ops ?? {
    recompute: (current, next) => recomputePlan(current, pkg.source, next),
    apply: (current, next, key, token) => submit(pkg.source, current, next, key, token),
    aud: 'apps.submit',
  }
  const [nodes, setNodes] = useState<InstallNode[] | null>(null)
  const [applied, setApplied] = useState<PlanInput>({})
  const [edit, setEdit] = useState<Edit>(() => ({ params: clone(plan.install_params), target: null, offline: false }))
  const [dirty, setDirty] = useState(false)
  const [rechecked, setRechecked] = useState(false)
  const [busy, setBusy] = useState<'recheck' | 'submit' | null>(null)
  const [picking, setPicking] = useState(false)
  const [error, setError] = useState<InstallerCallError | null>(null)
  const session = useRef(newIdempotencyKey('desktop'))
  const alive = useRef(true)
  useEffect(() => { alive.current = true; return () => { alive.current = false } }, [])
  useMobileBackHandler(step === 'configure' && !busy && !reconfigure ? () => setStep('check') : null)
  useEffect(() => {
    if (step !== 'configure' || nodes || reconfigure) return
    let live = true
    void listNodes().then(list => { if (live) setNodes(list) }, () => { if (live) setNodes([]) })
    return () => { live = false }
  }, [step, nodes, reconfigure])

  const satisfied = isSatisfied(inspection)
  const install = inspection.status.readiness.install
  const editable = install === 'CONFIG_BLOCKED' || install === 'UNSUPPORTED_TARGET'
  const blocked = (!READY_INSTALLS.has(install) && !editable) || packageBlockers(inspection).length > 0
  const upgrade = plan.plan_use === 'UPGRADE'
  const issues = [...(inspection.status.target_issues ?? []), ...(inspection.status.config_issues ?? [])]
  const params = edit.params
  const permissions = doc.permissions ?? []
  const endpoints = Object.entries(tips.service_endpoints ?? {})
  const components = Object.entries(doc.pkg_list ?? {})
  const optionalComponents = components.filter(([, desc]) => desc.required === false)
  const envs = Object.entries(tips.bash_envs ?? {})
  const reachOf = useServiceReach()
  const bucketTexts = useBucketTexts(tips)
  const highRisk = {
    container_param: inspection.high_risk_params?.container_param ?? tips.container_param ?? null,
    start_param: inspection.high_risk_params?.start_param ?? tips.start_param ?? null,
  }
  const currentTarget = edit.target ?? plan.target
  const change = (update: (draft: Edit) => void) => {
    setEdit(previous => { const next = clone(previous); update(next); return next })
    setDirty(true)
    setError(null)
  }
  const service = (name: string): WireServiceSetting => {
    const own = params.service_settings?.services?.[name]
    const tip = tips.service_endpoints?.[name]
    return own ?? (tip ? defaultService(tip) : { enabled: true })
  }
  const setService = (name: string, update: (setting: WireServiceSetting) => void) => change(draft => {
    const current = clone(draft.params.service_settings?.services?.[name] ?? service(name))
    const tip = tips.service_endpoints?.[name]
    if (!current.expose && tip) current.expose = defaultService(tip).expose
    update(current)
    draft.params.service_settings = { services: { ...(draft.params.service_settings?.services ?? {}), [name]: current } }
  })
  const togglePermission = (permission: WirePermission, on: boolean) => change(draft => {
    const rest = (draft.params.permissions ?? []).filter(item => !samePermission(item, permission))
    draft.params.permissions = on ? [...rest, clone(permission)] : rest
  })
  const shareLevel = (params.permissions ?? []).some(item => item.scope_path === SHARE_OPEN) ? 'open'
    : (params.permissions ?? []).some(item => item.scope_path === SHARE_DIRECTED) ? 'directed' : 'disabled'
  const setShareLevel = (level: string) => change(draft => {
    const rest = (draft.params.permissions ?? []).filter(item => item.scope_path !== SHARE_DIRECTED && item.scope_path !== SHARE_OPEN)
    const add = permissions.filter(item => (item.scope_path === SHARE_DIRECTED && level !== 'disabled') || (item.scope_path === SHARE_OPEN && level === 'open'))
    draft.params.permissions = [...rest, ...clone(add)]
  })
  const setMount = (kind: 'data' | 'external', path: string, mount: WireMountPoint | null) => change(draft => {
    const key = `${kind}_mount_points` as const
    const map = { ...(draft.params[key] ?? {}) }
    if (mount) map[path] = mount
    else delete map[path]
    draft.params[key] = map
  })
  const chooseMount = async (kind: 'data' | 'external', path: string) => {
    const tip = tips[`${kind}_mount_points`]?.[path]
    const access = tip?.access || (kind === 'external' ? 'read_only' : 'read_write')
    setPicking(true)
    try {
      const target = await pickZoneFolder(
        windowDialog,
        t('appInstaller.mount.pickTitle', 'Choose the folder the App sees as {{path}}', { path }),
        { start: params[`${kind}_mount_points`]?.[path]?.target_path, writable: access !== 'read_only' },
      )
      if (target && alive.current) setMount(kind, path, { target_path: target, access })
    } finally {
      if (alive.current) setPicking(false)
    }
  }
  const input = (): PlanInput => ({
    install_params: edit.params,
    ...(edit.target ? { target: edit.target } : {}),
    ...(edit.offline ? { offline: true } : {}),
  })

  const recheck = async () => {
    if (busy) return
    setBusy('recheck')
    setError(null)
    const next = input()
    try {
      const inspected = await planOps.recompute(plan, next)
      if (!alive.current) return
      setApplied(next)
      setDirty(false)
      setRechecked(true)
      setEdit({ params: clone(inspected.plan.install_params), target: edit.target, offline: edit.offline })
      onInspection(inspected)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('apps.plan.recompute', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }
  const confirm = async () => {
    if (busy || dirty) return
    setBusy('submit')
    setError(null)
    try {
      const token = await approve(planOps.aud, plan.app.show_name)
      if (!token || !alive.current) return
      const result = await planOps.apply(plan, applied, `${session.current}:${plan.plan_fingerprint}`, token)
      if (alive.current) onSubmitted(result)
    } catch (cause) {
      if (alive.current) setError(toInstallerError('apps.submit', cause))
    } finally {
      if (alive.current) setBusy(null)
    }
  }

  const declared = (
    <>
      <Section title={t('app22.components')}>
        <ul className="text-sm" data-testid="app-installer-components">
          {components.map(([name, desc]) => (
            <li key={name} className="break-all">
              {name} · {t(desc.required === false ? 'app22.optional' : 'app22.required')}
              {plan.selected_packages.some(item => item.sub_pkg_name === name) ? '' : ` · ${t('appInstaller.app.notSelected', 'not used on this node')}`}
            </li>
          ))}
        </ul>
      </Section>
      {endpoints.length ? (
        <Section title={t('app22.services')}>
          <ul className="space-y-1 text-sm">
            {endpoints.map(([name, tip]) => {
              const setting = service(name)
              return (
                <li key={name} className="break-words" data-testid="app-installer-service">
                  {name} · {reachOf(setting)}
                  <span className="block text-xs text-[var(--cp-muted)]">{t('appInstaller.access.inner', 'Inside the App: {{protocol}} port {{port}}. Your network does not see this port.', { protocol: tip.protocol, port: tip.inner_port })}</span>
                  {localized(tip.description, locale) ? <span className="block text-xs text-[var(--cp-muted)]">{localized(tip.description, locale)}</span> : null}
                </li>
              )
            })}
          </ul>
          <p className="text-xs leading-5 text-[var(--cp-muted)]">{t('appInstaller.access.outgoing', 'This is how others reach the App. Connections it makes to the internet itself are not limited.')}</p>
        </Section>
      ) : null}
      <Section title={t('app22.permissions')} testId="app-installer-permissions">
        {permissions.length ? (
          <ul className="space-y-1 text-sm">
            {permissions.map(permission => (
              <li key={permission.scope_path} className="break-all">
                {permission.scope_path === NOTIFY_PERMISSION ? t('permission.notify', 'Send you notifications') : `${permission.scope_path}${permission.actions?.length ? ` (${permission.actions.join(', ')})` : ''}`}
                {' · '}{t(permission.required ? 'app22.required' : 'app22.optional')}
              </li>
            ))}
          </ul>
        ) : <p className="text-sm text-[var(--cp-muted)]">{t('appInstaller.app.noPermissions', 'No permissions asked for.')}</p>}
      </Section>
      <Section title={t('appInstaller.folders.title', 'Folders it can open')}><FolderList tips={tips} params={params} /></Section>
      {bucketTexts.length ? (
        <Section title={t('appInstaller.buckets.title', 'What it stores itself')} testId="app-installer-buckets">
          <ul className="space-y-1 text-sm">{bucketTexts.map(text => <li key={text}>{text}</li>)}</ul>
        </Section>
      ) : null}
      {envs.length ? (
        <Section title={t('app22.environment')}>
          <ul className="space-y-1 text-sm">
            {envs.map(([name, env]) => <li key={name} className="break-all">{name} · {t(env.required ? 'app22.required' : 'app22.optional')}</li>)}
          </ul>
        </Section>
      ) : null}
      {highRisk.container_param || highRisk.start_param ? (
        <Section title={t('app22.risky')} testId="app-installer-risky-params">
          <p className="text-xs leading-5 text-[var(--cp-muted)]">{t('app22.riskyHint')}</p>
          {(['container_param', 'start_param'] as const).filter(key => highRisk[key]).map(key => (
            <div key={key} className="text-sm">
              {t(`appInstaller.risk.${key}`, key)}
              <pre className="mt-1 whitespace-pre-wrap break-all rounded-lg bg-[var(--cp-surface-2)] p-2 text-xs">{highRisk[key]}</pre>
            </div>
          ))}
        </Section>
      ) : null}
      <dl className="rounded-xl bg-[var(--cp-surface-2)] px-4">
        <Row label={t('app22.target')}>{currentTarget.node_id ?? currentTarget.node_did ?? t('app22.unknown')} · {currentTarget.os}/{currentTarget.arch}</Row>
        <Row label={t('app22.autoStart')}>{t(params.auto_start === false ? 'app22.no' : 'app22.yes')}</Row>
        <Row label={t('appInstaller.app.readiness', 'Readiness')}>{t(`appInstaller.readiness.${install}`, install)}</Row>
      </dl>
      {issues.length ? (
        <div data-testid="app-installer-blocking-reason" className="space-y-2">
          {issues.map((issue, index) => <Notice key={index} tone={blocked ? 'danger' : 'warn'}>{issue}</Notice>)}
        </div>
      ) : null}
    </>
  )

  if (step === 'check') {
    return (
      <div className="space-y-5">
        {satisfied ? (
          <Notice tone="ok" testId="app-installer-satisfied" title={t('app22.satisfied')}>{t('app22.satisfiedBody')}</Notice>
        ) : null}
        {declared}
        <Footer>
          {satisfied ? (
            <Button primary onClick={() => onOpenApp(plan.app_instance_id)}>{t('app22.viewApp')}</Button>
          ) : (
            <Button primary testId="app-installer-configure" disabled={!mayInstall || blocked} onClick={() => setStep('configure')}>{t('app22.configure')}</Button>
          )}
        </Footer>
      </div>
    )
  }

  const nodeList = nodes ?? []
  return (
    <div className="space-y-5" data-testid="app-installer-plan" style={picking ? { minHeight: 'min(70vh, 560px)' } : undefined}>
      <h2 className="text-lg font-semibold">{reconfigure ? t('appInstaller.reconfigure.title', 'Change installation options') : t(upgrade ? 'app22.upgradePlan' : 'app22.installPlan')}</h2>
      <fieldset disabled={busy !== null} className="space-y-5 disabled:opacity-60">
        {reconfigure ? null : <label className="block text-sm">
          {t('app22.target')}
          <select
            data-testid="app-installer-target"
            className="mt-2 min-h-11 w-full rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-3"
            value={currentTarget.node_id ?? ''}
            onChange={event => {
              const node = nodeList.find(item => item.node_id === event.target.value)
              if (node) change(draft => { draft.target = { node_id: node.node_id, ...(node.node_did ? { node_did: node.node_did } : {}), os: node.os, arch: node.arch } })
            }}
          >
            {!nodeList.some(node => node.node_id === currentTarget.node_id) ? <option value={currentTarget.node_id ?? ''}>{currentTarget.node_id ?? t('app22.unknown')} · {currentTarget.os}/{currentTarget.arch}</option> : null}
            {nodeList.map(node => <option key={node.node_id} value={node.node_id} disabled={!node.online}>{node.label} · {node.os}/{node.arch}{node.online ? '' : ` · ${t('appInstaller.app.offlineNode', 'offline')}`}</option>)}
          </select>
          {nodes === null ? <span className="mt-1 block text-xs text-[var(--cp-muted)]">{t('appInstaller.app.loadingNodes', 'Reading the Zone’s devices…')}</span> : null}
        </label>}
        {reconfigure ? null : <label className="flex min-h-11 items-center gap-3 text-sm">
          <input type="checkbox" checked={edit.offline} onChange={event => change(draft => { draft.offline = event.target.checked })} />
          {t('app22.offline')}
        </label>}
        {optionalComponents.length ? (
          <Section title={t('app22.components')}>
            {optionalComponents.map(([name]) => (
              <label key={name} className="flex min-h-11 items-center gap-3 text-sm">
                <input type="checkbox" checked={(params.selected_components ?? []).includes(name)} onChange={event => change(draft => {
                  const rest = (draft.params.selected_components ?? []).filter(item => item !== name)
                  draft.params.selected_components = event.target.checked ? [...rest, name] : rest
                })} />
                <span className="break-all">{name} · {t('app22.optional')}</span>
              </label>
            ))}
          </Section>
        ) : null}
        {endpoints.length ? (
          <Section title={t('app22.services')} testId="app-installer-access-settings">
            {endpoints.map(([name, tip]) => {
              const setting = service(name)
              const route = setting.expose?.route
              return (
                <div key={name} className="space-y-3 rounded-xl border border-[var(--cp-border)] p-4">
                  <label className="flex min-h-11 items-center gap-3 text-sm">
                    <input type="checkbox" checked={setting.enabled} disabled={tip.required} onChange={event => setService(name, current => { current.enabled = event.target.checked })} />
                    <span className="break-all">{name}{tip.required ? ` · ${t('app22.required')}` : ''}</span>
                  </label>
                  {setting.enabled && setting.expose ? (
                    <>
                      {route?.type === 'port' ? (
                        <label className="block text-sm">
                          {t('app22.port')}
                          <input type="number" min={1} max={65535} value={route.expose_port} className="mt-2 min-h-11 w-full rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-3"
                            onChange={event => setService(name, current => { current.expose = { ...current.expose!, route: { type: 'port', expose_port: Number(event.target.value) } } })} />
                        </label>
                      ) : null}
                      <label className="block text-sm">
                        {t('appInstaller.access.who', 'Who can open it')}
                        <select className="mt-2 min-h-11 w-full rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-3" value={setting.expose.allow_guest ? 'anyone' : 'signIn'}
                          onChange={event => setService(name, current => { const guest = event.target.value === 'anyone'; current.expose = { ...current.expose!, allow_guest: guest, ...(guest && current.expose!.scope === 'zone' ? { scope: '' } : {}) } })}>
                          <option value="signIn">{t('appInstaller.access.signIn', 'People sign in to your Zone to open it')}</option>
                          <option value="anyone">{t('appInstaller.access.anyone', 'Anyone who has its address can open it, without signing in')}</option>
                        </select>
                      </label>
                    </>
                  ) : null}
                </div>
              )
            })}
          </Section>
        ) : null}
        {permissions.length ? (
          <Section title={t('app22.permissions')}>
            {permissions.some(item => item.scope_path === SHARE_DIRECTED) ? (
              <label className="block text-sm">
                {t('sso.share.level', 'Resource invitations')}
                <select className="mt-2 min-h-11 w-full rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-3" value={shareLevel} onChange={event => setShareLevel(event.target.value)}>
                  <option value="disabled">{t('sso.share.disabled', 'Disabled')}</option>
                  <option value="directed">{t('sso.share.directed', 'Directed only')}</option>
                  {permissions.some(item => item.scope_path === SHARE_OPEN) ? <option value="open">{t('sso.share.open', 'Directed and open')}</option> : null}
                </select>
              </label>
            ) : null}
            {permissions.filter(item => item.scope_path !== SHARE_DIRECTED && item.scope_path !== SHARE_OPEN).map(permission => (
              <label key={permission.scope_path} className="flex min-h-11 items-center gap-3 text-sm">
                <input type="checkbox" disabled={permission.required} checked={(params.permissions ?? []).some(item => samePermission(item, permission))} onChange={event => togglePermission(permission, event.target.checked)} />
                <span className="min-w-0 break-all">
                  {permission.scope_path === NOTIFY_PERMISSION ? t('permission.notify', 'Send you notifications') : `${permission.scope_path}${permission.actions?.length ? ` (${permission.actions.join(', ')})` : ''}`}
                  {' · '}{t(permission.required ? 'app22.required' : 'app22.optional')}
                </span>
              </label>
            ))}
          </Section>
        ) : null}
        {(['data', 'external'] as const).some(kind => Object.keys(tips[`${kind}_mount_points`] ?? {}).length) ? (
          <Section title={t('app22.storage')} testId="app-installer-mount-settings">
            {(['data', 'external'] as const).flatMap(kind => Object.entries(tips[`${kind}_mount_points`] ?? {}).map(([path, tip]) => {
              const mount = params[`${kind}_mount_points`]?.[path]
              return (
                <div key={`${kind}:${path}`} data-testid="app-installer-mount" data-mount={path}>
                  <label className="flex min-h-11 items-center gap-3 text-sm">
                    <input type="checkbox" checked={Boolean(mount)} onChange={event => event.target.checked ? void chooseMount(kind, path) : setMount(kind, path, null)} />
                    <span className="min-w-0 break-all">
                      {t(`app22.mount.${kind}`)} · {path}{tip?.access ? ` · ${t(`app22.access.${tip.access}`, tip.access)}` : ''}
                      {localized(tip?.reason, locale) ? <span className="block text-xs text-[var(--cp-muted)]">{localized(tip?.reason, locale)}</span> : null}
                    </span>
                  </label>
                  {mount ? (
                    <div className="flex flex-wrap items-center gap-3 pl-7 text-sm">
                      <span className="min-w-0 flex-1 break-all" data-testid="app-installer-mount-target">{readableZoneFolder(mount.target_path)}</span>
                      <Button onClick={() => void chooseMount(kind, path)}>{t('appInstaller.mount.change', 'Change folder')}</Button>
                    </div>
                  ) : null}
                </div>
              )
            }))}
          </Section>
        ) : null}
        {envs.length ? (
          <Section title={t('app22.environment')} testId="app-installer-environment-settings">
            {envs.map(([name, env]) => (
              <label key={name} className="block text-sm">
                <span className="break-all">{name}{env.required ? ` · ${t('app22.required')}` : ''}</span>
                {localized(env.description, locale) ? <span className="block text-xs text-[var(--cp-muted)]">{localized(env.description, locale)}</span> : null}
                <input type={SECRET_ENV.test(name) ? 'password' : 'text'} autoComplete="off" value={params.bash_envs?.[name] ?? ''}
                  className="mt-2 min-h-11 w-full rounded-xl border border-[var(--cp-border)] bg-[var(--cp-surface)] px-3"
                  onChange={event => change(draft => { draft.params.bash_envs = { ...(draft.params.bash_envs ?? {}), [name]: event.target.value } })} />
              </label>
            ))}
          </Section>
        ) : null}
        <label className="flex min-h-11 items-center gap-3 text-sm">
          <input type="checkbox" checked={params.auto_start !== false} onChange={event => change(draft => { draft.params.auto_start = event.target.checked })} />
          {t('app22.autoStart')}
        </label>
      </fieldset>
      {dirty ? <p role="status" className="text-sm">{t('app22.dirty')}</p> : null}
      {!dirty && issues.length ? (
        <div data-testid="app-installer-blocking-reason" className="space-y-2">
          {issues.map((issue, index) => <Notice key={index} tone="danger">{issue}</Notice>)}
        </div>
      ) : null}
      {!dirty && !issues.length ? (
        <section data-testid="app-installer-approved-summary" className="rounded-xl bg-[var(--cp-surface-2)] p-4">
          <h3 className="text-sm font-semibold">{t('app22.finalSummary')}</h3>
          <dl>
            <Row label={t('app22.target')}>{plan.target.node_id ?? t('app22.unknown')} · {plan.target.os}/{plan.target.arch}</Row>
            <Row label={t('app22.version')}>{inspection.landing?.installed ? `${inspection.landing.installed.version} → ` : ''}{plan.app.version}</Row>
            <Row label={t('app22.download')}>{formatBytes(inspection.status.estimated_download_bytes ?? null, locale)}</Row>
            <Row label={t('app22.components')}>{plan.selected_packages.map(item => item.sub_pkg_name).join(', ') || '—'}</Row>
            <Row label={t('app22.permissions')}>{(plan.install_params.permissions ?? []).map(item => item.scope_path === NOTIFY_PERMISSION ? t('permission.notify', 'Send you notifications') : item.scope_path).join('; ') || '—'}</Row>
            {endpoints.length ? <Row label={t('app22.services')}>{endpoints.map(([name]) => `${name}: ${reachOf(plan.install_params.service_settings?.services?.[name] ?? service(name))}`).join('; ')}</Row> : null}
            <Row label={t('appInstaller.folders.title', 'Folders it can open')}>{(['data', 'external'] as const).flatMap(kind => Object.entries(plan.install_params[`${kind}_mount_points`] ?? {}).map(([path, mount]) => `${path} → ${readableZoneFolder(mount.target_path)} (${t(`app22.access.${mount.access}`, mount.access)})`)).join('; ') || '—'}</Row>
            {bucketTexts.length ? <Row label={t('appInstaller.buckets.title', 'What it stores itself')}>{bucketTexts.join('; ')}</Row> : null}
            <Row label={t('app22.environment')}>{Object.entries(plan.install_params.bash_envs ?? {}).map(([name, value]) => `${name}=${SECRET_ENV.test(name) ? '••••••' : value}`).join('; ') || '—'}</Row>
            <Row label={t('app22.autoStart')}>{t(plan.install_params.auto_start === false ? 'app22.no' : 'app22.yes')}</Row>
          </dl>
          <p className="mt-3 text-sm">{reconfigure ? t('appInstaller.reconfigure.impact', 'The App restarts with the new options. Its data stays.') : t(upgrade ? 'appInstaller.app.upgradeImpact' : 'app22.installImpact', upgrade ? 'The service stops while the new version starts. Its data stays; nothing rolls back by itself, and you can go back to the previous version afterwards.' : undefined)}</p>
          <details className="mt-2">
            <summary className="min-h-11 cursor-pointer py-3 text-xs">{t('app22.diagnostics')}</summary>
            <code className="block break-all text-xs">{plan.plan_fingerprint}</code>
          </details>
        </section>
      ) : null}
      <CallError error={error} />
      <Footer>
        {reconfigure ? null : <Button disabled={busy !== null} onClick={() => setStep('check')}>{t('common.back')}</Button>}
        {dirty ? (
          <Button primary testId="app-installer-recheck" disabled={busy !== null} onClick={() => void recheck()}>{t(busy === 'recheck' ? 'app22.rechecking' : 'app22.recheck')}</Button>
        ) : (
          <Button primary testId="app-installer-submit" disabled={busy !== null || !mayInstall || issues.length > 0 || (reconfigure && !rechecked)} onClick={() => void confirm()}>
            {busy === 'submit' ? t('app22.submitting') : reconfigure ? t('appInstaller.reconfigure.confirm', 'Confirm and apply') : t(upgrade ? 'app22.confirmUpgrade' : 'app22.confirmInstall')}
          </Button>
        )}
      </Footer>
      {busy === 'recheck' ? <Busy label={t('app22.rechecking')} /> : null}
    </div>
  )
}

