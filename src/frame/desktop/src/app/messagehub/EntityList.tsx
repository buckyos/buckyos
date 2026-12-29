import { useMessageHubClock } from './store'
import { relativeActivity } from '../../components/conversation/model/activity'
import { useCallback, useContext, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties, type RefObject } from 'react'
import {
  ArrowLeft,
  BellOff,
  Check,
  ChevronRight,
  Pin,
  Plus,
  Search,
  X,
} from 'lucide-react'
import { useAppScrollContainer, useMobileBackHandler, useMobileHeader } from '../../desktop/windows/MobileNavContext'
import { useI18n } from '../../i18n/provider'
import type {
  Entity,
  EntityChildrenSection,
  EntityFilter,
  EntityType,
} from './types'
import { HubAvatar, ProfileAvatarButton } from './HubAvatar'
import { HubProfileContext } from './hubProfile'
import { UNASSIGNED_ENTITY_ID } from '@buckyos/desktop-shared/messagehub/projection'
import { EntityListHeader, type HeaderMenuItem, type HubIdentity } from './EntityListHeader'
import { hubButtonClass } from '../../components/conversation/DialogFocus'
import { INSET_TOP, useHubWindowMenu, useInsetBottom } from './phoneChrome'

/** Pin and mute apply to every session of the chosen entities. */
export type EntityPreferencePatch = { pinned: boolean } | { muted: boolean }

interface EntityListProps {
  entities: Entity[]
  selectedEntityId: string | null
  filter: EntityFilter
  searchQuery: string
  identity: HubIdentity
  /** Shown in place of the identity while the list is not in sync. */
  syncStatus?: string
  createItems: HeaderMenuItem[]
  moreItems: HeaderMenuItem[]
  /** Edit mode is offered only with this; absent for an observer. */
  onEntityPreferences?: (entityIds: string[], patch: EntityPreferencePatch) => Promise<void>
  /** Whether an entity has sessions that pin and mute can apply to. */
  isEditable?: (entity: Entity) => boolean
  enableDrilldownNavigation?: boolean
  useCompactInlineChildren?: boolean
  childNavigationTrigger?: 'row' | 'icon'
  drilldownPath?: string[]
  onDrilldownPathChange?: (path: string[]) => void
  onSelectEntity: (id: string) => void
  onFilterChange: (filter: EntityFilter) => void
  onSearchChange: (query: string) => void
  /** More sessions exist on the backend beyond the loaded page. */
  hasMore?: boolean
  onLoadMore?: () => Promise<void>
  /** Shown as the first row of the Groups filter. */
  onCreateGroup?: () => void
  /** The phone's layout: the title, search, filters and menus go to the host's title row (TODO.md T4.2). */
  phone?: boolean
}

const filters: { key: EntityFilter; labelKey: string }[] = [
  { key: 'all', labelKey: 'messagehub.filter.all' },
  { key: 'unread', labelKey: 'messagehub.filter.unread' },
  { key: 'people', labelKey: 'messagehub.filter.people' },
  { key: 'agents', labelKey: 'messagehub.filter.agents' },
  { key: 'groups', labelKey: 'messagehub.filter.groups' },
  { key: 'requests', labelKey: 'messagehub.filter.requests' },
]

const searchPlaceholderOf = (t: ReturnType<typeof useI18n>['t'], filter: EntityFilter) => {
  const label = t('messagehub.search', 'Search')
  const active = filters.find((item) => item.key === filter)
  return filter === 'all' || !active ? label : `${label} · ${t(active.labelKey, filter)}`
}

function entityMatchesFilter(entity: Entity, filter: EntityFilter): boolean {
  switch (filter) {
    case 'all': return true
    case 'unread': return entity.unreadCount > 0
    case 'pinned': return !!entity.isPinned
    case 'agents': return entity.type === 'agent'
    case 'groups': return entity.type === 'group'
    case 'people': return entity.type === 'person'
    case 'requests': return (entity.requestCount ?? 0) > 0 || (entity.children ?? []).some(child => (child.requestCount ?? 0) > 0)
  }
}

function entityMatchesSearch(entity: Entity, query: string): boolean {
  if (!query) return true
  const q = query.toLowerCase()
  return (
    entity.name.toLowerCase().includes(q) ||
    entity.id.toLowerCase().includes(q) ||
    (entity.lastMessage?.text.toLowerCase().includes(q) ?? false)
  )
}

function previewText(text: string): string {
  return text
    .replace(/^\s{0,3}(`{3,}|~{3,}).*$/gm, '')
    .replace(/^\s{0,3}(#{1,6}\s+|>\s?|[-*+]\s+|\d{1,9}[.)]\s+)/gm, '')
    .replace(/\[([^\]\n]+)\]\([^)\s]+\)/g, '$1')
    .replace(/\*\*|__|~~|`/g, '')
    .replace(/\s+/g, ' ')
    .trim()
}

function findEntityInTree(entities: Entity[], id: string): Entity | null {
  const queue = [...entities]

  while (queue.length > 0) {
    const current = queue.shift()
    if (!current) {
      continue
    }

    if (current.id === id) {
      return current
    }

    if (current.children?.length) {
      queue.push(...current.children)
    }
  }

  return null
}

function hasInlineChildren(entity: Entity): boolean {
  return Boolean(entity.children?.length) && entity.childrenMode !== 'drilldown'
}

function hasDrilldownChildren(entity: Entity): boolean {
  return Boolean(entity.children?.length) && entity.childrenMode === 'drilldown'
}

function EntityActivityTime({ time }: { time: number }) {
  const { t, locale } = useI18n()
  const now = useMessageHubClock()
  return <time title={time ? new Date(time).toLocaleString(locale) : undefined}>{relativeActivity(time, now, t('messagehub.now'), locale)}</time>
}

function getEntityTypeLabel(type: EntityType, t: (key: string, fallback: string) => string) {
  switch (type) {
    case 'agent':
      return t('messagehub.entityType.agent', 'Agent')
    case 'group':
      return t('messagehub.entityType.group', 'Group')
    case 'service':
      return t('messagehub.entityType.service', 'Service')
    default:
      return t('messagehub.entityType.person', 'Person')
  }
}

function getChildrenSections(entity: Entity, t: ReturnType<typeof useI18n>['t']): Array<EntityChildrenSection & { items: Entity[] }> {
  const children = entity.children ?? []
  if (children.length === 0) {
    return []
  }

  const childMap = new Map(children.map((child) => [child.id, child]))
  const configuredSections = (entity.childrenSections ?? []).map((section) => ({
    ...section,
    items: section.childIds
      .map((childId) => childMap.get(childId))
      .filter((child): child is Entity => Boolean(child)),
  }))

  const claimedIds = new Set(
    configuredSections.flatMap((section) => section.items.map((child) => child.id)),
  )
  const remainingChildren = children.filter((child) => !claimedIds.has(child.id))

  if (configuredSections.length === 0) {
    return [
      {
        id: `${entity.id}-children`,
        title: t('messagehub.entity.items'),
        childIds: children.map((child) => child.id),
        items: children,
      },
    ]
  }

  if (remainingChildren.length === 0) {
    return configuredSections
  }

  return [
    ...configuredSections,
    {
      id: `${entity.id}-more`,
      title: t('messagehub.entity.more'),
      childIds: remainingChildren.map((child) => child.id),
      items: remainingChildren,
    },
  ]
}

function countUnread(entities: Entity[]): number {
  return entities.reduce((total, entity) => total + entity.unreadCount, 0)
}

function InlineExpandIndicator({ isExpanded }: { isExpanded: boolean }) {
  return (
    <span
      className="pointer-events-none absolute top-1/2 block -translate-y-1/2 transition-transform duration-150"
      aria-hidden="true"
      style={{
        left: 'calc(0.375rem - 2px)',
        width: 0,
        height: 0,
        borderTop: '4px solid transparent',
        borderBottom: '4px solid transparent',
        borderLeft: '5px solid var(--cp-muted)',
        transform: `translateY(-50%) rotate(${isExpanded ? 90 : 0}deg)`,
        transformOrigin: '38% 50%',
      }}
    />
  )
}

function EntityAvatar({
  entity,
  size = 48,
}: {
  entity: Entity
  size?: number
}) {
  return <HubAvatar type={entity.type} name={entity.name} did={entity.id} avatar={entity.avatar} size={size} isOnline={entity.isOnline} systemNotify={entity.systemNotify} />
}

/** Name, flags and time over the last message and unread count. */
function EntityRowBody({ entity }: { entity: Entity }) {
  return (
    <>
      <div className="flex items-center justify-between gap-2">
        <div className="flex min-w-0 items-center gap-1.5">
          <span
            className="truncate text-[15px] font-medium"
            style={{ color: 'var(--cp-text)' }}
          >
            {entity.name}
          </span>
          {entity.isPinned ? (
            <Pin size={12} style={{ color: 'var(--cp-muted)' }} />
          ) : null}
          {entity.isMuted ? (
            <BellOff size={12} style={{ color: 'var(--cp-muted)' }} />
          ) : null}
        </div>
        <div className="flex flex-shrink-0 items-center gap-1.5">
          {entity.lastActiveAt ? (
            <span
              className="text-xs tabular-nums"
              style={{ color: 'var(--cp-muted)' }}
            >
              <EntityActivityTime time={entity.lastActiveAt} />
            </span>
          ) : null}
        </div>
      </div>
      {entity.lastMessage ? (
        <div className="mt-0.5 flex items-center justify-between gap-2">
          <p
            className="truncate text-[13px]"
            style={{ color: 'var(--cp-muted)' }}
          >
            {entity.lastMessage.senderName && entity.type !== 'person'
              ? `${entity.lastMessage.senderName}: `
              : ''}
            {previewText(entity.lastMessage.text)}
          </p>
          {entity.unreadCount > 0 ? (
            <span
              className="flex h-5 min-w-5 flex-shrink-0 items-center justify-center rounded-full px-1.5 text-[11px] font-semibold tabular-nums"
              style={{
                background: entity.isMuted
                  ? 'color-mix(in srgb, var(--cp-muted) 22%, transparent)'
                  : 'var(--cp-accent)',
                color: entity.isMuted ? 'var(--cp-muted)' : 'var(--cp-surface-opaque)',
              }}
            >
              {entity.unreadCount}
            </span>
          ) : null}
        </div>
      ) : null}
    </>
  )
}

/** A row in edit mode: the whole row toggles the entity's selection. */
function SelectableEntityItem({
  entity,
  isSelected,
  disabled,
  disabledTitle,
  onToggle,
}: {
  entity: Entity
  isSelected: boolean
  disabled: boolean
  disabledTitle: string
  onToggle: () => void
}) {
  return (
    <button
      type="button"
      onClick={onToggle}
      disabled={disabled}
      aria-pressed={isSelected}
      title={disabled ? disabledTitle : undefined}
      className="relative flex w-full items-center gap-2.5 px-3 py-2.5 text-left transition-colors disabled:opacity-50"
      style={{
        background: isSelected
          ? 'color-mix(in srgb, var(--cp-accent) 14%, transparent)'
          : 'transparent',
      }}
      data-testid="entity-select-row"
    >
      <span
        className="flex h-5 w-5 flex-shrink-0 items-center justify-center rounded-full border"
        style={isSelected
          ? { background: 'var(--cp-accent)', borderColor: 'var(--cp-accent)', color: 'var(--cp-surface-opaque)' }
          : { borderColor: 'color-mix(in srgb, var(--cp-muted) 70%, transparent)' }}
        aria-hidden
      >
        {isSelected ? <Check size={13} strokeWidth={3} /> : null}
      </span>
      <EntityAvatar entity={entity} />
      <div className="min-w-0 flex-1">
        <EntityRowBody entity={entity} />
      </div>
    </button>
  )
}

function TopLevelEntityItem({
  entity,
  isExpanded,
  isSelected,
  childNavigationTrigger,
  onSelect,
  onOpenChildren,
}: {
  entity: Entity
  isExpanded: boolean
  isSelected: boolean
  childNavigationTrigger: 'row' | 'icon'
  onSelect: () => void
  onOpenChildren: () => void
}) {
  const canOpenChildren = hasInlineChildren(entity) || hasDrilldownChildren(entity)
  const usesIconTrigger = canOpenChildren && childNavigationTrigger === 'icon'
  // The avatar is the entity's profile; the rest of the row still opens its conversation.
  const { openProfile } = useContext(HubProfileContext)
  const hasProfile = !!openProfile && !entity.systemNotify && entity.id !== UNASSIGNED_ENTITY_ID

  if (!usesIconTrigger && hasProfile) {
    return (
      <div
        className="relative flex w-full items-center gap-2.5 px-3 py-2.5 transition-colors"
        style={{
          background: isSelected
            ? 'color-mix(in srgb, var(--cp-accent) 14%, transparent)'
            : 'transparent',
        }}
      >
        {hasInlineChildren(entity) ? <InlineExpandIndicator isExpanded={isExpanded} /> : null}
        <ProfileAvatarButton did={entity.id} name={entity.name}>
          <EntityAvatar entity={entity} />
        </ProfileAvatarButton>
        <button
          type="button"
          onClick={onSelect}
          className="min-w-0 flex-1 text-left before:absolute before:inset-0 before:content-['']"
        >
          <EntityRowBody entity={entity} />
        </button>
      </div>
    )
  }

  if (!usesIconTrigger) {
    return (
      <button
        onClick={onSelect}
        className="relative flex w-full items-center gap-2.5 px-3 py-2.5 text-left transition-colors"
        style={{
          background: isSelected
            ? 'color-mix(in srgb, var(--cp-accent) 14%, transparent)'
            : 'transparent',
        }}
        type="button"
      >
        {hasInlineChildren(entity) ? <InlineExpandIndicator isExpanded={isExpanded} /> : null}
        <EntityAvatar entity={entity} />
        <div className="min-w-0 flex-1">
          <EntityRowBody entity={entity} />
        </div>
      </button>
    )
  }

  return (
    <div
      className="relative flex w-full items-center gap-2.5 px-3 py-2.5 transition-colors"
      style={{
        background: isSelected
          ? 'color-mix(in srgb, var(--cp-accent) 14%, transparent)'
          : 'transparent',
      }}
    >
      {hasInlineChildren(entity) ? <InlineExpandIndicator isExpanded={isExpanded} /> : null}
      {usesIconTrigger ? (
        <button
          type="button"
          onClick={onOpenChildren}
          className="flex min-w-0 flex-shrink-0 items-center"
          aria-label={entity.name}
        >
          <EntityAvatar entity={entity} />
        </button>
      ) : (
        <EntityAvatar entity={entity} />
      )}
      <button
        type="button"
        onClick={onSelect}
        className="min-w-0 flex-1 text-left"
      >
        <EntityRowBody entity={entity} />
      </button>
    </div>
  )
}

function InlineChildItem({
  entity,
  isSelected,
  onSelect,
}: {
  entity: Entity
  isSelected: boolean
  onSelect: () => void
}) {
  return (
    <button
      onClick={onSelect}
      className="flex w-full items-center gap-2.5 px-4 py-1.5 text-left transition-colors"
      style={{
        background: isSelected
          ? 'color-mix(in srgb, var(--cp-accent) 11%, transparent)'
          : 'transparent',
      }}
      type="button"
    >
      <EntityAvatar entity={entity} size={30} />
      <span
        className="min-w-0 flex-1 truncate text-[13px] font-medium"
        style={{ color: 'var(--cp-text)' }}
      >
        {entity.name}
      </span>
      {entity.unreadCount > 0 ? (
        <span
          className="flex h-5 min-w-5 flex-shrink-0 items-center justify-center rounded-full px-1.5 text-[11px] font-medium tabular-nums"
          style={{
            background: 'color-mix(in srgb, var(--cp-accent) 16%, transparent)',
            color: 'var(--cp-accent)',
          }}
        >
          {entity.unreadCount}
        </span>
      ) : null}
    </button>
  )
}

/** A count in the drill-down summary line: the label muted, the figure in text colour. */
function SummaryCount({
  label,
  value,
}: {
  label: string
  value: number
}) {
  return (
    <span className="whitespace-nowrap">
      {label}{' '}
      <span className="tabular-nums" style={{ color: 'var(--cp-text)' }}>{value}</span>
    </span>
  )
}

function DrilldownEntityRow({
  entity,
  isSelected,
  onSelect,
  typeLabel,
}: {
  entity: Entity
  isSelected: boolean
  onSelect: () => void
  typeLabel: string
}) {
  const metaText = <EntityActivityTime time={entity.lastActiveAt} />

  return (
    <button
      onClick={onSelect}
      className="flex min-h-11 w-full items-center gap-3 rounded-lg px-3 py-1 text-left transition-colors hover:bg-[color:color-mix(in_srgb,var(--cp-text)_5%,transparent)]"
      style={{
        background: isSelected
          ? 'color-mix(in srgb, var(--cp-accent) 12%, transparent)'
          : undefined,
      }}
      type="button"
    >
      <EntityAvatar entity={entity} size={32} />
      <div className="min-w-0 flex-1">
        <div className="flex items-center gap-2">
          <span
            className="truncate text-sm font-medium"
            style={{ color: 'var(--cp-text)' }}
          >
            {entity.name}
          </span>
          <span
            className="shrink-0 text-xs"
            style={{ color: 'var(--cp-muted)' }}
          >
            {typeLabel}
          </span>
        </div>
      </div>
      <div className="flex flex-shrink-0 items-center gap-2">
        {metaText ? (
          <span
            className="text-xs tabular-nums"
            style={{ color: 'var(--cp-muted)' }}
          >
            {metaText}
          </span>
        ) : null}
        {entity.unreadCount > 0 ? (
          <span
            className="flex h-5 min-w-5 items-center justify-center rounded-full px-1.5 text-[11px] font-medium tabular-nums"
            style={{
              background: 'color-mix(in srgb, var(--cp-accent) 16%, transparent)',
              color: 'var(--cp-accent)',
            }}
          >
            {entity.unreadCount}
          </span>
        ) : null}
        <ChevronRight size={16} style={{ color: 'var(--cp-muted)' }} />
      </div>
    </button>
  )
}

function FilterStrip({
  filter,
  onFilterChange,
  searchQuery,
  onSearchChange,
}: {
  filter: EntityFilter
  onFilterChange: (filter: EntityFilter) => void
  searchQuery: string
  onSearchChange: (query: string) => void
}) {
  const { t } = useI18n()
  const [searchOpen, setSearchOpen] = useState(false)
  const searching = searchOpen || searchQuery !== ''
  const searchInputRef = useRef<HTMLInputElement>(null)
  const searchToggleRef = useRef<HTMLButtonElement>(null)
  const closeSearch = () => {
    onSearchChange('')
    setSearchOpen(false)
    requestAnimationFrame(() => searchToggleRef.current?.focus())
  }
  const searchLabel = t('messagehub.search', 'Search')
  const searchPlaceholder = searchPlaceholderOf(t, filter)

  useEffect(() => {
    if (searchOpen) searchInputRef.current?.focus()
  }, [searchOpen])

  const stripRef = useRef<HTMLDivElement>(null)
  const [fade, setFade] = useState<'none' | 'left' | 'right' | 'both'>('none')
  const updateFade = useCallback(() => {
    const strip = stripRef.current
    if (!strip) return
    const left = strip.scrollLeft > 1
    const right = strip.scrollLeft + strip.clientWidth < strip.scrollWidth - 1
    setFade(left && right ? 'both' : left ? 'left' : right ? 'right' : 'none')
  }, [])

  useLayoutEffect(() => {
    const strip = stripRef.current
    if (!strip) return
    updateFade()
    const observer = new ResizeObserver(updateFade)
    observer.observe(strip)
    return () => observer.disconnect()
  }, [updateFade])

  useEffect(() => {
    const strip = stripRef.current
    const chip = strip?.querySelector<HTMLElement>('[aria-pressed="true"]')
    if (!strip || !chip) return
    const box = strip.getBoundingClientRect()
    const item = chip.getBoundingClientRect()
    const margin = 36
    if (item.left < box.left + margin) strip.scrollBy({ left: item.left - box.left - margin, behavior: 'smooth' })
    else if (item.right > box.right - margin) strip.scrollBy({ left: item.right - box.right + margin, behavior: 'smooth' })
  }, [filter])

  return (
    <div data-testid="entity-filters" className="flex items-center pl-3">
      {searching ? (
        <div className="flex min-h-11 min-w-0 flex-1 items-center pl-1 pr-3 md:min-h-9">
          <div
            className="flex h-8 min-w-0 flex-1 items-center gap-2 rounded-full pl-3 pr-0.5"
            style={{ background: 'color-mix(in srgb, var(--cp-text) 6%, transparent)' }}
          >
            <Search size={15} className="shrink-0" style={{ color: 'var(--cp-muted)' }} aria-hidden />
            <input
              ref={searchInputRef}
              type="search"
              value={searchQuery}
              onChange={(event) => onSearchChange(event.target.value)}
              onFocus={() => setSearchOpen(true)}
              onBlur={() => { if (searchQuery === '') setSearchOpen(false) }}
              onKeyDown={(event) => {
                if (event.key === 'Escape') {
                  event.preventDefault()
                  event.stopPropagation()
                  closeSearch()
                }
              }}
              placeholder={searchPlaceholder}
              aria-label={searchLabel}
              className="min-w-0 flex-1 border-none bg-transparent text-sm outline-none [&::-webkit-search-cancel-button]:hidden"
              style={{ color: 'var(--cp-text)' }}
              data-testid="entity-search-input"
            />
            <button
              type="button"
              onClick={closeSearch}
              aria-label={t('messagehub.search.close', 'Close search')}
              title={t('messagehub.search.close', 'Close search')}
              className="flex h-7 w-7 shrink-0 items-center justify-center rounded-full text-[color:var(--cp-muted)] transition-colors hover:text-[color:var(--cp-text)]"
              data-testid="entity-search-close"
            >
              <X size={15} />
            </button>
          </div>
        </div>
      ) : (
        <button
          ref={searchToggleRef}
          type="button"
          onClick={() => setSearchOpen(true)}
          aria-label={searchLabel}
          title={searchLabel}
          className="flex min-h-11 min-w-11 shrink-0 items-center justify-center px-1 md:min-h-9"
          data-testid="entity-search-toggle"
        >
          <span
            className="flex h-7 w-7 items-center justify-center rounded-full transition-colors"
            style={{ background: 'color-mix(in srgb, var(--cp-text) 6%, transparent)', color: 'var(--cp-muted)' }}
          >
            <Search size={15} />
          </span>
        </button>
      )}
      <div
        ref={stripRef}
        onScroll={updateFade}
        data-fade={fade}
        className={`mh-filter-strip min-w-0 flex-1 items-center overflow-x-auto pr-3 ${searching ? 'hidden' : 'flex'}`}
      >
        {filters.map((item) => (
          <button
            key={item.key}
            onClick={() => onFilterChange(item.key)}
            aria-pressed={filter === item.key}
            className="flex min-h-11 min-w-11 shrink-0 items-center justify-center px-1 md:min-h-9"
            type="button"
          >
            <span
              className="whitespace-nowrap rounded-full px-3 py-1 text-[13px] font-medium leading-5 transition-colors"
              style={{
                background:
                  filter === item.key
                    ? 'var(--cp-text)'
                    : 'color-mix(in srgb, var(--cp-text) 6%, transparent)',
                color: filter === item.key ? 'var(--cp-surface-opaque)' : 'var(--cp-muted)',
              }}
            >
              {t(item.labelKey, item.key)}
            </span>
          </button>
        ))}
      </div>
    </div>
  )
}

function DrilldownPanel({
  entity,
  selectedEntityId,
  onSelectEntity,
  scrollRef,
  style,
}: {
  entity: Entity
  selectedEntityId: string | null
  onSelectEntity: (id: string) => void
  scrollRef?: RefObject<HTMLDivElement | null>
  style?: CSSProperties
}) {
  const { t } = useI18n()
  const sections = getChildrenSections(entity, t)
  const children = entity.children ?? []
  const unreadTotal = countUnread(children)

  return (
    <div ref={scrollRef} className="flex-1 overflow-y-auto px-4 pb-4 shell-scrollbar" style={style}>
      <section className="pt-2">
        <div className="flex items-start gap-3">
          <EntityAvatar entity={entity} size={40} />
          <div className="min-w-0 flex-1">
            <div className="flex items-baseline gap-2">
              <h2
                className="truncate text-base font-medium"
                style={{ color: 'var(--cp-text)' }}
              >
                {entity.name}
              </h2>
              {entity.statusText ? (
                <span
                  className="shrink-0 text-xs"
                  style={{ color: 'var(--cp-muted)' }}
                >
                  {entity.statusText}
                </span>
              ) : null}
            </div>
            <p
              className="mt-1 text-[13px] leading-5"
              style={{ color: 'var(--cp-muted)' }}
            >
              {entity.drilldownDescription
                ?? entity.lastMessage?.text
                ?? entity.statusText}
            </p>
            <p
              className="mt-2 flex flex-wrap gap-x-3 gap-y-1 text-xs"
              style={{ color: 'var(--cp-muted)' }}
            >
              <SummaryCount label={t('messagehub.drilldownItems', 'Items')} value={children.length} />
              <SummaryCount label={t('messagehub.drilldownSections', 'Sections')} value={sections.length} />
              {unreadTotal > 0 ? (
                <SummaryCount label={t('messagehub.filter.unread', 'Unread')} value={unreadTotal} />
              ) : null}
            </p>
          </div>
        </div>
      </section>

      <div className="mt-6 space-y-6">
        {sections.map((section) => (
          <section key={section.id}>
            <div className="mb-2 px-1">
              <div className="flex items-baseline justify-between gap-3">
                <h3
                  className="text-[13px] font-medium"
                  style={{ color: 'var(--cp-muted)' }}
                >
                  {section.title}
                </h3>
                <span
                  className="text-xs tabular-nums"
                  style={{ color: 'var(--cp-muted)' }}
                >
                  {section.items.length}
                </span>
              </div>
              {section.description ? (
                <p
                  className="mt-1 text-xs leading-5"
                  style={{ color: 'var(--cp-muted)' }}
                >
                  {section.description}
                </p>
              ) : null}
            </div>
            <div
              className="rounded-xl p-1"
              style={{
                background: 'var(--cp-surface-opaque)',
                border: '1px solid var(--cp-border)',
              }}
            >
              {section.items.map((child) => (
                <DrilldownEntityRow
                  key={child.id}
                  entity={child}
                  isSelected={selectedEntityId === child.id}
                  onSelect={() => onSelectEntity(child.id)}
                  typeLabel={getEntityTypeLabel(child.type, t)}
                />
              ))}
            </div>
          </section>
        ))}
      </div>
    </div>
  )
}

export function EntityList({
  entities,
  selectedEntityId,
  filter,
  searchQuery,
  identity,
  syncStatus,
  createItems,
  moreItems,
  onEntityPreferences,
  isEditable = () => true,
  enableDrilldownNavigation = true,
  useCompactInlineChildren = true,
  childNavigationTrigger = 'row',
  drilldownPath,
  onDrilldownPathChange,
  onSelectEntity,
  onFilterChange,
  onSearchChange,
  hasMore = false,
  onLoadMore,
  onCreateGroup,
  phone = false,
}: EntityListProps) {
  const { t } = useI18n()
  const [loadingMore, setLoadingMore] = useState(false)
  const [expandedGroups, setExpandedGroups] = useState<Set<string>>(new Set())
  const [internalDrilldownPath, setInternalDrilldownPath] = useState<string[]>([])
  const resolvedDrilldownPath = drilldownPath ?? internalDrilldownPath
  const [editing, setEditing] = useState(false)
  const [editSelection, setEditSelection] = useState<Set<string>>(new Set())
  const [editPending, setEditPending] = useState(false)
  const [editFailed, setEditFailed] = useState(false)
  const isEditing = editing && Boolean(onEntityPreferences)
  const editTargets = isEditing ? entities.filter(entity => editSelection.has(entity.id) && isEditable(entity)) : []
  const unreadTotal = entities.reduce((total, entity) => total + (entity.isMuted ? 0 : entity.unreadCount), 0)

  const setDrilldownPath = (next: string[] | ((prev: string[]) => string[])) => {
    const current = resolvedDrilldownPath
    const value = typeof next === 'function'
      ? next(current)
      : next

    if (drilldownPath === undefined) {
      setInternalDrilldownPath(value)
    }

    onDrilldownPathChange?.(value)
  }

  const filtered = entities
    .filter((entity) => entityMatchesFilter(entity, filter))
    .filter((entity) => entityMatchesSearch(entity, searchQuery))

  const drilldownEntities = useMemo(
    () => resolvedDrilldownPath
      .map((entityId) => findEntityInTree(entities, entityId))
      .filter((entity): entity is Entity => Boolean(entity)),
    [resolvedDrilldownPath, entities],
  )
  const drilldownEntity = drilldownEntities.at(-1) ?? null

  const toggleInlineGroup = (id: string) => {
    setExpandedGroups((prev) => {
      const next = new Set(prev)
      if (next.has(id)) {
        next.delete(id)
      } else {
        next.add(id)
      }
      return next
    })
  }

  const handleEntitySelect = (entity: Entity) => {
    onSelectEntity(entity.id)

    if (enableDrilldownNavigation && hasDrilldownChildren(entity)) {
      setDrilldownPath((prev) => (
        prev.at(-1) === entity.id ? prev : [...prev, entity.id]
      ))
      return
    }

    if (hasInlineChildren(entity) || hasDrilldownChildren(entity)) {
      toggleInlineGroup(entity.id)
    }
  }

  const breadcrumbLabel = drilldownEntities.map((entity) => entity.name).join(' / ')

  const stopEditing = () => {
    setEditing(false)
    setEditSelection(new Set())
    setEditFailed(false)
  }
  const toggleEditing = () => {
    if (isEditing) {
      stopEditing()
      return
    }
    setDrilldownPath([])
    setEditing(true)
  }
  const toggleEditSelection = (id: string) => {
    setEditFailed(false)
    setEditSelection((prev) => {
      const next = new Set(prev)
      if (next.has(id)) next.delete(id)
      else next.add(id)
      return next
    })
  }
  const applyEdit = (patch: EntityPreferencePatch) => {
    if (!onEntityPreferences || editPending || editTargets.length === 0) return
    setEditPending(true)
    setEditFailed(false)
    void onEntityPreferences(editTargets.map(entity => entity.id), patch)
      .then(stopEditing, () => setEditFailed(true))
      .finally(() => setEditPending(false))
  }
  const allPinned = editTargets.length > 0 && editTargets.every(entity => entity.isPinned)
  const allMuted = editTargets.length > 0 && editTargets.every(entity => entity.isMuted)

  // A phone: the host's title row holds the title (the filter, when it is not All), the unread count, the search, the
  // filters (in the title's menu) and the menus; Back leaves edit mode or the drill-down.
  const drilling = enableDrilldownNavigation && drilldownEntity !== null && !isEditing
  const insetBottom = useInsetBottom()
  const scrollRef = useRef<HTMLDivElement>(null)
  useAppScrollContainer(phone ? scrollRef : null)
  useMobileHeader(!phone ? null : isEditing ? {
    title: editTargets.length > 0 ? t('messagehub.header.selected', undefined, { count: editTargets.length }) : t('messagehub.header.selectChats'),
    subtitle: null,
    title_menu: [],
    search: null,
    second_row: null,
  } : drilling ? {
    title: drilldownEntity.name,
    subtitle: drilldownEntities.length > 1 ? drilldownEntities.slice(0, -1).map((entity) => entity.name).join(' / ') : null,
    title_menu: [],
    search: null,
    second_row: null,
  } : {
    title: filter === 'all' ? t('messagehub.mobile.title', 'Messages') : t(filters.find((item) => item.key === filter)?.labelKey ?? '', filter),
    subtitle: syncStatus ?? (unreadTotal > 0 ? t('messagehub.header.unread', undefined, { count: unreadTotal }) : null),
    title_menu: filters.map((item) => ({ id: item.key, label: t(item.labelKey, item.key), active: filter === item.key })),
    search: { placeholder: searchPlaceholderOf(t, filter), value: searchQuery },
    second_row: null,
  }, (event) => {
    if (event.kind === 'search') onSearchChange(event.value ?? '')
    else if (event.kind === 'title' && filters.some((item) => item.key === event.id)) onFilterChange(event.id as EntityFilter)
  })
  useMobileBackHandler(!phone ? null : isEditing ? stopEditing : drilling ? () => setDrilldownPath((prev) => prev.slice(0, -1)) : null)
  useHubWindowMenu(!phone || drilling ? [] : [
    ...(onEntityPreferences ? [{ key: 'edit', label: t(isEditing ? 'messagehub.header.done' : 'messagehub.header.edit'), icon: null, menuIcon: isEditing ? 'check' : 'select', onSelect: toggleEditing }] : []),
    ...(isEditing ? [] : [...createItems, ...moreItems]),
  ])
  const phoneTop: CSSProperties | undefined = phone ? { paddingTop: `calc(${INSET_TOP} + 4px)` } : undefined

  return (
    <div
      className="flex h-full flex-col"
      style={{ background: 'var(--cp-surface)' }}
      onKeyDown={(event) => {
        if (isEditing && event.key === 'Escape' && !event.defaultPrevented) {
          event.preventDefault()
          stopEditing()
        }
      }}
    >
      {phone ? null : <div className="px-4 pt-4">
        <EntityListHeader
          identity={identity}
          unreadTotal={unreadTotal}
          status={syncStatus}
          editing={isEditing}
          selectedCount={editTargets.length}
          canEdit={Boolean(onEntityPreferences)}
          onToggleEditing={toggleEditing}
          createItems={createItems}
          moreItems={moreItems}
        />

        {enableDrilldownNavigation && drilldownEntity && !isEditing ? (
          <div className="flex items-center gap-2 pb-2">
            <button
              type="button"
              onClick={() => setDrilldownPath((prev) => prev.slice(0, -1))}
              className="-ml-2 flex h-9 items-center gap-1.5 rounded-lg px-2 text-sm font-medium transition-colors hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)]"
              style={{ color: 'var(--cp-text)' }}
            >
              <ArrowLeft size={16} style={{ color: 'var(--cp-muted)' }} />
              {t('messagehub.backToEntities', 'Back to entities')}
            </button>
            <span
              className="min-w-0 truncate text-xs"
              style={{ color: 'var(--cp-muted)' }}
            >
              {breadcrumbLabel}
            </span>
          </div>
        ) : null}
      </div>}

      {enableDrilldownNavigation && drilldownEntity && !isEditing ? (
        <DrilldownPanel
          entity={drilldownEntity}
          selectedEntityId={selectedEntityId}
          onSelectEntity={onSelectEntity}
          scrollRef={scrollRef}
          style={phone ? { ...phoneTop, paddingBottom: `calc(${insetBottom} + 16px)` } : undefined}
        />
      ) : (
        <>
          {phone ? null : <FilterStrip filter={filter} onFilterChange={onFilterChange} searchQuery={searchQuery} onSearchChange={onSearchChange} />}

          <div
            ref={scrollRef}
            className="flex-1 overflow-y-auto pb-2 pt-1 shell-scrollbar"
            style={phone ? { ...phoneTop, paddingBottom: isEditing ? undefined : `calc(${insetBottom} + 8px)` } : undefined}
            data-testid="entity-list-scroller"
          >
            {filter === 'groups' && onCreateGroup && !isEditing ? (
              <button
                type="button"
                onClick={onCreateGroup}
                className="mb-1 flex w-full items-center gap-2.5 px-3 py-2.5 text-left"
                data-testid="entity-list-create-group"
              >
                <span
                  className="flex h-12 w-12 flex-shrink-0 items-center justify-center rounded-full border border-dashed"
                  style={{ borderColor: 'color-mix(in srgb, var(--cp-accent) 55%, transparent)', color: 'var(--cp-accent)' }}
                  aria-hidden
                >
                  <Plus size={20} />
                </span>
                <span className="min-w-0 flex-1">
                  <span className="block truncate text-[15px] font-medium" style={{ color: 'var(--cp-accent)' }}>{t('messagehub.group.create', 'New group')}</span>
                  <span className="block truncate text-[13px]" style={{ color: 'var(--cp-muted)' }}>{t('messagehub.group.createHint', 'Pick contacts and start a group chat')}</span>
                </span>
              </button>
            ) : null}
            {filtered.length === 0 ? (
              <div className="flex h-32 items-center justify-center" role="status">
                <p className="text-sm" style={{ color: 'var(--cp-muted)' }}>
                  {t(searchQuery ? 'messagehub.noSearchResults' : filter === 'unread' ? 'messagehub.noUnread' : filter === 'requests' ? 'messagehub.noRequests' : 'messagehub.noResults')}
                </p>
              </div>
            ) : isEditing ? (
              filtered.map((entity) => (
                <div key={entity.id} className="mb-1">
                  <SelectableEntityItem
                    entity={entity}
                    isSelected={editSelection.has(entity.id) && isEditable(entity)}
                    disabled={!isEditable(entity)}
                    disabledTitle={t('messagehub.edit.noSession')}
                    onToggle={() => toggleEditSelection(entity.id)}
                  />
                </div>
              ))
            ) : (
              filtered.map((entity) => {
                const isExpanded = expandedGroups.has(entity.id)

                return (
                  <div key={entity.id} className="mb-1">
                    <TopLevelEntityItem
                      entity={entity}
                      isExpanded={isExpanded}
                      isSelected={selectedEntityId === entity.id}
                      childNavigationTrigger={childNavigationTrigger}
                      onSelect={() => (
                        childNavigationTrigger === 'icon' && hasDrilldownChildren(entity)
                          ? (enableDrilldownNavigation
                            ? setDrilldownPath((prev) => (
                              prev.at(-1) === entity.id ? prev : [...prev, entity.id]
                            ))
                            : onSelectEntity(entity.id))
                          : childNavigationTrigger === 'icon'
                          ? (setDrilldownPath([]), onSelectEntity(entity.id))
                          : handleEntitySelect(entity)
                      )}
                      onOpenChildren={() => {
                        if (childNavigationTrigger === 'icon') {
                          if (enableDrilldownNavigation && hasDrilldownChildren(entity)) {
                            setDrilldownPath((prev) => (
                              prev.at(-1) === entity.id ? prev : [...prev, entity.id]
                            ))
                          } else if (hasInlineChildren(entity) || hasDrilldownChildren(entity)) {
                            toggleInlineGroup(entity.id)
                          }
                          return
                        }

                        handleEntitySelect(entity)
                      }}
                    />

                    {hasInlineChildren(entity) && isExpanded ? (
                      <div
                        className="ml-7 mt-1 border-l pl-2"
                        style={{
                          borderColor: 'color-mix(in srgb, var(--cp-border) 90%, transparent)',
                        }}
                      >
                        {entity.children?.map((child) => (
                          useCompactInlineChildren ? (
                            <InlineChildItem
                              key={child.id}
                              entity={child}
                              isSelected={selectedEntityId === child.id}
                              onSelect={() => onSelectEntity(child.id)}
                            />
                          ) : (
                            <TopLevelEntityItem
                              key={child.id}
                              entity={child}
                              isExpanded={false}
                              isSelected={selectedEntityId === child.id}
                              childNavigationTrigger="row"
                              onSelect={() => onSelectEntity(child.id)}
                              onOpenChildren={() => onSelectEntity(child.id)}
                            />
                          )
                        ))}
                      </div>
                    ) : null}
                  </div>
                )
              })
            )}
            {hasMore && onLoadMore ? (
              <div className="px-4 py-2">
                <button
                  type="button"
                  disabled={loadingMore}
                  className="min-h-11 w-full rounded-lg border border-[color:var(--cp-border)] text-sm disabled:opacity-40"
                  data-testid="entity-load-more"
                  onClick={() => { setLoadingMore(true); void onLoadMore().catch(error => console.warn('MessageHub load more failed.', error)).finally(() => setLoadingMore(false)) }}
                >
                  {t('messagehub.loadMore', 'Load more')}
                </button>
              </div>
            ) : null}
          </div>
          {isEditing ? (
            <div
              className="flex flex-shrink-0 flex-col gap-2 border-t px-4 py-3"
              style={{ borderColor: 'var(--cp-border)', paddingBottom: phone ? `calc(${insetBottom} + 12px)` : undefined }}
              role="toolbar"
              aria-label={t('messagehub.header.edit')}
              data-testid="entity-edit-actions"
            >
              {editFailed ? <p role="alert" className="text-xs" style={{ color: 'var(--cp-danger)' }}>{t('messagehub.edit.failed')}</p> : null}
              <div className="flex gap-2">
                <button
                  type="button"
                  className={`${hubButtonClass} flex flex-1 items-center justify-center gap-1.5`}
                  disabled={editTargets.length === 0 || editPending}
                  onClick={() => applyEdit({ pinned: !allPinned })}
                >
                  <Pin size={15} />
                  {t(allPinned ? 'messagehub.edit.unpin' : 'messagehub.pin')}
                </button>
                <button
                  type="button"
                  className={`${hubButtonClass} flex flex-1 items-center justify-center gap-1.5`}
                  disabled={editTargets.length === 0 || editPending}
                  onClick={() => applyEdit({ muted: !allMuted })}
                >
                  <BellOff size={15} />
                  {t(allMuted ? 'messagehub.edit.unmute' : 'messagehub.mute')}
                </button>
              </div>
            </div>
          ) : null}
        </>
      )}
    </div>
  )
}
