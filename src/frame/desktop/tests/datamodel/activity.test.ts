/// <reference types="vite/client" />
import { buckyos, TaskOutcome, TaskPhase, type NotifyStatus, type NotifyView } from 'buckyos'
import { MessageHubApiStore } from '../../src/app/messagehub/api/store.ts'
import { messageRows } from '../../src/desktop/tray/messageRows.ts'
import { nextNotificationHint } from '../../src/desktop/tray/notificationHints.ts'
import { ConversationReader } from '@buckyos/desktop-shared/activity/conversations'
import { notifyItem } from '@buckyos/desktop-shared/activity/notifies'
import type { ZoneChannel } from '@buckyos/desktop-shared/channel'
import type { ProjectionLabels } from '@buckyos/desktop-shared/messagehub/projection'
import type { MailboxRecord, SessionSummary } from '@buckyos/desktop-shared/messagehub/wire'

const OWNER = 'did:bns:me'
const ALICE = 'did:bns:alice'
const BOB = 'did:bns:bob'
const GROUP = 'did:bns:team'
const ZONE = 'did:bns:zone'
const AGENT = 'did:bns:jarvis.me'

function equal(actual: unknown, expected: unknown, what = '') {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw Error(`${what}\nexpected ${JSON.stringify(expected)}\nreceived ${JSON.stringify(actual)}`)
}

// The Desktop's English words, as MessageHub passes them (i18n falls back to them without a page).
const labels: ProjectionLabels = {
  direct: 'Direct Message', groupMain: 'Group chat', untitled: 'Untitled session', unassigned: 'Unassigned sessions', unassignedDescription: '',
  you: 'You', previewImage: '[Image]', previewAttachment: '[Attachment]', previewVoice: '[Voice message]', previewUnavailable: 'Message unavailable',
  systemNotify: 'System notifications', notifyCategories: { todo: 'To-do', agent: 'Agent', app: 'App notifications' },
}

// ── A Zone answering both the Shell's store and a channel ──

interface FakeSession { id: string; from: string; text: string; at: number; unread: number; kind?: 'chat' | 'group_msg'; title?: string; origin?: string; peer?: string }

function zone(sessions: FakeSession[], options: { muted?: string[]; titles?: Record<string, string>; notifies?: NotifyView[]; summary?: 'ok' | 'missing' } = {}) {
  const calls: Array<{ method: string; params: Record<string, unknown> }> = []
  const notifies = new Map((options.notifies ?? []).map((view) => [view.notify_id, view]))
  const records = new Map(sessions.map((session) => [session.id, Array.from({ length: session.unread }, (_, index) => ({ id: `${session.id}:${index}`, at: session.at - index, read: false }))]))
  const unreadOf = (session: FakeSession) => records.get(session.id)!.filter((record) => !record.read).length
  const summaryOf = (session: FakeSession): SessionSummary => {
    const group = session.kind === 'group_msg'
    const record: MailboxRecord = { record_id: `${session.id}:0`, mailbox: OWNER, owner: OWNER, box_kind: 'INBOX', msg_id: `msg:${session.id}`, state: 'UNREAD', from: session.from, to: OWNER, session_id: session.id, sort_key: session.at, created_at_ms: session.at, updated_at_ms: session.at }
    return {
      session_id: session.id, unread_count: unreadOf(session), updated_at_ms: session.at, last_activity_ms: session.at, request_count: 0, lifecycle: 'active',
      last_record: { record, msg: { from: session.from, to: [group ? GROUP : OWNER], kind: session.kind ?? 'chat', created_at_ms: session.at, content: { content: session.text } } },
      ...(session.peer ? { state: { owner: OWNER, session_id: session.id, lifecycle: 'active', registered: true, origin: session.origin, peer_did: session.peer, title: session.title, created_at_ms: 1, updated_at_ms: 1 } } : {}),
    }
  }
  const call = (method: string, params: Record<string, unknown>): unknown => {
    calls.push({ method, params })
    switch (method) {
      case 'user.get': return { local_profile: { did: OWNER } }
      case 'agent.list': return { agents: [{ agent_did: AGENT }] }
      case 'contact.list_contacts': return [
        { did: ALICE, name: 'Alice', avatar: 'data:image/png;base64,aaa', source: 'manual_create', is_verified: true, access_level: 'allow', created_at: 1, updated_at: 1 },
        { did: BOB, name: 'Bob', source: 'manual_create', is_verified: true, access_level: 'allow', created_at: 1, updated_at: 1 },
      ]
      case 'group.list_by_member': return { items: [{ obj_id: 'x', doc: { id: GROUP, owner: OWNER, controller: OWNER, host: ZONE, profile: { name: 'Team' }, revision: '1', lifecycle: 'active' } }] }
      case 'ui_session.list_state': {
        const id = String(params.session_id)
        return [
          ...(options.muted?.includes(id) ? [{ session_id: id, key: 'ui.muted', value: true, updated_at_ms: 1 }] : []),
          ...(options.titles?.[id] ? [{ session_id: id, key: 'ui.title', value: options.titles[id], updated_at_ms: 1 }] : []),
        ]
      }
      case 'msg.list_sessions': return { items: [...sessions].sort((a, b) => b.at - a.at).map(summaryOf) }
      case 'msg.list_session': return { items: records.get(String(params.session_id))!.map((record) => ({ record_id: record.id, msg_id: record.id, direction: 'in', box_kind: 'INBOX', sort_key: record.at, from: ALICE, to: OWNER, recipient_state: record.read ? 'READ' : 'UNREAD' })) }
      case 'msg.update_record_state': {
        const record = [...records.values()].flat().find((item) => item.id === params.record_id)!
        record.read = params.new_state === 'READ'
        return { record_id: record.id, state: params.new_state }
      }
      case 'notify.summary':
        if (options.summary === 'missing') throw Error('RPC error: Unknown method: notify.summary')
        return { notify: { open: 7, todo: 1, agent: 2, app: 4 }, messages: { unread: 9 } }
      case 'notify.list': {
        const wanted = params.status as NotifyStatus[] | undefined
        const [at, id] = typeof params.cursor === 'string' ? params.cursor.split('|') : []
        const matching = [...notifies.values()]
          .filter((view) => (!wanted || wanted.includes(view.status)) && (!params.kind || view.kind === params.kind))
          .sort((a, b) => b.created_at_ms - a.created_at_ms || b.notify_id.localeCompare(a.notify_id))
          .filter((view) => at === undefined || view.created_at_ms < Number(at) || (view.created_at_ms === Number(at) && view.notify_id < id))
        const items = matching.slice(0, Number(params.limit ?? 50))
        const last = items[items.length - 1]
        return { items, ...(matching.length > items.length ? { next_cursor: `${last.created_at_ms}|${last.notify_id}` } : {}) }
      }
      case 'notify.get': return notifies.get(String(params.notify_id))
      case 'notify.ack':
      case 'notify.dismiss': {
        const view = { ...notifies.get(String(params.notify_id))!, status: method === 'notify.ack' ? 'read' : 'dismissed' } as NotifyView
        notifies.set(view.notify_id, view)
        return view
      }
      case 'list_task_schemas': return { schemas: [] }
      case 'list_tasks': return { tasks: [] }
      default: throw Error(`Unexpected RPC ${method}`)
    }
  }
  const channel: ZoneChannel = {
    rpc: async <T>(_service: string, method: string, params: Record<string, unknown> = {}) => call(method, params) as T,
    fetch: () => Promise.reject(Error('no fetch')),
  }
  return { call, channel, calls, notifies, records }
}

const CHATS: FakeSession[] = [
  { id: `dm:${ALICE}`, from: ALICE, text: 'hello\nthere', at: 5_000, unread: 2 },
  { id: 'topic-1', from: ALICE, text: 'about the trip', at: 6_000, unread: 1, peer: ALICE, origin: 'manual', title: 'Trip' },
  { id: `dm:${BOB}`, from: BOB, text: 'muted', at: 7_000, unread: 4 },
  { id: GROUP, from: BOB, text: 'standup?', at: 4_000, unread: 3, kind: 'group_msg' },
  { id: `dm:${AGENT}`, from: AGENT, text: 'done', at: 3_000, unread: 0 },
  { id: 'sysnotify:app', from: ZONE, text: 'a notification', at: 9_000, unread: 5, peer: ZONE, origin: 'manual' },
]

// ── Messages ──

Deno.test('an unread conversation reads the same from msg-center alone as from the MessageHub store', async () => {
  const backend = zone(CHATS, { muted: [`dm:${BOB}`], titles: { 'topic-1': 'Trip to Lisbon' } })
  const rows = await new ConversationReader({ channel: backend.channel, userId: 'me', owner: OWNER, labels: () => labels }).read()
  equal(rows.unread, 6, 'muted and notification sessions do not count')
  equal(rows.items, [
    { sessionId: 'topic-1', entityId: ALICE, title: 'Alice · Trip to Lisbon', avatar: 'data:image/png;base64,aaa', isGroup: false, text: 'about the trip', unreadCount: 1, timestamp: 6_000 },
    { sessionId: `dm:${ALICE}`, entityId: ALICE, title: 'Alice · Direct Message', avatar: 'data:image/png;base64,aaa', isGroup: false, text: 'hello', unreadCount: 2, timestamp: 5_000 },
    { sessionId: GROUP, entityId: GROUP, title: 'Team', isGroup: true, senderName: 'Bob', text: 'standup?', unreadCount: 3, timestamp: 4_000 },
  ])

  const saved = { getCurrentIdentity: buckyos.getCurrentIdentity, getAccountInfo: buckyos.getAccountInfo, getServiceRpcClient: buckyos.getServiceRpcClient }
  buckyos.getCurrentIdentity = async () => ({ kind: 'anonymous' })
  buckyos.getAccountInfo = async () => ({ user_id: 'me', user_name: 'Me', session_token: 'test-only' })
  buckyos.getServiceRpcClient = (() => ({ call: async (method: string, params: Record<string, unknown>) => backend.call(method, params) })) as unknown as typeof buckyos.getServiceRpcClient
  try {
    const store = new MessageHubApiStore()
    await store.initialize()
    const context = store.defaultContext()
    await store.loadPreferences(context, CHATS.map((session) => session.id))
    equal(messageRows(store, context), rows, 'the Shell tray')
  } finally {
    Object.assign(buckyos, saved)
  }
})

// ── Notification hints ──

function notice(id: string, at: number, patch: Partial<NotifyView> = {}): NotifyView {
  return { notify_id: id, url: `/messagehub?notify=${id}`, to_user: 'me', kind: 'notice', category: 'app', level: 'normal', status: 'open', prompt: { title: id, controls: [] }, source: {}, created_at_ms: at, ...patch }
}

Deno.test('download hints use failure time and browser origin without changing the order of the inbox', () => {
  const now = 1_800_000_000_000
  const source = { event_type: 'task.failed', app_id: 'system:control-panel', subject_task_id: 't-42', link: '/taskcenter?taskid=t-42' }
  const download = (at: number, occurred_at_ms?: number) => notifyItem(notice('d', at, { level: 'timely', source: { ...source, occurred_at_ms } }))
  const local = (at: number, occurred?: number) => {
    const item = download(at, occurred)
    item.downloadFailure!.origin = {}
    return item
  }
  const prior = nextNotificationHint(null, [], true, now).baseline
  const delayed = local(now, now - 14 * 60_000)
  equal(delayed.timestamp, now)
  equal(delayed.downloadFailure?.occurredAt, now - 14 * 60_000)
  equal(nextNotificationHint(prior, [delayed], true, now).hint, undefined)
  equal(nextNotificationHint(prior, [local(now - 60_001)], true, now).hint, undefined)
  equal(nextNotificationHint(prior, [local(now - 60_000)], true, now).hint?.notifyId, 'd')
  equal(nextNotificationHint(prior, [download(now)], true, now).hint, undefined)
  const urgent = notifyItem(notice('urgent', now - 120_000, { level: 'urgent' }))
  equal(nextNotificationHint(prior, [delayed, urgent], true, now).hint?.notifyId, 'urgent')
  equal(nextNotificationHint(prior, [{ ...local(now), level: 'quiet' }], true, now).hint, undefined)
  equal(nextNotificationHint(prior, [{ ...local(now), status: 'read' }], true, now).hint, undefined)
  // Only what is timely interrupts: a normal notice is counted by the bell and shows no hint.
  equal(nextNotificationHint(prior, [notifyItem(notice('app', now - 120_000))], true, now).hint, undefined)
  equal(nextNotificationHint(prior, [notifyItem(notice('app', now - 120_000, { level: 'timely' }))], true, now).hint?.notifyId, 'app')
  equal(nextNotificationHint(prior, [notifyItem(notice('ask', now - 120_000, { kind: 'input', level: 'urgent' }))], true, now).hint?.notifyId, 'ask')
})

Deno.test('a failure arriving before download.create returns can pop up once while still open and visible', () => {
  const now = 1_800_000_000_000
  const source = { event_type: 'task.failed', app_id: 'system:control-panel', subject_task_id: 't', link: '/taskcenter?taskid=t' }
  // A download failure is sent as `timely` (`download_notice`).
  const item = notifyItem(notice('d', now, { level: 'timely', source }))
  const local = { ...item, downloadFailure: { ...item.downloadFailure!, origin: {} } }
  const first = nextNotificationHint(null, [local], true, now)
  equal(first.hint, undefined)
  equal(nextNotificationHint(first.baseline, [local], true, now).hint, undefined)
  const before = nextNotificationHint(null, [notifyItem(notice('other', now))], true, now).baseline
  const pending = nextNotificationHint(before, [item], true, now)
  equal(pending.hint, undefined)
  const matched = nextNotificationHint(pending.baseline, [local], true, now + 500)
  equal(matched.hint?.notifyId, 'd')
  equal(nextNotificationHint(matched.baseline, [local], true, now + 600).hint, undefined)
  equal(nextNotificationHint(pending.baseline, [local], true, now + 60_001).hint, undefined)
  const acked = nextNotificationHint(pending.baseline, [], true, now)
  equal(nextNotificationHint(acked.baseline, [local], true, now).hint, undefined)
  const hidden = nextNotificationHint(before, [item], false, now)
  equal(nextNotificationHint(hidden.baseline, [local], true, now).hint, undefined)
})
