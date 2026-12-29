/**
 * Readers behind the status-bar trays (loaded on demand by `trayModel.ts`):
 *
 * - messages: the shared MessageHub store, synchronised like MessageHub does
 *   (msg-center kevents plus a slow poll);
 * - notifications: `notify.list {status: [open]}` through MessageHub's
 *   notification cache, read again when a notification changes or the system
 *   notification sessions receive something;
 * - tasks: TaskMgr tasks of the schemas whose `presentation_schema` asks for
 *   system notifications, created by the viewer in the last days.
 *
 * Mock mode reads the MessageHub mock store, the mock notifications and the
 * mock downloads instead.
 */
import { buckyos, TaskPhase, type TaskOutcome } from 'buckyos'
import { getMessageHubStore, isMessageHubMock } from '../../app/messagehub/store'
import { getNotifyWatch } from '../../app/messagehub/notify'
import { fetchAccountUsername } from '../../app/messagehub/datamodel/sessionApi'
import type { MessageHubContext } from '../../app/messagehub/types'
import { shellChannel } from '../../api/channel'
import { localDownloads, onDownloadCreated } from '../../api/downloadOrigins'
import { onZoneRecovered } from '../../api/zone_link'
import { isMockRuntime } from '../../runtime'
import { loop } from '@buckyos/desktop-shared/activity/loop'
import type { UnreadConversations } from '@buckyos/desktop-shared/activity/messages'
import { orderTasks, type ActivityNotifyItem, type ActivityTaskItem } from '@buckyos/desktop-shared/activity/model'
import { notifyItem } from '@buckyos/desktop-shared/activity/notifies'
import { watchSummary, type SummaryWatch } from '@buckyos/desktop-shared/activity/summary'
import { createTaskReader, taskState, TRAY_TASK_WINDOW, type TaskReader } from '@buckyos/desktop-shared/activity/tasks'
import { messageRows } from './messageRows'
import type { TrayRuntimeSink } from './trayModel'

const MAX_MESSAGE_ROWS = 30
const MAX_NOTIFY_ROWS = 50
const NOTIFY_POLL_MS = 30_000
/** Task reads while one is running (progress) / while none is. */
const TASK_ACTIVE_POLL_MS = 2_000
const TASK_IDLE_POLL_MS = 20_000

function visible(): boolean {
  return typeof document === 'undefined' || document.visibilityState !== 'hidden'
}

/* ── Counts ── */

/** The mock runtime counts what is listed. */
function startSummary(onChange: () => void): SummaryWatch {
  if (isMessageHubMock()) return { current: () => null, kick: () => undefined, stop: () => undefined }
  return watchSummary(shellChannel, onChange)
}

/* ── Messages ── */

/** The system notification sessions changed: something arrived or was read. */
function notifySignature(context: MessageHubContext): string {
  const store = getMessageHubStore()
  return store
    .sessions(context)
    .filter((session) => store.findEntity(context, session.entityId)?.systemNotify)
    .map((session) => `${session.id}:${session.lastActiveAt}:${session.unreadCount}`)
    .join('|')
}

function startMessages(sink: TrayRuntimeSink, summary: SummaryWatch, onNotifySessionsChanged: () => void) {
  const store = getMessageHubStore()
  let stopped = false
  let stopSync: (() => void) | null = null
  let unsubscribe: (() => void) | null = null
  let queued = false
  let lastSignature = ''
  let lastUnread = ''
  let rows: UnreadConversations | null = null

  const show = () => {
    if (!rows || stopped) return
    const { unread, items } = rows
    sink.setMessages({ status: 'ready', unread: summary.current()?.messages.unread ?? unread, items: items.slice(0, MAX_MESSAGE_ROWS) })
  }
  const publish = (context: MessageHubContext) => {
    queued = false
    if (stopped) return
    rows = messageRows(store, context)
    show()
    const unreadRows = rows.items.map((item) => `${item.sessionId}:${item.unreadCount}`).join('|')
    if (unreadRows !== lastUnread) {
      lastUnread = unreadRows
      summary.kick()
    }
    // Muted state lives in per-session preferences, loaded on demand.
    void store.loadPreferences(context, store.sessions(context).filter((session) => session.unreadCount > 0).map((session) => session.id)).catch(() => undefined)
    const signature = notifySignature(context)
    if (signature !== lastSignature) {
      if (lastSignature) onNotifySessionsChanged()
      lastSignature = signature
    }
  }

  store.initialize().then(() => {
    if (stopped) return
    const context = store.defaultContext()
    stopSync = store.startSync(context, null)
    void store.ensureOwner(context)
    unsubscribe = store.subscribe(() => {
      if (queued) return
      queued = true
      queueMicrotask(() => publish(context))
    })
    publish(context)
  }, (error: unknown) => {
    console.warn('status tray: MessageHub unavailable', error)
    if (!stopped) sink.setMessages({ status: 'error', unread: 0, items: [] })
  })

  return {
    show,
    stop: () => {
      stopped = true
      stopSync?.()
      unsubscribe?.()
    },
  }
}

/* ── Notifications ── */

function startNotifies(sink: TrayRuntimeSink, summary: SummaryWatch) {
  let stopped = false
  const watch = getNotifyWatch()
  let items: ActivityNotifyItem[] = []
  let status: 'loading' | 'ready' | 'error' = 'loading'
  const show = () => {
    if (!stopped && status !== 'loading' && watch === getNotifyWatch()) sink.setNotifies(status, items, summary.current()?.notify.open ?? items.length)
  }
  const matchDownloads = () => {
    if (!items.some(item => item.downloadFailure)) return
    const origins = localDownloads()
    items = items.map(item => {
      const failure = item.downloadFailure
      if (!failure) return item
      const origin = origins.get(failure.taskId)
      return { ...item, downloadFailure: { ...failure, origin } }
    })
  }
  const stopDownloads = onDownloadCreated(() => {
    matchDownloads()
    show()
  })
  const reader = loop(async () => {
    summary.kick()
    try {
      const views = await watch.list({ status: ['open'], limit: MAX_NOTIFY_ROWS })
      if (stopped || watch !== getNotifyWatch()) return
      items = views.map(notifyItem).sort((a, b) => b.timestamp - a.timestamp)
      matchDownloads()
      status = 'ready'
    } catch (error) {
      console.warn('status tray: notify.list failed', error)
      status = items.length ? 'ready' : 'error'
    }
    show()
  }, () => NOTIFY_POLL_MS, visible)
  // Answered / acknowledged in MessageHub: read the list again.
  let pending: ReturnType<typeof setTimeout> | null = null
  const unsubscribe = watch.subscribe(() => {
    if (pending) return
    pending = setTimeout(() => { pending = null; reader.kick() }, 300)
  })
  return {
    kick: reader.kick,
    show,
    stop: () => {
      stopped = true
      reader.stop()
      stopDownloads()
      unsubscribe()
      if (pending) clearTimeout(pending)
    },
  }
}

/* ── Tasks ── */

async function mockTaskReader(): Promise<TaskReader> {
  const { listMockDownloads, mockDownloadState } = await import('../../api/downloads_mock')
  return {
    async read() {
      const now = Date.now()
      return listMockDownloads().flatMap((download): ActivityTaskItem[] => {
        const state = mockDownloadState(download, now)
        if (state.phase === 'Terminal' && now - (state.completedAt ?? now) > TRAY_TASK_WINDOW.finishedTtlMs) return []
        const terminal = state.phase === 'Terminal'
        return [{
          taskId: download.taskId,
          title: `Download ${download.filename}`,
          message: state.error,
          state: terminal ? taskState(TaskPhase.Terminal, state.outcome as TaskOutcome | undefined) : 'running',
          progress: terminal ? null : Math.round((state.completedBytes / download.totalBytes) * 100),
          timestamp: terminal ? state.completedAt ?? now : download.createdAt,
        }]
      })
    },
  }
}

function startTasks(sink: TrayRuntimeSink) {
  let stopped = false
  let active = false
  let reader: TaskReader | null = null
  let detachMock: (() => void) | null = null
  const tasks = loop(async () => {
    try {
      if (!reader) {
        if (isMockRuntime()) {
          reader = await mockTaskReader()
          const { subscribeMockDownloads } = await import('../../api/downloads_mock')
          if (stopped) return
          detachMock = subscribeMockDownloads(() => tasks.kick())
        } else {
          reader = createTaskReader({ client: buckyos.getTaskManagerClient(), username: fetchAccountUsername })
        }
      }
      const items = orderTasks(await reader.read())
      active = items.some((task) => task.state === 'running')
      if (!stopped) sink.setTasks(items)
    } catch (error) {
      console.warn('status tray: task read failed', error)
    }
  }, () => (active ? TASK_ACTIVE_POLL_MS : TASK_IDLE_POLL_MS), visible)
  return {
    kick: tasks.kick,
    stop: () => {
      stopped = true
      tasks.stop()
      detachMock?.()
    },
  }
}

/* ── Runtime ── */

export function startTrayRuntime(sink: TrayRuntimeSink): () => void {
  const summary = startSummary(() => {
    notifies.show()
    messages.show()
  })
  const notifies = startNotifies(sink, summary)
  const tasks = startTasks(sink)
  const messages = startMessages(sink, summary, notifies.kick)
  const kickAll = () => {
    notifies.kick()
    tasks.kick()
  }
  const onVisible = () => { if (visible()) kickAll() }
  document.addEventListener('visibilitychange', onVisible)
  const stopRecovered = onZoneRecovered(kickAll)
  const stopRefresh = sink.onRefreshRequest(kickAll)
  return () => {
    messages.stop()
    notifies.stop()
    tasks.stop()
    summary.stop()
    stopRefresh()
    document.removeEventListener('visibilitychange', onVisible)
    stopRecovered()
  }
}
