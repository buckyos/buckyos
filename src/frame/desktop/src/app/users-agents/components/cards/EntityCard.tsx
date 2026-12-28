/* ── Entity card for sidebar ── */

import type { CSSProperties } from 'react'
import { EntityAvatar } from '../shared/EntityAvatar'
import type { AnyEntity } from '../../datamodel/types'
import { useI18n } from '../../../../i18n/provider'
import { agentStatusLabelKey, agentStatusTone } from '../shared/agentLabels'

interface EntityCardProps {
  entity: AnyEntity
  isActive: boolean
  onClick: () => void
}

function getSubLabel(entity: AnyEntity, t: ReturnType<typeof useI18n>['t']) {
  if (entity.kind === 'self') {
    return entity.bio ?? t(`usersAgents.role.${entity.role}`)
  }
  if (entity.kind === 'agent') {
    return `@${entity.name} · ${t('usersAgents.agent.ownerShort', undefined, { owner: entity.ownerUserId })}`
  }
  if (entity.kind === 'local-user') {
    return `${entity.source === 'primary-did' ? 'BNS / DID' : t('usersAgents.source.local')} · ${t(`usersAgents.userStatus.${entity.status}`)}`
  }
  if (entity.kind === 'entity-group') {
    return `${t('usersAgents.group.members', undefined, { count: entity.memberCount })} · ${entity.isHostedBySelf ? t('usersAgents.group.selfHosted') : t('usersAgents.group.joined')}`
  }
  return ''
}

const toneColor = {
  success: 'var(--cp-success)',
  warning: 'var(--cp-warning)',
  danger: 'var(--cp-danger)',
  muted: 'var(--cp-muted)',
}

export function EntityCard({ entity, isActive, onClick }: EntityCardProps) {
  const { t } = useI18n()
  const isOnline =
    entity.kind === 'local-user' ? entity.isOnline :
    entity.kind === 'agent' ? entity.status === 'running' :
    entity.kind === 'self' ? true :
    undefined

  const subLabel = getSubLabel(entity, t)
  return (
    <button
      type="button"
      onClick={onClick}
      aria-current={isActive ? 'page' : undefined}
      data-entity-id={entity.id}
      className="ua-entity-row"
    >
      <EntityAvatar
        name={entity.displayName}
        kind={entity.kind}
        avatarUrl={entity.avatarUrl}
        size="sm"
        isOnline={isOnline}
      />
      <span className="min-w-0 flex-1">
        <span className="ua-entity-title">
          <span className="line-clamp-2 break-words min-w-0" title={entity.displayName}>{entity.displayName}</span>
          {entity.kind === 'agent' && (
            <span
              className="ua-entity-status"
              style={{ '--status-color': toneColor[agentStatusTone(entity.status)] } as CSSProperties}
            >
              {t(agentStatusLabelKey(entity.status))}
            </span>
          )}
        </span>
        <span className="ua-entity-meta block truncate" title={subLabel}>{subLabel}</span>
      </span>
    </button>
  )
}
