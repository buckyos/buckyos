import { useEffect, useState } from 'react'
import {
  AlertTriangle,
  ArrowLeft,
  Box,
  CheckCircle2,
  CircleStop,
  FileCode2,
  KeyRound,
  Layers,
  Play,
  RotateCw,
  ScrollText,
  Server,
  Settings2,
  Square,
  Users,
  Wrench,
  X,
} from 'lucide-react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { useMobileHeader } from '../../../desktop/windows/MobileNavContext'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { desktopUIStore, useFormFactor } from '../../../models/DesktopUIDataModel'
import { useServiceText } from '../useServiceText'
import { callControlPanel } from '../../../api/user_mgr'
import { AppIcon } from '../../../components/DesktopVisuals'
import { isMockRuntime } from '../../../runtime'
import {
  clearOperation,
  errorText,
  failOperation,
  followTask,
  getAppManagement,
  useAppManagementState,
  useFollowedOperation,
  useManagementAccess,
  type AppManagementState,
  type DataDisposition,
  type DeploymentState,
  type FollowedOperation,
  type LifecycleVerb,
  type ManagementAction,
  type UpgradeCheck,
} from '../data'
import { useAppInstallerLauncher } from '../data/installer'
import { useManagementSudo } from '../data/sudo'
import { REVOKED_DIAGNOSTIC } from '../realApps'
import { fetchAppLoginState, setAppLoginEnabled, type AppLoginState } from '../../../api/sso'
import { fetchAppAvailability, setAppAvailability, type AppAvailabilityPolicy } from '../../../api/app_mgr'
import { fetchUserGroups, fetchUserList, type UserGroupListItem, type UserInfo } from '../../../api/user_mgr'
import { availabilityEntries, availabilityPreset, withEntry, withoutEntry, withPreset, type AvailabilityEntry, type AvailabilityPreset, type AvailabilityRules } from '../availability'
import { useCurrentUser } from '../../../presentation/currentUser'
import type { AppServiceNav } from '../components/layout/navigation'
import { getSharedAppServiceStore, useAppServiceStore } from '../hooks/use-app-service-store'
import type { AppServiceItem } from '../types'
import { runtimeEvidenceValid, runtimeStatus } from '../mock/store'
import { RuntimeSummary } from '../components/RuntimeSummary'
import { formatBytes } from '../../../sysdlg/app_installer/ui'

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
    return <LoadingOrb size={14} decorative />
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
    void callControlPanel<SharePolicy>('apps.share.get',{app_instance_id:appInstanceId}).then(({data})=>{if (active) setPolicy(data)})
    return ()=>{active=false}
  },[appInstanceId])
  if (!policy || policy.maximum === 'disabled') return null
  return <label className="block text-sm">{t('sso.share.level','Resource invitations')}
    <select className="ml-2" disabled={busy} value={policy.level} onChange={async e=>{
      setBusy(true)
      const result=await callControlPanel<SharePolicy>('apps.share.set',{app_instance_id:appInstanceId,level:e.target.value})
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

type Translate = ReturnType<typeof useI18n>['t']

const buttonBase = 'inline-flex min-h-11 items-center justify-center gap-2 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40'
const quietButton = { background: 'var(--cp-surface-2)', color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }

function Dot({ color }: { color: string }) {
  return <span aria-hidden="true" className="inline-block size-2 shrink-0 rounded-full" style={{ background: color }} />
}

const factColor = (value: boolean | null) => (value === true ? 'var(--cp-success)' : value === false ? 'var(--cp-danger)' : 'var(--cp-muted)')

/** How the last operation on this App went, while it runs and once it ended. */
function OperationNotice({ operation, onDismiss }: { operation: FollowedOperation; onDismiss: () => void }) {
  const { t } = useI18n()
  const running = operation.state === 'running' || operation.state === 'waiting'
  const failed = operation.state === 'failed'
  const text = running
    ? t(`appServiceManage.op.running.${operation.kind}`)
    : operation.state === 'succeeded'
      ? t(`appServiceManage.op.succeeded.${operation.kind}`)
      : failed
        ? t(`appServiceManage.op.failed.${operation.kind}`)
        : t(operation.state === 'canceled' ? 'appServiceManage.op.canceled' : 'appServiceManage.op.unknown')
  return (
    <section
      data-testid="app-service-operation"
      data-kind={operation.kind}
      data-state={operation.state}
      className="flex flex-wrap items-center gap-3 rounded-[18px] border px-4 py-3"
      style={{
        borderColor: failed ? 'color-mix(in srgb, var(--cp-danger) 30%, var(--cp-border))' : 'var(--cp-border)',
        background: failed ? 'color-mix(in srgb, var(--cp-danger) 6%, var(--cp-surface))' : 'var(--cp-surface)',
      }}
    >
      {running ? <LoadingOrb size={15} decorative /> : <Dot color={failed ? 'var(--cp-danger)' : operation.state === 'succeeded' ? 'var(--cp-success)' : 'var(--cp-muted)'} />}
      <div className="min-w-0 flex-1 text-sm" style={{ color: 'var(--cp-text)' }}>
        <p>{text}</p>
        {operation.error && <p className="mt-1 break-words text-xs" style={{ color: 'var(--cp-muted)' }}>{operation.error}</p>}
        {operation.taskId && <p className="mt-1 break-all text-xs" style={{ color: 'var(--cp-muted)' }}>{operation.taskId}</p>}
      </div>
      {!running && (
        <button type="button" onClick={onDismiss} className={buttonBase} style={quietButton}>
          {t('appServiceManage.op.dismiss')}
        </button>
      )}
    </section>
  )
}

/** M5: a revoked document is shown, not acted on. */
function RevokedNotice() {
  const { t } = useI18n()
  return (
    <section
      data-testid="app-service-revoked"
      className="flex items-start gap-3 rounded-[18px] border px-4 py-3"
      style={{ borderColor: 'color-mix(in srgb, var(--cp-danger) 30%, var(--cp-border))', background: 'color-mix(in srgb, var(--cp-danger) 6%, var(--cp-surface))' }}
    >
      <AlertTriangle size={16} className="mt-0.5 shrink-0" aria-hidden="true" style={{ color: 'var(--cp-danger)' }} />
      <div className="min-w-0 text-sm">
        <p className="font-semibold" style={{ color: 'var(--cp-text)' }}>{t('appServiceManage.revoked.title')}</p>
        <p className="mt-1 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.revoked.body')}</p>
      </div>
    </section>
  )
}

/** I6: configuration published, deployed on its nodes and running healthy are three facts, shown apart. */
function DeploymentSection({ deployment, failed }: { deployment: DeploymentState | null; failed: boolean }) {
  const { t, locale } = useI18n()
  const upgrade = deployment?.upgrade
  const fact = (key: string, value: boolean | null) => t(
    key === 'healthy' && deployment?.stopped ? 'appServiceManage.deployment.stopped'
      : value === true ? 'appServiceManage.deployment.yes' : value === false ? 'appServiceManage.deployment.no' : 'appServiceManage.deployment.unknown',
  )
  return (
    <section data-testid="app-service-deployment">
      <SectionTitle icon={Layers}>{t('appServiceManage.deployment.title')}</SectionTitle>
      <div className="rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-4">
        {!deployment ? (
          <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t(failed ? 'appServiceManage.deployment.unavailable' : 'app22.unknown')}</p>
        ) : (
          <>
            <dl className="space-y-2.5">
              {([
                ['configPublished', deployment.configPublished],
                ['deployed', deployment.deployed],
                ['healthy', deployment.healthy],
              ] as const).map(([key, value]) => (
                <div key={key} className="flex items-center justify-between gap-4 text-xs" data-testid={`app-service-deployment-${key}`} data-value={String(value)}>
                  <dt className="inline-flex items-center gap-2" style={{ color: 'var(--cp-text)' }}>
                    <Dot color={factColor(value)} />
                    {t(`appServiceManage.deployment.${key}`)}
                  </dt>
                  <dd style={{ color: 'var(--cp-muted)' }}>{fact(key, value)}</dd>
                </div>
              ))}
            </dl>
            {upgrade && (
              <section className="mt-4 space-y-1 border-t border-[var(--cp-border)] pt-3 text-xs" data-testid="app-service-rdb-upgrade">
                <h3 className="font-semibold">{t(`appServiceManage.rdb.${upgrade.phase}`)}</h3>
                <p>{t(deployment.configPublished ? 'appServiceManage.rdb.versions' : 'appServiceManage.rdb.pending', undefined, {
                  target: upgrade.targetVersion, active: upgrade.activeVersion ?? '—', serving: upgrade.servingVersion ?? '—',
                })}</p>
                {upgrade.progress && <p className="break-words">{t('appServiceManage.rdb.progress', undefined, { progress: upgrade.progress })}</p>}
                {upgrade.retainedBytes !== null && <p>{t('appServiceManage.rdb.retained', undefined, { size: formatBytes(upgrade.retainedBytes, locale) })}</p>}
                {upgrade.error && <p className="break-words text-[var(--cp-danger)]">{upgrade.error}</p>}
              </section>
            )}
            <h3 className="mt-4 text-xs font-semibold" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.deployment.nodes')}</h3>
            {deployment.nodes.length === 0 ? (
              <p className="mt-2 text-xs" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.deployment.noNodes')}</p>
            ) : (
              <ul className="mt-2 space-y-2">
                {deployment.nodes.map((node) => (
                  <li key={node.nodeId} className="flex flex-wrap items-center justify-between gap-x-4 gap-y-1 text-xs" data-testid="app-service-deployment-node">
                    <span className="min-w-0 break-all font-medium" style={{ color: 'var(--cp-text)' }}>{node.nodeId}</span>
                    <span className="inline-flex items-center gap-1.5" style={{ color: 'var(--cp-muted)' }}>
                      <Dot color={factColor(node.healthy)} />
                      {t(`appServiceManage.deployment.state.${node.state}`, node.state)}
                      {node.healthy !== null && ` · ${t(node.healthy ? 'appServiceManage.deployment.nodeHealthy' : 'appServiceManage.deployment.nodeUnhealthy')}`}
                    </span>
                    {node.error && <span className="w-full break-words" style={{ color: 'var(--cp-danger)' }}>{t(`app22.error.${node.error}`, node.error)}</span>}
                  </li>
                ))}
              </ul>
            )}
          </>
        )}
      </div>
    </section>
  )
}

/** One administrator action of the Manage section: what it does, and its button. */
function ManageRow({ title, hint, children, testId }: { title: string; hint?: React.ReactNode; children: React.ReactNode; testId: string }) {
  return (
    <div className="flex flex-wrap items-center justify-between gap-x-4 gap-y-3 py-3 first:pt-0 last:pb-0" data-testid={testId}>
      <div className="min-w-0 flex-1 basis-56">
        <p className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{title}</p>
        {hint && <div className="mt-0.5 text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{hint}</div>}
      </div>
      <div className="flex shrink-0 flex-wrap gap-2">{children}</div>
    </div>
  )
}

function UpgradeResult({ check, interrupts, t }: { check: UpgradeCheck; interrupts: boolean; t: Translate }) {
  const available = check.state === 'UPDATE_AVAILABLE' || check.state === 'PERMISSION_RECONFIRM_REQUIRED'
  if (!available) return <p data-testid="app-service-upgrade-state" data-state={check.state}>{t(`appServiceManage.upgrade.state.${check.state}`)}</p>
  return (
    <div className="space-y-1.5" data-testid="app-service-upgrade-state" data-state={check.state}>
      <p style={{ color: 'var(--cp-text)' }}>{t('appServiceManage.upgrade.available', undefined, { version: check.availableVersion ?? '' })}</p>
      {check.permissionsAdded.length > 0 && (
        <div>
          <p>{t('appServiceManage.upgrade.permissions')}</p>
          <ul className="mt-1 space-y-0.5" data-testid="app-service-upgrade-permissions">
            {check.permissionsAdded.map((permission) => (
              <li key={permission.scopePath} className="break-all font-mono text-[11px]" style={{ color: 'var(--cp-text)' }}>
                {permission.scopePath}{permission.actions.length ? ` (${permission.actions.join(', ')})` : ''}
              </li>
            ))}
          </ul>
          <p className="mt-1">{t('appServiceManage.upgrade.permissionsConfirm')}</p>
        </div>
      )}
      {interrupts && <p data-testid="app-service-upgrade-interrupted">{t('appServiceManage.upgrade.interrupted')}</p>}
    </div>
  )
}

/** A secret garden being uninstalled (M7): what it may read now, and taking that back once it is gone. */
interface Gardens {
  grant: () => Promise<{ sources: string[] } | null>
  revoke: () => Promise<boolean>
}

/** The garden helpers of Agent Browser (H), loaded only when an App is uninstalled; null when it is not a garden. */
async function gardenOf(appInstanceId: string, categories: string[]): Promise<Gardens | null> {
  const gardens = await import('../../agent-browser/site/gardens')
  if (!gardens.isGardenApp({ categories })) return null
  return { grant: () => gardens.gardenGrant(appInstanceId), revoke: () => gardens.revokeGardenGrants(appInstanceId) }
}

/** Which data choice an uninstall makes; the garden warning when the App is one (M7). */
function UninstallBody({ name, garden, onDone }: { name: string; garden: Gardens | null; onDone: (choice?: DataDisposition) => void }) {
  const { t } = useI18n()
  const [choice, setChoice] = useState<DataDisposition>('retain')
  const [sources, setSources] = useState<number | null>(null)
  useEffect(() => {
    if (!garden) return
    let active = true
    garden.grant().then((grant) => { if (active && grant) setSources(grant.sources.length) }, () => undefined)
    return () => { active = false }
  }, [garden])
  return (
    <div className="space-y-4" data-testid="app-service-uninstall-dialog">
      <div role="radiogroup" aria-label={t('appServiceManage.uninstall.confirmTitle', undefined, { name })} className="flex flex-col gap-1">
        {(['retain', 'delete'] as const).map((item) => (
          <button
            key={item}
            type="button"
            role="radio"
            aria-checked={choice === item}
            onClick={() => setChoice(item)}
            data-testid={`app-service-uninstall-${item}`}
            className="flex min-h-14 w-full items-start gap-3 rounded-xl px-3 py-2.5 text-left"
            style={{ background: choice === item ? 'color-mix(in srgb, var(--cp-accent) 10%, transparent)' : 'transparent' }}
          >
            <span aria-hidden="true" className="mt-0.5 flex size-5 shrink-0 items-center justify-center rounded-full" style={{ border: `2px solid ${choice === item ? 'var(--cp-accent)' : 'var(--cp-border)'}` }}>
              {choice === item ? <span className="size-2.5 rounded-full" style={{ background: 'var(--cp-accent)' }} /> : null}
            </span>
            <span className="min-w-0">
              <span className="block text-sm font-medium" style={{ color: item === 'delete' ? 'var(--cp-danger)' : 'var(--cp-text)' }}>{t(`appServiceManage.uninstall.${item}`)}</span>
              <span className="block text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>{t(`appServiceManage.uninstall.${item}Hint`)}</span>
            </span>
          </button>
        ))}
      </div>
      {garden && (
        <p className="rounded-xl border px-3 py-2.5 text-xs leading-5" style={{ borderColor: 'var(--cp-border)', color: 'var(--cp-text)' }} data-testid="app-service-uninstall-garden">
          {t('appServiceManage.uninstall.garden')}
          {sources !== null ? ` ${t('appServiceManage.uninstall.gardenSources', undefined, { count: sources })}` : ''}
        </p>
      )}
      <div className="flex flex-wrap justify-end gap-2">
        <button type="button" onClick={() => onDone()} className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ color: 'var(--cp-text)', border: '1px solid var(--cp-border)' }}>
          {t('common.cancel')}
        </button>
        <button type="button" onClick={() => onDone(choice)} data-testid="app-service-uninstall-confirm" className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ background: 'var(--cp-danger)', color: 'var(--cp-surface)' }}>
          {t('appServiceManage.uninstall.confirm')}
        </button>
      </div>
    </div>
  )
}

/**
 * Upgrade, reconfigure, back to the previous version and uninstall (U5, M3, I9, I11, M7). For administrators only
 * (§3.7): anyone else sees the actions disabled, with the reason.
 */
function ManageSection({
  service,
  name,
  state,
  isAdmin,
  accessKnown,
  busy,
  onChanged,
}: {
  service: AppServiceItem
  name: string
  state: AppManagementState | null
  isAdmin: boolean
  /** Whether the account type is read yet: until then nothing is offered and no reason is given. */
  accessKnown: boolean
  busy: boolean
  onChanged: () => void
}) {
  const { t } = useI18n()
  const appInstanceId = service.app_instance_id!
  const windowDialog = useWindowDialog()
  const launcher = useAppInstallerLauncher()
  const sudo = useManagementSudo()
  const [check, setCheck] = useState<UpgradeCheck | 'checking' | null>(null)
  const [upgradeError, setUpgradeError] = useState<string | null>(null)
  // One key per offered upgrade: pressing Upgrade again after a failure replays the same task.
  const [upgradeKey, setUpgradeKey] = useState<string | null>(null)
  const offered = (action: ManagementAction) => isAdmin && !busy && !!state?.actions.includes(action)
  const sheet = windowDialog.surface === 'mobile' ? 'sheet' : 'modal'
  const adminReason = accessKnown && !isAdmin ? t('appServiceManage.adminOnly') : null

  // The dialog itself opens the App on "view app"; this page only reads its state again.
  const afterInstaller = () => onChanged()

  const runCheck = async () => {
    setCheck('checking')
    setUpgradeError(null)
    setUpgradeKey(`app-service:${crypto.randomUUID()}`)
    try {
      setCheck(await getAppManagement().checkUpgrade(appInstanceId))
    } catch {
      setCheck({ state: 'UNKNOWN', installedVersion: service.version, availableVersion: null, permissionsAdded: [], checkedAt: Date.now() })
    }
  }
  // No password here: the dialog asks for it when the user confirms the upgrade (M2: new permissions included).
  const upgrade = async () => {
    setUpgradeError(null)
    try {
      const started = await getAppManagement().upgrade(appInstanceId, upgradeKey ?? `app-service:${crypto.randomUUID()}`)
      if ('check' in started) {
        setCheck(started.check)
        return
      }
      await launcher.openUpgrade(started.launch)
      afterInstaller()
      setCheck(null)
    } catch (error) {
      setUpgradeError(t('appServiceManage.upgrade.failed', undefined, { detail: errorText(error) }))
    }
  }
  const reconfigure = async () => {
    await launcher.openReconfigure(appInstanceId)
    afterInstaller()
  }
  const rollback = async () => {
    const version = state?.rollbackVersion
    if (!version) return
    if (launcher.handlesRollback) {
      await launcher.openRollback(appInstanceId)
      afterInstaller()
      return
    }
    const confirmed = await windowDialog.open<boolean>({
      title: t('appServiceManage.rollback.confirmTitle', undefined, { version }),
      description: t('appServiceManage.rollback.confirmBody', undefined, { name, version }),
      size: 'sm',
      presentation: sheet,
      dismissible: true,
      renderBody: () => null,
      renderActions: ({ close, dismiss }) => (
        <>
          <button type="button" onClick={() => dismiss()} className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('common.cancel')}</button>
          <button type="button" onClick={() => close(true)} data-testid="app-service-rollback-confirm" className="min-h-11 rounded-xl px-4 text-sm font-semibold" style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}>{t('appServiceManage.rollback.confirm')}</button>
        </>
      ),
    })
    if (!confirmed) return
    const auth = await sudo(t('appServiceManage.rollback.sudoReason', undefined, { name, version }), t('appServiceManage.rollback.confirm'))
    if (!auth) return
    try {
      const { taskId } = await getAppManagement().rollback(appInstanceId, auth)
      followTask(appInstanceId, 'rollback', taskId, onChanged)
    } catch (error) {
      failOperation(appInstanceId, 'rollback', error)
    }
  }
  const uninstall = async () => {
    const garden = await gardenOf(appInstanceId, state?.categories ?? []).catch(() => null)
    const choice = await windowDialog.open<DataDisposition>({
      title: t('appServiceManage.uninstall.confirmTitle', undefined, { name }),
      size: 'sm',
      presentation: sheet,
      dismissible: true,
      renderBody: ({ close }) => <UninstallBody name={name} garden={garden} onDone={close} />,
    })
    if (!choice) return
    const auth = await sudo(t('appServiceManage.uninstall.sudoReason', undefined, { name }), t('appServiceManage.uninstall.confirm'))
    if (!auth) return
    try {
      const { taskId } = await getAppManagement().uninstall(appInstanceId, choice, auth)
      followTask(appInstanceId, 'uninstall', taskId, async (ended) => {
        if (ended === 'succeeded' && garden) await garden.revoke()
      })
    } catch (error) {
      failOperation(appInstanceId, 'uninstall', error)
    }
  }

  const checking = check === 'checking'
  const result = check && check !== 'checking' ? check : null
  const upgradable = result?.state === 'UPDATE_AVAILABLE' || result?.state === 'PERMISSION_RECONFIRM_REQUIRED'
  return (
    <section data-testid="app-service-manage">
      <SectionTitle icon={Wrench}>{t('appServiceManage.manage.title')}</SectionTitle>
      <div className="rounded-[18px] border border-[var(--cp-border)] bg-[var(--cp-surface)] p-4">
        {adminReason && <p className="mb-3 text-xs leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="app-service-manage-admin-only">{adminReason}</p>}
        <div className="divide-y" style={{ borderColor: 'var(--cp-border)' }}>
          <ManageRow
            testId="app-service-manage-upgrade"
            title={t('appServiceManage.upgrade.title')}
            hint={
              <>
                <p>{t('appServiceManage.upgrade.hint', undefined, { version: service.version })}</p>
                {result && <div className="mt-1.5"><UpgradeResult check={result} interrupts={!!state?.upgradeInterruptsService} t={t} /></div>}
                {upgradeError && <p className="mt-1.5" style={{ color: 'var(--cp-danger)' }}>{upgradeError}</p>}
              </>
            }
          >
            {upgradable ? (
              <button type="button" disabled={!offered('upgrade')} onClick={() => void upgrade()} className={buttonBase} style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }} data-testid="app-service-upgrade-start">
                {t('appServiceManage.upgrade.start')}
              </button>
            ) : (
              <button type="button" disabled={!offered('upgrade') || checking} onClick={() => void runCheck()} className={buttonBase} style={quietButton} data-testid="app-service-upgrade-check">
                {checking && <LoadingOrb size={14} decorative />}
                {t(checking ? 'appServiceManage.upgrade.checking' : 'appServiceManage.upgrade.check')}
              </button>
            )}
          </ManageRow>
          {service.runtime.type !== 'model' && <ManageRow
            testId="app-service-manage-reconfigure"
            title={t('appServiceManage.reconfigure.title')}
            hint={launcher.canReconfigure ? t('appServiceManage.reconfigure.hint') : t('appServiceManage.reconfigure.unavailable')}
          >
            <button type="button" disabled={!offered('reconfigure') || !launcher.canReconfigure} onClick={() => void reconfigure()} className={buttonBase} style={quietButton} data-testid="app-service-reconfigure">
              {t('appServiceManage.reconfigure.start')}
            </button>
          </ManageRow>}
          {state?.rollbackVersion && service.runtime.type !== 'model' && (
            <ManageRow testId="app-service-manage-rollback" title={t('appServiceManage.rollback.title', undefined, { version: state.rollbackVersion })} hint={t('appServiceManage.rollback.hint')}>
              <button type="button" disabled={!offered('rollback')} onClick={() => void rollback()} className={buttonBase} style={quietButton} data-testid="app-service-rollback">
                {t('appServiceManage.rollback.start')}
              </button>
            </ManageRow>
          )}
          <ManageRow testId="app-service-manage-uninstall" title={t('appServiceManage.uninstall.title')} hint={t('appServiceManage.uninstall.hint')}>
            <button type="button" disabled={!offered('uninstall')} onClick={() => void uninstall()} className={buttonBase} style={{ ...quietButton, color: 'var(--cp-danger)' }} data-testid="app-service-uninstall">
              {t('appServiceManage.uninstall.start')}
            </button>
          </ManageRow>
        </div>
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
  const access = useManagementAccess()
  const appInstanceId = service?.layer === 'app' ? service.app_instance_id : null
  const manage = useAppManagementState(
    appInstanceId,
    isMockRuntime() ? store.getRevision() : `${service?.version}:${service?.status}:${service?.spec.enable}`,
  )
  const operation = useFollowedOperation(appInstanceId ?? serviceId)
  const operationRunning = operation?.state === 'running' || operation?.state === 'waiting'
  const refresh = () => {
    manage.reload()
    if (!isMockRuntime()) void getSharedAppServiceStore().refreshRealApps()
  }

  if (!service) {
    const uninstalled = operation?.kind === 'uninstall' && operation.state === 'succeeded'
    return (
      <div className="mx-auto max-w-lg py-16" data-testid={uninstalled ? 'app-service-uninstalled' : undefined}>
        {uninstalled
          ? <CheckCircle2 size={24} style={{ color: 'var(--cp-success)' }} />
          : <AlertTriangle size={24} style={{ color: 'var(--cp-danger)' }} />}
        <h1
          className="mt-4 font-display text-lg font-semibold"
          style={{ color: 'var(--cp-text)' }}
        >
          {uninstalled
            ? t('appServiceManage.uninstalled.title')
            : t('appService.detail.notFound', 'Application not found')}
        </h1>
        {uninstalled && <p className="mt-2 text-sm" style={{ color: 'var(--cp-muted)' }}>{t('appServiceManage.uninstalled.body')}</p>}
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

  // The prototype keeps its store's rules: an administrator, fresh evidence, no operation under way. On a Zone,
  // `apps.status` says which actions the caller has (owner or administrator).
  const canRun = (verb: LifecycleVerb) => isMockRuntime()
    ? store.scope.role === 'admin' &&
      runtimeEvidenceValid(service.runtime) &&
      !service.operation &&
      service.available_actions.includes(verb === 'restart' ? 'stop' : verb)
    : !operationRunning && !!manage.state?.actions.includes(verb)
  const canStart = canRun('start')
  const canStop = canRun('stop')
  const canRestart = canRun('restart')
  const isModel = service.runtime.type === 'model'
  const runLifecycle = async (verb: LifecycleVerb) => {
    if (!service.app_instance_id) return
    const id = service.app_instance_id
    clearOperation(id)
    try {
      const started = await getAppManagement().lifecycle(id, verb, { sessionToken: null })
      if (started) followTask(id, verb, started.taskId, () => manage.reload())
    } catch (error) {
      failOperation(id, verb, error)
    }
  }
  const revoked = manage.state?.docState === 'revoked' || service.diagnostics.includes(REVOKED_DIAGNOSTIC)
  const diagnostics = service.diagnostics.filter((message) => message !== REVOKED_DIAGNOSTIC)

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
              {!isModel && <StateValue state={runtimeStatus(service.runtime)} />}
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
          {isModel ? (
            <button
              type="button"
              onClick={() => desktopUIStore.openAppWindow('ai-center', { launch: { requestId: crypto.randomUUID(), payload: { page: 'models' } } })}
              className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold"
              style={{ background: 'var(--cp-accent)', color: 'var(--cp-surface)' }}
              data-testid="app-service-open-models"
            >
              {t('appInstaller.model.openModels')}
            </button>
          ) : <>
          <button
            type="button"
            disabled={!canStart}
            onClick={() => void runLifecycle('start')}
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
            onClick={() => void runLifecycle('stop')}
            className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40"
            style={{
              background: canStop ? 'var(--cp-danger)' : 'var(--cp-surface-2)',
              color: canStop ? 'var(--cp-surface)' : 'var(--cp-muted)',
            }}
          >
            <Square size={13} aria-hidden="true" />
            {t('appService.action.stop', 'Stop')}
          </button>
          {service.layer === 'app' && (
            <button
              type="button"
              disabled={!canRestart}
              onClick={() => void runLifecycle('restart')}
              className="inline-flex min-h-11 items-center gap-2 rounded-xl px-3.5 text-xs font-semibold disabled:opacity-40"
              style={{
                background: 'var(--cp-surface-2)',
                color: canRestart ? 'var(--cp-text)' : 'var(--cp-muted)',
                border: '1px solid var(--cp-border)',
              }}
            >
              <RotateCw size={13} aria-hidden="true" />
              {t('appServiceManage.action.restart')}
            </button>
          )}
          </>}
        </div>
      </header>

      {operation && (
        <OperationNotice operation={operation} onDismiss={() => clearOperation(operation.appInstanceId)} />
      )}
      {revoked && <RevokedNotice />}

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

      {!isModel && (ownsInstance || currentUser?.userType === 'admin') && service.app_instance_id && <SharePolicySetting appInstanceId={service.app_instance_id} />}
      {!isModel && ownsInstance && service.app_instance_id && <AvailabilitySetting appInstanceId={service.app_instance_id} />}
      {!isModel && ownsInstance && service.app_instance_id && <AppLoginSwitch appInstanceId={service.app_instance_id} />}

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
              {service.runtime.type !== 'model' && <StateValue state={runtimeStatus(service.runtime)} />}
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

      {appInstanceId && (
        <DeploymentSection deployment={manage.state?.deployment ?? null} failed={!!manage.error && !manage.state} />
      )}
      {appInstanceId && (
        <ManageSection
          service={service}
          name={serviceText(service).title}
          state={manage.state}
          isAdmin={access.isAdmin}
          accessKnown={access.known}
          busy={operationRunning}
          onChanged={refresh}
        />
      )}

      <section>
        <SectionTitle icon={AlertTriangle}>
          {t('appService.detail.diagnostics', 'Diagnostics')}
        </SectionTitle>
        <div
          className="rounded-[18px] p-4"
          style={{
            background:
              diagnostics.length > 0
                ? 'color-mix(in srgb, var(--cp-danger) 6%, var(--cp-surface))'
                : 'var(--cp-surface)',
            border: `1px solid ${diagnostics.length > 0 ? 'color-mix(in srgb, var(--cp-danger) 24%, var(--cp-border))' : 'var(--cp-border)'}`,
          }}
        >
          {diagnostics.length > 0 ? (
            <div className="space-y-3">
              {diagnostics.map((message) => (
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
