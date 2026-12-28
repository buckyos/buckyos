import { useId } from 'react'
import { ArchiveRestore, ChevronRight, ContactRound, KeyRound, Layers, UsersRound, type LucideIcon } from 'lucide-react'
import { useI18n } from '../../../../i18n/provider'
import type { SidebarSelection } from '../../datamodel/types'
import { useUsersAgentsSnapshot } from '../../hooks/use-users-agents-store'
import styles from './ManagementNav.module.css'

interface ManagementNavProps {
  selection: SidebarSelection | null
  onSelect: (selection: SidebarSelection) => void
}

interface NavItem {
  kind: Exclude<SidebarSelection['kind'], 'entity' | 'self'>
  icon: LucideIcon
  label: string
  hint?: string
}

export function ManagementNav({ selection, onSelect }: ManagementNavProps) {
  const { t } = useI18n()
  const { viewerIsAdmin, userGroups } = useUsersAgentsSnapshot()
  const headingId = useId()
  if (!viewerIsAdmin) return null

  const items: NavItem[] = [
    {
      kind: 'user-groups',
      icon: UsersRound,
      label: t('usersAgents.userGroups.nav'),
      hint: userGroups
        ? t('usersAgents.userGroups.navHint', undefined, { count: userGroups.groups.length })
        : t('usersAgents.userGroups.navUnavailable'),
    },
    { kind: 'invited-identities', icon: ContactRound, label: t('sso.userInvite.directory') },
    {
      kind: 'exclusive-invites',
      icon: KeyRound,
      label: t('sso.invites.nav'),
      hint: t('sso.invites.navHint'),
    },
    { kind: 'deleted-users', icon: ArchiveRestore, label: t('usersAgents.deleted.title') },
    { kind: 'agent-templates', icon: Layers, label: t('agentTemplates.list.title') },
  ]

  return (
    <nav aria-labelledby={headingId}>
      <h2 className={styles.heading} id={headingId}>{t('agentSetup.steps.identity')}</h2>
      <div className={styles.list}>
        {items.map(({ kind, icon: Icon, label, hint }) => (
          <button
            key={kind}
            type="button"
            className={styles.item}
            data-testid={`users-agents-${kind}`}
            aria-current={selection?.kind === kind ? 'page' : undefined}
            onClick={() => onSelect({ kind })}
          >
            <span aria-hidden="true" className={styles.icon}><Icon size={16} /></span>
            <span className={styles.copy}>
              <span className={styles.label}>{label}</span>
              {hint && <span className={styles.hint}>{hint}</span>}
            </span>
            <ChevronRight aria-hidden="true" size={14} className={styles.chevron} />
          </button>
        ))}
      </div>
    </nav>
  )
}
