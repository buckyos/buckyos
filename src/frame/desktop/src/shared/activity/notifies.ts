/* ── System Notify as rows ── */

import type { MsgCenterClient, NotifyView } from 'buckyos'
import { isWorkspacePage, workspaceIdFromAppId } from '../workspaceApps.ts'
import { parseHumanTaskPrompt } from '../messagehub/msgobj.ts'
import { inActivity, newerStatus, messageSessionPath, notifyPath, taskPath, type ActivityNotifyItem } from './model.ts'

/** A page an App may send the user to: an address of its own, or a path of the Zone's root. */
function usableLink(value: unknown): string | undefined {
  const link = typeof value === 'string' ? value.trim() : ''
  return /^(https?:\/\/|\/(?!\/))/i.test(link) ? link : undefined
}

function failedDownload(view: NotifyView) {
  const { event_type, app_id, subject_task_id: taskId, link, occurred_at_ms: at } = view.source ?? {}
  if (view.kind !== 'notice' || event_type !== 'task.failed' || app_id !== 'system:control-panel' ||
      typeof taskId !== 'string' || !taskId || link !== taskPath(taskId)) return
  const occurredAt = typeof at === 'number' && at > 0 ? Math.min(at, view.created_at_ms) : view.created_at_ms
  return { taskId, occurredAt }
}

/** The row of a notification. Its prompt comes from an App and is read the way a card renders it. */
export function notifyItem(view: NotifyView): ActivityNotifyItem {
  const prompt = parseHumanTaskPrompt(view.prompt)
  const title = prompt.title?.trim()
  const message = prompt.message?.trim()
  const link = usableLink(view.source?.link)
  const downloadFailure = failedDownload(view)
  return {
    notifyId: view.notify_id,
    ...(view.activity_policy ? { activityPolicy: view.activity_policy } : {}),
    title: title || message || view.notify_id,
    ...(title && message ? { message } : {}),
    category: view.category,
    kind: view.kind,
    level: view.level,
    status: view.status,
    needsAnswer: view.kind === 'input' && view.status === 'open',
    ...(view.source?.app_id ? { appId: view.source.app_id } : {}),
    ...(view.source?.agent_did ? { agentDid: view.source.agent_did } : {}),
    ...(downloadFailure ? { downloadFailure } : {}),
    ...(link ? { link } : {}),
    timestamp: view.created_at_ms,
  }
}

export function notificationTarget(view: NotifyView) {
  const { event_type: event, app_id: sender, subject_task_id: task, link } = view.source
  const page = (app: string, href: string) => ({ app, path: '/' + href.slice(href.indexOf('?')), href })
  const question = view.question
  if (view.delivery_mode === 'conversation_only' && question) {
    return page('messagehub', messageSessionPath({ entityId: question.from, sessionId: question.session_id, messageId: question.msg_id }))
  }
  const download = failedDownload(view)
  if (download) return page('task-center', taskPath(download.taskId))
  if (view.kind === 'notice' && event === 'task.failed' && task && sender && /^[a-z0-9][a-z0-9.-]*$/.test(sender)
      && link === `/app/${sender}?${new URLSearchParams({ taskid: task })}`) return page(sender, link)
  if (link && sender === 'system:msg-center' && event === 'friend.request' && /^\/messagehub\?entityId=[^&#]+&sessionId=[^&#]+&messageId=[^&#]+$/.test(link)) {
    return page('messagehub', link)
  }
  if (link && ((sender === 'system:homestation' && (event === 'home.follow' || event === 'home.unfollow')) ||
    (sender === 'system:msg-center' && event === 'friend.added')) && /^\/app\/my-network\?entity=[^&#]+$/.test(link)) {
    return page('my-network', link)
  }
  if (link && sender === 'system:homestation' && ((event === 'home.comment' && /^\/homestation\?entry=[^&#]+&comment=[^&#]+$/.test(link)) ||
      (event === 'home.draft.failed' && /^\/homestation\?draft=[^&#]+$/.test(link)))) return page('homestation', link)
  if (link && sender === 'system:aiworkspace' && (!event || ['aiws.comment.direct', 'aiws.comment.participant', 'aiws.comment.resolved'].includes(event))) {
    try {
      const url = new URL(link)
      const host = new URL(view.url).hostname.replace(/^sys\./, '')
      if (url.protocol === 'https:' && workspaceIdFromAppId(url.hostname.split('.')[0]) && url.hostname.split('.').slice(1).join('.') === host
        && !url.username && !url.password && !url.port && !url.hash
        && (!event || url.searchParams.get('annotation')) && isWorkspacePage(url)) {
        return { app: 'aiworkspace', path: url.pathname + url.search, href: link }
      }
    } catch { /* no public host */ }
  }
  return page('messagehub', notifyPath(view.notify_id))
}

type NotifyClient = Pick<MsgCenterClient, 'notifyList' | 'notifyGet'>

/** Notifications of every status, newest first, read a page at a time and kept current. */
export class NotifyPages {
  private readonly client: NotifyClient
  private readonly pageSize: number
  private items = new Map<string, ActivityNotifyItem>()
  private cursor: string | undefined
  private queue: Promise<unknown> = Promise.resolve()

  constructor(client: NotifyClient, pageSize: number) {
    this.client = client
    this.pageSize = pageSize
  }

  list(): ActivityNotifyItem[] {
    return [...this.items.values()].sort((a, b) => b.timestamp - a.timestamp)
  }

  get hasMore(): boolean {
    return this.cursor !== undefined
  }

  put(view: NotifyView) {
    const previous = this.items.get(view.notify_id)
    if (previous && newerStatus(previous.status, view.status)) this.items.set(view.notify_id, notifyItem(view))
  }

  refresh(): Promise<void> {
    return this.enqueue(() => this.readPages(false))
  }

  loadMore(): Promise<void> {
    return this.enqueue(() => this.cursor ? this.readPages(true) : Promise.resolve())
  }

  private async readPages(more: boolean) {
    const known = this.list()
    const boundary = more ? undefined : known.at(-1)?.notifyId
    const fresh: ActivityNotifyItem[] = []
    let cursor = more ? this.cursor : undefined
    let reached = !boundary
    let visible = false
    const visited = new Set<string>()
    do {
      const result = await this.client.notifyList({ limit: this.pageSize, ...(cursor ? { cursor } : {}) })
      for (const view of result.items) {
        const item = notifyItem(view)
        fresh.push(item)
        reached ||= item.notifyId === boundary
        visible ||= inActivity(item)
      }
      cursor = result.next_cursor || undefined
      if (cursor && visited.has(cursor)) throw Error('notify.list repeated cursor')
      if (cursor) visited.add(cursor)
    } while (cursor && (!reached || !visible))
    for (const item of fresh) {
      if (newerStatus(this.items.get(item.notifyId)?.status, item.status)) this.items.set(item.notifyId, item)
    }
    this.cursor = cursor
  }

  /** One read at a time, so a page never lands on a list another read has replaced. */
  private enqueue(run: () => Promise<void>): Promise<void> {
    const next = this.queue.then(run, run)
    this.queue = next.catch(() => undefined)
    return next
  }
}
