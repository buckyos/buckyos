/* The management operations on a Zone: every Control Panel and TaskMgr call App Service makes for them, and how their
 * answers map to the view types. The RPC names and shapes are the ones of the PIKG TODO brief (A1, A2); this is the
 * one file to change when the backend settles them differently. */

import { buckyos, TaskOutcome, TaskPhase, type TaskSummary } from 'buckyos'
import { callRpc } from '../../../api/rpc'
import { systemServiceSettings } from './systemServices'
import type {
  AppManagementOps,
  AppManagementState,
  AppTaskKind,
  AppTaskState,
  AppTaskView,
  Authorization,
  DeploymentNode,
  DeploymentState,
  DocState,
  ManagementAction,
  PermissionRequest,
  DidPublication,
  ShelfItem,
  ShelfPublishResult,
  ShelfShare,
  StagedPackage,
  UpgradeCheck,
  UpgradeState,
  ZoneFile,
} from './types'

type Json = Record<string, unknown>

const isRecord = (value: unknown): value is Json => !!value && typeof value === 'object' && !Array.isArray(value)
const text = (value: unknown): string | null => (typeof value === 'string' && value.trim() ? value : null)
const count = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) && value >= 0 ? value : null)
const flag = (value: unknown): boolean | null => (typeof value === 'boolean' ? value : null)
const list = (value: unknown): unknown[] => (Array.isArray(value) ? value : [])
/** Seconds or milliseconds to milliseconds. */
const millis = (value: unknown): number | null => {
  const n = count(value)
  return n === null ? null : n < 10_000_000_000 ? n * 1000 : n
}

export class ManagementError extends Error {
  readonly method: string
  constructor(method: string, cause: unknown) {
    super(cause instanceof Error ? cause.message : typeof cause === 'string' ? cause : `${method} failed`)
    this.name = 'ManagementError'
    this.method = method
  }
}

async function rpc<T>(method: string, params: Json, auth?: Authorization): Promise<T> {
  const { data, error } = await callRpc<T>(method, params, auth?.sessionToken ? { sessionToken: auth.sessionToken } : {})
  if (error || data === null) throw new ManagementError(method, error)
  return data
}

const idempotencyKey = () => `app-service:${crypto.randomUUID()}`

function startedTask(method: string, value: unknown) {
  const taskId = isRecord(value) ? text(value.task_id) : null
  if (!taskId) throw new ManagementError(method, `${method} returned no task`)
  return { taskId }
}

// ── apps.status ──

const ACTIONS: readonly ManagementAction[] = ['start', 'stop', 'restart', 'upgrade', 'uninstall', 'rollback', 'reconfigure']

function upgradeOfDeployment(status: Json): DeploymentState['upgrade'] {
  const upgrade = isRecord(status.rdb_upgrade) ? status.rdb_upgrade : null
  const spec = isRecord(status.desired_spec) ? status.desired_spec : {}
  const config = isRecord(spec.spec_config) ? spec.spec_config : {}
  if (!upgrade && !config.rdb_upgrade) return undefined
  const desired = status.desired_deployment
  const matches = (deployment: unknown) => isRecord(desired) && isRecord(deployment) && !!text(desired.task_id)
    && ['app_instance_id', 'task_id', 'app_doc_object_id', 'spec_generation', 'pikg_digest'].every(key => desired[key] === deployment[key])
  const current = matches(upgrade?.targetDeployment)
  const failed = upgrade?.phase === 'failed' && (current || matches(upgrade.activeDeployment))
  const progress = current || failed ? upgrade?.progress : null
  const done = isRecord(progress) ? count(progress.done) ?? count(progress.cursor) : null
  const total = isRecord(progress) ? count(progress.total) : null
  const targetVersion = text(status.app_version) ?? text(upgrade?.targetVersion) ?? '—'
  const servingVersion = text(status.serving_version)
  const prior = isRecord(config.rdb_upgrade) ? text(config.rdb_upgrade.previous_version) : null
  return {
    targetVersion, servingVersion, activeVersion: upgrade ? text(upgrade.activeVersion) : prior,
    phase: failed ? 'failed' : current && upgrade?.phase === 'serving'
      ? list(upgrade.sources).length > 0 ? 'migrating' : 'serving'
      : 'preparing',
    progress: done === null ? text(progress) : total === null ? String(done) : `${done} / ${total}`,
    retainedBytes: count(upgrade?.retainedBytes),
    error: failed ? text(upgrade?.error) : null,
  }
}

/** I6: `apps.status.deployment` (`AppDeploymentStatus`, buckyos-api `app_lifecycle.rs`). */
function deploymentOf(status: Json): DeploymentState | null {
  const given = status.deployment
  if (!isRecord(given)) return null
  const stopped = given.should_run === false
  return {
    configPublished: flag(given.config_published),
    upgrade: upgradeOfDeployment(status),
    deployed: flag(given.deployed),
    healthy: stopped ? null : flag(given.healthy),
    stopped,
    nodes: list(given.nodes).filter(isRecord).map((node): DeploymentNode => {
      const state = text(node.state) ?? 'unknown'
      return {
        nodeId: text(node.node_id) ?? '',
        state,
        healthy: state === 'stopped' ? null : flag(node.healthy),
        error: isRecord(node.error) ? text(node.error.code) : null,
      }
    }).filter((node) => node.nodeId),
  }
}

function stateOf(status: Json): AppManagementState {
  const offered = new Set(list(status.available_actions).filter((item): item is string => typeof item === 'string'))
  // Whoever may uninstall an App may also upgrade and reconfigure it; rollback is listed by the Zone itself.
  if (offered.has('uninstall')) {
    offered.add('upgrade')
    offered.add('reconfigure')
  }
  // The version kept from before the last upgrade (I9), shown to anyone; going back is offered to administrators.
  const previous = isRecord(status.previous_version) ? status.previous_version : null
  const rollbackVersion = previous?.rollback_available === true ? text(previous.version) : null
  const spec = isRecord(status.desired_spec) ? status.desired_spec : {}
  const doc = isRecord(spec.app_doc) ? spec.app_doc : {}
  const docState = text(status.doc_state)
  return {
    actions: ACTIONS.filter((action) => offered.has(action)),
    rollbackVersion,
    deployment: deploymentOf(status),
    docState: docState === 'active' || docState === 'revoked' ? (docState as DocState) : 'unknown',
    appType: text(doc.app_type),
    upgradeInterruptsService: status.upgrade_interrupts_service === true,
    categories: list(doc.categories).filter((item): item is string => typeof item === 'string'),
  }
}

// ── apps.upgrade.check ──

const UPGRADE_STATES: readonly UpgradeState[] = ['UP_TO_DATE', 'UPDATE_AVAILABLE', 'INCOMPATIBLE_TARGET', 'PERMISSION_RECONFIRM_REQUIRED', 'TRUST_RESOLUTION_REQUIRED', 'IDENTITY_REVOKED', 'UNKNOWN']

const upgradeState = (value: unknown): UpgradeState | null => {
  const state = text(value) as UpgradeState | null
  return state && UPGRADE_STATES.includes(state) ? state : null
}

/** One `AppUpdateAvailability` (of `apps.upgrade.check` items, or of an `apps.upgrade` that had nothing to do). */
function availabilityOf(item: Json | undefined): UpgradeCheck {
  return {
    state: upgradeState(item?.state) ?? 'UNKNOWN',
    installedVersion: text(item?.installed_version),
    availableVersion: text(item?.resolved_version),
    permissionsAdded: list(item?.permissions_added).filter(isRecord).map((permission): PermissionRequest => ({
      scopePath: text(permission.scope_path) ?? '',
      actions: list(permission.actions).filter((action): action is string => typeof action === 'string'),
      required: permission.required === true,
    })),
    checkedAt: millis(item?.checked_at) ?? Date.now(),
  }
}

const upgradeOf = (value: unknown): UpgradeCheck => availabilityOf(isRecord(value) ? list(value.items).find(isRecord) : undefined)

// ── TaskMgr ──

const TASK_SCHEMAS: Record<string, AppTaskKind> = {
  'app.install/v1': 'install',
  'app.update/v1': 'update',
  'app.uninstall/v1': 'uninstall',
  'app.start/v1': 'lifecycle',
  'app.update_batch/v1': 'batch',
}

/** Finished tasks stay on the home page this long; Task Center keeps them all. */
const FINISHED_SHOWN_MS = 30 * 60_000

function taskStateOf(phase: unknown, outcome: unknown): AppTaskState {
  if (phase === TaskPhase.Terminal) {
    return outcome === TaskOutcome.Succeeded ? 'succeeded' : outcome === TaskOutcome.Canceled ? 'canceled' : outcome === TaskOutcome.Failed ? 'failed' : 'unknown'
  }
  if (phase === TaskPhase.Waiting || phase === TaskPhase.Paused) return 'waiting'
  return phase === TaskPhase.Running || phase === TaskPhase.Accepted || phase === TaskPhase.Promised ? 'running' : 'unknown'
}

async function installTaskTitle(summary: TaskSummary): Promise<{ title: string; ownerUserId: string | null }> {
  try {
    const status = await rpc<Json>('apps.install.status', { task_id: summary.task_id })
    const name = text(status.app_name)
    const instance = text(status.app_instance_id)
    return {
      title: name ? [name, text(status.app_version)].filter(Boolean).join(' · ') : summary.name,
      ownerUserId: instance ? instance.slice(instance.lastIndexOf('@') + 1) : null,
    }
  } catch {
    return { title: summary.name, ownerUserId: null }
  }
}

async function listAppTasks(): Promise<AppTaskView[]> {
  const client = buckyos.getTaskManagerClient()
  const pages = await Promise.all(Object.keys(TASK_SCHEMAS).map((schema_id) =>
    client.listTasks({ schema_id, newest_first: true, limit: 10 }).catch(() => ({ tasks: [] as TaskSummary[] }))))
  const now = Date.now()
  const shown = pages.flatMap((page) => page.tasks).filter((summary) =>
    summary.phase !== TaskPhase.Terminal || now - (millis(summary.updated_at) ?? 0) < FINISHED_SHOWN_MS)
  return Promise.all(shown.map(async (summary): Promise<AppTaskView> => {
    const kind = TASK_SCHEMAS[summary.schema_id] ?? 'other'
    const followInInstaller = kind === 'install' || kind === 'update'
    const { title, ownerUserId } = followInInstaller ? await installTaskTitle(summary) : { title: summary.name, ownerUserId: null }
    return {
      taskId: summary.task_id,
      kind,
      title,
      ownerUserId,
      state: taskStateOf(summary.phase, summary.outcome),
      updatedAt: millis(summary.updated_at) ?? 0,
      followInInstaller,
    }
  })).then((tasks) => tasks.sort((a, b) => b.updatedAt - a.updatedAt))
}

// ── Shelf (L2) ──

function shelfItemOf(value: unknown): ShelfItem | null {
  if (!isRecord(value)) return null
  const appId = text(value.app_id)
  const contentId = text(value.content_id)
  if (!appId || !contentId) return null
  return {
    appId,
    name: text(value.name) ?? appId,
    version: text(value.version) ?? '',
    appType: text(value.app_type) ?? '',
    size: count(value.size),
    publishedAt: millis(value.published_at),
    publishedBy: text(value.published_by),
    appDocObjectId: text(value.app_doc_object_id),
    contentId,
    didCurrent: value.did_current === true,
  }
}

function shelfShareOf(method: string, value: unknown): ShelfShare {
  const share = isRecord(value) ? value : {}
  const shareId = text(share.share_id)
  const status = share.status
  const createdAt = count(share.created_at)
  const expiresAt = count(share.expires_at)
  const url = status === 'active' ? text(share.url) : null
  if (!shareId || (status !== 'active' && status !== 'stopped' && status !== 'expired') ||
      createdAt === null || expiresAt === null) {
    throw new ManagementError(method, 'Invalid installation link')
  }
  return { shareId, status, createdAt, expiresAt, url }
}

function didPublicationOf(value: unknown): DidPublication | null {
  if (!isRecord(value)) return null
  const appDid = text(value.app_did)
  if (!appDid) return null
  return { appDid, published: value.published === true, reason: text(value.reason) }
}

/** `did:<method>:<name>.<parent>` → `did:<method>:<parent>` (the Zone a child name belongs to). */
function parentDid(did: string): string | null {
  const match = /^did:([a-z0-9]+):([^:]+)$/.exec(did)
  if (!match) return null
  const dot = match[2].indexOf('.')
  return dot > 0 ? `did:${match[1]}:${match[2].slice(dot + 1)}` : null
}

/** This Zone's DID (`zone.presentation.get`, public). */
async function zoneDid(): Promise<string | null> {
  const value = await rpc<Json>('zone.presentation.get', {}).catch(() => null)
  return text(value?.zone_did)
}

async function stagePackage(file: ZoneFile): Promise<StagedPackage> {
  const staged = await rpc<Json>('apps.staging.finalize', { zone_path: file.path, purpose: 'install', source: { kind: 'zone_file' } })
  const handle = text(staged.handle)
  if (!handle) throw new ManagementError('apps.staging.finalize', 'no staging handle')
  const size = count(staged.size) ?? file.size
  // What the package says it is; the shelf takes any type, so an install blocker does not stop publishing.
  const inspection = await rpc<Json>('apps.inspect', { source: { kind: 'local_pikg', staging_handle: handle } }).catch(() => null)
  const plan = isRecord(inspection?.plan) ? inspection.plan : {}
  const app = isRecord(plan.app) ? plan.app : {}
  const doc = isRecord(plan.app_doc) ? plan.app_doc : {}
  const trust = isRecord(inspection?.trust) ? inspection.trust : {}
  const landing = isRecord(inspection?.landing) ? inspection.landing : {}
  const appDid = text(app.did) ?? text(doc.did)
  const zone = appDid ? await zoneDid() : null
  return {
    handle,
    fileName: file.name,
    size,
    name: text(app.show_name) ?? text(doc.show_name) ?? file.name,
    version: text(app.version) ?? text(doc.version) ?? '',
    appType: text(doc.app_type) ?? text(landing.kind),
    securityLevel: text(trust.security_level),
    publishesDid: !!zone && !!appDid && parentDid(appDid) === zone && text(doc.owner) === zone,
  }
}

export const realManagement: AppManagementOps = {
  systemServices: {
    async list() {
      const result = await rpc<Json>('system.services.list', {})
      return systemServiceSettings(result.services)
    },
    async setEnabled(serviceId, enabled, auth) {
      const method = 'system.services.set_enabled'
      const result = await rpc<Json>(method, { service_id: serviceId, enabled }, auth)
      if (result.service_id !== serviceId || result.enabled !== enabled) {
        throw new ManagementError(method, 'Unexpected system service setting')
      }
    },
  },
  async state(appInstanceId) {
    return stateOf(await rpc<Json>('apps.status', { selector: appInstanceId }))
  },
  async lifecycle(appInstanceId, verb, auth) {
    const method = `apps.${verb}`
    return startedTask(method, await rpc<Json>(method, {
      selector: appInstanceId,
      idempotency_key: idempotencyKey(),
      ...(verb === 'restart' ? { restart_strategy: 'recreate' } : {}),
    }, auth))
  },
  async taskState(taskId) {
    const task = await buckyos.getTaskManagerClient().getTask(taskId)
    return taskStateOf(task.phase, task.outcome)
  },
  async checkUpgrade(appInstanceId) {
    return upgradeOf(await rpc<Json>('apps.upgrade.check', { selector: appInstanceId }))
  },
  async upgrade(appInstanceId, key) {
    const value = await rpc<Json>('apps.upgrade', { selector: appInstanceId, idempotency_key: key })
    // Without a selector `apps.upgrade` upgrades every App of the owner (a batch task the dialog cannot follow).
    if (value.action === 'batch_upgrade') throw new ManagementError('apps.upgrade', 'the Zone started a batch upgrade instead of upgrading this App')
    // `upgrade` (created, waiting for approval) and `replay` carry the task; any other action is why nothing started.
    const taskId = text(value.task_id)
    if (taskId) return { launch: { taskId } }
    const check = availabilityOf(isRecord(value.availability) ? value.availability : undefined)
    return { check: { ...check, state: upgradeState(value.action) ?? check.state } }
  },
  async uninstall(appInstanceId, disposition, auth) {
    return startedTask('apps.uninstall', await rpc<Json>('apps.uninstall', {
      selector: appInstanceId,
      data_disposition: disposition,
      idempotency_key: idempotencyKey(),
    }, auth))
  },
  async rollback() {
    // `apps.rollback` plans first and is confirmed with the plan's fingerprint: on a Zone the installer dialog does it.
    throw new ManagementError('apps.rollback', 'going back to the previous version is confirmed in the installer dialog')
  },
  tasks: listAppTasks,
  shelf: {
    async list() {
      const value = await rpc<Json>('apps.shelf.list', { mine: true })
      return list(value.entries).map(shelfItemOf).filter((item): item is ShelfItem => !!item)
    },
    stage: stagePackage,
    async release(handle) {
      await rpc('apps.staging.release', { staging_handle: handle })
    },
    async publish(handle, auth): Promise<ShelfPublishResult> {
      const value = await rpc<Json>('apps.shelf.publish', { staging_handle: handle }, auth)
      return { item: shelfItemOf(value.entry), did: didPublicationOf(value.did) }
    },
    async unpublish(item, auth) {
      await rpc('apps.shelf.unpublish', { content_id: item.contentId }, auth)
    },
    async listShares(contentId) {
      const method = 'apps.shelf.share.list'
      const value = await rpc<Json>(method, { content_id: contentId })
      if (!Array.isArray(value.items)) throw new ManagementError(method, 'Invalid installation links')
      return value.items.map((share) => shelfShareOf(method, share)).sort((a, b) => b.createdAt - a.createdAt)
    },
    async createShare(contentId, expiresIn, auth) {
      const method = 'apps.shelf.share.create'
      const value = await rpc<Json>(method, { content_id: contentId, expires_in: expiresIn }, auth)
      const share = shelfShareOf(method, value.share)
      if (!share.url) throw new ManagementError(method, 'Missing installation link URL')
      return share
    },
    async revokeShare(contentId, shareId, auth) {
      const method = 'apps.shelf.share.revoke'
      const value = await rpc<Json>(method, { content_id: contentId, share_id: shareId }, auth)
      if (value.ok !== true) throw new ManagementError(method, 'Installation link was not revoked')
    },
  },
}
