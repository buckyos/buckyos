import { useState } from 'react'
import { useMessageHubStore } from './store'
import { RelationSection } from './RelationPanel'
import { GroupPanel } from './GroupPanel'
import {
  X,
  Users,
  Bell,
  BellOff,
  Pin,
  PinOff,
  Link2,
  Edit3,
  UsersRound,
} from 'lucide-react'
import { useI18n } from '../../i18n/provider'
import type { EntityDetail, GroupInviteAction, MessageHubContext } from './types'
import type { EntityPreferencePatch } from './EntityList'
import { HubAvatar } from './HubAvatar'
import { tunnelSupportsManualSessions } from './sessionModel'

interface EntityDetailsProps {
  entity: EntityDetail
  context?: MessageHubContext
  onClose: () => void
  /** Opens the new-group dialog with these members preselected. */
  onCreateGroup?: (members: string[]) => void
  groupInvite?: GroupInviteAction
  /** Mute / pin of the entity as a whole (every session of it); without it the two actions are not offered. */
  onEntityPreferences?: (entityIds: string[], patch: EntityPreferencePatch) => Promise<void>
  /** The content alone, inside another panel that already shows who the entity is and its mute / pin (the Agent panel). */
  embedded?: boolean
}

function DetailAvatar({ entity }: { entity: EntityDetail }) {
  return (
    <div className="mx-auto flex w-fit">
      <HubAvatar type={entity.type} name={entity.name} did={entity.id} avatar={entity.avatar} size={80} systemNotify={entity.systemNotify} />
    </div>
  )
}

function InfoRow({
  label,
  value,
  icon,
}: {
  label: string
  value: string
  icon?: React.ReactNode
}) {
  return (
    <div className="flex items-center gap-3 py-2.5">
      {icon && (
        <span style={{ color: 'var(--cp-muted)' }}>{icon}</span>
      )}
      <div className="min-w-0 flex-1">
        <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
          {label}
        </p>
        <p className="text-sm" style={{ color: 'var(--cp-text)' }}>
          {value}
        </p>
      </div>
    </div>
  )
}

export function EntityDetails({ entity, context, onClose, onCreateGroup, groupInvite, onEntityPreferences, embedded = false }: EntityDetailsProps) {
  const { t } = useI18n()
  const store = useMessageHubStore()
  const [preferring, setPreferring] = useState(false)
  const [preferFailed, setPreferFailed] = useState(false)
  const canPrefer = !!onEntityPreferences && context?.mode !== 'observe' && !preferring
  const prefer = (patch: EntityPreferencePatch) => {
    setPreferring(true); setPreferFailed(false)
    void onEntityPreferences!([entity.id], patch).catch(() => setPreferFailed(true)).finally(() => setPreferring(false))
  }
  const groupInfo = context && entity.type === 'group' ? store.group(context, entity.id) : null
  const canStartGroup = Boolean(onCreateGroup && context?.mode === 'self' && context.ownerDid === context.viewerDid && (entity.type === 'person' || entity.type === 'agent') && entity.id.startsWith('did:') && !entity.id.startsWith('did:msgtunnel:') && entity.accessLevel !== 'block' && store.connections(context, entity.id).some(choice => choice.binding.kind === 'native'))

  const typeLabels: Record<string, string> = {
    person: t('messagehub.entityType.person', 'Person'),
    agent: t('messagehub.entityType.agent', 'Agent'),
    group: t('messagehub.entityType.group', 'Group'),
    service: t('messagehub.entityType.service', 'Service'),
  }

  return (
    <div
      className={embedded ? '' : 'flex flex-col h-full'}
      style={embedded ? undefined : { background: 'var(--cp-surface)' }}
      data-testid="entity-details"
    >
      {embedded ? null : <>
      <div
        className="flex flex-shrink-0 items-center justify-between py-1 pl-4 pr-1"
        style={{ borderBottom: '1px solid var(--cp-border)' }}
      >
        <h2
          className="text-sm font-medium"
          style={{ color: 'var(--cp-text)' }}
        >
          {t('messagehub.entityDetails')}
        </h2>
        <button
          type="button"
          aria-label={t('messagehub.close')}
          title={t('messagehub.close')}
          onClick={onClose}
          className="flex min-h-11 min-w-11 items-center justify-center rounded-lg"
          style={{ color: 'var(--cp-muted)' }}
        >
          <X size={18} />
        </button>
      </div>

      </>}
      {/* Content */}
      <div className={embedded ? '' : 'flex-1 overflow-y-auto px-4 py-4 shell-scrollbar'}>
        {/* Avatar & Name */}
        <div className={embedded ? 'hidden' : 'text-center mb-4'}>
          <DetailAvatar entity={entity} />
          <h3
            className="mt-3 text-lg font-medium"
            style={{ color: 'var(--cp-text)' }}
          >
            {entity.name}
          </h3>
          <p className="mx-auto mt-1 max-w-full select-text break-all text-xs" style={{ color: 'var(--cp-muted)' }} data-testid="entity-address">
            {entity.id}
          </p>
          <p className="text-xs mt-1" style={{ color: 'var(--cp-muted)' }}>
            {typeLabels[entity.type]}
            {entity.isOnline && (
              <span style={{ color: 'var(--cp-success)' }}> &bull; {t('messagehub.agentPanel.online')}</span>
            )}
          </p>
          {entity.statusText && (
            <p
              className="text-xs mt-0.5"
              style={{ color: 'var(--cp-muted)' }}
            >
              {entity.statusText}
            </p>
          )}
        </div>

        {/* Bio */}
        {entity.bio && (
          <div
            className="rounded-xl p-3 mb-4"
            style={{
              background:
                'color-mix(in srgb, var(--cp-text) 4%, transparent)',
            }}
          >
            <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
              {t('messagehub.bio', 'Bio')}
            </p>
            <p className="text-sm mt-1" style={{ color: 'var(--cp-text)' }}>
              {entity.bio}
            </p>
          </div>
        )}

        {/* Note */}
        {entity.note && (
          <div
            className="rounded-xl p-3 mb-4"
            style={{
              background:
                'color-mix(in srgb, var(--cp-text) 4%, transparent)',
            }}
          >
            <div className="flex items-center justify-between">
              <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>
                {t('messagehub.note', 'Note')}
              </p>
              <button disabled={context?.mode === 'observe'} style={{ color: 'var(--cp-muted)' }}>
                <Edit3 size={12} />
              </button>
            </div>
            <p className="text-sm mt-1" style={{ color: 'var(--cp-text)' }}>
              {entity.note}
            </p>
          </div>
        )}

        {context && entity.type === 'group' && <GroupPanel key={`group:${entity.id}`} entity={entity} context={context} groupInvite={groupInvite} />}

        {/* Info section */}
        <div
          className="rounded-xl px-3 mb-4"
          style={{
            background:
              'color-mix(in srgb, var(--cp-text) 4%, transparent)',
          }}
        >
          {entity.memberCount !== undefined && !groupInfo && (
            <InfoRow
              label={t('messagehub.members', 'Members')}
              value={`${entity.memberCount}`}
              icon={<Users size={16} />}
            />
          )}
          {entity.tags.length > 0 && (
            <div className="py-2.5">
              <p className="text-xs mb-1.5" style={{ color: 'var(--cp-muted)' }}>
                {t('messagehub.tags', 'Tags')}
              </p>
              <div className="flex flex-wrap gap-1.5">
                {entity.tags.map((tag) => (
                  <span
                    key={tag}
                    className="px-2 py-0.5 rounded-full text-xs"
                    style={{
                      background:
                        'color-mix(in srgb, var(--cp-accent) 12%, transparent)',
                      color: 'var(--cp-accent)',
                    }}
                  >
                    {tag}
                  </span>
                ))}
              </div>
            </div>
          )}
        </div>

        {/* Bindings */}
        {entity.bindings && entity.bindings.length > 0 && (
          <div
            className="rounded-xl px-3 mb-4"
            style={{
              background:
                'color-mix(in srgb, var(--cp-text) 4%, transparent)',
            }}
          >
            <p
              className="text-xs pt-2.5"
              style={{ color: 'var(--cp-muted)' }}
            >
              {t('messagehub.accounts', 'Linked Accounts')}
            </p>
            {entity.bindings.map((b) => (
              <InfoRow
                key={`${b.platform}-${b.accountId}`}
                label={b.platform}
                value={b.displayId}
                icon={<Link2 size={14} />}
              />
            ))}
          </div>
        )}

        {canStartGroup && (
          <button
            type="button"
            onClick={() => onCreateGroup?.([entity.id])}
            className="mb-4 flex min-h-11 w-full items-center gap-3 rounded-xl px-3 py-2.5 text-left text-sm font-medium"
            style={{ background: 'color-mix(in srgb, var(--cp-accent) 10%, transparent)', color: 'var(--cp-accent)' }}
            data-testid="entity-create-group"
          >
            <UsersRound size={16} aria-hidden />
            {t('messagehub.group.createWith', undefined, { name: entity.name })}
          </button>
        )}

        {/* Actions */}
        {embedded || !onEntityPreferences ? null : <div
          className="rounded-xl overflow-hidden mb-4"
          style={{
            background:
              'color-mix(in srgb, var(--cp-text) 4%, transparent)',
          }}
          data-testid="entity-preferences"
        >
          <button
            type="button"
            disabled={!canPrefer}
            aria-pressed={!!entity.isMuted}
            onClick={() => prefer({ muted: !entity.isMuted })}
            className="flex items-center gap-3 w-full px-3 py-2.5 text-sm text-left transition-colors disabled:opacity-50"
            style={{ color: 'var(--cp-text)' }}
            data-testid="entity-mute"
          >
            {entity.isMuted ? (
              <>
                <Bell size={16} />
                {t('messagehub.unmute', 'Unmute')}
              </>
            ) : (
              <>
                <BellOff size={16} />
                {t('messagehub.mute', 'Mute')}
              </>
            )}
          </button>
          <button
            type="button"
            disabled={!canPrefer}
            aria-pressed={!!entity.isPinned}
            onClick={() => prefer({ pinned: !entity.isPinned })}
            className="flex items-center gap-3 w-full px-3 py-2.5 text-sm text-left transition-colors disabled:opacity-50"
            style={{ color: 'var(--cp-text)' }}
            data-testid="entity-pin"
          >
            {entity.isPinned ? (
              <>
                <PinOff size={16} />
                {t('messagehub.unpin', 'Unpin')}
              </>
            ) : (
              <>
                <Pin size={16} />
                {t('messagehub.pin', 'Pin')}
              </>
            )}
          </button>
          {preferFailed ? <p role="alert" className="px-3 pb-2 text-xs text-[color:var(--cp-danger)]">{t('messagehub.sessionMenu.failed')}</p> : null}
        </div>}

        {/* The system notify sender is neither a contact to admit nor a peer to start sessions with. */}
        {context && !entity.systemNotify && <RelationSection key={`relation:${entity.id}`} entity={entity} context={context} />}
        {context && !entity.systemNotify && <TunnelSessionCapabilities entity={entity} context={context} />}
      </div>
    </div>
  )
}

/**
 * The tunnels this entity is reached over, each with whether it lets the owner open more
 * conversations by hand. Read from the tunnel's own capability; nothing here is a setting.
 */
function TunnelSessionCapabilities({ entity, context }: { entity: EntityDetail; context: MessageHubContext }) {
  const { t } = useI18n(), store = useMessageHubStore()
  const tunnels = store.connections(context, entity.id).flatMap(choice => choice.binding.kind === 'tunnel' ? [{ id: choice.id, label: choice.label, binding: choice.binding }] : [])
  if (tunnels.length === 0) return null
  return <div className="mb-4 rounded-xl px-3 py-2.5" style={{ background: 'color-mix(in srgb, var(--cp-text) 4%, transparent)' }} data-testid="entity-tunnels">
    <p className="text-xs" style={{ color: 'var(--cp-muted)' }}>{t('messagehub.tunnels')}</p>
    <ul className="mt-1 space-y-1.5">
      {tunnels.map(tunnel => {
        const manual = tunnelSupportsManualSessions(tunnel.binding)
        return <li key={tunnel.id} className="flex flex-wrap items-center justify-between gap-2 text-sm" data-testid="entity-tunnel" data-tunnel={tunnel.id} data-manual-sessions={manual ? 'yes' : 'no'}>
          <span className="min-w-0 break-words">{tunnel.label}</span>
          <span className="shrink-0 rounded-full px-2 py-0.5 text-xs" style={{ background: 'color-mix(in srgb, var(--cp-text) 7%, transparent)', color: manual ? 'var(--cp-text)' : 'var(--cp-muted)' }}>{t(manual ? 'messagehub.tunnelManualSessions' : 'messagehub.tunnelNoManualSessions')}</span>
        </li>
      })}
    </ul>
  </div>
}
