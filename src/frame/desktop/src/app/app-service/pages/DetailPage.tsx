import { useEffect, useState } from 'react'
import {
  AlertTriangle,
  ArrowLeft,
  Box,
  CheckCircle2,
  CircleStop,
  FileCode2,
  KeyRound,
  Loader2,
  Play,
  ScrollText,
  Server,
  Settings2,
  Square,
  Users,
  X,
} from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { useMobileHeader } from '../../../desktop/windows/MobileNavContext'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { useServiceText } from '../useServiceText'
import { callRpc } from '../../../api/rpc'
import { AppIcon } from '../../../components/DesktopVisuals'
import { fetchAppLoginState, setAppLoginEnabled, type AppLoginState } from '../../../api/sso'
import { fetchAppAvailability, setAppAvailability, type AppAvailabilityPolicy } from '../../../api/app_mgr'
import { fetchUserGroups, fetchUserList, type UserGroupListItem, type UserInfo } from '../../../api/user_mgr'
import { availabilityEntries, availabilityPreset, withEntry, withoutEntry, withPreset, type AvailabilityEntry, type AvailabilityPreset, type AvailabilityRules } from '../availability'
import { useCurrentUser } from '../../../presentation/currentUser'
import type { AppServiceNav } from '../components/layout/navigation'
import { useAppServiceStore } from '../hooks/use-app-service-store'
import type { AppServiceItem } from '../types'
import { runtimeEvidenceValid, runtimeStatus } from '../mock/store'
import { RuntimeSummary } from '../components/RuntimeSummary'

function stateColor(state: string) {
  switch (state) {
    case 'running':
    case 'present':
      return 'var(--cp-success)'
    case 'starting':
      return 'var(--cp-accent)'
    case 'installing':
    case 'pulling':
      return 'var(--cp-warning)'
    case 'error':
    case 'activation_failed':
    case 'not_running':
    case 'missing':
      return 'var(--cp-danger)'
    case 'stopped':
    case 'not_created':
    default:
      return 'var(--cp-muted)'
  }
}

function StateMark({ state }: { state: string }) {
  const color = stateColor(state)
  if (state === 'starting' || state === 'pulling' || state === 'installing') {
    return (
      <Loader2
        size={14}
        className="animate-spin"
        style={{ color }}
        aria-hidden="true"
      />
    )
  }
  if (
    ['error', 'activation_failed', 'not_running', 'missing'].includes(state)
  ) {
    return <AlertTriangle size={14} style={{ color }} aria-hidden="true" />
  }
  if (state === 'running' || state === 'present') {
    return <CheckCircle2 size={14} style={{ color }} aria-hidden="true" />
  }
  return <CircleStop size={14} style={{ color }} aria-hidden="true" />
}

function stateLabel(state: string, t: ReturnType<typeof useI18n>['t']) {
  return t(`app22.status.${state}`, t('app22.unknown'))
}

function StateValue({ state }: { state: string }) {
  const { t } = useI18n()
  return (
    <span
      className="inline-flex items-center gap-1.5 text-xs font-semibold"
      style={{ color: stateColor(state) }}
    >
      <StateMark state={state} />
      {stateLabel(state, t)}
    </span>
  )
}

function SectionTitle({
  icon: Icon,
  children,
}: {
  icon: typeof Box
  children: React.ReactNode
}) {
  return (
    <div className="mb-3 flex items-center gap-2">
      <Icon size={15} aria-hidden="true" style={{ color: 'var(--cp-muted)' }} />
      <h2
        className="font-display text-sm font-semibold"
        style={{ color: 'var(--cp-text)' }}
      >
        {children}
      </h2>
    </div>
  )
}

function DefinitionRows({ values }: { values: Record<string, string> }) {
  return (
    <dl className="divide-y" style={{ borderColor: 'var(--cp-border)' }}>
      {Object.entries(values).map(([key, value]) => (
        <div
          key={key}
          className="grid gap-1 py-2.5 first:pt-0 last:pb-0 sm:grid-cols-[minmax(120px,0.55fr)_minmax(0,1fr)] sm:gap-4"
        >
          <dt className="text-xs" style={{ color: 'var(--cp-muted)' }}>
            {key}
          </dt>
          <dd
            className="min-w-0 break-words text-xs font-medium sm:text-right"
            style={{ color: 'var(--cp-text)' }}
          >
            {value}
          </dd>
        </div>
      ))}
    </dl>
  )
}

/**
 * The owner's "customer sign-in by this App" switch (`apps.app_login.get/set`, EXT-09 /
 * EXT-11). Only the installing account sees it; the Control Panel refuses anyone else.
 */
type SharePolicy = {level:'disabled' | 'directed' | 'open'; maximum:'disabled' | 'directed' | 'open'}

function SharePolicySetting({appInstanceId}:{appInstanceId:string}) {
  const {t}=useI18n()
  const [policy,setPolicy]=useState<SharePolicy|null>(null)
  const [busy,setBusy]=useState(false)
  const [error,setError]=useState(false)
  useEffect(()=>{
    let active=true
    void callRpc<SharePolicy>('apps.share.get',{app_instance_id:appInstanceId}).then(({data})=>{if (active) setPolicy(data)})
    return ()=>{active=false}
  },[appInstanceId])
  if (!policy || policy.maximum === 'disabled') return null
  return <label className="block text-sm">{t('sso.share.level','Resource invitations')}
    <select className="ml-2" disabled={busy} value={policy.level} onChange={async e=>{
      setBusy(true)
      const result=await callRpc<SharePolicy>('apps.share.set',{app_instance_id:appInstanceId,level:e.target.value})
      if (result.data) setPolicy(result.data)
      setError(!result.data)
      setBusy(false)
    }}>
      <option value="disabled">{t('sso.share.disabled','Disabled')}</option>
      <option value="directed">{t('sso.share.directed','Directed only')}</option>
      {policy.maximum === 'open' && <option value="open">{t('sso.share.open','Directed and open')}</option>}
    </select>
    {error && <span role="alert">{t('sso.share.saveFailed','Could not update invitation permissions.')}</span>}
  </label>
}

const PRESETS: AvailabilityPreset[] = ['owner', 'selected', 'public']

/**
 * Who can use the App besides its owner (`apps.availability.get/set`): three presets, and for "specific people or
 * groups" the users and system user groups let in, added from the Zone's lists and removed one by one. Each change is
 * written at once, against the revision it was made on. Only the installing account sees it: the Control Panel lets
 * nobody else change it.
 */
function AvailabilitySetting({ appInstanceId }: { appInstanceId: string }) {
  const { t } = useI18n()
  const [policy, setPolicy] = useState<AppAvailabilityPolicy | null>(null)
  const [preset, setPreset] = useState<AvailabilityPreset>('owner')
  const [users, setUsers] = useState<UserInfo[]>([])
  const [groups, setGroups] = useState<UserGroupListItem[]>([])
  const [busy, setBusy] = useState(false)
  const [failed, setFailed] = useState<string | null>(null)
  useEffect(() => {
    let active = true
    void fetchAppAvailability(appInstanceId).then(({ data }) => {
      if (!active || !data) return
      setPolicy(data)
      setPreset(availabilityPreset(data))
    })
    void fetchUserList().then(({ data }) => { if (active && data) setUsers(data.users.filter((user) => user.state === 'active')) })
    // Only administrators may list the system user groups: anyone else adds people.
    void fetchUserGroups().then(({ data }) => { if (active && data) setGroups(data.groups) })
    return () => { active = false }
  }, [appInstanceId])
  if (!policy) return null
  const owner = appInstanceId.slice(appInstanceId.lastIndexOf('@') + 1)
  const entries = availabilityEntries(policy)
  const save = async (next: AvailabilityRules) => {
    setBusy(true)
    setFailed(null)
    const { data, error } = await setAppAvailability(appInstanceId, policy.revision, next.group_rules, next.user_rules)
    if (data) setPolicy(data)
    else {
      setFailed(error instanceof Error ? error.message : String(error ?? ''))
      const { data: now } = await fetchAppAvailability(appInstanceId)
      if (now) {
        setPolicy(now)
        setPreset(availabilityPreset(now))
      }
    }
    setBusy(false)
  }
  const choose = (next: AvailabilityPreset) => {
    if (next === preset || busy) return
    setPreset(next)
    const rules = withPreset(policy, next)
    if (JSON.stringify(rules) !== JSON.stringify({ group_rules: policy.group_rules, user_rules: policy.user_rules })) void save(rules)
  }
  const nameOf = (entry: AvailabilityEntry): string => {
    if (entry.kind === 'user') return users.find((user) => user.user_id === entry.id)?.show_name || entry.id
    if (entry.id.startsWith('group:')) return groups.find((group) => `group:${group.group_id}` === entry.id)?.name || entry.id.slice('group:'.length)
    return t(`app22.availability.group.${entry.id}`, entry.id)
  }
  const addable = {
    users: users.filter((user) => user.user_id !== owner && !entries.some((entry) => entry.kind === 'user' && entry.id === user.user_id)),
    groups: groups.filter((group) => !entries.some((entry) => entry.kind === 'group' && entry.id === `group:${group.group_id}`)),
  }
  const add = (value: string) => {
    const [kind, id] = [value.slice(0, value.indexOf(':')), value.slice(value.indexOf(':') + 1)]
    if (kind === 'user') void save(withEntry(policy, { kind: 'user', id }))
    else if (kind === 'group') void save(withEntry(policy, { kind: 'group', id: `group:${id}` }))
  }
  return (
    <section data-testid="app-service-availability" data-preset={preset}>
      <SectionTitle icon={Users}>{t('app22.availability.title')}</SectionTitle>
      <div className="rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-2">
        <div role="radiogroup" aria-label={t('app22.availability.title')} className="flex flex-col gap-1">
          {PRESETS.map((item) => (
            <button
              key={item}
              type="button"
              role="radio"
              aria-checked={preset === item}
              disabled={busy}
              onClick={() => choose(item)}
              className="flex min-h-14 w-full items-start gap-3 rounded-xl px-3 py-2.5 text-left disabled:opacity-60"
              style={{ background: preset === item ? 'color-mix(in srgb, var(--cp-accent) 10%, transparent)' : 'transparent' }}
              data-testid={`app-service-availability-preset-${item}`}
            >
              <span
                aria-hidden="true"
                className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full"
                style={{ border: `2px solid ${preset === item ? 'var(--cp-accent)' : 'var(--cp-border)'}` }}
              >
                {preset === item ? <span className="size-2.5 rounded-full" style={{ background: 'var(--cp-accent)' }} /> : null}
              </span>
              <span className="min-w-0">
                <span className="block text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t(`app22.availability.preset.${item}`)}</span>
                <span className="block text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t(`app22.availability.preset.${item}Hint`)}</span>
              </span>
            </button>
          ))}
        </div>
        {preset === 'selected' ? (
          <div className="mt-2 border-t px-1 pt-2" style={{ borderColor: 'var(--cp-border)' }}>
            {entries.length === 0 ? (
              <p className="px-2 py-1.5 text-xs leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="app-service-availability-empty">{t('app22.availability.empty')}</p>
            ) : (
              <ul className="flex flex-col">
                {entries.map((entry) => (
                  <li key={`${entry.kind}:${entry.id}`} className="flex min-h-12 items-center gap-2 px-2" data-testid="app-service-availability-entry" data-kind={entry.kind} data-id={entry.id}>
                    <span className="min-w-0 flex-1">
                      <span className="block truncate text-sm" style={{ color: 'var(--cp-text)' }}>{nameOf(entry)}</span>
                      <span className="block text-xs" style={{ color: 'var(--cp-muted)' }}>{t(`app22.availability.kind.${entry.kind}`)}</span>
                    </span>
                    <button
                      type="button"
                      disabled={busy}
                      onClick={() => void save(withoutEntry(policy, entry))}
                      aria-label={t('app22.availability.remove', undefined, { name: nameOf(entry) })}
                      className="flex size-10 shrink-0 items-center justify-center rounded-lg disabled:opacity-40"
                      style={{ color: 'var(--cp-muted)' }}
                      data-testid="app-service-availability-remove"
                    >
                      <X size={16} aria-hidden="true" />
                    </button>
                  </li>
                ))}
              </ul>
            )}
            {addable.users.length + addable.groups.length > 0 ? (
              <select
                value=""
                disabled={busy}
                onChange={(event) => add(event.target.value)}
                aria-label={t('app22.availability.add')}
                className="mt-1 min-h-11 w-full rounded-xl border px-3 text-sm"
                style={{ background: 'var(--cp-surface-2)', borderColor: 'var(--cp-border)', color: 'var(--cp-text)' }}
                data-testid="app-service-availability-add"
              >
                <option value="">{t('app22.availability.add')}</option>
                {addable.users.length > 0 ? (
                  <optgroup label={t('app22.availability.people')}>
                    {addable.users.map((user) => <option key={user.user_id} value={`user:${user.user_id}`}>{user.show_name || user.user_id}</option>)}
                  </optgroup>
                ) : null}
                {addable.groups.length > 0 ? (
                  <optgroup label={t('app22.availability.groups')}>
                    {addable.groups.map((group) => <option key={group.group_id} value={`group:${group.group_id}`}>{group.name || group.group_id}</option>)}
                  </optgroup>
                ) : null}
              </select>
            ) : null}
          </div>
        ) : null}
        {failed !== null ? (
          <p role="alert" className="px-3 pb-1 pt-2 text-xs" style={{ color: 'var(--cp-danger)' }} data-testid="app-service-availability-failed">
            {t('app22.availability.failed', undefined, { detail: failed })}
          </p>
        ) : null}
      </div>
    </section>
  )
}

function AppLoginSwitch({ appInstanceId }: { appInstanceId: string }) {
  const { t } = useI18n()
  const [state, setState] = useState<AppLoginState | null>(null)
  const [pending, setPending] = useState(false)
  const [failed, setFailed] = useState(false)
  const [revoked, setRevoked] = useState<number | null>(null)
  useEffect(() => {
    let cancelled = false
    void fetchAppLoginState(appInstanceId).then(({ data }) => {
      if (!cancelled && data) setState(data)
    })
    return () => {
      cancelled = true
    }
  }, [appInstanceId])
  const enabled = state?.settings.enabled ?? false
  const toggle = async () => {
    if (pending) return
    setPending(true)
    setFailed(false)
    setRevoked(null)
    const { data } = await setAppLoginEnabled(appInstanceId, !enabled)
    setPending(false)
    if (!data) {
      setFailed(true)
      return
    }
    setState((current) => ({ settings: data.settings, bound_accounts: current?.bound_accounts ?? 0 }))
    if (!data.settings.enabled) setRevoked(data.families_revoked)
  }
  return (
    <section data-testid="app-service-app-login">
      <SectionTitle icon={KeyRound}>{t('app22.appLogin.title')}</SectionTitle>
      <div className="rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-4">
        <div className="flex flex-wrap items-center justify-between gap-3">
          <span
            className="text-xs font-semibold"
            style={{ color: enabled ? 'var(--cp-success)' : 'var(--cp-muted)' }}
            data-testid="app-service-app-login-state"
          >
            {t(enabled ? 'app22.appLogin.on' : 'app22.appLogin.off')}
          </span>
          <button
            type="button"
            role="switch"
            aria-checked={enabled}
            aria-label={t('app22.appLogin.title')}
            disabled={pending || !state}
            onClick={() => void toggle()}
            className="relative inline-flex h-7 w-12 shrink-0 items-center rounded-full transition-colors disabled:opacity-40"
            style={{ background: enabled ? 'var(--cp-accent)' : 'var(--cp-surface-2)', border: '1px solid var(--cp-border)' }}
            data-testid="app-service-app-login-toggle"
          >
            <span
              className="absolute size-5 rounded-full transition-transform"
              style={{ background: 'var(--cp-surface)', transform: enabled ? 'translateX(24px)' : 'translateX(3px)', boxShadow: 'var(--cp-panel-shadow)' }}
            />
          </button>
        </div>
        <p className="mt-3 text-xs leading-5 text-[var(--cp-muted)]">{t('app22.appLogin.hint')}</p>
        {state && (
          <p className="mt-2 text-xs text-[var(--cp-muted)]">
            {t('app22.appLogin.boundAccounts', undefined, { count: state.bound_accounts })}
            {revoked !== null ? ` · ${t('app22.appLogin.revoked', undefined, { count: revoked })}` : ''}
          </p>
        )}
        {failed && (
          <p role="alert" className="mt-2 text-xs" style={{ color: 'var(--cp-danger)' }}>
            {t('app22.appLogin.failed')}
          </p>
        )}
      </div>
    </section>
  )
}

function SettingsEditor({ service }: { service: AppServiceItem }) {
  const { t } = useI18n()
  return (
    <section>
      <SectionTitle icon={Settings2}>
        {t('appService.detail.settings')}
      </SectionTitle>
      <div className="rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-4">
        <p className="mb-3 text-xs leading-5 text-[var(--cp-muted)]">
          {t('app22.settingsReadOnly')}
        </p>
        <DefinitionRows values={service.settings} />
      </div>
    </section>
  )
}

interface DetailPageProps {
  serviceId: string
  onNavigate: (nav: AppServiceNav) => void
}

export function DetailPage({ serviceId, onNavigate }: DetailPageProps) {
  const store = useAppServiceStore()
  const { t } = useI18n()
  const serviceText = useServiceText()
  const isMobile = useFormFactor() === 'mobile'
  const [logsOpen, setLogsOpen] = useState(false)
  const service = store.getById(serviceId)
  // A phone names the app in the title row (Back is the shell's); the card below keeps its header.
  useMobileHeader(isMobile && service ? { title: serviceText(service).title } : null)
  const currentUser = useCurrentUser()
  const ownsInstance = !!service?.app_instance_id && !!service.owner_user_id && service.owner_user_id === currentUser?.userId

  if (!service) {
    return (
      <div className="mx-auto max-w-lg py-16">
        <AlertTriangle size={24} style={{ color: 'var(--cp-danger)' }} />
        <h1
          className="mt-4 font-display text-lg font-semibold"
          style={{ color: 'var(--cp-text)' }}
        >
          {t('appService.detail.notFound', 'Application not found')}
        </h1>
        <button
          type="button"
          onClick={() => onNavigate({ page: 'home' })}
          className="mt-5 inline-flex min-h-11 items-center gap-2 rounded-xl px-4 text-sm font-semibold"
          style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
        >
          <ArrowLeft size={15} aria-hidden="true" />
          {t('appService.detail.back', 'Back to applications')}
        </button>
      </div>
    )
  }

  const canStart =
    store.scope.role === 'admin' &&
    runtimeEvidenceValid(service.runtime) &&
    !service.operation &&
    service.available_actions.includes('start')
  const canStop =
    store.scope.role === 'admin' &&
    runtimeEvidenceValid(service.runtime) &&
    !service.operation &&
    service.available_actions.includes('stop')

  return (
    <div className="space-y-7">
      {!isMobile && (
        <button
          type="button"
          onClick={() => onNavigate({ page: 'home' })}
          className="inline-flex min-h-11 items-center gap-2 rounded-lg pr-3 text-sm font-semibold"
          style={{ color: 'var(--cp-muted)' }}
        >
          <ArrowLeft size={16} aria-hidden="true" />
          {t('appService.detail.back', 'Back to applications')}
        </button>
      )}

      <header
        className="grid gap-5 rounded-[22px] p-5 md:grid-cols-[minmax(0,1fr)_auto] md:items-center"
        style={{
          background: 'var(--cp-surface)',
          border: '1px solid var(--cp-border)',
          boxShadow: 'var(--cp-panel-shadow)',
        }}
      >
        <div className="flex min-w-0 items-start gap-4">
          <div
            className="flex size-14 shrink-0 items-center justify-center rounded-[16px]"
            style={{
              background: 'var(--cp-surface-2)',
              border: '1px solid var(--cp-border)',
              color: 'var(--cp-text)',
            }}
          >
            <AppIcon iconKey={service.iconKey} iconUrl={service.iconUrl} className="!size-7" />
          </div>
          <div className="min-w-0">
            <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
              <h1
                className="font-display text-xl font-semibold"
                style={{ color: 'var(--cp-text)' }}
              >
                {serviceText(service).title}
              </h1>
              <StateValue state={runtimeStatus(service.runtime)} />
            </div>
            <p
              className="mt-1 max-w-2xl text-sm leading-6"
              style={{ color: 'var(--cp-muted)' }}
            >
              {serviceText(service).summary}
            </p>
            <div
              className="mt-2 text-[11px] tabular-nums"
              style={{ color: 'var(--cp-muted)' }}
            >
              {t('app22.owner')}:{' '}
              {service.owner_user_id ?? service.system_service_id} · v
              {service.version} ·{' '}
              {service.serviceInfo.node ??
                t('appService.home.localNode', 'Local node')}
            </div>
          </div>
        </div>

        <div className="flex flex-wrap gap-2">
          <button
            type="button"
            onClick={() => setLogsOpen((open) => !open)}
            className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold"
            style={{
              background: 'var(--cp-surface-2)',
              color: 'var(--cp-text)',
              border: '1px solid var(--cp-border)',
            }}
          >
            <ScrollText size={14} aria-hidden="true" />
            {logsOpen
              ? t('appService.detail.hideLogs', 'Hide log')
              : t('appService.detail.openLogs', 'Open log')}
          </button>
          <button
            type="button"
            disabled={!canStart}
            onClick={() => store.startService(service.id)}
            className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40"
            style={{
              background: canStart
                ? 'var(--cp-success)'
                : 'var(--cp-surface-2)',
              color: canStart ? 'var(--cp-bg-strong)' : 'var(--cp-muted)',
            }}
          >
            <Play size={14} aria-hidden="true" />
            {t('appService.action.start', 'Start')}
          </button>
          <button
            type="button"
            disabled={!canStop}
            onClick={() => store.stopService(service.id)}
            className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40"
            style={{
              background: canStop ? 'var(--cp-danger)' : 'var(--cp-surface-2)',
              color: canStop ? 'var(--cp-surface)' : 'var(--cp-muted)',
            }}
          >
            <Square size={13} aria-hidden="true" />
            {t('appService.action.stop', 'Stop')}
          </button>
        </div>
      </header>

      {logsOpen && (
        <section>
          <SectionTitle icon={ScrollText}>
            {t('appService.detail.runtimeLog', 'Runtime log')}
          </SectionTitle>
          <div
            className="overflow-x-auto rounded-[18px] p-4 font-mono text-xs leading-6"
            data-testid="app-service-runtime-log"
            style={{
              background: 'var(--cp-bg-strong)',
              color: 'var(--cp-text)',
              border: '1px solid var(--cp-border)',
            }}
          >
            {service.logs.length > 0 ? (
              service.logs.map((line) => (
                <div key={line} className="whitespace-nowrap">
                  {line}
                </div>
              ))
            ) : (
              <span style={{ color: 'var(--cp-muted)' }}>
                {t(
                  'appService.detail.noLogs',
                  'No runtime log entries are available.',
                )}
              </span>
            )}
          </div>
        </section>
      )}

      {(ownsInstance || currentUser?.userType === 'admin') && service.app_instance_id && <SharePolicySetting appInstanceId={service.app_instance_id} />}
      {ownsInstance && service.app_instance_id && <AvailabilitySetting appInstanceId={service.app_instance_id} />}
      {ownsInstance && service.app_instance_id && <AppLoginSwitch appInstanceId={service.app_instance_id} />}

      <div className="grid gap-6 lg:grid-cols-[minmax(0,1.15fr)_minmax(280px,0.85fr)]">
        <section>
          <SectionTitle icon={Server}>
            {t('appService.detail.statusOverview', 'Status overview')}
          </SectionTitle>
          <div
            className="rounded-[18px] p-4"
            style={{
              background: 'var(--cp-surface)',
              border: '1px solid var(--cp-border)',
            }}
          >
            <div
              className="flex min-h-10 items-center justify-between gap-4 border-b pb-3"
              style={{ borderColor: 'var(--cp-border)' }}
            >
              <span
                className="text-xs font-medium"
                style={{ color: 'var(--cp-text)' }}
              >
                {t('appService.detail.appStatus', 'Application')}
              </span>
              <StateValue state={runtimeStatus(service.runtime)} />
            </div>
            <div className="mt-3">
              <RuntimeSummary service={service} />
            </div>
          </div>
        </section>

        <section>
          <SectionTitle icon={Box}>
            {t('appService.detail.runtimeInfo', 'Runtime info')}
          </SectionTitle>
          <div
            className="rounded-[18px] p-4"
            style={{
              background: 'var(--cp-surface)',
              border: '1px solid var(--cp-border)',
            }}
          >
            <DefinitionRows
              values={{
                version: service.version,
                ...(service.docker ? { image: service.docker.imageName } : {}),
                ...service.serviceInfo,
              }}
            />
          </div>
        </section>
      </div>

      <section>
        <SectionTitle icon={AlertTriangle}>
          {t('appService.detail.diagnostics', 'Diagnostics')}
        </SectionTitle>
        <div
          className="rounded-[18px] p-4"
          style={{
            background:
              service.diagnostics.length > 0
                ? 'color-mix(in srgb, var(--cp-danger) 6%, var(--cp-surface))'
                : 'var(--cp-surface)',
            border: `1px solid ${service.diagnostics.length > 0 ? 'color-mix(in srgb, var(--cp-danger) 24%, var(--cp-border))' : 'var(--cp-border)'}`,
          }}
        >
          {service.diagnostics.length > 0 ? (
            <div className="space-y-3">
              {service.diagnostics.map((message) => (
                <div key={message} className="flex items-start gap-2.5">
                  <AlertTriangle
                    size={15}
                    className="mt-0.5 shrink-0"
                    aria-hidden="true"
                    style={{ color: 'var(--cp-danger)' }}
                  />
                  <span
                    className="text-xs leading-5"
                    style={{ color: 'var(--cp-text)' }}
                  >
                    {t(message)}
                  </span>
                </div>
              ))}
            </div>
          ) : (
            <div className="flex items-center gap-2.5">
              <CircleStop
                size={15}
                aria-hidden="true"
                style={{ color: 'var(--cp-muted)' }}
              />
              <span
                className="text-xs font-medium"
                style={{ color: 'var(--cp-muted)' }}
              >
                {t('app22.unknown')}
              </span>
            </div>
          )}
        </div>
      </section>

      <div className="grid gap-6 lg:grid-cols-2">
        <section>
          <SectionTitle icon={FileCode2}>
            {t('appService.detail.spec', 'Installation spec')}
          </SectionTitle>
          <div
            className="rounded-[18px] p-4"
            style={{
              background: 'var(--cp-surface)',
              border: '1px solid var(--cp-border)',
            }}
          >
            <DefinitionRows values={service.spec} />
          </div>
        </section>
        <SettingsEditor service={service} />
      </div>
    </div>
  )
}
