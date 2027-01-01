import { useCallback, useEffect, useLayoutEffect, useMemo, useRef, useState, type CSSProperties } from 'react'
import { CheckCheck, ChevronRight, House, X, ImagePlay, LogIn, MessageSquare, MessageSquarePlus, PanelLeftClose, SquarePen, Users } from 'lucide-react'
import './messagehub.css'
import { useZoneReachable } from '../../api/useZoneReachable'
import { useI18n } from '../../i18n/provider'
import { ConversationView } from './ConversationView'
import { ForwardMessageForm, PickEntityForm } from './ForwardDialog'
import { InMemoryConversationMessageReader } from '../../components/conversation/history/data-source'
import type { ConversationMessageReader } from '../../components/conversation/history/types'
import type { MessageObject } from '../../components/conversation/model/msgobj'
import { useMessageMediaHost } from '../../components/conversation/media/context'
import { MessageMediaHost } from '../../components/conversation/media/MessageMediaHost'
import { ConversationWindowContext } from '../../components/conversation/transferTarget'
import { EntityDetails } from './EntityDetails'
import { AgentSessionPanel } from './agentpanel/AgentSessionPanel'
import { GoalList } from './agentpanel/GoalList'
import { GoalConversation } from '../../components/conversation/goals/GoalConversation'
import type { ShareRequest } from 'buckyos/content'
import type { Goal } from '../../components/conversation/goals/model'
import { AgentWorklog } from '../../components/conversation/worklog/AgentWorklog'
import { filesFromInputList } from '../../components/conversation/input/attachmentDraft'
import { conversationInputState } from '../../components/conversation/input/inputState'
import { useSwipe } from '../../components/conversation/swipe'
import { MessageDetails } from './MessageDetails'
import type { WorklogDestination } from '../../components/conversation/worklog/model'
import { messageObjId } from '../../components/conversation/history/relations'
import { friendlyDidName } from './api/projection'
import { EntityList, type EntityPreferencePatch } from './EntityList'
import type { HeaderMenuItem, HubIdentity } from './EntityListHeader'
import { CreateGroupForm, InviteFailures } from './GroupDialogs'
import { GROUP_MEMBER_KINDS, GROUP_MEMBER_LIMIT, groupFailureText, inviteBlocked } from './groupModel'
import { groupErrorCode } from '../../components/conversation/model/groupNotice'
import { resolveMessageHubContext, type MessageHubContextRequest } from './launch'
import { ShareIntake } from './ShareIntake'
import { getNotifyWatch } from './notify'
import { useMessageHubStore, useMessageHubReady, useMessageHubRuntime } from './store'
import { AgentControlsContext } from '../../components/conversation/agentControls'
import { ConversationClockContext } from '../../components/conversation/clock'
import { getAgentPanelSource } from './agentpanel/source'
import { messageHubClock } from './conversationSource'
import { loadSources, sessionSource } from '../../components/conversation/agentSessions'
import { channelAccess, creationReason, isChannelSession, latestActiveSession, readingContext, sessionDescription, sortSessions, viewerSessionKey } from './sessionModel'
import { usePaneResizer } from './paneResize'
import { WindowDialogProvider, useWindowDialog } from '../../desktop/windows/dialogs'
import { useMobileBackHandler } from '../../desktop/windows/MobileNavContext'
import { useAppPath } from '../pathContext'
import { appPath } from '../standalone/address'
import { useStandalonePage } from '../standalone/context'
import { standaloneFrame } from '../standalone/frame'
import { readShareFiles, shareErrorText, shareSummary, shareText, useReceivedShare } from '../standalone/share'
import { SessionDetails } from './SessionDetails'
import { confirmDefaultChange } from './defaultChange'
import { CreateSessionForm, ManageSessionForm } from './SessionDialogs'
import { hubButtonClass } from '../../components/conversation/DialogFocus'
import { NewChatForm, type NewChatDraft, type NewChatTarget } from './NewChatDialog'
import { ProfileDetails } from './ProfileDetails'
import { HubProfileContext } from './hubProfile'
import { confirmGroupAction } from '../../components/conversation/confirmDialog'
import { ENTITY_INFO_DIALOG_PATH, useSystemDialog, type EntityInfoDialogParams } from '../../sysdlg'
import type { Entity, MessageHubContext, Session } from './types'
import { SessionSidebar } from './SessionSidebar'
import { useNetworkDialogs } from '../../components/network/dialogs'
import {
  CONVERSATION_MIN_READING_WIDTH,
  DETAILS_PANEL_WIDTH,
  ENTITY_LIST_COLLAPSED_WIDTH,
  ENTITY_LIST_DEFAULT_WIDTH,
  ENTITY_LIST_MAX_WIDTH,
  ENTITY_LIST_MIN_WIDTH,
  PANEL_SPLITTER_WIDTH,
  SESSION_SIDEBAR_DEFAULT_WIDTH,
  SESSION_SIDEBAR_MAX_WIDTH,
  SESSION_SIDEBAR_MIN_WIDTH,
} from './layout'
import type {
  EntityFilter,
  MobileView,
} from './types'
import { didDisplayName } from '../../presentation/model'
import { useCurrentUser } from '../../presentation/currentUser'
import { useFormFactor } from '../../models/DesktopUIDataModel'
import { INSET_TOP, useInsetBottom } from './phoneChrome'

const EMPTY_READER = InMemoryConversationMessageReader.empty()
/** The Agent panel is a little wider than the other details: its work tree has controls on every row. */
const AGENT_PANEL_WIDTH = 380
const AGENT_PANEL_KEY = 'buckyos.messagehub.agentPanelOpen.v1'
/** Whether the viewer left the Agent panel open on the desktop layout the last time (it never opens by itself otherwise). */
const agentPanelRemembered = () => { try { return localStorage.getItem(AGENT_PANEL_KEY) === '1' } catch { return false } }
const rememberAgentPanel = (open: boolean) => { try { if (open) localStorage.setItem(AGENT_PANEL_KEY, '1'); else localStorage.removeItem(AGENT_PANEL_KEY) } catch { /* this page only */ } }
type DetailsTarget = 'entity' | 'session' | 'message' | 'profile' | 'agent' | 'worklog' | 'goals' | 'goal'
/** What opens from the Agent panel lies over it and goes back to it. */
const AGENT_TARGETS: readonly (DetailsTarget | null)[] = ['agent', 'worklog', 'goals', 'goal']
const EMPTY_SESSIONS: Session[] = []
const EMPTY_TIMELINE: readonly MessageObject[] = []
const noConfirmation = () => undefined

interface MessageHubViewProps {
  initialEntityId?: string | null
  /** Session to open instead of the entity's default one; without an entity, the session's own entity opens. */
  initialSessionId?: string | null
  /** ObjId of a message of that session to locate; its details open on the desktop layout. */
  initialMessageId?: string | null
  /** false: only locate the message (a notification card is handled in place, not in its details). */
  linkedMessageDetails?: boolean
  /** A share from the system share dialog to send (ShareIntake). */
  initialShareId?: string
  contextRequest?: MessageHubContextRequest | MessageHubContext
  windowId?: string
  /** Standalone route only: leave MessageHub for the desktop. */
  onHome?: () => void
  /** Standalone route only: drop the observed owner from the address, so a reload stays in the viewer's own messages. */
  onExitObserver?: () => void
}

export function MessageHubView({ initialEntityId = null, initialSessionId = null, initialMessageId = null, linkedMessageDetails = true, initialShareId, contextRequest, windowId, onHome, onExitObserver }: MessageHubViewProps) {
  const { t } = useI18n()
  const [exitFrom, setExitFrom] = useState<string | null>(null)
  const { status, retry } = useMessageHubReady()
  // Phone or desktop as the shell (or a page of its own, when it started) decided it.
  const isDesktop = useFormFactor() !== 'mobile'
  if (status !== 'ready') return <div className="flex h-full items-center justify-center gap-3"><p role="status">{t(status === 'loading' ? 'messagehub.loading' : 'messagehub.loadFailed')}</p>{status === 'error' && <button type="button" className={hubButtonClass} onClick={retry}>{t('messagehub.retry')}</button>}</div>
  const exit = (value: string | null) => { setExitFrom(value); onExitObserver?.() }
  return <MessageHubOwnerGate initialEntityId={initialEntityId} initialSessionId={initialSessionId} initialMessageId={initialMessageId} linkedMessageDetails={linkedMessageDetails} initialShareId={initialShareId} contextRequest={contextRequest} exitFrom={exitFrom} onExit={exit} isDesktop={isDesktop} windowId={windowId} onHome={onHome} />
}

/** How long a freshly created account may wait for its mailbox permission to propagate. */
const SELF_DENIED_RETRY_DELAYS_MS = [1_000, 2_000, 4_000, 8_000, 15_000]

function MessageHubOwnerGate({ initialEntityId, initialSessionId, initialMessageId, linkedMessageDetails, initialShareId, contextRequest, exitFrom, onExit, isDesktop, windowId, onHome }: { initialEntityId: string | null; initialSessionId: string | null; initialMessageId: string | null; linkedMessageDetails: boolean; initialShareId?: string; contextRequest?: MessageHubContextRequest | MessageHubContext; exitFrom: string | null; onExit: (value: string | null) => void; isDesktop: boolean; windowId?: string; onHome?: () => void }) {
  const { t } = useI18n()
  const store = useMessageHubStore()
  const requested = resolveMessageHubContext(store.defaultContext(), contextRequest)
  const context = exitFrom === JSON.stringify(requested) ? store.defaultContext() : requested
  const ownerStatus = store.ownerStatus(context)
  const isOwn = context.mode === 'self' && context.ownerDid === context.viewerDid
  const [selfRetry, setSelfRetry] = useState(0)
  // A share is sent from the user's own conversations.
  const leavesObserver = !!useReceivedShare() && context.mode === 'observe'
  useEffect(() => { if (leavesObserver) onExit(JSON.stringify(requested)) }, [leavesObserver]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => { if (store.canView(context)) void store.ensureOwner(context) }, [store, context.ownerDid, context.mode, context.viewerDid]) // eslint-disable-line react-hooks/exhaustive-deps
  // Permission for a new account's own mailbox reaches msg-center a little
  // after the account itself; the own view retries on a backoff instead of
  // stopping at "no permission".
  const selfDenied = isOwn && ownerStatus.phase === 'denied'
  useEffect(() => {
    if (!selfDenied || selfRetry >= SELF_DENIED_RETRY_DELAYS_MS.length) return
    const timer = setTimeout(() => { setSelfRetry(value => value + 1); void store.ensureOwner(context, true) }, SELF_DENIED_RETRY_DELAYS_MS[selfRetry])
    return () => clearTimeout(timer)
  }, [selfDenied, selfRetry]) // eslint-disable-line react-hooks/exhaustive-deps
  if (selfDenied || (isOwn && selfRetry > 0 && ownerStatus.phase === 'loading')) {
    const waiting = selfRetry < SELF_DENIED_RETRY_DELAYS_MS.length
    return <div role={waiting ? 'status' : 'alert'} className="flex h-full flex-col items-center justify-center gap-3 p-6 text-center">
      <p>{t(waiting ? 'messagehub.preparingMailbox' : 'messagehub.mailboxUnavailable')}</p>
      {!waiting && <button type="button" className={hubButtonClass} onClick={() => { setSelfRetry(0); void store.ensureOwner(context, true) }}>{t('messagehub.retry')}</button>}
    </div>
  }
  if (!store.canView(context)) return <div role="alert" className="flex h-full flex-col items-center justify-center gap-3 p-6"><p>{t('messagehub.reason.permission_denied')}</p>{context.mode === 'observe' && <button type="button" className={hubButtonClass} onClick={() => onExit(JSON.stringify(requested))}>{t('messagehub.exitObserver')}</button>}</div>
  if (ownerStatus.phase === 'loading' || ownerStatus.phase === 'idle') return <div className="flex h-full items-center justify-center"><p role="status">{t('messagehub.loading')}</p></div>
  if (ownerStatus.phase === 'error') return <div role="alert" className="flex h-full flex-col items-center justify-center gap-3 p-6"><p>{t('messagehub.loadFailed')}</p><p className="max-w-md break-words text-xs text-[color:var(--cp-muted)]">{ownerStatus.message}</p><button type="button" className={hubButtonClass} onClick={() => void store.ensureOwner(context, true)}>{t('messagehub.retry')}</button></div>
  const observed = context.mode === 'observe'
  return <div className="relative flex h-full min-h-0 flex-col text-[color:var(--cp-text)]">
    {observed && <div className="flex shrink-0 items-center justify-between gap-2 border-b border-[color:var(--cp-border)] p-2 text-xs" style={isDesktop ? undefined : { paddingTop: `calc(${INSET_TOP} + 8px)` }} data-testid="owner-banner"><span>{t('messagehub.observing')} · {didDisplayName(context.ownerDid)} · {t('messagehub.readOnly')}</span><button type="button" className={hubButtonClass} onClick={() => onExit(JSON.stringify(requested))}>{t('messagehub.exitObserver')}</button></div>}
    <div className="relative min-h-0 flex-1" style={observed && !isDesktop ? { '--buckyos-inset-top': '0px' } as CSSProperties : undefined}><ConversationClockContext.Provider value={messageHubClock(store)}><AgentControlsContext.Provider value={getAgentPanelSource()}><MessageMediaHost windowId={windowId}><WindowDialogProvider key={JSON.stringify(context)} surface={isDesktop ? 'desktop' : 'mobile'} permissions={{ fullscreen: false }}>{initialShareId && context.mode === 'self' ? <ShareIntake context={context} shareId={initialShareId} confirmationFor={noConfirmation} /> : null}<ConversationWindowContext.Provider value={windowId}><MessageHubContent key={`${JSON.stringify(context)}:${initialEntityId}:${initialSessionId}:${initialMessageId}`} initialEntityId={initialEntityId} initialSessionId={initialSessionId} initialMessageId={initialMessageId} linkedMessageDetails={linkedMessageDetails} context={context} onHome={onHome} /></ConversationWindowContext.Provider></WindowDialogProvider></MessageMediaHost></AgentControlsContext.Provider></ConversationClockContext.Provider></div>
  </div>
}

/** The signed-in user's own name and picture, or the observed owner's. */
function useHubIdentity(context: MessageHubContext): HubIdentity {
  const store = useMessageHubStore()
  const me = useCurrentUser()
  if (context.mode === 'observe') {
    const entity = store.findEntity(store.defaultContext(), context.ownerDid)
    return { type: entity?.type ?? 'agent', did: context.ownerDid, name: entity?.name ?? didDisplayName(context.ownerDid), avatar: entity?.avatar }
  }
  return { type: 'person', did: context.ownerDid, name: me?.displayName || didDisplayName(context.ownerDid), avatar: me?.avatarUrl ?? store.avatarOf(context, context.ownerDid) }
}

function MessageHubContent({ initialEntityId, initialSessionId, initialMessageId, linkedMessageDetails, context, onHome }: { initialEntityId: string | null; initialSessionId: string | null; initialMessageId: string | null; linkedMessageDetails: boolean; context: MessageHubContext; onHome?: () => void }) {
  const { t } = useI18n()
  const isDesktop = useFormFactor() !== 'mobile'
  const insetBottom = useInsetBottom()
  const store = useMessageHubStore()
  const dialog = useWindowDialog()
  const dialogs = useNetworkDialogs()
  const systemDialog = useSystemDialog()
  const mediaHost = useMessageMediaHost()
  const identity = useHubIdentity(context)
  const zoneReachable = useZoneReachable()
  useMessageHubRuntime()
  // Without an explicit entity the most recent one opens (pinned first), which
  // is what the mock route did with the CodeAssistant seed.
  // Resolved once: the component is keyed on the context and the initial entity.
  // A requested session (a link from another app) wins over the default one;
  // it may be archived, and without an entity it brings its own.
  const findRequestedSession = (entityId?: string | null) => initialSessionId
    ? (['active', 'archived'] as const).flatMap(lifecycle => store.sessions(context, entityId ?? undefined, lifecycle)).find(session => session.id === initialSessionId) ?? null
    : null
  // A DID the owner has no conversation with yet (a link from My Network) opens as a new peer.
  const canOpenPeer = (did: string) => context.mode === 'self' && context.ownerDid === context.viewerDid && did !== context.ownerDid && /^did:[a-z0-9]+:\S+$/i.test(did)
  const [resolvedInitialEntityId] = useState(() => initialEntityId ? store.findEntity(context, initialEntityId)?.id ?? (canOpenPeer(initialEntityId) ? initialEntityId : null) : findRequestedSession()?.entityId ?? store.entities(context)[0]?.id ?? null)
  const getDefaultSessionId = (entityId: string | null) => entityId ? store.defaultSession(context, entityId)?.id ?? null : null
  const contextEpoch = useRef(0)
  const contextActive = useRef(true)
  const ownerDid = context.ownerDid
  useEffect(() => {
    const epoch = contextEpoch
    contextActive.current = true
    return () => { contextActive.current = false; epoch.current++; store.clearTransient(ownerDid) }
  }, [ownerDid, store])
  const [archived, setArchived] = useState(() => findRequestedSession(resolvedInitialEntityId)?.lifecycle === 'archived')
  const [writeConfirmations, setWriteConfirmations] = useState<Record<string, string>>({})
  const [markingAllRead, setMarkingAllRead] = useState(false)
  const [invitingGroup, setInvitingGroup] = useState<string | null>(null)

  const [selectedEntityId, setSelectedEntityId] = useState<string | null>(resolvedInitialEntityId)
  const [selectedSessionId, setSelectedSessionId] = useState<string | null>(
    () => findRequestedSession(resolvedInitialEntityId)?.id ?? getDefaultSessionId(resolvedInitialEntityId),
  )
  const [defaultSessionError, setDefaultSessionError] = useState(false)
  const [defaultSessionPending, setDefaultSessionPending] = useState(false)
  const resolveDefaultSession = useCallback((entityId: string, epoch: number) => {
    setDefaultSessionPending(true)
    void store.ensureDefaultSession(context, entityId).then(session => {
      if (contextEpoch.current === epoch) {
        setSelectedSessionId(session?.id ?? null)
        setDefaultSessionError(false)
        setDefaultSessionPending(false)
      }
    }).catch(() => { if (contextEpoch.current === epoch) { setDefaultSessionError(true); setDefaultSessionPending(false) } })
  }, [store, context.ownerDid, context.viewerDid, context.mode]) // eslint-disable-line react-hooks/exhaustive-deps
  useEffect(() => {
    if (!resolvedInitialEntityId) return
    if (!store.findEntity(context, resolvedInitialEntityId)) store.addPeer(context, resolvedInitialEntityId)
    if (!findRequestedSession(resolvedInitialEntityId)) resolveDefaultSession(resolvedInitialEntityId, contextEpoch.current)
  }, [resolvedInitialEntityId, resolveDefaultSession]) // eslint-disable-line react-hooks/exhaustive-deps
  const [filter, setFilter] = useState<EntityFilter>('all')
  const [searchQuery, setSearchQuery] = useState('')
  const standalone = useStandalonePage()
  const inTab = standalone?.presentation === 'tab'
  const [mobileView, setMobileView] = useState<MobileView>(
    // A tab of the client starts on the list, unless it was opened on a conversation.
    () => (!isDesktop && resolvedInitialEntityId && (!inTab || initialEntityId || initialSessionId) ? 'conversation' : 'entity-list'),
  )
  const [showSessionSidebar, setShowSessionSidebar] = useState(false)
  // A message link only applies to the session it names: without that session the message is not looked up elsewhere.
  const [linkedMessageId] = useState(() => initialMessageId && findRequestedSession(resolvedInitialEntityId) ? initialMessageId : null)
  /** The Agent panel a conversation with one of the viewer's own Agents opens with on the desktop layout, when it was left open. */
  const restingDetails = (entityId: string | null): DetailsTarget | null => isDesktop && entityId && agentPanelRemembered() && store.isOwnAgent(context, entityId) ? 'agent' : null
  const [detailsTarget, setDetailsTarget] = useState<DetailsTarget | null>(() => linkedMessageId && isDesktop && linkedMessageDetails ? 'message' : restingDetails(resolvedInitialEntityId))
  const [panelWorklog, setPanelWorklog] = useState<(WorklogDestination & { request: number; from: 'agent' | 'goal' }) | null>(null)
  const [panelGoal, setPanelGoal] = useState<Goal | null>(null)
  /** A text put into the composer of a session: each one mounts the conversation again, with the saved draft. */
  const [prefill, setPrefill] = useState({ sessionId: '', request: 0 })
  const share = useReceivedShare()
  /** The share last asked about, and the session whose draft has it. */
  const askedShare = useRef('')
  const draftedShare = useRef<{ requestId: string; sessionId: string } | null>(null)
  const [rotating, setRotating] = useState(false)
  const [locateMessageId, setLocateMessageId] = useState<string | null>(null)
  const [profile, setProfile] = useState<EntityInfoDialogParams | null>(null)
  const [detailMessageId, setDetailMessageId] = useState<string | null>(linkedMessageId)
  const [detailWorklog, setDetailWorklog] = useState<(WorklogDestination & { request: number }) | null>(null)
  const showDetails = detailsTarget !== null
  const [entityListDrilldownPath, setEntityListDrilldownPath] = useState<string[]>([])
  const [entityListWidth, setEntityListWidth] = useState(ENTITY_LIST_DEFAULT_WIDTH)
  const [sessionSidebarWidth, setSessionSidebarWidth] = useState(SESSION_SIDEBAR_DEFAULT_WIDTH)
  const [isEntityListCollapsed, setIsEntityListCollapsed] = useState(false)
  const [layoutWidth, setLayoutWidth] = useState(0)
  const desktopLayoutRef = useRef<HTMLDivElement>(null)
  const entityListPaneRef = useRef<HTMLDivElement>(null)
  const sessionSidebarPaneRef = useRef<HTMLDivElement>(null)
  const entityListWidthRef = useRef(ENTITY_LIST_DEFAULT_WIDTH)
  const sessionSidebarWidthRef = useRef(SESSION_SIDEBAR_DEFAULT_WIDTH)

  const clampEntityListWidth = useCallback((width: number) => (
    Math.min(Math.max(width, ENTITY_LIST_MIN_WIDTH), ENTITY_LIST_MAX_WIDTH)
  ), [])
  const clampSessionSidebarWidth = useCallback((width: number) => (
    Math.min(Math.max(width, SESSION_SIDEBAR_MIN_WIDTH), SESSION_SIDEBAR_MAX_WIDTH)
  ), [])

  useEffect(() => {
    entityListWidthRef.current = entityListWidth
  }, [entityListWidth])

  useEffect(() => {
    sessionSidebarWidthRef.current = sessionSidebarWidth
  }, [sessionSidebarWidth])

  useLayoutEffect(() => {
    const element = desktopLayoutRef.current

    if (!isDesktop || !element) {
      return
    }

    setLayoutWidth(element.clientWidth)
    const resizeObserver = new ResizeObserver(() => {
      setLayoutWidth(element.clientWidth)
      setEntityListWidth((prev) => clampEntityListWidth(prev))
      setSessionSidebarWidth((prev) => clampSessionSidebarWidth(prev))
    })

    resizeObserver.observe(element)

    return () => {
      resizeObserver.disconnect()
    }
  }, [clampEntityListWidth, clampSessionSidebarWidth, isDesktop])

  const snapshot = store.getSnapshot()
  const entities = useMemo(() => store.entities(context), [store, snapshot, context.ownerDid, context.mode, context.viewerDid]) // eslint-disable-line react-hooks/exhaustive-deps
  const findProjectedEntity = (id: string | null) => {
    const queue = [...entities]
    while (queue.length) { const item = queue.shift()!; if (item.id === id) return item; queue.push(...(item.children ?? [])) }
    return null
  }
  const selectedEntity = findProjectedEntity(selectedEntityId)
  // An open entity that leaves the list (its contact and conversations were deleted) closes its view.
  const [shownEntityId, setShownEntityId] = useState<string | null>(null)
  if (selectedEntity && shownEntityId !== selectedEntity.id) setShownEntityId(selectedEntity.id)
  if (!selectedEntity && selectedEntityId && shownEntityId === selectedEntityId && store.ownerStatus(context).phase === 'ready') {
    setShownEntityId(null); setSelectedEntityId(null); setSelectedSessionId(null); setDetailsTarget(null); setShowSessionSidebar(false)
    if (!isDesktop) setMobileView('entity-list')
  }
  // Without a selected entity nothing is rendered, so no session may become
  // active (an empty entity id would otherwise return every session).
  const sessions = useMemo(() => {
    if (!selectedEntityId) return EMPTY_SESSIONS
    const own = store.sessions(context, selectedEntityId, archived ? 'archived' : 'active')
    const channels = archived ? EMPTY_SESSIONS : store.channelSessions(context, selectedEntityId)
    return channels.length > 0 ? sortSessions([...own, ...channels], id => store.preferences(context, id)) : own
  }, [store, snapshot, selectedEntityId, archived, context.ownerDid, context.mode, context.viewerDid]) // eslint-disable-line react-hooks/exhaustive-deps
  const defaultSession = selectedEntityId ? store.defaultSession(context, selectedEntityId) : null
  // An archived default shows once entering has restored it.
  const activeSession = sessions.find(session => session.id === selectedSessionId) ?? (archived ? sessions[0] : defaultSession?.lifecycle === 'active' ? defaultSession : null) ?? null
  const channel = !!activeSession && isChannelSession(context, activeSession)
  const reading = activeSession ? readingContext(context, activeSession) : context
  const messageReader = activeSession ? store.reader(reading, activeSession.id) : EMPTY_READER
  const entityDetail = selectedEntity ? store.entityDetail(context, selectedEntity.id) : null
  const confirmed = !!activeSession && writeConfirmations[activeSession.id] === JSON.stringify(activeSession.binding)
  const access = !activeSession ? null : channel ? channelAccess : store.access(context, activeSession, confirmed)
  const canManage = context.mode === 'self' && context.viewerDid === context.ownerDid
  const activeSessionId = activeSession?.id ?? null
  const archivedSessions = selectedEntityId ? store.sessions(context, selectedEntityId, 'archived') : EMPTY_SESSIONS
  const otherSessionsUnread = selectedEntityId ? store.sessions(context, selectedEntityId).reduce((sum, session) => session.id === activeSessionId ? sum : sum + session.unreadCount, 0) : 0
  const ownSessionId = channel ? null : activeSessionId
  const peerDid = selectedEntity?.id
  useEffect(() => store.startSync(context, ownSessionId, peerDid), [store, context.ownerDid, context.mode, context.viewerDid, ownSessionId, peerDid]) // eslint-disable-line react-hooks/exhaustive-deps
  // A conversation on a channel is followed in the Agent's mailbox.
  useEffect(() => channel ? store.startSync(reading, activeSessionId) : undefined, [store, channel, reading.ownerDid, reading.viewerDid, activeSessionId]) // eslint-disable-line react-hooks/exhaustive-deps
  const selectedAgentId = canManage && selectedEntity?.type === 'agent' ? selectedEntity.id : null
  // However the Agent was entered, its default and its conversations on channels are known.
  useEffect(() => { if (selectedAgentId) void store.loadConversations(context, selectedAgentId) }, [store, context.ownerDid, context.viewerDid, context.mode, selectedAgentId]) // eslint-disable-line react-hooks/exhaustive-deps
  const selectedGroupId = selectedEntity?.type === 'group' ? selectedEntity.id : null
  useEffect(() => { if (selectedGroupId) void store.ensureGroup(context, selectedGroupId) }, [store, context.ownerDid, context.mode, context.viewerDid, selectedGroupId]) // eslint-disable-line react-hooks/exhaustive-deps
  const createReason = selectedEntity ? (() => {
    const choices = store.connections(context, selectedEntity.id)
    return choices.some(choice => !creationReason(context, selectedEntity, choice.binding)) ? undefined : creationReason(context, selectedEntity, choices[0]?.binding)
  })() : undefined
  const openCreate = () => {
    const entity = selectedEntity
    if (!entity) return
    const epoch = ++contextEpoch.current, trigger = document.activeElement
    setDefaultSessionError(false); setDefaultSessionPending(false)
    void dialog.open({ title: `${t('messagehub.newSession')}: ${entity.name}`, size: 'sm', presentation: 'page', dismissible: false, renderBody: controls => <CreateSessionForm context={context} entityId={entity.id} onCancel={() => { contextEpoch.current++; controls.close() }} onCreated={session => {
      controls.close()
      if (contextEpoch.current !== epoch) return
      setSelectedEntityId(session.entityId); setSelectedSessionId(session.id); setArchived(false); setDetailsTarget(restingDetails(session.entityId)); setMobileView('conversation')
      // The touch layout's session list covers the conversation the new session opens in.
      if (!isDesktop) setShowSessionSidebar(false)
    }} /> }).then(() => { if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus() })
  }
  /** `/new` in a chat the viewer started with an Agent: a new chat becomes the default and opens; the text is not sent. */
  const startNewChat = async (session: Session) => {
    const epoch = ++contextEpoch.current
    try {
      if (sessionSource(session.id) === undefined) await loadSources([session.id])
      if (typeof sessionSource(session.id) === 'string') { await store.send(context, session.id, { content: '/new', attachments: [] }, undefined); return }
      const setDefault = await confirmDefaultChange(dialog, t, store, context, session.entityId)
      const created = await store.create(context, { entityId: session.entityId, title: '', connection: 'native', setDefault })
      if (contextEpoch.current !== epoch) return
      setSelectedSessionId(created.id); setArchived(false); setDetailsTarget(restingDetails(created.entityId)); setMobileView('conversation')
    } catch {
      reportFailure(t('messagehub.newSession'), t('messagehub.operationFailed'))
    }
  }
  const ownChat = !!activeSession && !channel && selectedAgentId !== null && activeSession.origin === 'manual' && activeSession.binding.kind === 'native' && access?.mode === 'read_write'
  const commands = ownChat && typeof sessionSource(activeSession.id) !== 'string' ? { '/new': () => { void startNewChat(activeSession) } } : undefined
  const openManage = (session: Session) => {
    const epoch = contextEpoch.current, trigger = document.activeElement
    void dialog.open({ title: `${t('messagehub.manageSession')}: ${store.title(context, session)}`, size: 'sm', presentation: 'page', dismissible: false, renderBody: controls => <ManageSessionForm context={context} session={session} onCancel={() => controls.close()} onDone={action => {
      controls.close()
      if (contextEpoch.current !== epoch) return
      if (session.id === activeSession?.id) {
        const preferred = store.defaultSession(context, session.entityId)
        const next = preferred?.lifecycle === 'active' ? preferred : latestActiveSession(store.sessions(context, session.entityId))
        setSelectedSessionId(next?.id ?? null)
        // An Agent's default deleted with nothing else to show: the main entry is entered again.
        if (!next && action === 'delete' && session.entityId === selectedAgentId) resolveDefaultSession(session.entityId, epoch)
        setArchived(false); setDetailsTarget(null); setMobileView('conversation')
      }
    }} /> }).then(() => { if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus() })
  }
  const sidebarProps = {
    onCreate: openCreate, onManage: openManage, onToggleArchived: () => { contextEpoch.current++; setArchived(value => !value); setSelectedSessionId(null); setDetailsTarget(null); setDefaultSessionError(false); setDefaultSessionPending(false) }, archived,
    archivedCount: archivedSessions.length, archivedUnread: archivedSessions.reduce((sum, session) => sum + session.unreadCount, 0), canManage, creationReason: createReason, titleFor: (session: Session) => store.title(context, session),
    manageable: (session: Session) => !isChannelSession(context, session),
    statusFor: (session: Session) => store.runtimeFor(readingContext(context, session), session.id).map(state => t(`messagehub.runtime.${state.status}`)).join(' · '),
    descriptionFor: (session: Session) => sessionDescription(session, store.preferences(context, session.id)) || (selectedEntity?.type === 'group' ? store.groupSession(context, selectedEntity.id, session.id)?.description ?? '' : ''),
    badgeFor: (session: Session) => selectedAgentId && session.id === defaultSession?.id ? t('messagehub.defaultSession.badge') : selectedEntity?.type === 'group' && store.groupSession(context, selectedEntity.id, session.id)?.hasGuests ? t('messagehub.group.hasGuests') : undefined,
  }

  const handleSelectEntity = (
    (id: string) => {
      const epoch = ++contextEpoch.current
      setArchived(false)
      setSelectedEntityId(id)
      setSelectedSessionId(getDefaultSessionId(id))
      setDefaultSessionError(false)
      resolveDefaultSession(id, epoch)
      setDetailsTarget(restingDetails(id))
      setShowSessionSidebar(false)

      if (!isDesktop) {
        setMobileView('conversation')
      }
    }
  )

  /** Opens an entity on the session that saw its latest activity; its default session when it has none yet. */
  const enterEntity = (id: string) => {
    const epoch = ++contextEpoch.current
    const latest = latestActiveSession(store.sessions(context, id, 'active'))
    setArchived(false)
    setSelectedEntityId(id)
    setSelectedSessionId(latest?.id ?? null)
    setDefaultSessionError(false)
    setDefaultSessionPending(false)
    if (!latest) resolveDefaultSession(id, epoch)
    setDetailsTarget(restingDetails(id))
    setShowSessionSidebar(false)
    if (!isDesktop) setMobileView('conversation')
  }

  const openNewChat = () => {
    const trigger = document.activeElement
    const draft: NewChatDraft = { query: '', picked: null }
    void dialog.open<NewChatTarget>({ title: t('messagehub.newChat'), size: 'sm', presentation: 'page', dismissible: false, renderBody: controls => <NewChatForm context={context} draft={draft} onCancel={() => controls.close()} onEnter={target => controls.close(target)} /> }).then((target) => {
      if (!target) { if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus(); return }
      if (!target.listed) store.addPeer(context, target.id, { name: target.name, type: target.type === 'agent' ? 'agent' : 'person' })
      setSearchQuery('')
      setFilter('all')
      enterEntity(target.id)
    })
  }

  const openCreateGroup = (members: string[] = []) => {
    const trigger = document.activeElement
    void dialog.open({ title: t('messagehub.group.create'), size: 'md', presentation: 'page', dismissible: false, renderBody: controls => <CreateGroupForm context={context} initialMembers={members} onCancel={() => controls.close()} onCreated={groupDid => {
      controls.close()
      setSearchQuery('')
      setFilter(current => current === 'groups' || current === 'all' ? current : 'all')
      handleSelectEntity(groupDid)
    }} /> }).then(() => { if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus() })
  }

  const nameOf = (did: string) => did === context.ownerDid ? t('messagehub.you') : store.findEntity(context, did)?.name ?? friendlyDidName(did, false)
  const openGroupInvite = async () => {
    if (!selectedGroupId || !selectedEntity || invitingGroup === selectedGroupId) return
    const title = t('messagehub.group.inviteMembers')
    const denied = () => reportFailure(title, t(store.group(context, selectedGroupId)?.myRole === 'member'
      ? 'messagehub.group.inviteDenied' : 'messagehub.groupError.capability-denied'))
    if (!canManage) return denied()
    const epoch = contextEpoch.current, trigger = document.activeElement
    setInvitingGroup(selectedGroupId)
    try {
      const group = await store.groupForInvite(context, selectedGroupId)
      if (epoch !== contextEpoch.current) return
      const exclude = (group.members ?? []).filter(inviteBlocked).map(member => ({ did: member.did, reason: t(`messagehub.group.state.${member.state}`) }))
      const result = await dialogs.pickPeople({
        title: t('messagehub.group.inviteTitle', undefined, { name: group.name || selectedEntity.name }),
        confirmLabel: t('messagehub.group.invite'),
        limit: GROUP_MEMBER_LIMIT,
        filter: { kinds: GROUP_MEMBER_KINDS, exclude },
      })
      if (epoch !== contextEpoch.current) return
      if (result.action === 'selected') {
        const failures = await store.inviteGroupMembers(context, group.did, result.people.map(person => person.did))
        if (epoch !== contextEpoch.current) return
        if (failures.length === result.people.length && failures.every(item => groupErrorCode(item.reason) === 'capability-denied')) return denied()
        if (failures.length) await dialog.open({ title: t('messagehub.group.inviteFailed'), size: 'sm', dismissible: false, renderBody: controls => <InviteFailures failures={failures} nameOf={nameOf} onClose={() => controls.close()} /> })
      }
      requestAnimationFrame(() => {
        if (trigger instanceof HTMLElement && trigger.isConnected && document.activeElement === document.body) trigger.focus()
      })
    } catch (error) {
      if (epoch !== contextEpoch.current) return
      if (groupErrorCode(error) === 'capability-denied') return denied()
      reportFailure(title, groupFailureText(t, error))
    } finally {
      setInvitingGroup(current => current === selectedGroupId ? null : current)
    }
  }
  const groupInvite = selectedGroupId ? { open: () => { void openGroupInvite() }, pending: invitingGroup === selectedGroupId } : undefined
  const openJoinGroup = async () => {
    const trigger = document.activeElement
    const result = await dialogs.joinGroup()
    if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
    if (result.action !== 'joined') return
    await store.ensureOwner(context, true).catch(() => undefined)
    if (result.state !== 'active') return
    setSearchQuery('')
    setFilter(current => current === 'groups' || current === 'all' ? current : 'all')
    handleSelectEntity(result.groupDid)
  }

  const handleBack = useCallback(() => {
    setMobileView('entity-list')
    setDetailsTarget(null)
    setShowSessionSidebar(false)
  }, [])

  // In a conversation with one of the viewer's own Agents the picture, the name and the subtitle all open the Agent panel.
  const handleOpenDetails = (target: 'entity' | 'session' = 'entity') => {
    const agent = target === 'entity' && !!selectedEntityId && store.isOwnAgent(context, selectedEntityId)
    setDetailsTarget(agent ? 'agent' : target)
    if (agent && isDesktop) rememberAgentPanel(true)
    if (!isDesktop) setMobileView('details')
  }

  const handleCloseDetails = () => {
    // What was opened from the Agent panel goes back the way it came.
    if (detailsTarget === 'worklog') { setDetailsTarget(panelWorklog?.from ?? 'agent'); return }
    if (detailsTarget === 'goal') { setDetailsTarget('goals'); return }
    if (detailsTarget === 'goals') { setDetailsTarget('agent'); return }
    if (isDesktop) {
      if (detailsTarget === 'agent') rememberAgentPanel(false)
      setDetailsTarget(null)
      return
    }

    if (detailsTarget === 'agent') setDetailsTarget(null)
    setMobileView('conversation')
  }

  // Back of the phone's title row (and the system key): the details, then the session list, then the conversation.
  const closeSessionSidebar = useCallback(() => setShowSessionSidebar(false), [])
  useMobileBackHandler(isDesktop || mobileView === 'entity-list' ? null : mobileView === 'details' ? handleCloseDetails : showSessionSidebar ? closeSessionSidebar : handleBack)
  const shown = isDesktop || mobileView !== 'entity-list'
  const observed = context.mode === 'observe'
  useAppPath(appPath('', { entityId: shown ? selectedEntityId : null, sessionId: shown ? selectedSessionId : null, ownerDid: observed ? context.ownerDid : null, mode: observed ? 'observe' : null }))

  const toggleAgentPanel = () => {
    if (AGENT_TARGETS.includes(detailsTarget)) { rememberAgentPanel(false); setDetailsTarget(null) }
    else handleOpenDetails('entity')
  }

  /** A participant's profile: a details page on the touch layout, the system's entity info dialog on the desktop one. */
  const openProfile = (did: string, name: string) => {
    const entity = store.findEntity(context, did)
    const type = entity?.type ?? 'person'
    const params: EntityInfoDialogParams = { did, name: entity?.name ?? name, avatar: did === context.ownerDid ? identity.avatar ?? store.avatarOf(context, did) : store.avatarOf(context, did), kind: type === 'agent' ? 'agent' : type === 'group' ? 'group' : 'user', canMessage: canManage && did !== context.ownerDid && (Boolean(entity) || canOpenPeer(did)) }
    if (!isDesktop) { setProfile(params); setDetailsTarget('profile'); setMobileView('details'); return }
    const trigger = document.activeElement
    void systemDialog.open(ENTITY_INFO_DIALOG_PATH, params).then((result) => {
      if (result.action === 'message') messageProfile(result.person.did, result.person.name, result.person.kind === 'agent' ? 'agent' : type)
      else if (trigger instanceof HTMLElement && trigger.isConnected) trigger.focus()
    })
  }
  const profileContext = { selfAvatar: identity.avatar, openProfile }
  const messageProfile = (did: string, name: string, type: Entity['type']) => {
    if (!store.findEntity(context, did)) store.addPeer(context, did, { name, type: type === 'agent' ? 'agent' : 'person' })
    handleSelectEntity(did)
  }

  const handleSelectSession = (id: string) => {
    contextEpoch.current++; setSelectedSessionId(id); setDefaultSessionError(false); setDefaultSessionPending(false)
    if (detailsTarget === 'message') setDetailsTarget(null)
    if (detailsTarget === 'worklog') setDetailsTarget(panelWorklog?.from ?? 'agent')
    setLocateMessageId(null)
    if (!isDesktop) setShowSessionSidebar(false)
  }

  const handleCollapseEntityList = useCallback(() => {
    setIsEntityListCollapsed(true)
  }, [])

  const handleExpandEntityList = useCallback(() => {
    setIsEntityListCollapsed(false)
    setEntityListWidth(clampEntityListWidth(entityListWidthRef.current))
  }, [clampEntityListWidth])

  // While dragging, the pane width is written straight to the DOM once per
  // frame; React state (and the layout decisions derived from it) only change
  // when the drag ends, so the rest of the view does not re-render per move.
  const entityListResizer = usePaneResizer({
    getWidth: () => entityListWidthRef.current,
    clamp: clampEntityListWidth,
    preview: (width: number) => { const element = entityListPaneRef.current; if (element) element.style.width = `${width}px` },
    commit: setEntityListWidth,
    disabled: isEntityListCollapsed,
  })
  // The session list stays inline while it is dragged: a width that would
  // turn it into an overlay drawer mid-drag is not reachable by dragging.
  const sessionSidebarDragMax = Math.max(SESSION_SIDEBAR_MIN_WIDTH, Math.min(SESSION_SIDEBAR_MAX_WIDTH, layoutWidth - (isEntityListCollapsed ? ENTITY_LIST_COLLAPSED_WIDTH : entityListWidth) - CONVERSATION_MIN_READING_WIDTH))
  const sessionSidebarResizer = usePaneResizer({
    getWidth: () => sessionSidebarWidthRef.current,
    clamp: (width: number) => Math.min(clampSessionSidebarWidth(width), sessionSidebarDragMax),
    preview: (width: number) => { const element = sessionSidebarPaneRef.current; if (element) element.style.width = `${width}px` },
    commit: setSessionSidebarWidth,
  })
  const isResizingEntityList = entityListResizer.active
  const isResizingSessionSidebar = sessionSidebarResizer.active

  const openForward = (message: import('../../components/conversation/model/msgobj').MessageObject) => {
    void dialog.open({ title: t('messagehub.forward.title'), size: 'sm', presentation: 'page', dismissible: false, renderBody: controls => <ForwardMessageForm context={context} message={message} confirmationFor={sessionId => writeConfirmations[sessionId]} onCancel={() => controls.close()} onDone={() => controls.close()} /> })
  }
  const openMessageDetails = (message: import('../../components/conversation/model/msgobj').MessageObject, worklog?: WorklogDestination) => {
    const id = messageObjId(message)
    if (!id) return
    setDetailMessageId(id)
    setDetailWorklog(previous => worklog ? { ...worklog, request: (previous?.request ?? 0) + 1 } : null)
    setDetailsTarget('message')
    if (!isDesktop) setMobileView('details')
  }
  const conversationKey = activeSession ? `${viewerSessionKey(context, activeSession.id)}${activeSession.id === prefill.sessionId ? `:${prefill.request}` : ''}` : selectedEntityId
  const conversationProps = {
    onOpenMessage: openMessageDetails,
    focusMessageId: locateMessageId ?? (activeSession && activeSession.id === initialSessionId ? linkedMessageId : null),
    agentPanel: selectedEntityId && store.isOwnAgent(context, selectedEntityId) ? { open: AGENT_TARGETS.includes(detailsTarget), onToggle: toggleAgentPanel } : undefined,
    sendBlockedReason: rotating ? t('messagehub.agentPanel.newConversationPending') : undefined,
    onForward: openForward,
    context, confirmation: activeSession ? writeConfirmations[activeSession.id] : undefined, confirmed,
    title: activeSession ? store.title(context, activeSession) : '', creationReason: createReason,
    muted: activeSession ? store.preferences(context, activeSession.id).muted : false,
    commands,
    onToggleMute: canManage && !channel ? () => { void toggleMute() } : undefined,
    groupInvite: activeSession?.binding.kind === 'native' ? groupInvite : undefined,
    onClearHistory: canManage && !channel ? () => { void clearHistory() } : undefined,
    onOpenProfile: openProfile,
    defaultSessionPending: defaultSessionPending && !activeSession,
    defaultSessionError, onRetryDefaultSession: () => { if (selectedEntityId) handleSelectEntity(selectedEntityId) },
    onSent: (sessionId: string) => {
      const drafted = draftedShare.current
      if (drafted?.sessionId !== sessionId) return
      draftedShare.current = null
      standaloneFrame.settleShare(drafted.requestId, 'done')
    },
    onOpenEntity: handleSelectEntity,
    onOpenSessionDetails: () => handleOpenDetails('session'), onOpenDetails: () => handleOpenDetails('entity'),
  }
  // Pinning the entity's default session is enough to lift the entity and leaves its other sessions' order alone;
  // unpinning and muting cover every session, as the entity is pinned while any of them is and muted while all are.
  const pinTarget = (entityId: string) => {
    const session = store.defaultSession(context, entityId)
    return session && !isChannelSession(context, session) ? session : store.sessions(context, entityId)[0]
  }
  const updateEntityPreferences = async (entityIds: string[], patch: EntityPreferencePatch) => {
    const targets = entityIds.flatMap(id => 'pinned' in patch && patch.pinned ? [pinTarget(id)].filter((session): session is Session => Boolean(session)) : store.sessions(context, id))
    await Promise.all(targets.map(session => store.updatePreferences(context, session.id, patch)))
  }
  const sessionDetailsProps = activeSession && selectedEntity && access ? { session: activeSession, entity: selectedEntity, context, access, showActions: store.preferences(reading, activeSession.id).showActions, onShowActions: async (showActions: boolean) => { await store.updatePreferences(reading, activeSession.id, { showActions }) }, onClose: handleCloseDetails, onManage: () => openManage(activeSession), onWrite: (enabled: boolean) => setWriteConfirmations(previous => ({ ...previous, [activeSession.id]: enabled ? JSON.stringify(activeSession.binding) : '' })) } : null
  const timeline = (messageReader as ConversationMessageReader).timeline ?? EMPTY_TIMELINE
  const openPanelWorklog = (destination: WorklogDestination, from: 'agent' | 'goal') => {
    setPanelWorklog(previous => ({ ...destination, from, request: (previous?.request ?? 0) + 1 }))
    setDetailsTarget('worklog')
    if (!isDesktop) setMobileView('details')
  }
  /** A goal is asked for in the default conversation with the Agent: its composer gets the beginning of the request. */
  const startGoal = async (agentDid: string) => {
    const epoch = ++contextEpoch.current
    setDefaultSessionError(false); setDefaultSessionPending(false)
    const session = await store.ensureDefaultSession(context, agentDid, { writable: true })
    if (!session) throw Error('session_missing')
    const text = t('messagehub.goals.newDraft')
    const draft = store.draft(context, session.id)
    if (!draft.includes(text.trim())) await store.saveDraft(context, session.id, draft.trim() ? `${draft.trimEnd()}\n${text}` : text)
    if (contextEpoch.current !== epoch) return
    openPrefilled(agentDid, session.id)
  }
  const openPrefilled = (entityId: string, sessionId: string) => {
    setPrefill(previous => ({ sessionId, request: previous.request + 1 }))
    setSelectedEntityId(entityId); setSelectedSessionId(sessionId); setArchived(false); setDetailsTarget(restingDetails(entityId)); setShowSessionSidebar(false); setMobileView('conversation')
  }
  /** What another App shared goes into the composer of whoever is picked; the user sends it. */
  const draftShare = async (received: ShareRequest, entity: Entity) => {
    const epoch = ++contextEpoch.current
    setDefaultSessionError(false); setDefaultSessionPending(false)
    const session = await store.ensureDefaultSession(context, entity.id, { writable: true })
    if (!session) throw Error('session_missing')
    const files = await readShareFiles(received)
    const text = shareText(received), draft = store.draft(context, session.id).trimEnd()
    if (text) await store.saveDraft(context, session.id, `${draft ? `${draft}\n` : ''}${text}\n`)
    if (files.length) await store.saveAttachments(context, session.id, [...store.attachments(context, session.id), ...filesFromInputList(files)])
    draftedShare.current = { requestId: received.requestId, sessionId: session.id }
    if (contextEpoch.current === epoch) openPrefilled(entity.id, session.id)
  }
  useEffect(() => {
    if (!share || !canManage || askedShare.current === share.requestId) return
    askedShare.current = share.requestId
    void dialog.open({ title: t('messagehub.share.title'), size: 'sm', presentation: 'page', dismissible: false, renderBody: controls => <ReceivedShareForm
      context={context}
      share={share}
      onPick={entity => draftShare(share, entity)}
      onClose={() => controls.close()}
    /> })
  }, [share, canManage]) // eslint-disable-line react-hooks/exhaustive-deps
  const agentPane = AGENT_TARGETS.includes(detailsTarget) && entityDetail ? <AgentSessionPanel
    key={activeSession ? viewerSessionKey(context, activeSession.id) : entityDetail.id}
    entity={entityDetail} session={activeSession} context={context}
    answering={!channel && conversationInputState(timeline, context.ownerDid).mode === 'answer'}
    timeline={channel ? EMPTY_TIMELINE : timeline}
    onClose={handleCloseDetails}
    onEntityPreferences={canManage ? updateEntityPreferences : undefined}
    onOpenWorklog={destination => openPanelWorklog(destination, 'agent')}
    onOpenGoals={() => setDetailsTarget('goals')}
    onLocateMessage={id => { setLocateMessageId(id); if (!isDesktop) setMobileView('conversation') }}
    onForward={openForward}
    onRotating={setRotating}
    sessionDetails={sessionDetailsProps ? <SessionDetails key={viewerSessionKey(context, sessionDetailsProps.session.id)} {...sessionDetailsProps} embedded /> : null}
    entityDetails={<EntityDetails entity={entityDetail} context={context} onClose={handleCloseDetails} onCreateGroup={canManage ? openCreateGroup : undefined} embedded />}
  /> : null
  const worklogPane = detailsTarget === 'worklog' && panelWorklog ? <section className="flex h-full flex-col bg-[color:var(--cp-surface)]" data-testid="agent-panel-worklog">
    <header className="flex shrink-0 items-center justify-between border-b border-[color:var(--cp-border)] py-1 pl-4 pr-1"><h2 className="min-w-0 truncate text-sm font-medium">{panelWorklog.title}</h2><button type="button" className="flex min-h-11 min-w-11 items-center justify-center" aria-label={t('messagehub.close')} title={t('messagehub.close')} onClick={handleCloseDetails}><X size={18} /></button></header>
    <AgentWorklog key={panelWorklog.request} initial={panelWorklog} onExit={handleCloseDetails} />
  </section> : null
  const overGoal = detailsTarget === 'worklog' && panelWorklog?.from === 'goal'
  const goalPane = (detailsTarget === 'goal' || overGoal) && panelGoal && entityDetail ? <GoalConversation key={panelGoal.goal_id} agentDid={entityDetail.id} agentName={entityDetail.name} goalId={panelGoal.goal_id} title={panelGoal.title} viewerDid={context.viewerDid} active={!overGoal} onBack={handleCloseDetails} onOpenWorklog={destination => openPanelWorklog(destination, 'goal')} /> : null
  const goalsPane = (detailsTarget === 'goals' || goalPane) && entityDetail ? <GoalList key={entityDetail.id} agentDid={entityDetail.id} active={detailsTarget === 'goals'} onBack={handleCloseDetails} onOpen={goal => { setPanelGoal(goal); setDetailsTarget('goal') }} onNew={() => startGoal(entityDetail.id)} /> : null
  // What lies under the topmost pane stays mounted, so going back finds it as it was left.
  const agentLayers = [['agent', agentPane], ['goals', goalsPane], ['goal', goalPane], ['worklog', worklogPane]] as const
  const topLayer = agentLayers.findLast(([, pane]) => pane)?.[0]
  const agentDetails = agentPane ? <div className="relative h-full" data-testid="agent-details">{agentLayers.map(([id, pane]) => pane ? <div key={id} className="absolute inset-0" hidden={id !== topLayer} inert={id !== topLayer}>{pane}</div> : null)}</div> : null
  const detailsPane = agentDetails ?? (detailsTarget === 'profile' && profile ? <ProfileDetails key={profile.did} params={{ canMessage: true, ...profile }} onMessage={profile.canMessage === false ? undefined : person => messageProfile(person.did, person.name, person.kind === 'agent' ? 'agent' : 'person')} onClose={handleCloseDetails} /> : detailsTarget === 'message' && activeSession && selectedEntity && detailMessageId ? <MessageDetails key={`${viewerSessionKey(context, activeSession.id)}:${detailMessageId}`} context={reading} entityId={selectedEntity.id} sessionId={activeSession.id} messageId={detailMessageId} initialWorklog={detailWorklog ?? undefined} reader={messageReader} displayName={nameOf} onClose={handleCloseDetails} /> : detailsTarget === 'session' && sessionDetailsProps ? <SessionDetails key={viewerSessionKey(context, sessionDetailsProps.session.id)} {...sessionDetailsProps} /> : detailsTarget === 'entity' && entityDetail ? <EntityDetails entity={entityDetail} context={context} groupInvite={groupInvite} onClose={handleCloseDetails} onCreateGroup={canManage ? openCreateGroup : undefined} onEntityPreferences={canManage ? updateEntityPreferences : undefined} /> : null)
  const entityListExtras = { hasMore: store.hasMoreEntities(context), onLoadMore: () => store.loadMoreEntities(context), onCreateGroup: canManage ? () => openCreateGroup() : undefined }
  const newChatLabel = t('messagehub.newChat')
  const newGroupLabel = t('messagehub.group.create')
  const createItems: HeaderMenuItem[] = [
    { key: 'chat', label: newChatLabel, icon: <MessageSquarePlus size={16} />, menuIcon: 'new', onSelect: openNewChat, disabled: !canManage, testId: 'new-chat' },
    { key: 'group', label: newGroupLabel, icon: <Users size={16} />, menuIcon: 'add', onSelect: () => openCreateGroup(), disabled: !canManage, testId: 'new-group' },
    { key: 'join', label: t('messagehub.group.joinGroup'), icon: <LogIn size={16} />, menuIcon: 'link', onSelect: () => { void openJoinGroup() }, disabled: !canManage, testId: 'join-group' },
  ]
  const reportFailure = (title: string, body: string) => {
    if (contextActive.current) void dialog.open({
      title, size: 'sm',
      renderBody: () => <p role="alert" className="text-sm">{body}</p>,
      renderActions: controls => <button type="button" className={hubButtonClass} onClick={() => controls.close()}>{t('messagehub.close')}</button>,
    })
  }
  const toggleMute = async () => {
    if (!activeSession || !canManage) return
    const muted = store.preferences(context, activeSession.id).muted
    try {
      await store.updatePreferences(context, activeSession.id, { muted: !muted })
    } catch {
      reportFailure(t(muted ? 'messagehub.unmute' : 'messagehub.mute'), t('messagehub.sessionMenu.failed'))
    }
  }
  const clearHistory = async () => {
    const session = activeSession
    if (!session || !canManage) return
    const title = t('messagehub.sessionMenu.clearHistory')
    if (!await confirmGroupAction(dialog, t, { title, body: t('messagehub.sessionMenu.clearHistoryConfirm', undefined, { name: store.title(context, session) }), confirm: title })) return
    try {
      await store.clearHistory(context, session.id)
    } catch {
      reportFailure(title, t('messagehub.sessionMenu.failed'))
    }
  }
  const markAllRead = async () => {
    if (!canManage || markingAllRead) return
    setMarkingAllRead(true)
    try {
      await store.markAllRead(context)
    } catch {
      reportFailure(t('messagehub.header.markAllRead'), t('messagehub.header.markAllReadFailed'))
    } finally {
      // The notices were acknowledged on the host: the cards on screen read their state again.
      void getNotifyWatch().resync()
      if (contextActive.current) setMarkingAllRead(false)
    }
  }
  const moreItems: HeaderMenuItem[] = [
    ...(canManage ? [{ key: 'mark-all-read', label: t(markingAllRead ? 'messagehub.header.markingAllRead' : 'messagehub.header.markAllRead'), icon: <CheckCheck size={16} />, menuIcon: 'check', onSelect: () => { void markAllRead() }, disabled: markingAllRead || (!store.hasMoreEntities(context) && !store.sessions(context).some(session => session.unreadCount > 0)), testId: 'mark-all-read' }] : []),
    // On a phone the title row's minimize leads to the desktop.
    ...(onHome && isDesktop ? [{ key: 'home', label: t('messagehub.home', 'Back to desktop'), icon: <House size={16} />, onSelect: onHome, testId: 'messagehub-home' }] : []),
    ...(mediaHost ? [{ key: 'media', label: t('messagehub.media.settings', 'Media settings'), icon: <ImagePlay size={16} />, menuIcon: 'settings', onSelect: () => mediaHost.openSettings(), testId: 'media-settings' }] : []),
    ...(isDesktop ? [{ key: 'collapse', label: t('messagehub.collapseEntityList', 'Collapse entity list'), icon: <PanelLeftClose size={16} />, onSelect: handleCollapseEntityList, testId: 'collapse-entity-list' }] : []),
  ]
  const ownerStatus = store.ownerStatus(context)
  const refreshing = ownerStatus.phase === 'ready' && ownerStatus.refreshing
  const syncStatus = !zoneReachable ? t('messagehub.sync.offline') : refreshing ? t('states.loading') : store.syncStatus(context) === 'connecting' ? t('messagehub.sync.connecting') : undefined
  const entityListHeader = {
    identity, syncStatus, createItems, moreItems,
    onEntityPreferences: canManage ? updateEntityPreferences : undefined,
    isEditable: (entity: { id: string }) => store.sessions(context, entity.id).length > 0,
  }
  const conversationSpace = layoutWidth - (isEntityListCollapsed ? ENTITY_LIST_COLLAPSED_WIDTH : entityListWidth)
  const sessionSidebarInline = conversationSpace - sessionSidebarWidth >= CONVERSATION_MIN_READING_WIDTH
  const detailsWidth = detailsTarget === 'message' || detailsTarget === 'worklog' || detailsTarget === 'goal' ? 640 : detailsTarget === 'agent' || detailsTarget === 'goals' ? AGENT_PANEL_WIDTH : DETAILS_PANEL_WIDTH
  const detailsInline = conversationSpace - (showSessionSidebar && sessionSidebarInline ? sessionSidebarWidth : 0) - detailsWidth >= CONVERSATION_MIN_READING_WIDTH
  const closeDesktopDrawer = (event: React.KeyboardEvent) => {
    if (event.key !== 'Escape' || event.defaultPrevented) return
    if (showDetails && !detailsInline) { event.preventDefault(); handleCloseDetails() }
    else if (showSessionSidebar && !sessionSidebarInline) { event.preventDefault(); setShowSessionSidebar(false) }
  }

  // On the touch layout a swipe to the right over the Agent panel goes back to the conversation, over its goals one step back.
  const panelSwipe = useSwipe({ onRight: !isDesktop && (detailsTarget === 'agent' || detailsTarget === 'goals' || detailsTarget === 'goal') ? handleCloseDetails : undefined })

  const desktopSessionSidebarPane = showSessionSidebar && !sessionSidebarInline ? (
    <>
      <div className="absolute inset-0 z-30" style={{ background: 'color-mix(in srgb, var(--cp-shadow) 22%, transparent)' }} onClick={() => setShowSessionSidebar(false)} />
      <div
        className="absolute inset-y-0 left-0 z-40"
        style={{
          width: sessionSidebarWidth,
          maxWidth: '85%',
          borderRight: '1px solid var(--cp-border)',
          background: 'var(--cp-surface-opaque)',
          boxShadow: 'var(--cp-panel-shadow)',
        }}
      >
        <SessionSidebar
          {...sidebarProps}
          sessions={sessions}
          activeSessionId={activeSession?.id ?? null}
          onSelectSession={handleSelectSession}
          onClose={() => setShowSessionSidebar(false)}
          showHeader={false}
        />
      </div>
    </>
  ) : showSessionSidebar ? (
    <>
      <div
        ref={sessionSidebarPaneRef}
        className="h-full flex-shrink-0"
        style={{
          width: sessionSidebarWidth,
          minWidth: SESSION_SIDEBAR_MIN_WIDTH,
          maxWidth: SESSION_SIDEBAR_MAX_WIDTH,
          borderRight: '1px solid var(--cp-border)',
          background: 'var(--cp-surface)',
        }}
      >
        <SessionSidebar
          {...sidebarProps}
          sessions={sessions}
          activeSessionId={activeSession?.id ?? null}
          onSelectSession={handleSelectSession}
          onClose={() => setShowSessionSidebar(false)}
          showHeader={false}
        />
      </div>

      <PaneSplitter
        label={t('messagehub.resizeSessionList', 'Resize session list')}
        active={isResizingSessionSidebar}
        value={sessionSidebarWidth}
        min={SESSION_SIDEBAR_MIN_WIDTH}
        max={sessionSidebarDragMax}
        onPointerDown={sessionSidebarResizer.onPointerDown}
        onKeyDown={sessionSidebarResizer.onKeyDown}
        testId="session-sidebar-splitter"
      />
    </>
  ) : null

  if (!isDesktop) {
    return (
      <HubProfileContext.Provider value={profileContext}>
      <div className="relative h-full w-full" style={{ background: 'var(--cp-bg)', zIndex: 1 }}>
        {mobileView === 'entity-list' ? (
          <EntityList
            entities={entities}
            selectedEntityId={selectedEntityId}
            filter={filter}
            searchQuery={searchQuery}
            {...entityListHeader}
            enableDrilldownNavigation
            useCompactInlineChildren
            childNavigationTrigger="icon"
            drilldownPath={entityListDrilldownPath}
            onDrilldownPathChange={setEntityListDrilldownPath}
            {...entityListExtras}
            onSelectEntity={handleSelectEntity}
            onFilterChange={setFilter}
            onSearchChange={setSearchQuery}
            phone
          />
        ) : null}

        {mobileView !== 'entity-list' && selectedEntity ? (
          <div className="relative h-full" inert={mobileView === 'details' && !!detailsPane}>
            <ConversationView
              {...conversationProps}
              key={conversationKey}
              entity={selectedEntity}
              session={activeSession}
              onOpenSessionSidebar={() => setShowSessionSidebar(value => !value)}
              otherSessionsUnread={otherSessionsUnread}
              isSessionSidebarOpen={showSessionSidebar}
              phone
              covered={mobileView === 'details' && !!detailsPane}
            />

            {showSessionSidebar ? (
              <>
                <div
                  className="absolute inset-0 z-40"
                  style={{ background: 'color-mix(in srgb, var(--cp-shadow) 30%, transparent)' }}
                  onClick={() => setShowSessionSidebar(false)}
                />
                {/* Under the title row, whose list button closes it again. */}
                <div
                  className="absolute left-0 z-50"
                  style={{ width: 280, top: INSET_TOP, bottom: 0, paddingBottom: insetBottom, background: 'var(--cp-surface)' }}
                >
                  <SessionSidebar
          {...sidebarProps}
                    sessions={sessions}
                    activeSessionId={activeSession?.id ?? null}
                    onSelectSession={handleSelectSession}
                    onClose={() => setShowSessionSidebar(false)}
                  />
                </div>
              </>
            ) : null}
          </div>
        ) : null}

        {mobileView === 'details' && detailsPane ? (
          <div className="absolute inset-x-0 bottom-0 z-50" style={{ top: INSET_TOP, paddingBottom: insetBottom, background: 'var(--cp-surface-opaque)' }} data-testid="mobile-details" {...panelSwipe}>
            {detailsPane}
          </div>
        ) : null}
      </div>
      </HubProfileContext.Provider>
    )
  }

  return (
    <HubProfileContext.Provider value={profileContext}>
    <div
      ref={desktopLayoutRef}
      className="relative flex h-full w-full"
      onKeyDown={closeDesktopDrawer}
      style={{
        background: 'var(--cp-bg)',
        zIndex: 1,
        cursor: isResizingEntityList || isResizingSessionSidebar ? 'col-resize' : 'default',
      }}
    >
      <div
        ref={entityListPaneRef}
        className="h-full flex-shrink-0"
        style={{
          width: isEntityListCollapsed ? ENTITY_LIST_COLLAPSED_WIDTH : entityListWidth,
          minWidth: isEntityListCollapsed ? ENTITY_LIST_COLLAPSED_WIDTH : ENTITY_LIST_MIN_WIDTH,
          maxWidth: isEntityListCollapsed ? ENTITY_LIST_COLLAPSED_WIDTH : ENTITY_LIST_MAX_WIDTH,
          borderRight: '1px solid var(--cp-border)',
          background: 'var(--cp-surface)',
        }}
      >
        {isEntityListCollapsed ? (
          <div className="flex h-full flex-col items-center gap-3 px-2 py-4">
            <button
              type="button"
              onClick={handleExpandEntityList}
              className="flex h-10 w-10 items-center justify-center rounded-lg transition-colors hover:bg-[color:color-mix(in_srgb,var(--cp-text)_6%,transparent)] hover:text-[color:var(--cp-text)]"
              style={{ color: 'var(--cp-muted)' }}
              aria-label={t('messagehub.expandEntityList', 'Expand entity list')}
              title={t('messagehub.expandEntityList', 'Expand entity list')}
            >
              <ChevronRight size={18} />
            </button>
            <div
              className="flex flex-1 items-center justify-center"
              style={{ color: 'var(--cp-muted)' }}
            >
              <span
                className="text-[13px] font-medium"
                style={{ writingMode: 'vertical-rl', textOrientation: 'mixed' }}
              >
                {t('messagehub.entitiesShort', 'Entities')}
              </span>
            </div>
          </div>
        ) : (
          <EntityList
            entities={entities}
            selectedEntityId={selectedEntityId}
            filter={filter}
            searchQuery={searchQuery}
            enableDrilldownNavigation
            useCompactInlineChildren
            {...entityListHeader}
            {...entityListExtras}
            onSelectEntity={handleSelectEntity}
            onFilterChange={setFilter}
            onSearchChange={setSearchQuery}
          />
        )}
      </div>

      <PaneSplitter
        label={t('messagehub.resizeEntityList', 'Resize entity list')}
        active={isResizingEntityList}
        disabled={isEntityListCollapsed}
        value={entityListWidth}
        min={ENTITY_LIST_MIN_WIDTH}
        max={ENTITY_LIST_MAX_WIDTH}
        onPointerDown={entityListResizer.onPointerDown}
        onKeyDown={entityListResizer.onKeyDown}
        testId="entity-list-splitter"
      />

      <div className="h-full min-w-0 flex-1">
        {selectedEntity ? (
          <ConversationView
              {...conversationProps}
              key={conversationKey}
            entity={selectedEntity}
            session={activeSession}
            onOpenSessionSidebar={() => setShowSessionSidebar((prev) => !prev)}
            otherSessionsUnread={otherSessionsUnread}
            leadingPane={desktopSessionSidebarPane}
            isSessionSidebarOpen={showSessionSidebar}
          />
        ) : (
          <EmptyConversation action={<div className="flex flex-wrap justify-center gap-2"><button className={`${hubButtonClass} flex items-center gap-2`} type="button" disabled={!canManage} onClick={openNewChat}><SquarePen size={16} />{newChatLabel}</button><button className={`${hubButtonClass} flex items-center gap-2`} type="button" disabled={!canManage} onClick={() => openCreateGroup()}><Users size={16} />{newGroupLabel}</button></div>} />
        )}
      </div>

      {/* One element for both placements, so a pane that changes width (a work log opened from the Agent panel) is not mounted again. */}
      {showDetails && entityDetail ? (
        <>
          {detailsInline ? null : <div className="absolute inset-0 z-40" style={{ background: 'color-mix(in srgb, var(--cp-shadow) 22%, transparent)' }} onClick={handleCloseDetails} />}
          <div
            className={detailsInline ? 'h-full flex-shrink-0' : 'absolute inset-y-0 right-0 z-50'}
            style={detailsInline ? { width: detailsWidth, borderLeft: '1px solid var(--cp-border)' } : {
              width: detailsWidth,
              maxWidth: '90%',
              borderLeft: '1px solid var(--cp-border)',
              background: 'var(--cp-surface-opaque)',
              boxShadow: 'var(--cp-panel-shadow)',
            }}
          >
            {detailsPane}
          </div>
        </>
      ) : null}
    </div>
    </HubProfileContext.Provider>
  )
}

/** Who gets what another App shared. Gone when a later share takes its place. */
function ReceivedShareForm({ context, share, onPick, onClose }: { context: MessageHubContext; share: ShareRequest; onPick: (entity: Entity) => Promise<void>; onClose: () => void }) {
  const { t } = useI18n()
  const current = useReceivedShare()
  const gone = current?.requestId !== share.requestId
  const close = useRef(onClose)
  useEffect(() => { if (gone) close.current() }, [gone])
  return <PickEntityForm
    context={context}
    preview={shareSummary(t, share)}
    pendingLabel={t('messagehub.share.preparing')}
    failure={(error, entity) => shareErrorText(t, error) ?? t('messagehub.share.failed', undefined, { name: entity.name })}
    onPick={async entity => { await onPick(entity); onClose() }}
    onCancel={() => { standaloneFrame.settleShare(share.requestId, 'canceled'); onClose() }}
  />
}

function EmptyConversation({ action }: { action?: React.ReactNode }) {
  const { t } = useI18n()

  return (
    <div
      className="flex h-full flex-col items-center justify-center gap-3"
      style={{ color: 'var(--cp-muted)', background: 'var(--cp-message-canvas)' }}
    >
      <MessageSquare size={48} strokeWidth={1.2} />
      <p className="text-sm">
        {t('messagehub.selectConversation', 'Select a conversation to start')}
      </p>
      {action}
    </div>
  )
}

/** The draggable vertical splitter next to a resizable pane (a `separator`, not a button, so clicking it does not steal focus). */
function PaneSplitter({ label, active, disabled = false, value, min, max, onPointerDown, onKeyDown, testId }: {
  label: string
  active: boolean
  disabled?: boolean
  value: number
  min: number
  max: number
  onPointerDown: (event: React.PointerEvent<HTMLElement>) => void
  onKeyDown: (event: React.KeyboardEvent<HTMLElement>) => void
  testId: string
}) {
  return (
    <div
      role="separator"
      aria-orientation="vertical"
      aria-label={label}
      aria-valuenow={Math.round(value)}
      aria-valuemin={Math.round(min)}
      aria-valuemax={Math.round(max)}
      aria-disabled={disabled || undefined}
      aria-hidden={disabled || undefined}
      tabIndex={disabled ? -1 : 0}
      title={disabled ? undefined : label}
      className="group relative h-full flex-shrink-0 outline-none focus-visible:ring-2 focus-visible:ring-[color:var(--cp-accent)]"
      onPointerDown={onPointerDown}
      onKeyDown={onKeyDown}
      data-testid={testId}
      data-active={active || undefined}
      style={{
        width: PANEL_SPLITTER_WIDTH,
        marginLeft: -(PANEL_SPLITTER_WIDTH / 2),
        marginRight: -(PANEL_SPLITTER_WIDTH / 2),
        cursor: disabled ? 'default' : 'col-resize',
        pointerEvents: disabled ? 'none' : undefined,
        background: 'transparent',
        zIndex: 10,
        touchAction: 'none',
      }}
    >
      <span
        className="pointer-events-none absolute left-1/2 w-px rounded-full transition-[transform,background-color] duration-150"
        style={{
          top: 16,
          bottom: 16,
          transform: `translateX(-50%) scaleX(${active ? 3 : 1})`,
          background: active ? 'var(--cp-accent)' : 'var(--cp-border)',
        }}
      />
    </div>
  )
}
