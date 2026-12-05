import { Button, Dialog, DialogActions, DialogContent, DialogTitle, IconButton, Menu, MenuItem, Tooltip } from '@mui/material'
import { RefreshCw } from 'lucide-react'
import { useCallback, useEffect, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import {
  checkExtToolsFeed,
  downloadExtToolsOnline,
  fetchExtToolsPlan,
  fetchExtToolsSkills,
  fetchExtToolsStatus,
  setExtToolsDesired,
  type ExtToolsDesiredRequest,
  type ExtToolsNodeStatus,
  type ExtToolsOnlineStatus,
  type ExtToolsPackage,
  type ExtToolsPlan,
  type ExtToolsSkillsResponse,
  type ExtToolsStage,
  type ExtToolsStatusResponse,
  type ExtToolsSubscription,
} from '../../../api/settings'
import { useOpenPikgInstaller } from '../../../sysdlg/app_installer/open'
import { useViewerIsAdmin } from '../hooks/use-viewer-is-admin'
import { ListCard, Section, SectionNote, StatusBadge } from '../components/shared/Section'
import { formatBytes } from '../components/shared/format'
import {
  ONLINE_POLL_MS,
  onlineBadge,
  onlineBusy,
  onlineErrorText,
  onlineItemName,
  onlineItemsOf,
  onlineRequest,
  onlineStateLabel,
  requestPending,
  waitingOf,
  type OnlineRequest,
} from './extToolsOnline'
import { OnlineProgress } from './OnlineProgress'

type Translate = ReturnType<typeof useI18n>['t']

const POLL_MS = 5000

/** One online item of one package on one node. */
interface OnlineTarget {
  pkg: string
  item: string
  node: string
}

const requestKey = ({ pkg, item, node }: OnlineTarget) => `${pkg}/${item}/${node}`

interface OnlineActions {
  requests: Record<string, OnlineRequest>
  busy: boolean
  /** `again`: the item is ready there and is downloaded anew, which asks first. */
  onDownload: (target: OnlineTarget, before: ExtToolsOnlineStatus, again: boolean) => void
}

function stageBadge(stage: ExtToolsStage): 'pass' | 'warn' | 'fail' | 'neutral' {
  if (stage === 'active') return 'pass'
  if (stage === 'failed') return 'fail'
  if (stage === 'unsupported' || stage === 'removed') return 'neutral'
  return 'warn'
}

function stageLabel(stage: ExtToolsStage, t: Translate): string {
  const labels: Record<ExtToolsStage, string> = {
    queued: t('settings.extTools.stage.queued', 'Queued'),
    downloading: t('settings.extTools.stage.downloading', 'Downloading'),
    verifying: t('settings.extTools.stage.verifying', 'Verifying'),
    staging: t('settings.extTools.stage.staging', 'Unpacking'),
    checking: t('settings.extTools.stage.checking', 'Checking'),
    active: t('settings.extTools.stage.active', 'Active'),
    removing: t('settings.extTools.stage.removing', 'Removing'),
    removed: t('settings.extTools.stage.removed', 'Removed'),
    failed: t('settings.extTools.stage.failed', 'Failed'),
    unsupported: t('settings.extTools.stage.unsupported', 'No payload for this platform'),
  }
  return labels[stage] ?? stage
}

interface PendingChange {
  request: ExtToolsDesiredRequest
  plan: ExtToolsPlan
  /** By id, the version enabled now: what an upgrade or a way back starts from. */
  current: Record<string, string>
}

function isEnabled(pkg: ExtToolsPackage): boolean {
  if (pkg.desired) return pkg.desired.enabled
  return Object.keys(pkg.nodes ?? {}).length > 0
}

function NodeRow({ node, status, t }: { node: string; status: ExtToolsNodeStatus; t: Translate }) {
  return (
    <div className="flex flex-wrap items-center gap-2 text-sm" data-testid={`ext-tools-node-${node}`}>
      <span className="text-[color:var(--cp-muted)]">{node}</span>
      <StatusBadge status={stageBadge(status.stage)} label={stageLabel(status.stage, t)} />
      {status.version ? <span>{status.version}</span> : null}
      {status.error ? <span className="break-all text-[color:var(--cp-danger)]">{status.error}</span> : null}
    </div>
  )
}

function OnlineNodeRow({ target, status, actions, t }: { target: OnlineTarget; status: ExtToolsOnlineStatus; actions: OnlineActions; t: Translate }) {
  const pending = requestPending(actions.requests[requestKey(target)], status)
  const action = pending || status.state === 'downloading' ? null : status.state === 'ready' ? 'again' : status.state === 'failed' ? 'retry' : 'download'
  const problem = onlineErrorText(status, t)
  const labels = {
    download: t('settings.extTools.online.download', 'Download'),
    retry: t('settings.extTools.online.retry', 'Retry'),
    again: t('settings.extTools.online.again', 'Download again'),
  }
  return (
    <div className="flex flex-col gap-1.5 text-sm" data-testid={`ext-tools-online-${target.item}-${target.node}`} data-state={pending ? 'requested' : status.state}>
      <div className="flex flex-wrap items-center gap-2">
        <span className="text-[color:var(--cp-muted)]">{target.node}</span>
        <StatusBadge status={onlineBadge(status, pending)} label={onlineStateLabel(status, pending, t)} />
        {action ? (
          <Button size="small" variant={action === 'again' ? 'text' : 'outlined'} disabled={actions.busy} onClick={() => actions.onDownload(target, status, action === 'again')} data-testid="ext-tools-online-download">
            {labels[action]}
          </Button>
        ) : null}
      </div>
      {status.state === 'downloading' ? <OnlineProgress status={status} /> : null}
      {problem ? <span className="break-words text-[color:var(--cp-danger)]" data-testid="ext-tools-online-error">{problem}</span> : null}
      {action === 'again' ? <span className="text-xs text-[color:var(--cp-muted)]">{t('settings.extTools.online.againHint', 'Downloading again fetches it anew and replaces the copy as a whole.')}</span> : null}
    </div>
  )
}

/** What the package only declares and each node downloads: where every node got to, and a download for the administrator. */
function OnlineItems({ pkg, actions, t }: { pkg: ExtToolsPackage; actions: OnlineActions; t: Translate }) {
  const items = onlineItemsOf(pkg)
  if (items.length === 0) return null
  const declared = new Map((pkg.latest?.manifest.online ?? []).map((item) => [item.id, item]))
  return (
    <div className="mt-1 flex flex-col gap-3 border-t border-[color:var(--cp-border)] pt-3" data-testid={`ext-tools-online-${pkg.id}`}>
      <div>
        <p className="text-sm font-medium">{t('settings.extTools.online.title', 'Online items')}</p>
        <p className="text-xs text-[color:var(--cp-muted)]">{t('settings.extTools.online.hint', 'Not in the package: once it is installed, each node downloads these from their official source.')}</p>
      </div>
      {items.map((item) => {
        const manifest = declared.get(item)
        const nodes = Object.entries(pkg.nodes ?? {}).flatMap(([node, status]) => (status.online?.[item] ? [{ node, status: status.online[item] }] : []))
        const version = manifest?.version ?? nodes[0]?.status.version
        const size = nodes.find((entry) => entry.status.size_bytes > 0)?.status.size_bytes ?? Math.max(0, ...Object.values(manifest?.platforms ?? {}).map((platform) => platform.size_bytes))
        return (
          <div key={item} className="flex flex-col gap-2" data-testid={`ext-tools-online-item-${item}`}>
            <div className="flex flex-wrap items-baseline gap-x-2 text-sm">
              <span className="font-medium">{item}</span>
              {version ? <span className="text-[color:var(--cp-muted)]">{version}</span> : null}
              {size ? <span className="text-[color:var(--cp-muted)]">{formatBytes(size)}</span> : null}
            </div>
            {manifest?.desc ? <p className="text-xs text-[color:var(--cp-muted)]">{manifest.desc}</p> : null}
            {manifest?.license ? (
              <details className="text-xs" data-testid="ext-tools-online-license">
                <summary className="cursor-pointer text-[color:var(--cp-muted)]">{t('settings.extTools.online.license', 'Source and terms')}</summary>
                <p className="mt-1 break-words">{manifest.license}</p>
              </details>
            ) : null}
            {nodes.map(({ node, status }) => <OnlineNodeRow key={node} target={{ pkg: pkg.id, item, node }} status={status} actions={actions} t={t} />)}
          </div>
        )
      })}
    </div>
  )
}

/** The subscription that brings the package: what it offers now, why its last version did not go in, and Check now. */
function SubscriptionInfo({ subscription, checking, onCheck, t }: { subscription: ExtToolsSubscription; checking: boolean; onCheck: () => void; t: Translate }) {
  const latest = subscription.latest
  return (
    <div className="flex flex-col gap-1 text-sm" data-testid="ext-tools-subscription">
      <div className="flex flex-wrap items-center gap-x-3 gap-y-1">
        <span className="text-[color:var(--cp-muted)]" data-testid="ext-tools-subscription-latest">
          {!latest
            ? t('settings.extTools.subscription.none', 'The subscription ({{namespace}}) has no version of it yet', { namespace: subscription.namespace })
            : latest.publisher
              ? t('settings.extTools.subscription.latest', 'Latest in the subscription: {{version}}, published by {{publisher}}', { version: latest.version, publisher: latest.publisher })
              : t('settings.extTools.subscription.latestBuiltIn', 'Latest in the subscription: {{version}}, built into this BuckyOS', { version: latest.version })}
        </span>
        <Button size="small" variant="text" disabled={checking || subscription.running} onClick={onCheck} data-testid="ext-tools-subscription-check">
          {checking || subscription.running ? t('settings.extTools.subscription.checking', 'Checking…') : t('settings.extTools.subscription.check', 'Check now')}
        </Button>
      </div>
      {subscription.failure ? (
        <span className="break-words text-[color:var(--cp-danger)]" data-testid="ext-tools-subscription-failure">
          {t('settings.extTools.subscription.failed', 'Installing {{version}} from the subscription failed: {{message}}', { version: subscription.failure.version, message: subscription.failure.message })}
        </span>
      ) : null}
    </div>
  )
}

/** The skills of the caller's Agents that rely on what `pkg` provides, as `skill (agent)`. */
function skillsOf(pkg: ExtToolsPackage, skills: ExtToolsSkillsResponse | null, t: Translate): string[] {
  const commands = (pkg.latest?.manifest.provides ?? []).map((p) => p.command)
  const found = commands.flatMap((command) => skills?.commands[command] ?? [])
  return [...new Set(found.map((used) => t('settings.extTools.skillOf', '{{skill}} ({{agent}})', { skill: used.skill, agent: used.agent_id })))].sort()
}

function PackageCard({ pkg, onChange, busy, online, skillsIndex, checking, onCheckFeed, t }: {
  pkg: ExtToolsPackage
  onChange: (request: ExtToolsDesiredRequest) => void
  busy: boolean
  online: OnlineActions
  skillsIndex: ExtToolsSkillsResponse | null
  checking: boolean
  onCheckFeed: () => void
  t: Translate
}) {
  const manifest = pkg.latest?.manifest
  const enabled = isEnabled(pkg)
  const current = pkg.desired?.enabled ? pkg.desired.version : Object.values(pkg.nodes ?? {})[0]?.version
  const appId = pkg.app_id || undefined
  const upgrade = pkg.upgrade ?? null
  const previous = pkg.desired?.enabled ? pkg.desired.previous ?? null : null
  const seeded = !pkg.desired && Object.keys(pkg.nodes ?? {}).length > 0
  const seedOnly = Boolean(pkg.latest?.seed) && !seeded
  const skills = skillsOf(pkg, skillsIndex, t)
  const record = pkg.desired?.enabled ? pkg.desired.record ?? null : null
  const otherVersions = (pkg.versions ?? []).filter((version) => version !== current)
  const [versionMenu, setVersionMenu] = useState<HTMLElement | null>(null)
  const sizes = Object.values(manifest?.size_bytes ?? {})
  const waiting = waitingOf(pkg)
  const waitingFor = (items: string[]) => t('settings.extTools.waiting', 'waiting for {{item}} to download', { item: items.map((item) => onlineItemName(item, t)).join(', ') })
  const waitingByItem = new Map<string, string[]>()
  for (const [command, items] of waiting) for (const item of items) waitingByItem.set(item, [...(waitingByItem.get(item) ?? []), command])
  return (
    <div className="flex flex-col gap-2 p-4" data-testid={`ext-tools-package-${pkg.id}`}>
      <div className="flex flex-wrap items-center justify-between gap-2">
        <div className="min-w-0">
          <span className="font-medium">{pkg.id}</span>
          {current ?? manifest?.version ? <span className="ml-2 text-sm text-[color:var(--cp-muted)]">{current ?? manifest?.version}</span> : null}
          {seeded ? <span className="ml-2 text-sm text-[color:var(--cp-muted)]">{t('settings.extTools.seeded', 'Came with BuckyOS')}</span> : null}
          {seedOnly ? <span className="ml-2 text-sm text-[color:var(--cp-muted)]" data-testid="ext-tools-seed-only">{t('settings.extTools.seedOnly', 'Came with BuckyOS, not in the Repo')}</span> : null}
        </div>
        <div className="flex flex-wrap gap-2">
          {upgrade && enabled ? (
            <Button size="small" variant="outlined" disabled={busy} onClick={() => onChange({ id: pkg.id, enabled: true, version: upgrade.version, app_id: appId })} data-testid="ext-tools-upgrade">
              {upgrade.seed ? t('settings.extTools.upgradeSeed', 'Upgrade to {{version}} (came with this BuckyOS)', { version: upgrade.version }) : t('settings.extTools.upgrade', 'Upgrade to {{version}}', { version: upgrade.version })}
            </Button>
          ) : null}
          {previous ? (
            <Button size="small" variant="text" disabled={busy} onClick={() => onChange({ id: pkg.id, enabled: true, rollback: true, app_id: appId })} data-testid="ext-tools-rollback">
              {t('settings.extTools.rollback', 'Back to {{version}}', { version: previous.version })}
            </Button>
          ) : null}
          {enabled && otherVersions.length > 0 ? (
            <>
              <Button size="small" variant="text" disabled={busy} onClick={(event) => setVersionMenu(event.currentTarget)} aria-label={t('settings.extTools.otherVersionLabel', 'Version of {{id}}', { id: pkg.id })}>
                {t('settings.extTools.otherVersion', 'Other version')}
              </Button>
              <Menu anchorEl={versionMenu} open={versionMenu != null} onClose={() => setVersionMenu(null)}>
                {otherVersions.map((version) => (
                  <MenuItem
                    key={version}
                    onClick={() => {
                      setVersionMenu(null)
                      onChange({ id: pkg.id, enabled: true, version, app_id: appId })
                    }}
                  >
                    {version}
                  </MenuItem>
                ))}
              </Menu>
            </>
          ) : null}
          <Button size="small" variant={enabled ? 'text' : 'contained'} disabled={busy} onClick={() => onChange({ id: pkg.id, enabled: !enabled, app_id: enabled ? undefined : appId })}>
            {enabled ? t('settings.extTools.disable', 'Disable') : t('settings.extTools.enable', 'Enable')}
          </Button>
        </div>
      </div>
      {appId ? (
        <p className="break-all text-xs text-[color:var(--cp-muted)]">
          {t('settings.extTools.publisher', 'Publisher')}: {appId}
        </p>
      ) : null}
      {pkg.desired_error ? (
        <p className="break-words text-sm text-[color:var(--cp-danger)]" data-testid="ext-tools-desired-error">
          {t('settings.extTools.desiredError', 'The Zone’s record for this package cannot be read ({{error}}). Nodes keep what they have; enabling or disabling it again replaces the record.', { error: pkg.desired_error })}
        </p>
      ) : null}
      {record ? (
        <p className="text-xs text-[color:var(--cp-muted)]" data-testid="ext-tools-record">
          {t('settings.extTools.approved', 'Enabled by {{by}} · security: {{security}} · risk: {{risk}}', {
            by: pkg.subscription?.applied ? t('settings.extTools.subscription.by', 'the subscription ({{namespace}})', { namespace: pkg.subscription.namespace }) : record.approved_by,
            security: t(`settings.extTools.security.${record.security_level}`, record.security_level),
            risk: t(`settings.extTools.risk.${record.risk_level}`, record.risk_level),
          })}
        </p>
      ) : null}
      {pkg.subscription ? <SubscriptionInfo subscription={pkg.subscription} checking={checking} onCheck={onCheckFeed} t={t} /> : null}
      {manifest?.desc ? <p className="text-sm text-[color:var(--cp-muted)]">{manifest.desc}</p> : null}
      {manifest ? (
        manifest.provides.length === 0 ? null : <p className="break-words text-sm">
          <span className="text-[color:var(--cp-muted)]">{t('settings.extTools.provides', 'Commands')}: </span>
          {manifest.provides.map((p, index) => (
            <span key={p.command}>
              {index ? ', ' : ''}
              {p.command}
              {waiting.has(p.command) ? <span className="text-[color:var(--cp-warning)]" data-testid={`ext-tools-waiting-${p.command}`}> ({waitingFor(waiting.get(p.command) ?? [])})</span> : null}
            </span>
          ))}
        </p>
      ) : (
        [...waitingByItem].map(([item, commands]) => (
          <p key={item} className="break-words text-sm text-[color:var(--cp-warning)]" data-testid={`ext-tools-waiting-for-${item}`}>
            {commands.join(', ')} ({waitingFor([item])})
          </p>
        ))
      )}
      {manifest?.requires?.length ? (
        <p className="text-sm">
          <span className="text-[color:var(--cp-muted)]">{t('settings.extTools.requires', 'Requires')}: </span>
          {manifest.requires.map((r) => r.id).join(', ')}
        </p>
      ) : null}
      {sizes.length ? (
        <p className="text-sm">
          <span className="text-[color:var(--cp-muted)]">{t('settings.extTools.size', 'Size')}: </span>
          {formatBytes(Math.max(...sizes))}
        </p>
      ) : null}
      {skills.length ? (
        <p className="break-words text-sm">
          <span className="text-[color:var(--cp-muted)]">{t('settings.extTools.skills', 'Skills that use it')}: </span>
          {skills.join(', ')}
        </p>
      ) : null}
      {(pkg.others ?? []).map((other) => (
        <div key={other.app_id} className="flex flex-wrap items-center gap-2 text-sm" data-testid="ext-tools-other-publisher">
          <span className="break-all text-[color:var(--cp-muted)]">{t('settings.extTools.others', 'Also published by {{app_id}}: {{version}}', { app_id: other.app_id, version: other.latest.manifest.version })}</span>
          <Button size="small" variant="text" disabled={busy} onClick={() => onChange({ id: pkg.id, enabled: true, app_id: other.app_id, replace: true })}>
            {t('settings.extTools.useOther', 'Use this one instead')}
          </Button>
        </div>
      ))}
      {Object.entries(pkg.nodes ?? {}).map(([node, status]) => <NodeRow key={node} node={node} status={status} t={t} />)}
      <OnlineItems pkg={pkg} actions={online} t={t} />
    </div>
  )
}

/** One line of the confirmation: a package, its version, and what that is against what the Zone has. */
function PlanEntry({ entry, plan, current, t }: { entry: ExtToolsPlan['enable'][number]; plan: ExtToolsPlan; current: Record<string, string>; t: Translate }) {
  const id = entry.manifest.id
  const decision = plan.decisions?.[id]
  const from = current[id] ?? ''
  const labels: Record<string, string> = {
    install: t('settings.extTools.decision.install', 'new'),
    upgrade: t('settings.extTools.decision.upgrade', 'upgrade from {{from}}', { from }),
    satisfied: t('settings.extTools.decision.satisfied', 'already enabled'),
    rollback_to_previous: t('settings.extTools.decision.rollback_to_previous', 'back from {{from}}', { from }),
    dev_overwrite: t('settings.extTools.decision.dev_overwrite', 'same version, new content'),
  }
  const details = [decision ? labels[decision] : null, entry.seed ? t('settings.extTools.fromSeed', 'from this BuckyOS release') : null].filter(Boolean)
  return (
    <li>
      {id} {entry.manifest.version}
      {details.length ? <span className="text-[color:var(--cp-muted)]"> ({details.join(', ')})</span> : null}
    </li>
  )
}

/** The Zone's extension packages. What is ticked here is what every node installs for all its Agents, on its own time. */
export function ExtToolsPage() {
  const { t } = useI18n()
  const isAdmin = useViewerIsAdmin()
  const openInstaller = useOpenPikgInstaller()
  const [status, setStatus] = useState<ExtToolsStatusResponse | null>(null)
  const [skills, setSkills] = useState<ExtToolsSkillsResponse | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [pending, setPending] = useState<PendingChange | null>(null)
  const [busy, setBusy] = useState(false)
  const [requests, setRequests] = useState<Record<string, OnlineRequest>>({})
  const [again, setAgain] = useState<{ target: OnlineTarget; before: ExtToolsOnlineStatus } | null>(null)
  const [checking, setChecking] = useState(false)

  const load = useCallback(async () => {
    const { data, error: failed } = await fetchExtToolsStatus()
    if (data) setStatus(data)
    setError(failed ? String(failed) : null)
  }, [])

  const loadSkills = useCallback(async () => {
    const { data } = await fetchExtToolsSkills()
    if (data) setSkills(data)
  }, [])

  // A download under way, or asked for, is followed closely; the rest of the page at the usual pace.
  const following = (status?.packages ?? []).some((pkg) =>
    Object.entries(pkg.nodes ?? {}).some(([node, report]) =>
      Object.entries(report.online ?? {}).some(([item, online]) => onlineBusy(online, requests[requestKey({ pkg: pkg.id, item, node })])),
    ),
  )

  useEffect(() => {
    if (isAdmin !== true) return
    const first = window.setTimeout(() => {
      void load()
      void loadSkills()
    }, 0)
    return () => window.clearTimeout(first)
  }, [load, loadSkills, isAdmin])

  useEffect(() => {
    if (isAdmin !== true) return
    const timer = window.setInterval(() => void load(), following ? ONLINE_POLL_MS : POLL_MS)
    return () => window.clearInterval(timer)
  }, [load, following, isAdmin])

  const download = async (target: OnlineTarget, before: ExtToolsOnlineStatus) => {
    setBusy(true)
    const { error: failed } = await downloadExtToolsOnline(target.pkg, target.item, target.node)
    setBusy(false)
    if (failed) {
      setError(String(failed))
      return
    }
    setRequests((current) => ({ ...current, [requestKey(target)]: onlineRequest(before) }))
    void load()
  }

  const online: OnlineActions = {
    requests,
    busy,
    onDownload: (target, before, isAgain) => {
      if (isAgain) setAgain({ target, before })
      else void download(target, before)
    },
  }

  const ask = async (request: ExtToolsDesiredRequest) => {
    setBusy(true)
    const { data, error: failed } = await fetchExtToolsPlan(request)
    setBusy(false)
    const current = Object.fromEntries((status?.packages ?? []).flatMap((pkg) => (pkg.desired?.enabled ? [[pkg.id, pkg.desired.version]] : [])))
    if (data) setPending({ request, plan: data, current })
    else setError(String(failed))
  }

  const confirm = async () => {
    if (!pending) return
    setBusy(true)
    const { error: failed } = await setExtToolsDesired(pending.request)
    setBusy(false)
    setPending(null)
    if (failed) setError(String(failed))
    void load()
  }

  const checkFeed = async () => {
    setChecking(true)
    const { error: failed } = await checkExtToolsFeed()
    setChecking(false)
    if (failed) setError(String(failed))
    void load()
  }

  const importPackage = async () => {
    setNotice(null)
    try {
      const result = await openInstaller({ pick: true, expectKind: 'ext_tools' })
      if (result.action === 'installed' && result.kind === 'ext_tools') {
        setNotice(t('settings.extTools.importDone', '{{id}} {{version}} is in the Zone. Enable it below when you want the nodes to install it.', { id: result.detail ?? result.app_id, version: result.version }))
      }
    } catch (cause) {
      setError(cause instanceof Error ? cause.message : String(cause))
    }
    void load()
  }

  if (isAdmin === false) {
    return (
      <Section testId="ext-tools-page" title={t('settings.extTools.title', 'Extension tools')}>
        <SectionNote>{t('settings.extTools.adminOnly', 'Only an administrator of the Zone manages extension tools.')}</SectionNote>
      </Section>
    )
  }

  const packages = status?.packages ?? []
  const title = pending?.request.rollback
    ? t('settings.extTools.confirmRollback', 'Go back to {{version}} of {{id}}?', { id: pending.request.id, version: pending.plan.enable[0]?.manifest.version ?? '' })
    : pending?.request.enabled
      ? t('settings.extTools.confirmEnable', 'Enable {{id}}?', { id: pending.request.id })
      : t('settings.extTools.confirmDisable', 'Disable {{id}}?', { id: pending?.request.id ?? '' })
  return (
    <Section
      testId="ext-tools-page"
      title={t('settings.extTools.title', 'Extension tools')}
      description={t('settings.extTools.description', 'Packages of local tools every Agent in the Zone shares. Each node installs what is enabled here on its own and reports back below.')}
      actions={
        <>
          <Button size="small" variant="outlined" disabled={isAdmin !== true} onClick={() => void importPackage()} data-testid="ext-tools-import">
            {t('settings.extTools.import', 'Import package')}
          </Button>
          <Tooltip title={t('settings.common.refresh', 'Refresh')}>
            <IconButton
              size="small"
              onClick={() => {
                void load()
                void loadSkills()
              }}
            >
              <RefreshCw size={16} />
            </IconButton>
          </Tooltip>
        </>
      }
    >
      {error ? <SectionNote tone="danger">{error}</SectionNote> : null}
      {notice ? <SectionNote>{notice}</SectionNote> : null}
      {status && packages.length === 0 ? (
        <SectionNote>{t('settings.extTools.emptyImport', 'No extension package in this Zone yet. Import a .pikg to add one.')}</SectionNote>
      ) : null}
      {packages.map((pkg) => (
        <ListCard key={pkg.id}>
          <PackageCard pkg={pkg} onChange={(request) => void ask(request)} busy={busy} online={online} skillsIndex={skills}
            checking={checking} onCheckFeed={() => void checkFeed()} t={t} />
        </ListCard>
      ))}
      <Dialog open={pending != null} onClose={() => setPending(null)} data-testid="ext-tools-confirm">
        <DialogTitle>{title}</DialogTitle>
        <DialogContent>
          {pending?.plan.errors.length ? (
            <SectionNote tone="danger">{pending.plan.errors.join('; ')}</SectionNote>
          ) : pending?.request.enabled ? (
            <>
              {(pending.plan.replaces ?? []).map((replaced) => (
                <SectionNote key={replaced.id} tone="warning">
                  {t('settings.extTools.confirmReplace', '{{id}} of {{app_id}} is enabled now. It will be replaced by the one of {{by_app_id}}.', replaced)}
                </SectionNote>
              ))}
              <p className="mb-2 text-sm">{t('settings.extTools.confirmNodes', 'Every node of the Zone will install these for all its Agents:')}</p>
              <ul className="list-disc pl-5 text-sm">
                {pending.plan.enable.map((entry) => <PlanEntry key={entry.manifest.id} entry={entry} plan={pending.plan} current={pending.current} t={t} />)}
              </ul>
              {(pending.plan.notes ?? []).map((note) => (
                <p key={note} className="mt-2 text-xs text-[color:var(--cp-muted)]">{note}</p>
              ))}
            </>
          ) : (
            <p className="text-sm">{t('settings.extTools.confirmRemove', 'Every node will remove it. Skills that rely on its commands stay installed and report what is missing.')}</p>
          )}
        </DialogContent>
        <DialogActions>
          <Button onClick={() => setPending(null)}>{t('settings.common.cancel', 'Cancel')}</Button>
          <Button variant="contained" disabled={busy || Boolean(pending?.plan.errors.length)} onClick={() => void confirm()} data-testid="ext-tools-confirm-ok">
            {t('settings.common.confirm', 'Confirm')}
          </Button>
        </DialogActions>
      </Dialog>
      <Dialog open={again != null} onClose={() => setAgain(null)} data-testid="ext-tools-online-again">
        <DialogTitle>{t('settings.extTools.online.againTitle', 'Download {{item}} again on {{node}}?', { item: again?.target.item ?? '', node: again?.target.node ?? '' })}</DialogTitle>
        <DialogContent>
          <p className="text-sm">{t('settings.extTools.online.againBody', 'The node downloads it anew from its official source and then replaces the copy it has as a whole. The copy in use keeps working until then; if the download fails, it is kept.')}</p>
        </DialogContent>
        <DialogActions>
          <Button onClick={() => setAgain(null)}>{t('settings.common.cancel', 'Cancel')}</Button>
          <Button
            variant="contained"
            disabled={busy}
            onClick={() => {
              if (again) void download(again.target, again.before)
              setAgain(null)
            }}
            data-testid="ext-tools-online-again-ok"
          >
            {t('settings.extTools.online.again', 'Download again')}
          </Button>
        </DialogActions>
      </Dialog>
    </Section>
  )
}
