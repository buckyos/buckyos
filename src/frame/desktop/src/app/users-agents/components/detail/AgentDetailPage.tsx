/* ── Agent detail page ── */

import { useEffect, useState } from 'react'
import { useNavigate } from 'react-router-dom'
import { Alert, Button, Chip, Switch } from '@mui/material'
import { Bot, Home, Layers, MessageSquare, Radio, Settings2, Star, Trash2, UserRound, UserRoundPlus } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import { desktopUIStore } from '../../../../models/DesktopUIDataModel'
import { getMessageHubStore } from '../../../messagehub/store'
import { openAgentSetup } from '../../../agent-setup/launch'
import { classifyAgentError, errorMessage, statusTime } from '../../../agent-setup/model'
import { fetchAgentRuntimeDirectory, type AgentRuntimeOffer } from '../../../../api/user_mgr'
import { AGENT_RUNTIMES_SETTINGS_PAGE } from '../../../settings/components/layout/navigation'
import { openSettings } from '../../../settings/launch'
import { HeaderSection } from '../sections/HeaderSection'
import { AgentTemplateSettings } from './AgentTemplateSettings'
import { useUsersAgentsSnapshot, useUsersAgentsStore } from '../../hooks/use-users-agents-store'
import { agentStatusLabelKey, agentStatusTone } from '../shared/agentLabels'
import type { AgentEntity } from '../../datamodel/types'

const toneColor = {
  success: 'var(--cp-success)',
  warning: 'var(--cp-warning)',
  danger: 'var(--cp-danger)',
  muted: 'var(--cp-muted)',
}

function Card({ icon, title, children, testId }: { icon: React.ReactNode; title: string; children: React.ReactNode; testId?: string }) {
  return (
    <div
      className="rounded-[22px] px-5 py-4"
      data-testid={testId}
      style={{
        background: 'color-mix(in srgb, var(--cp-surface-2) 40%, var(--cp-surface))',
        border: '1px solid color-mix(in srgb, var(--cp-border) 50%, transparent)',
      }}
    >
      <div className="mb-3 flex items-center gap-2">
        <span style={{ color: 'var(--cp-accent)' }}>{icon}</span>
        <h3 className="font-display text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{title}</h3>
      </div>
      {children}
    </div>
  )
}

function Rows({ rows }: { rows: Array<[string, React.ReactNode]> }) {
  return (
    <div className="space-y-1.5">
      {rows.map(([label, value]) => (
        <div key={label} className="flex flex-col gap-0.5 sm:flex-row sm:items-baseline sm:gap-3">
          <span className="w-36 shrink-0 text-[12px] font-medium" style={{ color: 'var(--cp-muted)' }}>{label}</span>
          <span className="min-w-0 break-words text-sm" style={{ color: 'var(--cp-text)' }}>{value}</span>
        </div>
      ))}
    </div>
  )
}

export function AgentDetailPage({ agent, onRemoved }: { agent: AgentEntity; onRemoved?: () => void }) {
  const { t } = useI18n()
  const store = useUsersAgentsStore()
  const navigate = useNavigate()
  const [groupPending, setGroupPending] = useState(false)
  const [groupError, setGroupError] = useState<string | null>(null)
  const [socialPending, setSocialPending] = useState<'homestation' | 'autoShare' | null>(null)
  const [socialError, setSocialError] = useState<string | null>(null)
  const [confirmDelete, setConfirmDelete] = useState(false)
  const [deleting, setDeleting] = useState(false)
  const [deleteError, setDeleteError] = useState<string | null>(null)
  const [directory, setDirectory] = useState<{ agentId: string; runtimes: AgentRuntimeOffer[] } | null>(null)
  const { agents, mainAgents, self, canCreateAgents } = useUsersAgentsSnapshot()
  const [mainPending, setMainPending] = useState(false)
  const [mainError, setMainError] = useState<string | null>(null)
  const mainChoice = mainAgents[agent.ownerUserId]
  const isMain = mainChoice?.agentId === agent.id
  const mainName = agents.find((item) => item.id === mainChoice?.agentId)?.displayName ?? mainChoice?.agentId
  const readOnly = agent.permissionMode === 'read_only'
  const otherReadWrite = agents.some((item) =>
    item.id !== agent.id &&
    item.ownerUserId === agent.ownerUserId &&
    item.permissionMode === 'read_write' &&
    item.install?.state !== 'failed' &&
    item.install?.state !== 'removed')
  const canCreateReplacement = canCreateAgents && self.id === agent.ownerUserId
  const runtimes = Object.entries(agent.settings?.runtimes ?? {})
  const hasRuntimes = runtimes.length > 0
  useEffect(() => {
    if (!hasRuntimes) return
    let live = true
    void fetchAgentRuntimeDirectory(agent.id).then(({ data }) => { if (live && data) setDirectory({ agentId: agent.id, runtimes: data.runtimes }) })
    return () => { live = false }
  }, [agent.id, hasRuntimes])
  const offerOf = (id: string) => (directory?.agentId === agent.id ? directory.runtimes.find((offer) => offer.assigned && offer.runtime_id === id) : undefined)
  const runtimeName = (id: string) => {
    const offer = offerOf(id)
    return offer?.name || offer?.node_id || id
  }
  const defaultRuntime = agent.settings?.default_runtime_id
  const configuredDefault = agent.settings?.configured_default_runtime_id
  const ready = agent.install?.state === 'ready'
  const unfinished = !ready
  const tone = toneColor[agentStatusTone(agent.status)]

  const openMessages = async (observe: boolean) => {
    const hub = getMessageHubStore()
    // The viewer is always the logged-in user; the store resolves it once.
    try { await hub.initialize() } catch { /* the view reports load errors itself */ }
    const defaultContext = hub.defaultContext()
    const ownerDid = agent.did ?? agent.id
    const context = observe ? { ...defaultContext, ownerDid, mode: 'observe' as const } : defaultContext
    const entityId = observe ? (hub.isMock ? 'did:buckyos:person:alice' : null) : ownerDid
    const payload = { kind: 'messagehub', entityId, context }
    if (!desktopUIStore.openAppWindow('messagehub', { launch: { requestId: crypto.randomUUID(), payload } })) navigate(`/messagehub?${new URLSearchParams({ ...(entityId ? { entityId } : {}), ownerDid: context.ownerDid, mode: context.mode })}`)
  }

  const toggleGroup = async (allow: boolean) => {
    setGroupPending(true)
    setGroupError(null)
    const error = await store.setAgentAllowGroup(agent.id, allow)
    setGroupPending(false)
    if (error) setGroupError(t('usersAgents.agent.updateFailed', undefined, { detail: errorMessage(error) }))
  }

  const toggleSocial = async (field: 'homestation' | 'autoShare', on: boolean) => {
    setSocialPending(field)
    setSocialError(null)
    const error = await store.setAgentSocial(agent.id, field === 'homestation' ? { homestation: on } : { autoShareResults: on })
    setSocialPending(null)
    if (error) setSocialError(t('usersAgents.agent.updateFailed', undefined, { detail: errorMessage(error) }))
  }

  const makeMain = async () => {
    setMainPending(true)
    setMainError(null)
    const error = await store.setMainAgent(agent.ownerUserId, agent.id)
    setMainPending(false)
    if (error) {
      setMainError(classifyAgentError(error).kind === 'main_agent_read_only'
        ? t('usersAgents.agent.mainReadOnly')
        : t('usersAgents.agent.mainFailed', undefined, { detail: errorMessage(error) }))
    }
  }

  const remove = async () => {
    setDeleting(true)
    setDeleteError(null)
    const error = await store.deleteAgent(agent.id)
    setDeleting(false)
    if (error) {
      setConfirmDelete(false)
      setDeleteError(classifyAgentError(error).kind === 'main_agent_undeletable'
        ? t('agentSetup.submitError.main_agent_undeletable')
        : t('usersAgents.agent.deleteFailed', undefined, { detail: errorMessage(error) }))
      return
    }
    onRemoved?.()
  }

  const created = statusTime(agent.install?.created_at)
  const lastError = agent.install?.last_error
  const tunnelState = agent.install?.tunnel_state ?? 'none'
  const homestationOn = agent.settings?.homestation ?? true

  return (
    <div className="space-y-4" data-testid="agent-detail" data-agent-id={agent.id}>
      <HeaderSection
        name={agent.displayName}
        kind="agent"
        avatarUrl={agent.avatarUrl}
        did={agent.did}
        subtitle={`@${agent.name} · ${t('usersAgents.agent.ownerShort', undefined, { owner: agent.ownerUserId })}`}
        previewUrl={`/profile/${encodeURIComponent(agent.did ?? agent.id)}`}
        badges={
          <>
            <Chip
              label={t(agentStatusLabelKey(agent.status))}
              size="small"
              variant="outlined"
              sx={{ color: `color-mix(in srgb, ${tone} 75%, var(--cp-text))`, borderColor: `color-mix(in srgb, ${tone} 40%, var(--cp-border))` }}
            />
            {isMain ? <Chip label={t('usersAgents.agent.main')} size="small" color="primary" variant="outlined" data-testid="agent-main-badge" /> : null}
            {agent.createdFromGuide ? <Chip label={t('usersAgents.agent.desktopEntry')} size="small" variant="outlined" /> : null}
          </>
        }
      />

      {ready ? (
        <div className="flex flex-wrap gap-2">
          <button type="button" className="min-h-11 rounded-lg border border-[color:var(--cp-border)] px-4 text-sm" onClick={() => void openMessages(false)}>{t('messagehub.chatWithAgent')}</button>
          <button type="button" className="min-h-11 rounded-lg border border-[color:var(--cp-border)] px-4 text-sm" onClick={() => void openMessages(true)}>{t('messagehub.viewAgentSessions')}</button>
        </div>
      ) : null}

      <Card icon={<Bot size={16} />} title={t('usersAgents.agent.install')} testId="agent-install-status">
        <Rows
          rows={[
            [t('usersAgents.agent.state'), t(agentStatusLabelKey(agent.status))],
            ...(unfinished ? [[t('usersAgents.agent.step'), t(`agentSetup.status.step.${agent.install?.step === 'done' ? 'start' : agent.install?.step ?? 'runtime'}`)] as [string, string]] : []),
            ...(lastError ? [[t('usersAgents.agent.lastError'), `${lastError.message} (${lastError.code})`] as [string, string]] : []),
            ...(created ? [[t('usersAgents.created'), created.toLocaleString()] as [string, string]] : []),
          ]}
        />
        {unfinished ? (
          <div className="mt-3">
            <Button
              size="small"
              variant="outlined"
              onClick={() => openAgentSetup({ source: agent.createdFromGuide ? 'jarvis_guide' : 'users_agents', agent_id: agent.id })}
            >
              {t('usersAgents.agent.viewProgress')}
            </Button>
          </div>
        ) : null}
      </Card>

      {mainChoice ? (
        <Card icon={<Star size={16} />} title={t('usersAgents.agent.main')} testId="agent-main">
          <p className="text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.agent.mainHint')}</p>
          <p className="mt-2 text-sm" style={{ color: 'var(--cp-text)' }} data-testid="agent-main-state">
            {isMain
              ? t(mainChoice.explicit ? 'usersAgents.agent.mainChosen' : 'usersAgents.agent.mainByDefault')
              : mainName
                ? t('usersAgents.agent.mainOther', undefined, { name: mainName })
                : t('usersAgents.agent.mainNone')}
          </p>
          {!isMain && readOnly ? (
            <p className="mt-1 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="agent-main-read-only">{t('usersAgents.agent.mainReadOnly')}</p>
          ) : null}
          {mainError ? <Alert severity="error" className="mt-2">{mainError}</Alert> : null}
          {!isMain && ready && !readOnly ? (
            <Button
              className="mt-3"
              size="small"
              variant="outlined"
              disabled={mainPending}
              aria-busy={mainPending}
              startIcon={mainPending ? <LoadingOrb size={13} decorative /> : <Star size={14} />}
              onClick={() => void makeMain()}
              data-testid="agent-set-main"
            >
              {t('usersAgents.agent.setMain')}
            </Button>
          ) : null}
        </Card>
      ) : null}

      <Card icon={<UserRound size={16} />} title={t('usersAgents.section.profile')} testId="agent-profile">
        <Rows
          rows={[
            [t('agentSetup.name.label'), agent.name],
            [t('agentSetup.nickname.label'), agent.nickname ?? t('usersAgents.agent.nicknameFallback')],
            [t('agentSetup.bio.label'), agent.bio ?? t('agentSetup.confirm.empty')],
            [t('agentSetup.owner.title'), agent.ownerUserId],
          ]}
        />
      </Card>

      <Card icon={<MessageSquare size={16} />} title={t('agentSetup.access.title')} testId="agent-access">
        <div className="space-y-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="flex flex-wrap items-center gap-2 text-sm font-medium" style={{ color: 'var(--cp-text)' }}>
                {t('agentSetup.access.sharing')}
                <Chip label={t('agentSetup.unsupported')} size="small" variant="outlined" />
              </div>
              <p className="mt-0.5 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('agentSetup.access.sharingUnsupported')}</p>
            </div>
            <Switch checked={false} disabled slotProps={{ input: { 'aria-label': t('agentSetup.access.sharing') } }} />
          </div>
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('agentSetup.access.group')}</div>
              <p className="mt-0.5 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('agentSetup.access.groupHint')}</p>
            </div>
            <span className="flex items-center gap-1">
              {groupPending ? <LoadingOrb size={14} role="progressbar" label={t('states.loading')} /> : null}
              <Switch
                checked={agent.settings?.allow_group ?? false}
                disabled={groupPending || !ready}
                onChange={(event) => void toggleGroup(event.target.checked)}
                slotProps={{ input: { 'aria-label': t('agentSetup.access.group') } }}
              />
            </span>
          </div>
          {groupError ? <Alert severity="error">{groupError}</Alert> : null}
        </div>
      </Card>

      <Card icon={<Home size={16} />} title={t('agentSetup.social.title')} testId="agent-social">
        <div className="space-y-3">
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('agentSetup.social.homestation')}</div>
              <p className="mt-0.5 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('agentSetup.social.homestationHint')}</p>
            </div>
            <span className="flex items-center gap-1">
              {socialPending === 'homestation' ? <LoadingOrb size={14} role="progressbar" label={t('states.loading')} /> : null}
              <Switch
                checked={homestationOn}
                disabled={socialPending !== null || !ready}
                onChange={(event) => void toggleSocial('homestation', event.target.checked)}
                slotProps={{ input: { 'aria-label': t('agentSetup.social.homestation') } }}
              />
            </span>
          </div>
          <div className="flex items-start justify-between gap-3">
            <div className="min-w-0">
              <div className="text-sm font-medium" style={{ color: 'var(--cp-text)' }}>{t('agentSetup.social.autoShare')}</div>
              <p className="mt-0.5 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('agentSetup.social.autoShareHint')}</p>
            </div>
            <span className="flex items-center gap-1">
              {socialPending === 'autoShare' ? <LoadingOrb size={14} role="progressbar" label={t('states.loading')} /> : null}
              <Switch
                checked={homestationOn && (agent.settings?.auto_share_results ?? true)}
                disabled={socialPending !== null || !ready || !homestationOn}
                onChange={(event) => void toggleSocial('autoShare', event.target.checked)}
                slotProps={{ input: { 'aria-label': t('agentSetup.social.autoShare') } }}
              />
            </span>
          </div>
          {socialError ? <Alert severity="error">{socialError}</Alert> : null}
        </div>
      </Card>

      <Card icon={<Settings2 size={16} />} title={t('agentSetup.confirm.runtime')} testId="agent-runtime">
        <Rows
          rows={[
            [t('agentSetup.loader.label'), 'OpenDAN'],
            [t('usersAgents.agent.app'), agent.runtime?.app_instance_id ?? t('usersAgents.agent.appPending')],
            ...(agent.runtime ? [[t('usersAgents.agent.appState'), agent.runtime.state ?? t('usersAgents.agentStatus.unknown')] as [string, string]] : []),
            [t('usersAgents.agent.defaultRuntime'), `${defaultRuntime && defaultRuntime !== 'container' ? runtimeName(defaultRuntime) : t('usersAgents.agent.runtimeContainer')}${
              configuredDefault && configuredDefault !== defaultRuntime ? ` · ${t('usersAgents.agent.defaultConfiguredOff', undefined, { name: runtimeName(configuredDefault) })}` : ''}`],
            ...runtimes.map(([id, runtime]) => [
              t('usersAgents.agent.runtimeEntry', undefined, { id }),
              `${runtimeName(id)} · ${t(runtime.target.kind === 'node' ? 'usersAgents.agent.runtimeNode' : 'usersAgents.agent.runtimeDevice')} · ${t(runtime.enabled ? 'usersAgents.agent.runtimeOn' : 'usersAgents.agent.runtimeOff')}`,
            ] as [string, string]),
          ]}
        />
        <p className="mt-3 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.agent.runtimesHint')}</p>
        <Button className="mt-1" size="small" variant="outlined" onClick={() => openSettings(AGENT_RUNTIMES_SETTINGS_PAGE)} data-testid="agent-runtimes-manage">
          {t('usersAgents.agent.runtimesManage')}
        </Button>
      </Card>

      <Card icon={<Layers size={16} />} title={t('agentTemplates.agent.title')} testId="agent-template">
        <AgentTemplateSettings agent={agent} />
      </Card>

      <Card icon={<Radio size={16} />} title={t('usersAgents.agent.channels')} testId="agent-channels">
        {(agent.settings?.msg_tunnels ?? []).length === 0 ? (
          <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.agent.noChannels')}</p>
        ) : (
          <Rows
            rows={(agent.settings?.msg_tunnels ?? []).map((tunnel) => [
              tunnel.platform === 'telegram' ? 'Telegram' : tunnel.platform,
              `${tunnel.bot_account_id ? `@${tunnel.bot_account_id}` : t('usersAgents.agent.channelConfigured')} · ${t(`agentSetup.status.tunnel.${tunnelState}`)}`,
            ])}
          />
        )}
      </Card>

      <div
        className="rounded-[22px] px-5 py-4"
        data-testid="agent-delete"
        style={{
          background: 'color-mix(in srgb, var(--cp-danger) 6%, var(--cp-surface))',
          border: '1px solid color-mix(in srgb, var(--cp-danger) 22%, var(--cp-border))',
        }}
      >
        <h3 className="font-display text-sm font-semibold" style={{ color: 'var(--cp-text)' }}>{t('usersAgents.agent.deleteTitle')}</h3>
        <p className="mt-1 text-[12px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('usersAgents.agent.deleteHint')}</p>
        {deleteError ? <Alert severity="error" className="mt-2">{deleteError}</Alert> : null}
        {isMain ? (
          <div className="mt-3 space-y-2" data-testid="agent-delete-main">
            <p className="text-sm" style={{ color: 'var(--cp-text)' }}>
              {t(otherReadWrite ? 'usersAgents.agent.deleteMainSwitch' : 'usersAgents.agent.deleteMainReplace')}
            </p>
            <div className="flex flex-wrap gap-2">
              <Button size="small" color="error" variant="outlined" disabled startIcon={<Trash2 size={14} />}>
                {t('usersAgents.agent.deleteAction')}
              </Button>
              {!otherReadWrite && canCreateReplacement ? (
                <Button
                  size="small"
                  variant="outlined"
                  startIcon={<UserRoundPlus size={14} />}
                  onClick={() => openAgentSetup({ source: 'users_agents' })}
                  data-testid="agent-delete-main-create"
                >
                  {t('usersAgents.agent.createReplacement')}
                </Button>
              ) : null}
            </div>
          </div>
        ) : confirmDelete ? (
          <div className="mt-3 space-y-2">
            <p className="text-sm" style={{ color: 'var(--cp-text)' }}>{t('usersAgents.agent.deleteConfirm', undefined, { name: agent.displayName })}</p>
            {hasRuntimes ? (
              <div className="text-[12px] leading-5" style={{ color: 'var(--cp-text)' }} data-testid="agent-delete-runtimes">
                <p>{t('usersAgents.agent.deleteRuntimes', undefined, { path: `.opendan/${agent.id}/` })}</p>
                <ul className="mt-1 list-disc pl-5">
                  {runtimes.map(([id]) => {
                    const roots = offerOf(id)?.workdir_roots ?? []
                    return (
                      <li key={id} className="break-all">
                        {runtimeName(id)} ({id}){roots.length > 0 ? ` · ${t('usersAgents.agent.deleteRuntimeRoots', undefined, { roots: roots.join(', ') })}` : ''}
                      </li>
                    )
                  })}
                </ul>
              </div>
            ) : null}
            <div className="flex flex-wrap gap-2">
              <Button size="small" variant="text" disabled={deleting} onClick={() => setConfirmDelete(false)}>{t('common.cancel')}</Button>
              <Button size="small" color="error" disabled={deleting} aria-busy={deleting} startIcon={deleting ? <LoadingOrb size={13} decorative /> : <Trash2 size={14} />} onClick={() => void remove()}>
                {t('usersAgents.agent.deleteAction')}
              </Button>
            </div>
          </div>
        ) : (
          <Button className="mt-3" size="small" color="error" variant="outlined" startIcon={<Trash2 size={14} />} onClick={() => setConfirmDelete(true)}>
            {t('usersAgents.agent.deleteAction')}
          </Button>
        )}
      </div>
    </div>
  )
}
