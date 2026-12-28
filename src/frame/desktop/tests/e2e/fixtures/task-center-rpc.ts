import {
  baselineTaskControlProfile, buckyos, DEFAULT_CHILD_CONTROL_POLICY, DOWNLOAD_TASK_SCHEMA_ID, StorageDomain,
  TASK_POLICY_PRESET_COLLABORATIVE_TREE_V1, TaskControlAction, TaskExecutorKind, TaskOutcome, TaskPhase,
} from 'buckyos'
import type { ListTasksReq, Task, TaskManagerClient, TaskSummary } from 'buckyos'
import { TaskCenterRpcModel } from '../../../src/api/task_mgr.ts'

/** Exercise the production model with an older active task outside the newest list page. */
export async function pollOlderTask() {
  const summary = (id: string, when: number, phase: TaskPhase) => ({
    task_id: id, name: id, root_id: id, created_at: when, updated_at: when, revision: 1,
    phase, schema_id: 'test', schema_version: 1, executor_kind: TaskExecutorKind.App,
    creator: { user_id: 'test', app_id: 'test' }, storage_domain: StorageDomain.User,
  } satisfies TaskSummary)
  const head = summary('recent', 2000, TaskPhase.Terminal)
  const old = summary('old', 1000, TaskPhase.Running)
  const { executor_kind, ...fields } = old
  let snapshot: Task = {
    ...fields,
    executor: { kind: executor_kind, app_id: old.creator.app_id },
    child_control_policy: DEFAULT_CHILD_CONTROL_POLICY,
    input: {},
    input_digest: 'test-digest',
    idempotency_key: old.task_id,
    runner_epoch: 1,
    control_profile: baselineTaskControlProfile(old.updated_at),
    policy_preset: TASK_POLICY_PRESET_COLLABORATIVE_TREE_V1,
    permission_boundary: false,
  }
  let detailError = ''
  let detailReads = 0
  let hold: Promise<void> | undefined
  let started: (() => void) | undefined
  const fakeClient = {
    async listTasks(req: ListTasksReq) {
      if (req.cursor) return { tasks: detailError === 'permission_denied' ? [] : [old] }
      return { tasks: [head], next_cursor: req.created_after ? undefined : 'older' }
    },
    async getTask() {
      detailReads++
      started?.()
      await hold
      if (detailError) throw new Error(detailError)
      return snapshot
    },
  }
  const original = buckyos.getTaskManagerClient
  buckyos.getTaskManagerClient = () => fakeClient as unknown as TaskManagerClient
  const model = new TaskCenterRpcModel()
  const states = []
  try {
    const first = model.refresh()
    const shared = first === model.refresh()
    await first
    states.push(model.getTaskById('old')?.phase)
    detailError = 'connection interrupted'
    await model.refresh()
    states.push(model.getTaskById('old')?.phase)
    detailError = ''
    snapshot = { ...snapshot, phase: TaskPhase.Waiting, revision: 2 }
    await model.refresh()
    states.push(model.getTaskById('old')?.phase)

    let release!: () => void
    hold = new Promise<void>((resolve) => { release = resolve })
    const inFlight = new Promise<void>((resolve) => { started = resolve })
    snapshot = { ...snapshot, revision: 3, phase: TaskPhase.Terminal, outcome: TaskOutcome.Succeeded }
    const before = detailReads
    const poll = model.refresh()
    await inFlight
    const detail = model.loadTaskDetail('old')
    release()
    await Promise.all([poll, detail])
    const sharedReads = detailReads - before
    states.push(model.getTaskById('old')?.phase)
    detailError = 'permission_denied'
    await model.loadTaskDetail('old')
    states.push(model.getTaskById('old')?.phase ?? null)
    return { states, shared, sharedReads }
  } finally {
    model.dispose()
    buckyos.getTaskManagerClient = original
  }
}

export async function pollDownloadProgress(observe?: (stage: string, model: TaskCenterRpcModel) => Promise<void>) {
  let snapshot: Task = {
    task_id: 'download', name: 'Download', root_id: 'download',
    created_at: 1000, updated_at: 1000, revision: 1,
    phase: TaskPhase.Promised, schema_id: DOWNLOAD_TASK_SCHEMA_ID, schema_version: 1,
    creator: { user_id: 'test', app_id: 'test' }, storage_domain: StorageDomain.User,
    executor: { kind: TaskExecutorKind.App, app_id: 'test' },
    child_control_policy: DEFAULT_CHILD_CONTROL_POLICY,
    input: { request: { download_url: 'https://example.com/file.zip' } },
    input_digest: 'test-digest', idempotency_key: 'download', runner_epoch: 1,
    control_profile: baselineTaskControlProfile(1000),
    policy_preset: TASK_POLICY_PRESET_COLLABORATIVE_TREE_V1, permission_boundary: false,
    progress: null,
  }
  let detailError = ''
  let hold: Promise<void> | undefined
  let started: (() => void) | undefined
  const fakeClient = {
    async listTasks() {
      return { tasks: [{
        task_id: snapshot.task_id, name: snapshot.name, root_id: snapshot.root_id,
        created_at: snapshot.created_at, updated_at: snapshot.updated_at, revision: snapshot.revision,
        phase: snapshot.phase, outcome: snapshot.outcome,
        pending_control_action: snapshot.pending_control?.action,
        schema_id: snapshot.schema_id, schema_version: snapshot.schema_version,
        creator: snapshot.creator, storage_domain: snapshot.storage_domain, executor_kind: snapshot.executor.kind,
      }] }
    },
    async getTask() {
      started?.()
      await hold
      if (detailError) throw new Error(detailError)
      return snapshot
    },
  }
  const original = buckyos.getTaskManagerClient
  buckyos.getTaskManagerClient = () => fakeClient as unknown as TaskManagerClient
  const model = new TaskCenterRpcModel()
  const view = () => {
    const task = model.getTaskById('download')
    return { progress: task?.progress ?? null, cancellable: task?.cancellable ?? false,
      url: task?.download?.url ?? null, pendingControl: task?.pendingControlAction ?? null }
  }
  const advance = async (stage: string, patch: Partial<Task>, error = '') => {
    snapshot = { ...snapshot, ...patch, revision: snapshot.revision + 1 }
    detailError = error
    let release!: () => void
    hold = new Promise<void>((resolve) => { release = resolve })
    const inFlight = new Promise<void>((resolve) => { started = resolve })
    const refresh = model.refresh()
    await inFlight
    const pending = view()
    await observe?.(`${stage}.pending`, model)
    release()
    await refresh
    await observe?.(`${stage}.settled`, model)
    return { pending, settled: view() }
  }
  try {
    const initial = await advance('initial', {})
    const started = await advance('started', {
      phase: TaskPhase.Running,
      control_profile: { ...snapshot.control_profile, cancel: { kind: 'Safe' } },
    })
    const zero = await advance('zero', { progress: { bytes: { completed: 0, total: 1000 } } })
    const stillZero = await advance('stillZero', { progress: { percent: 0 } })
    const updated = await advance('updated', { progress: { percent: 35 } })
    const interrupted = await advance('interrupted', { progress: { percent: 45 } }, 'connection interrupted')
    const cleared = await advance('cleared', { progress: null })
    const unknownTotal = await advance('unknownTotal', { progress: { bytes: { completed: 500 } } })
    await advance('resumed', { progress: { percent: 70 } })
    const canceling = await advance('canceling', { pending_control: {
      action: TaskControlAction.Cancel, request_id: 'cancel', requested_by: snapshot.creator, requested_at: 2000,
    } })
    const revoked = await advance('revoked', {
      pending_control: undefined,
      control_profile: { ...snapshot.control_profile, cancel: { kind: 'Unavailable' } },
    })
    snapshot = { ...snapshot, revision: snapshot.revision + 1, phase: TaskPhase.Terminal, outcome: TaskOutcome.Succeeded }
    await model.refresh()
    const completed = { status: model.getTaskById('download')?.status, ...view() }
    detailError = 'permission_denied'
    await model.loadTaskDetail('download')
    return { initial, started, zero, stillZero, updated, interrupted, cleared, unknownTotal, canceling, revoked,
      completed, removed: model.getTaskById('download') === null }
  } finally {
    model.dispose()
    buckyos.getTaskManagerClient = original
  }
}
