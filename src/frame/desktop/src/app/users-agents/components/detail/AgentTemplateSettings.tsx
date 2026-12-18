/* ── Agent detail: its template (follow / update / change, XA6, M10), access and role supplement ── */

import { useEffect, useState } from 'react'
import { Alert, Button, MenuItem, Switch, TextField } from '@mui/material'
import { ArrowUpCircle, Repeat } from 'lucide-react'
import { LoadingOrb } from '../../../../components/LoadingOrb'
import { useI18n } from '../../../../i18n/provider'
import {
  fetchAgentTemplates,
  fetchAgentTemplateUpdatePlan,
  updateAgentTemplate,
  type AgentPermissionMode,
  type AgentTemplate,
  type AgentTemplatePlanItem,
  type AgentTemplateUpdatePlan,
} from '../../../../api/user_mgr'
import { classifyAgentError, errorMessage } from '../../../agent-setup/model'
import { useUsersAgentsSnapshot, useUsersAgentsStore } from '../../hooks/use-users-agents-store'
import type { AgentEntity } from '../../datamodel/types'

const GROUPS = ['added', 'updated', 'kept', 'removed'] as const

function PlanGroup({ group, items }: { group: (typeof GROUPS)[number]; items: AgentTemplatePlanItem[] }) {
  const { t } = useI18n()
  if (items.length === 0) return null
  return (
    <div data-testid={`agent-template-plan-${group}`}>
      <p className="text-[12px] font-semibold text-[color:var(--cp-text)]">{t(`agentTemplates.plan.${group}`)} · {items.length}</p>
      <ul className="mt-1 space-y-0.5 pl-4 text-[12px] leading-5 text-[color:var(--cp-muted)]">
        {items.map((item) => (
          <li key={item.path} className="list-disc break-all">
            <code className="text-[color:var(--cp-text)]">{item.path}</code>
            {item.kept_keys?.length ? ` · ${t('agentTemplates.plan.keptKeys', undefined, { keys: item.kept_keys.join(', ') })}` : ''}
            {item.reason && item.reason !== 'modified' ? ` · ${t(`agentTemplates.plan.reason.${item.reason}`)}` : ''}
          </li>
        ))}
      </ul>
    </div>
  )
}

/** The change summary of a template update, then the update itself once confirmed. */
function TemplateUpdatePanel({
  agentId,
  templateId,
  onDone,
  onCancel,
}: {
  agentId: string
  templateId?: string
  onDone: (notice: string) => void
  onCancel: () => void
}) {
  const { t } = useI18n()
  const [attempt, setAttempt] = useState(0)
  const [plan, setPlan] = useState<{ status: 'loading' } | { status: 'ready'; plan: AgentTemplateUpdatePlan } | { status: 'error'; detail: string }>({ status: 'loading' })
  const [submitting, setSubmitting] = useState(false)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    let live = true
    void fetchAgentTemplateUpdatePlan(agentId, templateId).then(({ data, error: failure }) => {
      if (!live) return
      setPlan(data ? { status: 'ready', plan: data } : { status: 'error', detail: errorMessage(failure) })
    })
    return () => { live = false }
  }, [agentId, templateId, attempt])

  if (plan.status === 'loading') {
    return (
      <p role="status" className="flex items-center gap-2 text-sm text-[color:var(--cp-muted)]">
        <LoadingOrb size={14} decorative />
        {t('agentTemplates.plan.loading')}
      </p>
    )
  }
  if (plan.status === 'error') {
    return (
      <Alert severity="error" action={<Button size="small" onClick={onCancel}>{t('common.cancel')}</Button>}>
        {t('agentTemplates.plan.failed', undefined, { detail: plan.detail })}
      </Alert>
    )
  }
  const { to, from, changes } = plan.plan
  const groups = GROUPS.map((group) => [group, changes[group] ?? []] as const)
  const nothing = changes.available && groups.every(([, items]) => items.length === 0)

  const confirm = async () => {
    setSubmitting(true)
    setError(null)
    const { data, error: failure } = await updateAgentTemplate({ agentId, planDigest: plan.plan.plan_digest, templateId })
    setSubmitting(false)
    if (!data) {
      const detail = errorMessage(failure)
      if (detail.includes('plan_changed')) {
        setError(t('agentTemplates.plan.changed'))
        setAttempt((value) => value + 1)
        setPlan({ status: 'loading' })
        return
      }
      setError(t('agentTemplates.plan.failed', undefined, { detail }))
      return
    }
    onDone(t('agentTemplates.plan.started'))
  }

  return (
    <div
      className="space-y-3 rounded-[14px] border px-3 py-3"
      style={{ borderColor: 'color-mix(in srgb, var(--cp-accent) 24%, var(--cp-border))' }}
      data-testid="agent-template-plan"
    >
      <div>
        <p className="text-sm font-semibold text-[color:var(--cp-text)]">{t('agentTemplates.plan.title', undefined, { name: to.template_id, version: to.version })}</p>
        <p className="text-[12px] text-[color:var(--cp-muted)]">{t('agentTemplates.plan.from', undefined, { version: from.version })}</p>
      </div>
      {changes.available ? (
        <>
          {groups.map(([group, items]) => <PlanGroup key={group} group={group} items={items} />)}
          {nothing ? <p className="text-[12px] text-[color:var(--cp-muted)]">{t('agentTemplates.plan.none')}</p> : null}
          {changes.unchanged ? <p className="text-[12px] text-[color:var(--cp-muted)]">{t('agentTemplates.plan.unchanged', undefined, { count: changes.unchanged })}</p> : null}
        </>
      ) : (
        <Alert severity="info">{t(`agentTemplates.plan.unavailable.${changes.reason}`)}</Alert>
      )}
      <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.plan.restart')}</p>
      {error ? <Alert severity="warning">{error}</Alert> : null}
      <div className="flex flex-wrap gap-2">
        <Button size="small" variant="text" disabled={submitting} onClick={onCancel}>{t('common.cancel')}</Button>
        <Button
          size="small"
          variant="contained"
          disabled={submitting}
          aria-busy={submitting}
          startIcon={submitting ? <LoadingOrb size={13} decorative /> : <ArrowUpCircle size={14} />}
          onClick={() => void confirm()}
          data-testid="agent-template-plan-confirm"
        >
          {t('agentTemplates.plan.confirm')}
        </Button>
      </div>
    </div>
  )
}

export function AgentTemplateSettings({ agent }: { agent: AgentEntity }) {
  const { t } = useI18n()
  const store = useUsersAgentsStore()
  const { mainAgents } = useUsersAgentsSnapshot()
  const isMain = mainAgents[agent.ownerUserId]?.agentId === agent.id
  const ready = agent.install?.state === 'ready'
  const template = agent.template
  const follows = agent.settings?.template_auto_update !== false
  const [pending, setPending] = useState<'follow' | 'permission' | 'role' | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [panel, setPanel] = useState<{ templateId?: string } | null>(null)
  const [changing, setChanging] = useState(false)
  const [choices, setChoices] = useState<AgentTemplate[] | null>(null)
  const [target, setTarget] = useState('')
  const savedRole = agent.settings?.role_supplement ?? ''
  const [roleDraft, setRoleDraft] = useState<string | null>(null)
  const role = roleDraft ?? savedRole

  useEffect(() => {
    if (!changing || choices) return
    let live = true
    void fetchAgentTemplates().then(({ data }) => {
      if (live) setChoices((data?.templates ?? []).filter((item) => item.loader === 'opendan' && item.template_id !== template?.template_id))
    })
    return () => { live = false }
  }, [changing, choices, template?.template_id])

  const save = async (field: 'follow' | 'permission' | 'role', input: Parameters<typeof store.setAgentSetup>[1]) => {
    setPending(field)
    setError(null)
    setNotice(null)
    const failure = await store.setAgentSetup(agent.id, input)
    setPending(null)
    if (!failure) {
      if (field === 'role') {
        setRoleDraft(null)
        setNotice(t('agentTemplates.agent.saved'))
      }
      return
    }
    const detail = errorMessage(failure)
    setError(detail.includes('template_update_required')
      ? t('agentTemplates.agent.templateUpdateRequired')
      : classifyAgentError(failure).kind === 'main_agent_read_only'
        ? t('usersAgents.agent.mainMustReadWrite')
        : t('agentTemplates.agent.updateFailed', undefined, { detail }))
  }

  const done = (message: string) => {
    setPanel(null)
    setChanging(false)
    setNotice(message)
    void store.reload().catch(() => undefined)
  }

  return (
    <div className="space-y-4" data-testid="agent-template-settings">
      {template ? (
        <div className="space-y-2">
          <p className="text-sm text-[color:var(--cp-text)]">
            {t('agentTemplates.agent.current', undefined, { name: template.template_id, version: template.loaded_version ?? template.version })}
          </p>
          <p className="text-[12px] text-[color:var(--cp-muted)]" data-testid="agent-template-update-state">
            {template.update_available && template.latest_version
              ? t('agentTemplates.agent.updateAvailable', undefined, { version: template.latest_version })
              : t('agentTemplates.agent.upToDate')}
          </p>
          {ready && !panel ? (
            <div className="flex flex-wrap gap-2">
              {template.update_available ? (
                <Button size="small" variant="outlined" startIcon={<ArrowUpCircle size={14} />} onClick={() => setPanel({})} data-testid="agent-template-update">
                  {t('agentTemplates.agent.update')}
                </Button>
              ) : null}
              <Button size="small" variant="text" startIcon={<Repeat size={14} />} onClick={() => setChanging((value) => !value)}>
                {t('agentTemplates.agent.change')}
              </Button>
            </div>
          ) : null}
          {changing && !panel ? (
            <div className="space-y-2">
              <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.agent.changeHint')}</p>
              {choices === null ? (
                <LoadingOrb size={14} role="progressbar" label={t('states.loading')} />
              ) : (
                <div className="flex flex-wrap items-center gap-2">
                  <TextField select size="small" label={t('agentTemplates.agent.changeLabel')} value={target} onChange={(event) => setTarget(event.target.value)} sx={{ minWidth: 220 }}>
                    {choices.map((item) => (
                      <MenuItem key={item.template_id} value={item.template_id}>{item.show_name || item.name} · {item.version}</MenuItem>
                    ))}
                  </TextField>
                  <Button size="small" variant="outlined" disabled={!target} onClick={() => setPanel({ templateId: target })}>
                    {t('agentTemplates.agent.review')}
                  </Button>
                </div>
              )}
            </div>
          ) : null}
          {panel ? <TemplateUpdatePanel agentId={agent.id} templateId={panel.templateId} onDone={done} onCancel={() => setPanel(null)} /> : null}
        </div>
      ) : null}

      <div className="flex items-start justify-between gap-3">
        <div className="min-w-0">
          <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentTemplates.agent.follow')}</div>
          <p className="mt-0.5 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.agent.followHint')}</p>
        </div>
        <span className="flex items-center gap-1">
          {pending === 'follow' ? <LoadingOrb size={14} role="progressbar" label={t('states.loading')} /> : null}
          <Switch
            checked={follows}
            disabled={pending !== null || !ready}
            onChange={(event) => void save('follow', { templateAutoUpdate: event.target.checked })}
            slotProps={{ input: { 'aria-label': t('agentTemplates.agent.follow') } }}
          />
        </span>
      </div>

      <div className="space-y-1">
        <TextField
          select
          size="small"
          label={t('agentTemplates.agent.permission')}
          value={agent.permissionMode}
          disabled={pending !== null || !ready}
          onChange={(event) => void save('permission', { permissionMode: event.target.value as AgentPermissionMode })}
          inputProps={{ 'data-testid': 'agent-permission-mode' }}
          sx={{ minWidth: 220 }}
        >
          <MenuItem value="read_write">{t('agentSetup.permission.read_write')}</MenuItem>
          <MenuItem value="read_only" disabled={isMain && agent.permissionMode === 'read_write'}>{t('agentSetup.permission.read_only')}</MenuItem>
        </TextField>
        <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.agent.permissionHint')}</p>
        {isMain ? <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]" data-testid="agent-permission-main">{t('usersAgents.agent.mainMustReadWrite')}</p> : null}
      </div>

      <div className="space-y-1">
        <TextField
          multiline
          minRows={2}
          fullWidth
          size="small"
          label={t('agentTemplates.agent.role')}
          placeholder={t('agentSetup.role.placeholder')}
          value={role}
          disabled={pending !== null || !ready}
          onChange={(event) => setRoleDraft(event.target.value)}
          inputProps={{ 'data-testid': 'agent-role-supplement' }}
        />
        <div className="flex flex-wrap items-center justify-between gap-2">
          <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentTemplates.agent.roleHint')}</p>
          <Button
            size="small"
            variant="outlined"
            disabled={pending !== null || !ready || role.trim() === savedRole.trim()}
            aria-busy={pending === 'role'}
            startIcon={pending === 'role' ? <LoadingOrb size={13} decorative /> : null}
            onClick={() => void save('role', { roleSupplement: role })}
          >
            {t('agentTemplates.agent.save')}
          </Button>
        </div>
      </div>

      {error ? <Alert severity="error" onClose={() => setError(null)}>{error}</Alert> : null}
      {notice ? <Alert severity="success" onClose={() => setNotice(null)}>{notice}</Alert> : null}
    </div>
  )
}
