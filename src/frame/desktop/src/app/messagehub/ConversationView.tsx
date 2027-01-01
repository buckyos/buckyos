import {
  Bell,
  BellOff,
  Eraser,
  Info,
  Menu,
  MoreVertical,
  Pencil,
  Plus,
} from 'lucide-react'
import { useRef, useState, type ReactNode } from 'react'
import { notifyCategoryFromSessionId } from 'buckyos'
import { badgeLabel } from '@buckyos/desktop-shared/activity/model'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useAppScrollContainer, useMobileHeader } from '../../desktop/windows/MobileNavContext'
import { useI18n } from '../../i18n/provider'
import { ConversationSurface, type ConversationHeaderControls } from '../../components/conversation/ConversationSurface'
import type { ConversationHostActions } from '../../components/conversation/messageActions'
import { useNotifyFilteredReader, useNotifyPendingCount } from './notify'
import { NOTIFY_FILTERS, type NotifyFilter } from './notify/model'
import type { Entity, GroupInviteAction, Session, MessageHubContext } from './types'
import { useMessageHubRuntime, useMessageHubStore } from './store'
import { useMessageHubConversationSource } from './conversationSource'
import { RequestBanner } from './RelationPanel'
import { HubAvatar } from './HubAvatar'
import { HeaderMenu, type HeaderMenuItem } from './EntityListHeader'
import { INSET_TOP, useHubWindowMenu, useInsetBottom } from './phoneChrome'

interface ConversationViewProps extends ConversationHostActions {
  entity: Entity
  session: Session | null
  context: MessageHubContext
  /** The write confirmation of a tunnel session, and whether the session's binding is confirmed. */
  confirmation?: string
  confirmed?: boolean
  onOpenSessionSidebar: () => void
  onOpenDetails: () => void
  title?: string
  onOpenSessionDetails?: () => void
  groupInvite?: GroupInviteAction
  creationReason?: string
  /** The session's notifications are muted for the owner. */
  muted?: boolean
  /** The session menu's mute / unmute; without it the entry is not offered. */
  onToggleMute?: () => void
  /** The session menu's "Clear history" (the host confirms); without it the entry is not offered. */
  onClearHistory?: () => void
  /** Which session opens is still being resolved. */
  defaultSessionPending?: boolean
  defaultSessionError?: boolean
  /** Texts carried out as commands instead of being sent. */
  commands?: Record<string, () => void>
  onRetryDefaultSession?: () => void
  /** A message of the composer was sent in this session. */
  onSent?: (sessionId: string) => void
  leadingPane?: ReactNode
  isSessionSidebarOpen?: boolean
  /** Unread messages of the entity's other sessions, shown on the session list button. */
  otherSessionsUnread?: number
  /** Extra content of the session panel, shown when it is expanded (host-defined). */
  sessionPanelDetails?: ReactNode
  /** ObjId of a message to bring into view (a deep link, or the message whose details are open). */
  focusMessageId?: string | null
  /**
   * The conversation is with one of the viewer's own Agents: its header opens
   * the Agent panel (`open`: the panel is showing; the Info button toggles
   * it), the viewer controls the Agent's Turns, and nothing is sent while
   * the Agent handles the message in front.
   */
  agentPanel?: { open: boolean; onToggle: () => void }
  /** Why nothing may be sent right now, in words (the conversation is being archived). */
  sendBlockedReason?: string
  /** The phone's layout: no header of its own; the peer, the session list button, the menu and the notification
   * filters go to the host's title row (TODO.md T4.2). */
  phone?: boolean
  /** A details page lies over the conversation (phone): the title row keeps only the peer's name. */
  covered?: boolean
}

/** MessageHub's conversation: its header (entity, sessions, search, Agent panel, ⋮ menu) around the conversation
 * component; on a phone the host's title row in place of the header. */
export function ConversationView({
  entity,
  session,
  context,
  confirmation,
  confirmed,
  onOpenSessionSidebar,
  onOpenDetails,
  groupInvite,
  title = session?.title ?? '', onOpenSessionDetails, creationReason, muted = false, onToggleMute, onClearHistory, defaultSessionPending = false, defaultSessionError, onRetryDefaultSession, onSent, commands,
  leadingPane = null,
  isSessionSidebarOpen = false,
  otherSessionsUnread = 0,
  sessionPanelDetails,
  focusMessageId = null,
  agentPanel,
  sendBlockedReason,
  onOpenMessage,
  onForward,
  onOpenEntity,
  onOpenProfile,
  phone = false,
  covered = false,
}: ConversationViewProps) {
  const { t } = useI18n()
  const store = useMessageHubStore()
  useMessageHubRuntime()
  const source = useMessageHubConversationSource({ context, entityId: entity.id, session, confirmation, confirmed, creationReason, onSent })
  const ownerStatus = store.ownerStatus(context)
  const refreshing = ownerStatus.phase === 'ready' && ownerStatus.refreshing
  const requestCount = session?.requestCount ?? 0
  // A notification session (`sysnotify:*`) is not a conversation: its cards are filtered, never answered by typing.
  const notifyCategory = session ? notifyCategoryFromSessionId(session.id) : undefined
  const [notifyFilter, setNotifyFilter] = useState<NotifyFilter>('all')
  const notifyReader = useNotifyFilteredReader(source.reader, notifyCategory ? notifyFilter : 'all')
  const pendingCount = useNotifyPendingCount(notifyCategory, source.reader.timeline)
  const subtitle = session ? [...new Set([title, session.binding.kind === 'tunnel' ? session.binding.connectionName : ''])].filter(Boolean).join(' · ') : defaultSessionPending ? '' : t('messagehub.noSessions')
  const isOwner = context.mode === 'self' && context.ownerDid === context.viewerDid
  const inviteLabel = t('messagehub.group.inviteMembers')
  const mutedMark = muted ? <BellOff size={13} className="shrink-0 text-[color:var(--cp-muted)]" role="img" aria-label={t('messagehub.sessionMenu.muted')} data-testid="session-muted" /> : null
  const menuItems: HeaderMenuItem[] = session ? [
    { key: 'edit-info', label: t('messagehub.sessionMenu.editInfo'), icon: <Pencil size={16} />, onSelect: () => onOpenSessionDetails?.(), disabled: !onOpenSessionDetails, testId: 'session-menu-edit-info' },
    ...(onToggleMute ? [{ key: 'mute', label: t(muted ? 'messagehub.unmute' : 'messagehub.mute'), icon: muted ? <Bell size={16} /> : <BellOff size={16} />, onSelect: onToggleMute, disabled: !isOwner, testId: 'session-menu-mute' }] : []),
    ...(onClearHistory && !notifyCategory ? [{ key: 'clear-history', label: t('messagehub.sessionMenu.clearHistory'), icon: <Eraser size={16} />, onSelect: onClearHistory, disabled: !isOwner || source.reader.totalCount === 0, danger: true, testId: 'session-menu-clear-history' }] : []),
  ] : []

  // A phone: the title row holds the peer's name and the first line of the status, the session list button and the
  // menu; the title itself is not a button there, so the details (the Agent panel) open from the menu.
  const insetBottom = useInsetBottom()
  // The history runs under the title row (its glass shows it through) and is the main scroller: the row's fade
  // follows it. In a notification session the page, which does not scroll, is the main scroller; its filters are in
  // the title's menu. The search's query is typed in the row; the surface steps through the matches.
  const pageRef = useRef<HTMLDivElement>(null)
  const [scroller, setScroller] = useState<HTMLDivElement | null>(null)
  useAppScrollContainer(!phone ? null : notifyCategory ? pageRef : scroller)
  const [searchQuery, setSearchQuery] = useState('')
  const searchable = phone && !covered && !notifyCategory && Boolean(session)
  useMobileHeader(!phone ? null : {
    title: entity.name,
    subtitle: covered ? null : [notifyCategory && notifyFilter !== 'all' ? t(`messagehub.notify.filter.${notifyFilter}`) : '', subtitle, muted ? t('messagehub.sessionMenu.muted') : ''].filter(Boolean).join(' · ') || null,
    title_menu: !covered && notifyCategory ? NOTIFY_FILTERS.map(value => ({ id: value, label: t(`messagehub.notify.filter.${value}`) + (value === 'pending' && pendingCount ? ` (${badgeLabel(pendingCount)})` : ''), active: notifyFilter === value })) : [],
    list: covered ? null : { active: isSessionSidebarOpen },
    search: searchable ? { placeholder: t('messagehub.search.placeholder'), value: searchQuery } : null,
    second_row: null,
  }, (event) => {
    if (event.kind === 'list') onOpenSessionSidebar()
    else if (event.kind === 'search') setSearchQuery(event.value ?? '')
    else if (event.kind === 'title' && NOTIFY_FILTERS.some(value => value === event.id)) setNotifyFilter(event.id as NotifyFilter)
  })
  useHubWindowMenu(!phone || covered ? [] : [
    // No icons: the title row has none for mute, and the entries stay aligned.
    { key: 'details', label: t(agentPanel ? 'messagehub.agentPanel.toggle' : 'messagehub.entityDetails'), icon: null, onSelect: onOpenDetails },
    ...(groupInvite ? [{ key: 'invite-members', label: inviteLabel, icon: null, onSelect: groupInvite.open, disabled: groupInvite.pending }] : []),
    ...menuItems,
  ])

  const header = ({ searchButton }: ConversationHeaderControls) => (
        <div
          className="flex items-center gap-2 px-3 py-1.5 flex-shrink-0"
          style={{
            borderBottom: '1px solid var(--cp-border)',
            background: 'var(--cp-surface)',
          }}
        >
          <button onClick={onOpenSessionSidebar} aria-label={t('messagehub.sessions')} title={otherSessionsUnread > 0 ? t('messagehub.otherSessionsUnread', '{{count}} unread in other sessions', { count: otherSessionsUnread }) : t('messagehub.sessions')} className="relative flex min-h-11 min-w-11 items-center justify-center" style={{ color: isSessionSidebarOpen ? 'var(--cp-accent)' : 'var(--cp-muted)' }} type="button"><Menu size={18} />{otherSessionsUnread > 0 && <span data-testid="other-sessions-unread" className="absolute right-0.5 top-1 flex h-4 min-w-4 items-center justify-center rounded-full bg-[color:var(--cp-accent)] px-1 text-[10px] font-semibold leading-none tabular-nums text-[color:var(--cp-surface-opaque)]">{otherSessionsUnread}</span>}</button>
          <div className="min-w-0 flex-1">
            <div className="relative flex min-h-11 min-w-0 flex-col justify-center" data-testid="conversation-identity">
              <button onClick={onOpenDetails} className="flex min-w-0 flex-col justify-center pl-12 text-left" type="button" aria-label={`${t('messagehub.entityDetails')}: ${entity.name}`} title={t('messagehub.entityDetails')}>
                <span className="absolute left-0 top-1/2 flex -translate-y-1/2">
                  <HubAvatar type={entity.type} name={entity.name} did={entity.id} avatar={entity.avatar} size={40} systemNotify={entity.systemNotify} />
                </span>
                <span className="flex max-w-full items-center gap-1.5"><span className="truncate text-[15px] font-medium">{entity.name}</span>{mutedMark}</span>
              </button>
              <button onClick={agentPanel ? onOpenDetails : onOpenSessionDetails} disabled={!session} type="button" className="ml-12 block min-w-0 truncate text-left text-xs text-[color:var(--cp-muted)]" aria-label={t('messagehub.sessionDetails')} title={t('messagehub.sessionDetails')}>{subtitle}</button>
            </div>
            <div role="status" data-testid="session-runtime" className="truncate pl-12 text-xs text-[color:var(--cp-accent)]">{source.runtime.map(state => `${state.memberDid === context.ownerDid ? t('messagehub.you') : session?.members[state.memberDid]?.nickname || entity.name} · ${t(`messagehub.runtime.${state.status}`)}${state.statusLine ? ` · ${state.statusLine}` : ''}`).join(' · ')}</div>
          </div>
          {refreshing ? <span role="status" className="flex min-w-0 max-w-28 items-center gap-1.5 text-xs text-[color:var(--cp-muted)]" data-testid="conversation-refresh-status"><LoadingOrb size={14} decorative /><span className="truncate">{t('states.loading')}</span></span> : null}
          {searchButton}
          {groupInvite && (
            <button type="button" onClick={groupInvite.open} disabled={groupInvite.pending} title={inviteLabel} aria-label={inviteLabel} className="-mx-2 flex min-h-11 min-w-8 items-center justify-center rounded-lg text-[color:var(--cp-muted)] disabled:opacity-40" data-testid="conversation-invite-members">
              <Plus size={18} aria-hidden />
            </button>
          )}
          {agentPanel ? <button type="button" onClick={agentPanel.onToggle} aria-pressed={agentPanel.open} title={t('messagehub.agentPanel.toggle')} aria-label={t('messagehub.agentPanel.toggle')} className="flex min-h-11 min-w-11 items-center justify-center rounded-lg" style={{ color: agentPanel.open ? 'var(--cp-accent)' : 'var(--cp-muted)' }} data-testid="agent-panel-toggle"><Info size={18} /></button> : null}
          <HeaderMenu label={t('messagehub.sessionMenu.label')} icon={<MoreVertical size={18} />} items={menuItems} testId="session-menu" buttonClassName="flex min-h-11 min-w-11 items-center justify-center rounded-lg text-[color:var(--cp-muted)] disabled:opacity-40" />
        </div>
  )

  // On a touch layout a swipe to the left over the history opens the Agent panel (a second way in beside the title).
  // A phone has no header: the search is the title row's, the surface keeps its runtime line, and the history runs
  // from the top of the screen to its bottom, under the title row and under the composer floating over its end.
  const composer = !notifyCategory && !defaultSessionPending
  const surface = (
    <ConversationSurface
      source={source}
      features={{ search: !notifyCategory }}
      header={phone ? undefined : header}
      banner={<>
        {session ? <RequestBanner entity={entity} context={context} requestCount={requestCount} /> : null}
        {notifyCategory && !phone ? <div role="group" aria-label={t('messagehub.notify.filter.label')} className="flex shrink-0 items-center gap-1.5 overflow-x-auto border-b border-[color:var(--cp-border)] bg-[color:var(--cp-surface)] px-3 py-1.5" data-testid="notify-filter">
          {NOTIFY_FILTERS.map(value => <button key={value} type="button" className="mh-notify-filter" aria-pressed={notifyFilter === value} onClick={() => setNotifyFilter(value)} data-filter={value}>{t(`messagehub.notify.filter.${value}`)}{value === 'pending' && pendingCount ? <span className="mh-notify-filter-count" data-testid="notify-pending-count">{badgeLabel(pendingCount)}</span> : null}</button>)}
        </div> : null}
        {defaultSessionError && <div role="alert" className="flex shrink-0 items-center gap-2 px-3 py-2 text-xs text-[color:var(--cp-danger)]"><span>{t('messagehub.operationFailed')}</span><button type="button" className="min-h-8 rounded-lg border border-[color:var(--cp-border)] px-2" onClick={onRetryDefaultSession}>{t('messagehub.retry')}</button></div>}
      </>}
      leadingPane={leadingPane}
      panelDetails={sessionPanelDetails}
      historyReader={notifyCategory ? notifyReader : undefined}
      composer={composer}
      floating={phone ? { topInset: INSET_TOP, bottomInset: insetBottom } : undefined}
      searchQuery={phone ? (searchable ? searchQuery : '') : undefined}
      onScroller={phone ? setScroller : undefined}
      commands={commands}
      emptyLabel={!session ? t(defaultSessionPending ? 'messagehub.loadingHistory' : 'messagehub.noSessions') : notifyCategory ? t(`messagehub.notify.empty.${notifyFilter}`) : undefined}
      sendBlockedReason={sendBlockedReason}
      focusMessageId={focusMessageId}
      onSwipeLeft={agentPanel && !agentPanel.open ? onOpenDetails : undefined}
      onOpenMessage={onOpenMessage}
      onForward={onForward}
      onOpenEntity={onOpenEntity}
      onOpenProfile={onOpenProfile}
    />
  )
  if (!phone) return surface
  return (
    <div ref={pageRef} className="relative flex h-full flex-col" style={{ background: 'var(--cp-message-canvas)' }} data-testid="conversation-page">
      <div className="min-h-0 flex-1">{surface}</div>
      {refreshing ? (
        <span role="status" className="mh-refresh-pill pointer-events-none absolute left-1/2 z-30 flex -translate-x-1/2 items-center gap-1.5 rounded-full px-3 py-1 text-xs" style={{ top: `calc(${INSET_TOP} + 8px)` }} data-testid="conversation-refresh-status">
          <LoadingOrb size={14} decorative /><span>{t('states.loading')}</span>
        </span>
      ) : null}
    </div>
  )
}

