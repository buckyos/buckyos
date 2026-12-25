import { ACCESS_DENIED_ERROR_CODE, buckyos, RPCError, taskMgrErrorCode, TASK_ERR_NOT_FOUND, TASK_ERR_PERMISSION_DENIED } from 'buckyos'
import { getTaskWatchSource } from '../../../components/conversation/tasks'
import { ackNotify, dismissNotify, getNotify, listNotify, MessageHubApiError } from '../datamodel/sessionApi'
import { parseHumanTaskPrompt } from '../../../components/conversation/model/msgobj'
import type { NotifyView } from './model'
import type { NotifyBackend } from './watch'

/** The prompt comes from an App: read it the way a card renders it. */
function normalized(view: NotifyView): NotifyView {
  return { ...view, prompt: parseHumanTaskPrompt(view.prompt), source: view.source ?? {} }
}

/**
 * msg-center `notify.get / ack / dismiss` and the TaskMgr side of an answer:
 * `get_task` and `commit_result` with `expected_revision`, using the
 * logged-in user's own permissions (the user is the task's assignee). The
 * task's `/obj/taskmgr/<id>/changed` kevent shares MessageHub's one event stream.
 */
export function createApiNotifyBackend(isCurrent: () => boolean): NotifyBackend {
  return {
    get: notifyId => getNotify(notifyId).then(normalized),
    async list(query) {
      const views: NotifyView[] = []
      const visited = new Set<string>()
      let cursor: string | undefined
      do {
        const page = await listNotify({ ...query, cursor })
        views.push(...page.items.map(normalized))
        if (!page.next_cursor) break
        if (visited.has(page.next_cursor)) throw Error('notify.list repeated cursor')
        visited.add(page.next_cursor)
        cursor = page.next_cursor
      } while (cursor)
      return views
    },
    ack: notifyId => ackNotify(notifyId).then(normalized),
    dismiss: notifyId => dismissNotify(notifyId).then(normalized),
    getTask: taskId => buckyos.getTaskManagerClient().getTask(taskId),
    async commitResult(taskId, result, expectedRevision) {
      if (!isCurrent()) throw Error(TASK_ERR_PERMISSION_DENIED)
      return buckyos.getTaskManagerClient().commitResult({ task_id: taskId, result, expected_revision: expectedRevision })
    },
    taskErrorCode(error) {
      if (error instanceof RPCError) {
        const status = error.code === 'http_error' ? (error.data as { status?: number } | undefined)?.status : undefined
        if (error.code === ACCESS_DENIED_ERROR_CODE || status === 401 || status === 403) return TASK_ERR_PERMISSION_DENIED
        if (error.code === 'transport' || error.code === 'http_error') return null
      }
      return taskMgrErrorCode(error)
    },
    failure(error) {
      if (error instanceof MessageHubApiError) return error.kind === 'not_found' ? 'missing' : error.kind === 'permission_denied' ? 'denied' : 'error'
      const code = taskMgrErrorCode(error)
      return code === TASK_ERR_PERMISSION_DENIED ? 'denied' : code === TASK_ERR_NOT_FOUND ? 'missing' : 'error'
    },
    subscribe(_notifyId, taskId, onHint) {
      return taskId ? getTaskWatchSource().subscribe('task', taskId, onHint) : () => {}
    },
    async submitter() {
      const identity = await buckyos.getCurrentIdentity()
      if (identity.kind !== 'account' || !isCurrent()) throw Error('login_required')
      return identity.user_id
    },
    now: () => Date.now(),
  }
}
