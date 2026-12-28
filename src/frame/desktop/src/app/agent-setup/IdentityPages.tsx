/* ── Step 1: identity (account profile) and Agent permissions ── */

import { useState } from 'react'
import { Alert, Button, Checkbox, Switch, TextField } from '@mui/material'
import { CheckCircle2, ChevronDown, ChevronRight, Waypoints, ShieldCheck, Users } from 'lucide-react'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useI18n } from '../../i18n/provider'
import type { CurrentAccount } from '../../api/account'
import { AvatarPicker } from './AvatarPicker'
import type { NameCheckState, RuntimeDirectoryState } from './hooks'
import type { AgentRuntimeOffer } from '../../api/user_mgr'
import { canChooseRuntime, draftDisplayName, extraRuntimeOffers, runsOnHost, type AgentSetupDraft, type ClassifiedAgentError } from './model'
import { OptionCard, Section, StatusPill } from './ui'
import { ObjectAvatar } from '../../presentation/ObjectIcon'
import type { ObjectPresentation } from '../../presentation/model'
import { parseUserType } from '../../api/user_type'

const NICKNAME_MAX = 64
const BIO_MAX = 500
const ROLE_MAX = 4000

function NameStatus({ state, onUseSuggestion, onRetry, conflict }: {
  state: NameCheckState
  onUseSuggestion: (name: string) => void
  onRetry: () => void
  conflict: boolean
}) {
  const { t } = useI18n()
  switch (state.status) {
    case 'empty':
      return <span>{t('agentSetup.name.hint')}</span>
    case 'invalid':
      return <span className="text-[color:var(--cp-danger)]">{t('agentSetup.name.reason.invalid')}</span>
    case 'checking':
      return (
        <span className="inline-flex items-center gap-1.5" data-testid="agent-setup-name-checking">
          <LoadingOrb size={11} decorative />
          {t('agentSetup.name.checking')}
        </span>
      )
    case 'error':
      return (
        <span className="inline-flex flex-wrap items-center gap-2 text-[color:var(--cp-danger)]">
          {state.error.kind === 'limited_user'
            ? t('agentSetup.error.limited')
            : t('agentSetup.name.checkFailed', undefined, { detail: state.error.detail })}
          <button type="button" className="underline" onClick={onRetry}>{t('common.retry')}</button>
        </span>
      )
    case 'checked': {
      const { result } = state
      if (result.available) {
        return (
          <span className="inline-flex items-center gap-1 text-[color:color-mix(in_srgb,var(--cp-success)_70%,var(--cp-text))]" data-testid="agent-setup-name-available">
            <CheckCircle2 size={13} />
            {t('agentSetup.name.available')}
          </span>
        )
      }
      const reasonKey = `agentSetup.name.reason.${result.reason ?? 'other'}`
      return (
        <span className="flex flex-col gap-1 text-[color:var(--cp-danger)]" data-testid="agent-setup-name-unavailable">
          <span>{conflict ? t('agentSetup.name.conflictOnSubmit') : t(reasonKey, result.message ?? t('agentSetup.name.reason.other'))}</span>
          {result.suggestion ? (
            <span className="text-[color:var(--cp-text)]">
              {t('agentSetup.name.suggestion')}{' '}
              <button
                type="button"
                className="font-semibold text-[color:var(--cp-accent)] underline"
                onClick={() => onUseSuggestion(result.suggestion as string)}
              >
                {result.suggestion}
              </button>
            </span>
          ) : null}
        </span>
      )
    }
  }
}

export function AccountPage({
  draft,
  update,
  nameCheck,
  onRetryNameCheck,
  nameConflict,
  templateIcon,
  bio,
  onSessionExpired,
}: {
  draft: AgentSetupDraft
  update: (patch: Partial<AgentSetupDraft>) => void
  nameCheck: NameCheckState
  onRetryNameCheck: () => void
  nameConflict: boolean
  templateIcon?: string
  bio: string
  onSessionExpired?: (error: ClassifiedAgentError) => void
}) {
  const { t } = useI18n()
  const [roleOpen, setRoleOpen] = useState(Boolean(draft.roleSupplement))
  const didPreview = nameCheck.status === 'checked' && nameCheck.result.available ? nameCheck.result.agent_did : null
  const nameError = nameCheck.status === 'invalid' || (nameCheck.status === 'checked' && !nameCheck.result.available)
  const sessionError = nameCheck.status === 'error' && nameCheck.error.kind === 'session_expired' ? nameCheck.error : null

  return (
    <div className="space-y-4">
      {nameConflict ? (
        <Alert severity="error" data-testid="agent-setup-name-conflict">{t('agentSetup.name.conflictOnSubmit')}</Alert>
      ) : null}
      {sessionError && onSessionExpired ? (
        <Alert
          severity="warning"
          action={<Button size="small" variant="text" onClick={() => onSessionExpired(sessionError)}>{t('agentSetup.session.relogin')}</Button>}
        >
          {t('agentSetup.session.expired')}
        </Alert>
      ) : null}
      <Section title={t('agentSetup.account.title')} description={t('agentSetup.account.description')}>
        <div className="space-y-4">
          <AvatarPicker
            name={draftDisplayName(draft)}
            avatar={draft.avatar}
            fallbackSrc={templateIcon}
            onChange={(avatar) => update({ avatar })}
          />
          <div>
            <TextField
              label={t('agentSetup.name.label')}
              required
              value={draft.name}
              autoComplete="off"
              inputProps={{ 'data-testid': 'agent-setup-name', spellCheck: false, maxLength: 63 }}
              error={nameError}
              onChange={(event) => update({ name: event.target.value.toLowerCase().replace(/\s+/g, ''), nameEdited: true })}
              helperText={
                <NameStatus
                  state={nameCheck}
                  conflict={nameConflict}
                  onRetry={onRetryNameCheck}
                  onUseSuggestion={(name) => update({ name, nameEdited: true })}
                />
              }
            />
            <div className="mt-2 flex flex-wrap items-baseline gap-2 text-[12px]">
              <span className="font-medium text-[color:var(--cp-muted)]">{t('agentSetup.did.label')}</span>
              {didPreview ? (
                <code data-testid="agent-setup-did" className="break-all rounded-md px-1.5 py-0.5 text-[color:var(--cp-text)]" style={{ background: 'color-mix(in srgb, var(--cp-accent-soft) 14%, var(--cp-surface))' }}>
                  {didPreview}
                </code>
              ) : (
                <span className="text-[color:var(--cp-muted)]">{t('agentSetup.did.pending')}</span>
              )}
            </div>
          </div>
          <TextField
            label={t('agentSetup.nickname.label')}
            value={draft.displayName}
            inputProps={{ maxLength: NICKNAME_MAX, 'data-testid': 'agent-setup-nickname' }}
            onChange={(event) => update({ displayName: event.target.value })}
            helperText={t('agentSetup.nickname.hint')}
          />
          <TextField
            label={t('agentSetup.bio.label')}
            value={bio}
            multiline
            minRows={2}
            maxRows={6}
            inputProps={{ maxLength: BIO_MAX, 'data-testid': 'agent-setup-bio' }}
            onChange={(event) => update({ bio: event.target.value, bioEdited: true })}
            helperText={t('agentSetup.bio.hint')}
          />
        </div>
      </Section>

      <Section>
        <button
          type="button"
          aria-expanded={roleOpen}
          className="flex w-full items-center gap-2 text-left"
          onClick={() => setRoleOpen((value) => !value)}
        >
          {roleOpen ? <ChevronDown size={16} /> : <ChevronRight size={16} />}
          <span className="font-display text-sm font-semibold text-[color:var(--cp-text)]">{t('agentSetup.role.title')}</span>
          <StatusPill tone="muted">{t('agentSetup.optional')}</StatusPill>
          {draft.roleSupplement.trim() && !roleOpen ? <StatusPill tone="accent">{t('agentSetup.role.filled')}</StatusPill> : null}
        </button>
        {roleOpen ? (
          <div className="mt-3 space-y-2">
            <p className="text-[13px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.role.hint')}</p>
            <TextField
              label={t('agentSetup.role.label')}
              value={draft.roleSupplement}
              multiline
              minRows={3}
              maxRows={10}
              placeholder={t('agentSetup.role.placeholder')}
              inputProps={{ maxLength: ROLE_MAX, 'data-testid': 'agent-setup-role' }}
              onChange={(event) => update({ roleSupplement: event.target.value })}
              helperText={t('agentSetup.role.private')}
            />
          </div>
        ) : null}
      </Section>
    </div>
  )
}

function userTypeLabelKey(userType: string) {
  const type = parseUserType(userType)
  if (type === 'root') return 'agentSetup.userType.root'
  if (type === 'admin') return 'agentSetup.userType.admin'
  return 'agentSetup.userType.user'
}

export function PermissionsPage({
  draft,
  becomesMain,
  update,
  account,
  owner,
  host,
  runtimeDirectory,
  onReloadRuntimes,
}: {
  draft: AgentSetupDraft
  /** The user has no main Agent yet: this one becomes it and must read and write. */
  becomesMain: boolean
  update: (patch: Partial<AgentSetupDraft>) => void
  account: CurrentAccount
  owner: ObjectPresentation
  host: AgentRuntimeOffer | null
  runtimeDirectory: RuntimeDirectoryState
  onReloadRuntimes: () => void
}) {
  const { t } = useI18n()
  const directory = runtimeDirectory.status === 'ready' ? runtimeDirectory.directory : null
  const onHost = runsOnHost(draft, host, directory)
  const extras = extraRuntimeOffers(directory)
  const allows = (offer: AgentRuntimeOffer) => [
    offer.workdir_roots?.length ? t('agentSetup.host.roots', undefined, { roots: offer.workdir_roots.join(', ') }) : null,
    t(offer.read_only ? 'agentSetup.runtimes.readOnly' : 'agentSetup.runtimes.readWrite'),
    t('agentSetup.runtimes.computer', undefined, { computer: t(`agentSetup.confirm.computer.${offer.computer}`) }),
  ].filter(Boolean).join(' · ')
  return (
    <div className="space-y-4">
      <Section title={t('agentSetup.owner.title')} description={t('agentSetup.owner.description')}>
        <div className="flex items-center gap-3" data-testid="agent-setup-owner">
          <ObjectAvatar title={owner.title} icons={owner.icons} size={40} decorative />
          <div className="min-w-0">
            <div className="truncate text-sm font-semibold text-[color:var(--cp-text)]">{owner.title}</div>
            <div className="truncate text-[12px] text-[color:var(--cp-muted)]">{account.user_id}</div>
          </div>
          <StatusPill tone="muted">{t('agentSetup.readonly')}</StatusPill>
        </div>
      </Section>

      <Section title={t('agentSetup.permission.title')}>
        <div className="space-y-3" data-testid="agent-setup-permission">
          <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">
            {t('agentSetup.permission.role', undefined, { role: t(userTypeLabelKey(account.user_type)) })}
          </p>
          <div className="space-y-3" role="radiogroup" aria-label={t('agentSetup.permission.title')}>
            <OptionCard
              testId="agent-setup-permission-read-write"
              selected={draft.permissionMode === 'read_write'}
              onSelect={() => update({ permissionMode: 'read_write' })}
              title={t('agentSetup.permission.read_write')}
              description={t('agentSetup.permission.readWriteHint')}
            />
            <OptionCard
              testId="agent-setup-permission-read-only"
              selected={draft.permissionMode === 'read_only'}
              disabled={becomesMain}
              onSelect={() => update({ permissionMode: 'read_only' })}
              title={t('agentSetup.permission.read_only')}
              description={t('agentSetup.permission.readOnlyHint')}
            />
          </div>
          {becomesMain ? (
            <p className="text-[12px] leading-5 text-[color:var(--cp-text)]" data-testid="agent-setup-permission-main">
              {t('agentSetup.permission.mainRequired')}
            </p>
          ) : null}
          <div className="flex items-start gap-2 text-[12px] leading-5 text-[color:var(--cp-muted)]">
            <ShieldCheck size={16} className="mt-0.5 shrink-0 text-[color:var(--cp-accent)]" />
            <p>{t('agentSetup.permission.agentRoot')}</p>
          </div>
          <div className="border-t pt-3" style={{ borderColor: 'var(--cp-border)' }} data-testid="agent-setup-host-runtime">
            <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentSetup.host.choice')}</div>
            <p className="mt-1 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.host.hint')}</p>
            {directory && host && canChooseRuntime(host, directory) ? (
              <div className="mt-2 space-y-3" role="radiogroup" aria-label={t('agentSetup.host.choice')}>
                <OptionCard
                  testId="agent-setup-runtime-host"
                  selected={onHost}
                  onSelect={() => update({ hostRuntimeEnabled: true })}
                  title={t('agentSetup.host.onHost', undefined, { name: host.name || host.node_id || 'host' })}
                  description={t('agentSetup.host.onHostHint')}
                />
                <OptionCard
                  testId="agent-setup-runtime-container"
                  selected={!onHost}
                  onSelect={() => update({ hostRuntimeEnabled: false })}
                  title={t('agentSetup.host.inContainer')}
                  description={t('agentSetup.host.inContainerHint')}
                />
              </div>
            ) : null}
            {runtimeDirectory.status === 'loading' ? (
              <p className="mt-2 text-[12px] text-[color:var(--cp-muted)]">{t('agentSetup.host.loading')}</p>
            ) : runtimeDirectory.status === 'error' ? (
              <Alert severity="error" className="mt-2" action={<Button size="small" onClick={onReloadRuntimes}>{t('agentSetup.host.retry')}</Button>}>
                {t('agentSetup.host.failed')}
              </Alert>
            ) : !host || host.closed ? (
              <p className="mt-2 text-[12px] text-[color:var(--cp-muted)]">{t(host?.closed ? 'agentSetup.host.closed' : 'agentSetup.host.unavailable')}</p>
            ) : onHost ? (
              <div className="mt-2 space-y-1 text-[12px] leading-5 text-[color:var(--cp-muted)]">
                {directory?.container_available === false ? <p>{t('agentSetup.host.noContainer')}</p> : null}
                <p>{t('agentSetup.host.node', undefined, { name: host.name || host.node_id || 'host', computer: t(`agentSetup.confirm.computer.${host.computer}`) })}</p>
                {host.workdir_roots?.length ? <p className="break-all">{t('agentSetup.host.roots', undefined, { roots: host.workdir_roots.join(', ') })}</p> : null}
              </div>
            ) : null}
          </div>
          {extras.length > 0 ? (
            <div className="border-t pt-3" style={{ borderColor: 'var(--cp-border)' }} data-testid="agent-setup-extra-runtimes">
              <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentSetup.runtimes.title')}</div>
              <p className="mt-1 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.runtimes.hint')}</p>
              <div className="mt-2 space-y-1">
                {extras.map((offer) => {
                  const name = offer.name || offer.node_id || offer.runtime_id
                  const inUse = Boolean(offer.in_use_by)
                  return (
                    <label key={offer.runtime_id} className="flex items-start gap-1" data-testid={`agent-setup-runtime-${offer.runtime_id}`}>
                      <Checkbox
                        size="small"
                        checked={!inUse && draft.extraRuntimeIds.includes(offer.runtime_id)}
                        disabled={inUse}
                        onChange={(event) => update({
                          extraRuntimeIds: event.target.checked
                            ? [...draft.extraRuntimeIds.filter((id) => id !== offer.runtime_id), offer.runtime_id]
                            : draft.extraRuntimeIds.filter((id) => id !== offer.runtime_id),
                        })}
                        slotProps={{ input: { 'aria-label': name } }}
                      />
                      <span className="min-w-0 pt-1.5">
                        <span className="flex flex-wrap items-center gap-2 text-sm text-[color:var(--cp-text)]">
                          {name}
                          <StatusPill tone="muted">{t(offer.kind === 'executor' ? 'agentSetup.runtimes.device' : 'agentSetup.runtimes.node')}</StatusPill>
                          {inUse ? <StatusPill tone="warning">{t('agentSetup.runtimes.inUse', undefined, { agent: offer.in_use_by ?? '' })}</StatusPill> : null}
                        </span>
                        <span className="block break-all text-[12px] leading-5 text-[color:var(--cp-muted)]">{allows(offer)}</span>
                      </span>
                    </label>
                  )
                })}
              </div>
            </div>
          ) : null}
        </div>
      </Section>

      <Section title={t('agentSetup.access.title')}>
        <div className="space-y-4">
          <div className="flex items-start justify-between gap-3" data-testid="agent-setup-sharing">
            <div className="flex min-w-0 items-start gap-3">
              <Users size={18} className="mt-0.5 shrink-0 text-[color:var(--cp-muted)]" />
              <div className="min-w-0">
                <div className="flex flex-wrap items-center gap-2 text-sm font-medium text-[color:var(--cp-text)]">
                  {t('agentSetup.access.sharing')}
                  <StatusPill tone="warning">{t('agentSetup.unsupported')}</StatusPill>
                </div>
                <p className="mt-0.5 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.access.sharingHint')}</p>
                <p className="text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.access.sharingUnsupported')}</p>
              </div>
            </div>
            <Switch checked={false} disabled slotProps={{ input: { 'aria-label': t('agentSetup.access.sharing') } }} />
          </div>
          <div className="flex items-start justify-between gap-3" data-testid="agent-setup-group">
            <div className="min-w-0 pl-[30px]">
              <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentSetup.access.group')}</div>
              <p className="mt-0.5 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.access.groupHint')}</p>
            </div>
            <Switch
              checked={draft.allowGroup}
              onChange={(event) => update({ allowGroup: event.target.checked })}
              slotProps={{ input: { 'aria-label': t('agentSetup.access.group') } }}
            />
          </div>
        </div>
      </Section>

      <Section title={t('agentSetup.social.title')}>
        <div className="space-y-4">
          <div className="flex items-start justify-between gap-3" data-testid="agent-setup-homestation">
            <div className="flex min-w-0 items-start gap-3">
              <Waypoints size={18} className="mt-0.5 shrink-0 text-[color:var(--cp-muted)]" />
              <div className="min-w-0">
                <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentSetup.social.homestation')}</div>
                <p className="mt-0.5 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.social.homestationHint')}</p>
              </div>
            </div>
            <Switch
              checked={draft.homestation}
              onChange={(event) => update({ homestation: event.target.checked })}
              slotProps={{ input: { 'aria-label': t('agentSetup.social.homestation') } }}
            />
          </div>
          <div className="flex items-start justify-between gap-3" data-testid="agent-setup-auto-share">
            <div className="min-w-0 pl-[30px]">
              <div className="text-sm font-medium text-[color:var(--cp-text)]">{t('agentSetup.social.autoShare')}</div>
              <p className="mt-0.5 text-[12px] leading-5 text-[color:var(--cp-muted)]">{t('agentSetup.social.autoShareHint')}</p>
            </div>
            <Switch
              checked={draft.homestation && draft.autoShareResults}
              disabled={!draft.homestation}
              onChange={(event) => update({ autoShareResults: event.target.checked })}
              slotProps={{ input: { 'aria-label': t('agentSetup.social.autoShare') } }}
            />
          </div>
        </div>
      </Section>
    </div>
  )
}
