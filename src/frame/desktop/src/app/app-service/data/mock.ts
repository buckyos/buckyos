/* The management operations of the prototype: start and stop are the App Service mock store's own simulation; the rest
 * is kept here, in memory, and never reaches a Zone. `?appServiceScenario=revoked-doc` shows every App's document as
 * revoked (M5), `?appServiceScenario=garden` makes Home Dashboard a secret garden (M7). */

import { getSharedAppServiceStore } from '../hooks/use-app-service-store'
import { nowSeconds } from '../../../sysdlg/shareFormat'
import { runtimeEvidenceValid } from '../mock/store'
import type { AppServiceItem, InstallTask } from '../types'
import type {
  AppManagementOps,
  AppManagementState,
  AppTaskState,
  AppTaskView,
  ManagementAction,
  ShelfItem,
  ShelfShare,
  StagedPackage,
  UpgradeCheck,
} from './types'

const delay = (ms: number) => new Promise<void>((resolve) => window.setTimeout(resolve, ms))
const scenario = () => new URLSearchParams(window.location.search).get('appServiceScenario')
const fixtureOf = (service: AppServiceItem) => service.app_instance_id?.split('.')[0] ?? service.id

/** What a mock upgrade offers: the installer prototype plans `<fixture>-upgrade` as version 29.0.0. */
const UPGRADABLE: Record<string, UpgradeCheck['permissionsAdded']> = {
  'home-assistant': [{ scopePath: 'msg-center/notify', actions: ['write'], required: false }],
  opendan: [],
}

/** Apps of alice that kept their previous version after an upgrade. */
const previous = new Map<string, string>([['nostr-relay.buckyos.bns.did@alice', '1.1.0']])

interface MockTask {
  view: AppTaskView
  doneAt: number
  onDone?: () => void
}
const tasks = new Map<string, MockTask>()

function startTask(kind: AppTaskView['kind'], title: string, ownerUserId: string | null, onDone?: () => void) {
  const taskId = `t-${crypto.randomUUID().replaceAll('-', '')}`
  tasks.set(taskId, {
    view: { taskId, kind, title, ownerUserId, state: 'running', updatedAt: Date.now(), followInInstaller: false },
    doneAt: Date.now() + 1500,
    onDone,
  })
  return { taskId }
}

function settle(task: MockTask): AppTaskState {
  if (task.view.state === 'running' && Date.now() >= task.doneAt) {
    task.view = { ...task.view, state: 'succeeded', updatedAt: Date.now() }
    task.onDone?.()
  }
  return task.view.state
}

function serviceOf(appInstanceId: string) {
  const service = getSharedAppServiceStore().getById(appInstanceId)
  if (!service) throw new Error('APP_NOT_FOUND')
  return service
}

const appTypeOf = (service: AppServiceItem) =>
  service.runtime.type === 'web' ? 'web' : service.runtime.type === 'agent' ? 'agent' : 'dapp'

function stateOf(service: AppServiceItem): AppManagementState {
  const store = getSharedAppServiceStore()
  const actions = new Set<ManagementAction>(service.available_actions)
  if (service.available_actions.includes('stop')) actions.add('restart')
  const admin = store.scope.role === 'admin' && service.layer === 'app' && !!service.app_instance_id
  if (admin) {
    actions.add('upgrade')
    actions.add('uninstall')
    actions.add('reconfigure')
  }
  const rollbackVersion = admin ? previous.get(service.id) ?? null : null
  if (rollbackVersion) actions.add('rollback')
  const runtime = service.runtime
  const valid = runtimeEvidenceValid(runtime)
  const appType = appTypeOf(service)
  const garden = scenario() === 'garden' && fixtureOf(service) === 'home-dashboard'
  const stopped = runtime.status === 'stopped'
  return {
    actions: (['start', 'stop', 'restart', 'upgrade', 'uninstall', 'rollback', 'reconfigure'] as const).filter((action) => actions.has(action)),
    rollbackVersion,
    deployment: runtime.expected_deployment
      ? {
          configPublished: true,
          deployed: valid ? true : null,
          healthy: valid && !stopped ? runtime.status === 'running' : null,
          stopped,
          nodes: [{
            nodeId: service.serviceInfo.node ?? 'home-server',
            state: valid ? runtime.status : 'unknown',
            healthy: valid && !stopped ? runtime.status === 'running' : null,
            error: runtime.reason,
          }],
        }
      : null,
    docState: scenario() === 'revoked-doc' ? 'revoked' : 'active',
    appType,
    upgradeInterruptsService: appType !== 'web' && runtime.status === 'running',
    categories: garden ? [appType, 'garden'] : [appType],
  }
}

function installTaskView(task: InstallTask): AppTaskView {
  return {
    taskId: task.task_id,
    kind: task.schema_id === 'app.update/v1' ? 'update' : 'install',
    title: `${task.app.show_name} · ${task.owner_user_id}`,
    ownerUserId: task.owner_user_id,
    state: task.phase === 'Terminal'
      ? task.outcome === 'Succeeded' ? 'succeeded' : task.outcome === 'Canceled' ? 'canceled' : 'failed'
      : task.phase === 'Waiting' ? 'waiting' : task.phase === 'Running' ? 'running' : 'unknown',
    updatedAt: task.updated_at,
    followInInstaller: true,
  }
}

const shelf: ShelfItem[] = [
  { appId: 'home-dashboard.alice.bns.did', name: 'Home Dashboard', version: '0.8.4', appType: 'web', size: 1_842_000, publishedAt: Date.now() - 3 * 86_400_000, publishedBy: 'alice', appDocObjectId: 'appdoc:mock-dashboard', contentId: 'mock-content-dashboard', didCurrent: true },
  { appId: 'reading-desk.alice.bns.did', name: 'Reading Desk', version: '1.0.0', appType: 'aiws', size: 412_000, publishedAt: Date.now() - 86_400_000, publishedBy: 'alice', appDocObjectId: 'appdoc:mock-reading', contentId: 'mock-content-reading', didCurrent: false },
]
const staged = new Map<string, StagedPackage>()
const shares = new Map<string, ShelfShare[]>()
const systemServices = ['aicc', 'aiworkspace', 'homestation', 'local-models', 'msg-center', 'repo-service']
  .map((serviceId) => ({ serviceId, enabled: true }))

export const mockManagement: AppManagementOps = {
  systemServices: {
    async list() {
      return structuredClone(systemServices)
    },
    async setEnabled(serviceId, enabled) {
      const service = systemServices.find((entry) => entry.serviceId === serviceId)
      if (!service || getSharedAppServiceStore().scope.role !== 'admin') throw new Error('ADMIN_REQUIRED')
      service.enabled = enabled
    },
  },
  async state(appInstanceId) {
    return stateOf(serviceOf(appInstanceId))
  },
  async lifecycle(appInstanceId, verb) {
    const store = getSharedAppServiceStore()
    if (verb === 'start') store.startService(appInstanceId)
    else if (verb === 'stop') store.stopService(appInstanceId)
    else {
      store.stopService(appInstanceId)
      for (let waited = 0; waited < 10_000; waited += 200) {
        await delay(200)
        const service = store.getById(appInstanceId)
        if (!service || service.operation_error) return null
        if (!service.operation) break
      }
      store.startService(appInstanceId)
    }
    return null
  },
  async taskState(taskId) {
    const task = tasks.get(taskId)
    return task ? settle(task) : 'unknown'
  },
  async checkUpgrade(appInstanceId) {
    const service = serviceOf(appInstanceId)
    await delay(300)
    const added = service.owner_user_id === 'alice' ? UPGRADABLE[fixtureOf(service)] : undefined
    return {
      state: added ? (added.length ? 'PERMISSION_RECONFIRM_REQUIRED' : 'UPDATE_AVAILABLE') : 'UP_TO_DATE',
      installedVersion: service.version,
      availableVersion: added ? '29.0.0' : service.version,
      permissionsAdded: added ?? [],
      checkedAt: Date.now(),
    }
  },
  async upgrade(appInstanceId) {
    // The installer prototype plans `<fixture>-upgrade` as an upgrade of the installed App.
    return { launch: { identifier: `${appInstanceId.split('.')[0]}-upgrade` } }
  },
  async uninstall(appInstanceId) {
    const service = serviceOf(appInstanceId)
    await delay(200)
    return startTask('uninstall', service.name, service.owner_user_id)
  },
  async rollback(appInstanceId) {
    const service = serviceOf(appInstanceId)
    await delay(200)
    return startTask('update', `${service.name} · ${previous.get(appInstanceId) ?? ''}`, service.owner_user_id, () => previous.delete(appInstanceId))
  },
  async tasks() {
    for (const task of tasks.values()) settle(task)
    return [
      ...getSharedAppServiceStore().getTasks().map(installTaskView),
      ...[...tasks.values()].map((task) => task.view),
    ].sort((a, b) => b.updatedAt - a.updatedAt)
  },
  shelf: {
    async list() {
      await delay(150)
      return shelf.map((item) => ({ ...item }))
    },
    async stage(file) {
      await delay(400)
      const handle = `staging:${crypto.randomUUID()}`
      const name = file.name.replace(/\.pikg$/i, '')
      const item: StagedPackage = { handle, fileName: file.name, size: file.size, name, version: '1.0.0', appType: 'web', securityLevel: 'unsigned', publishesDid: true }
      staged.set(handle, item)
      return item
    },
    async release(handle) {
      staged.delete(handle)
    },
    async publish(handle) {
      const item = staged.get(handle)
      if (!item) throw new Error('STAGING_NOT_FOUND')
      await delay(300)
      staged.delete(handle)
      const published: ShelfItem = {
        appId: `${item.name.toLowerCase().replace(/[^a-z0-9-]+/g, '-')}.alice.bns.did`,
        name: item.name,
        version: item.version,
        appType: item.appType ?? '',
        size: item.size,
        publishedAt: Date.now(),
        publishedBy: getSharedAppServiceStore().scope.user_id,
        appDocObjectId: null,
        contentId: `mock-content-${crypto.randomUUID()}`,
        didCurrent: item.publishesDid,
      }
      for (const entry of shelf) if (entry.appId === published.appId && published.didCurrent) entry.didCurrent = false
      shelf.unshift(published)
      return {
        item: published,
        did: { appDid: `did:bns:${published.appId.split('.')[0]}.alice`, published: item.publishesDid, reason: item.publishesDid ? null : 'not_in_zone' },
      }
    },
    async unpublish(item) {
      await delay(200)
      const index = shelf.findIndex((entry) => entry.contentId === item.contentId)
      if (index >= 0) shelf.splice(index, 1)
      shares.delete(item.contentId)
    },
    async listShares(contentId) {
      return (shares.get(contentId) ?? []).map((share) =>
        share.status === 'active' && share.expiresAt <= nowSeconds()
          ? { ...share, status: 'expired', url: null }
          : { ...share })
    },
    async createShare(contentId, expiresIn) {
      if (!shelf.some((item) => item.contentId === contentId)) throw new Error('PACKAGE_NOT_FOUND')
      const createdAt = nowSeconds()
      const token = btoa(String.fromCharCode(...crypto.getRandomValues(new Uint8Array(32)))).replaceAll('+', '-').replaceAll('/', '_').replaceAll('=', '')
      const share: ShelfShare = {
        shareId: crypto.randomUUID(), status: 'active', createdAt, expiresAt: createdAt + expiresIn,
        url: `https://share.alice.example/s/${token}`,
      }
      shares.set(contentId, [share, ...(shares.get(contentId) ?? [])])
      return { ...share }
    },
    async revokeShare(contentId, shareId) {
      const share = shares.get(contentId)?.find((entry) => entry.shareId === shareId)
      if (!share) throw new Error('SHARE_NOT_FOUND')
      share.status = 'stopped'
      share.url = null
    },
  },
}
