import { useMemo, useState } from 'react'
import { useI18n } from '../../../../i18n/provider'
import type { SidebarSelection } from '../../datamodel/types'
import { useSelf, useAgents, useLocalUsers, useEntityGroups } from '../../hooks/use-users-agents-store'
import { EntityCard } from '../cards/EntityCard'
import { filterInternalEntities, getInternalEntities, type InternalEntityFilter } from '../shared/entityFilters'
import { DirectoryToolbar, type DirectoryActions } from './DirectoryToolbar'
import { ManagementNav } from './ManagementNav'

interface SidebarProps extends DirectoryActions {
  selection: SidebarSelection | null
  onSelect: (sel: SidebarSelection) => void
}

export function Sidebar({ selection, onSelect, ...actions }: SidebarProps) {
  const { t } = useI18n()
  const [query, setQuery] = useState('')
  const [filter, setFilter] = useState<InternalEntityFilter>('all')
  const self = useSelf()
  const agents = useAgents()
  const localUsers = useLocalUsers()
  const entityGroups = useEntityGroups()

  const entities = useMemo(
    () => filterInternalEntities(getInternalEntities(self, agents, localUsers, entityGroups), query, filter),
    [agents, entityGroups, filter, localUsers, query, self],
  )
  const selectedId = selection?.kind === 'self' ? self.id : selection?.kind === 'entity' ? selection.entityId : undefined

  return (
    <aside className="ua-sidebar desktop-scrollbar">
      <section>
        <DirectoryToolbar
          count={entities.length}
          query={query}
          filter={filter}
          onQueryChange={setQuery}
          onFilterChange={setFilter}
          {...actions}
        />
        <div className="ua-entity-list">
          {entities.length === 0 && <p className="ua-directory-empty">{t('usersAgents.noMatch')}</p>}
          {entities.map((entity) => (
            <EntityCard
              key={entity.id}
              entity={entity}
              isActive={entity.id === selectedId}
              onClick={() => onSelect({ kind: 'entity', entityId: entity.id })}
            />
          ))}
        </div>
      </section>
      <ManagementNav selection={selection} onSelect={onSelect} />
    </aside>
  )
}
