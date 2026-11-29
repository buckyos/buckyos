import { useId, useState } from 'react'
import { Bot, Search, UserPlus } from 'lucide-react'
import { Tooltip } from '@mui/material'
import { useI18n } from '../../../../i18n/provider'
import { entityFilterOptions, type InternalEntityFilter } from '../shared/entityFilters'
import './directory.css'

export interface DirectoryActions {
  onAddUser?: () => void
  onAddAgent?: () => void
  canCreateAgents?: boolean
}

interface DirectoryToolbarProps extends DirectoryActions {
  count: number
  query: string
  filter: InternalEntityFilter
  onQueryChange: (query: string) => void
  onFilterChange: (filter: InternalEntityFilter) => void
}

export function DirectoryToolbar({
  count, query, filter, onQueryChange, onFilterChange,
  onAddUser, onAddAgent, canCreateAgents = true,
}: DirectoryToolbarProps) {
  const { t } = useI18n()
  const [expanded, setExpanded] = useState(false)
  const searchId = useId()
  const searchLabel = t('usersAgents.searchOrFilter')

  return (
    <>
      <div className="ua-directory-toolbar">
        <h2 className="ua-directory-heading">
          <span>{t('usersAgents.internalEntities')}</span>
          <span className="ua-directory-count">{count}</span>
        </h2>
        <div className="ua-directory-actions">
          <Tooltip title={searchLabel}>
            <button
              type="button"
              aria-label={searchLabel}
              aria-expanded={expanded}
              aria-controls={searchId}
              data-filtering={Boolean(query) || filter !== 'all' || undefined}
              onClick={() => setExpanded(!expanded)}
            >
              <Search size={15} />
            </button>
          </Tooltip>
          {onAddAgent && (
            <Tooltip title={t(canCreateAgents ? 'usersAgents.addAgent' : 'usersAgents.addAgent.limited')}>
              <button
                type="button"
                onClick={onAddAgent}
                aria-label={t('usersAgents.addAgent')}
                aria-disabled={!canCreateAgents || undefined}
                data-testid="users-agents-add-agent"
              >
                <Bot size={16} />
              </button>
            </Tooltip>
          )}
          {onAddUser && (
            <Tooltip title={t('usersAgents.addUser')}>
              <button type="button" onClick={onAddUser} aria-label={t('usersAgents.addUser')}>
                <UserPlus size={15} />
              </button>
            </Tooltip>
          )}
        </div>
      </div>
      <div id={searchId} hidden={!expanded} className="ua-directory-search">
        <label className="ua-directory-input">
          <Search size={14} aria-hidden="true" />
          <input
            type="search"
            aria-label={t('usersAgents.searchPlaceholder')}
            placeholder={t('usersAgents.searchPlaceholder')}
            value={query}
            onChange={(event) => onQueryChange(event.target.value)}
          />
        </label>
        <div className="ua-directory-filters">
          {entityFilterOptions.map((item) => (
            <button
              key={item.value}
              type="button"
              aria-pressed={filter === item.value}
              onClick={() => onFilterChange(item.value)}
            >
              {t(item.labelKey)}
            </button>
          ))}
        </div>
      </div>
    </>
  )
}
