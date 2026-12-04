// The `local-models` management kRPC (`POST /kapi/local-models`, BuckyOS session), the install tasks of model Apps
// (TaskMgr + `apps.install.status`) and their uninstall (`apps.uninstall`). The prototype runtime answers from
// MockLocalModelsWorld.
import { buckyos, TaskPhase } from 'buckyos'
import { isMockRuntime } from '../../../runtime'
import { prepareSessionToken } from '../../../api/aicc_mgr'
import { toAiccRpcCallOptions } from '../../../api/aicc_rpc_options'
import { getAppManagement } from '../../app-service/data'
import { taskStatus } from '../../../sysdlg/app_installer/rpc'
import { MockLocalModelsError, mockLocalModelsWorld } from '../mock/local-models'
import {
  LM_METHOD_CATALOG_LIST,
  LM_METHOD_DEPLOY_OPTIONS,
  LM_METHOD_DEPLOY_PREPARE,
  LM_METHOD_DEVICE_SET,
  LM_METHOD_ENGINE_LIST,
  LM_METHOD_ENGINE_SELECT,
  LM_METHOD_HARDWARE_GET,
  LM_METHOD_MODEL_LIST,
  LM_METHOD_MODEL_LOAD,
  LM_METHOD_MODEL_SET,
  LM_METHOD_MODEL_UNLOAD,
  type LmCatalogResult,
  type LmDeployOptionsRequest,
  type LmDeployOptionsResult,
  type LmDeployPrepareRequest,
  type LmDeployPrepareResult,
  type LmDeviceSetRequest,
  type LmEngineListResult,
  type LmEngineSelectRequest,
  type LmHardwareResult,
  type LmModelListResult,
  type LmModelRef,
  type LmModelSetRequest,
  type LmModelSetResult,
  type LmNodeQuery,
  type LocalInstallTask,
} from '../datamodel/local-models'

export const LOCAL_MODELS_SERVICE = 'local-models'

/** A failed `local-models` call. `unavailable`: the service did not answer (not deployed, down, unreachable). */
export class LocalModelsError extends Error {
  readonly code?: string
  readonly unavailable: boolean

  constructor(message: string, code: string | undefined, unavailable: boolean) {
    super(message)
    this.name = 'LocalModelsError'
    this.code = code
    this.unavailable = unavailable
  }
}

const UNAVAILABLE_HTTP = new Set([404, 502, 503, 504])

export function toLocalModelsError(error: unknown): LocalModelsError {
  if (error instanceof LocalModelsError) return error
  const e = (typeof error === 'object' && error !== null ? error : {}) as { message?: unknown; code?: unknown; data?: unknown }
  const code = typeof e.code === 'string' ? e.code : undefined
  const status = (e.data as { status?: unknown } | undefined)?.status
  const unavailable = code === 'transport' || (code === 'http_error' && typeof status === 'number' && UNAVAILABLE_HTTP.has(status))
  const message = (typeof e.message === 'string' ? e.message : String(error)).replace(/^RPC call (error|failed): /, '')
  return new LocalModelsError(message, code, unavailable)
}

export interface LocalModelsApi {
  hardware(query?: LmNodeQuery): Promise<LmHardwareResult>
  engines(query?: LmNodeQuery): Promise<LmEngineListResult>
  selectEngine(request: LmEngineSelectRequest): Promise<void>
  setDevice(request: LmDeviceSetRequest): Promise<void>
  catalog(): Promise<LmCatalogResult>
  models(): Promise<LmModelListResult>
  setModel(request: LmModelSetRequest): Promise<LmModelSetResult>
  load(ref: LmModelRef): Promise<void>
  unload(ref: LmModelRef): Promise<void>
  /** Every engine × variant × node of one catalog model, one of them recommended (admin). */
  deployOptions(request: LmDeployOptionsRequest): Promise<LmDeployOptionsResult>
  /** Remembers the engine for a model App before it is installed (admin). */
  deployPrepare(request: LmDeployPrepareRequest): Promise<LmDeployPrepareResult>
  /** Model App installs under way, with their progress. */
  installTasks(): Promise<LocalInstallTask[]>
  /** Uninstalls the model App (`apps.uninstall`, data deleted); the task, when the Zone started one. */
  uninstall(appInstanceId: string, sessionToken: string | null): Promise<{ taskId: string | null }>
}

interface RpcClient { call(method: string, params: Record<string, unknown>, options?: { sessionToken: string }): Promise<unknown> }

const params = <T extends object>(value: T) => ({ ...value }) as Record<string, unknown>

class RpcLocalModelsApi implements LocalModelsApi {
  private client: RpcClient | null = null

  private async call<T>(method: string, body: Record<string, unknown>): Promise<T> {
    this.client ??= buckyos.getServiceRpcClient(LOCAL_MODELS_SERVICE) as unknown as RpcClient
    try {
      const sessionToken = await prepareSessionToken(true)
      return await this.client.call(method, body, toAiccRpcCallOptions(sessionToken)) as T
    } catch (error) {
      throw toLocalModelsError(error)
    }
  }

  hardware(query: LmNodeQuery = {}) { return this.call<LmHardwareResult>(LM_METHOD_HARDWARE_GET, params(query)) }
  engines(query: LmNodeQuery = {}) { return this.call<LmEngineListResult>(LM_METHOD_ENGINE_LIST, params(query)) }
  async selectEngine(request: LmEngineSelectRequest) { await this.call(LM_METHOD_ENGINE_SELECT, params(request)) }
  async setDevice(request: LmDeviceSetRequest) { await this.call(LM_METHOD_DEVICE_SET, params(request)) }
  catalog() { return this.call<LmCatalogResult>(LM_METHOD_CATALOG_LIST, {}) }
  models() { return this.call<LmModelListResult>(LM_METHOD_MODEL_LIST, {}) }
  setModel(request: LmModelSetRequest) { return this.call<LmModelSetResult>(LM_METHOD_MODEL_SET, params(request)) }
  async load(ref: LmModelRef) { await this.call(LM_METHOD_MODEL_LOAD, params(ref)) }
  async unload(ref: LmModelRef) { await this.call(LM_METHOD_MODEL_UNLOAD, params(ref)) }
  deployOptions(request: LmDeployOptionsRequest) { return this.call<LmDeployOptionsResult>(LM_METHOD_DEPLOY_OPTIONS, params(request)) }
  deployPrepare(request: LmDeployPrepareRequest) { return this.call<LmDeployPrepareResult>(LM_METHOD_DEPLOY_PREPARE, params(request)) }

  async installTasks(): Promise<LocalInstallTask[]> {
    const page = await buckyos.getTaskManagerClient().listTasks({ schema_id: 'app.install/v1', newest_first: true, limit: 20 })
    const running = page.tasks.filter((task) => task.phase !== TaskPhase.Terminal)
    const statuses = await Promise.all(running.map((task) => taskStatus(task.task_id).catch(() => null)))
    return statuses.flatMap((status) => {
      if (!status?.app_did || status.task_phase === 'Terminal' || status.plan?.app_doc.app_type !== 'model') return []
      return [{
        task_id: status.task_id,
        app_did: status.app_did,
        ...(status.app_name ? { app_name: status.app_name } : {}),
        percent: typeof status.progress?.percent === 'number' ? status.progress.percent : null,
        ...(status.stage ? { stage: status.stage } : {}),
        ...(status.progress?.message ? { message: status.progress.message } : {}),
        cancellable: (status.available_actions ?? []).includes('cancel') && !status.commit_point,
      }]
    })
  }

  async uninstall(appInstanceId: string, sessionToken: string | null) {
    const started = await getAppManagement().uninstall(appInstanceId, 'delete', { sessionToken })
    return { taskId: started.taskId }
  }
}

class MockLocalModelsApi implements LocalModelsApi {
  private async run<T>(work: () => T): Promise<T> {
    await new Promise((resolve) => setTimeout(resolve, 60))
    try {
      return structuredClone(work())
    } catch (error) {
      if (error instanceof MockLocalModelsError) throw new LocalModelsError(error.message, error.code, error.code === 'transport')
      throw error
    }
  }

  private get world() { return mockLocalModelsWorld() }

  hardware() { return this.run(() => this.world.hardware()) }
  engines() { return this.run(() => this.world.engines()) }
  async selectEngine(request: LmEngineSelectRequest) { await this.run(() => this.world.selectEngine(request)) }
  async setDevice(request: LmDeviceSetRequest) { await this.run(() => this.world.setDevice(request)) }
  catalog() { return this.run(() => this.world.catalog()) }
  models() { return this.run(() => this.world.models()) }
  setModel(request: LmModelSetRequest) { return this.run(() => this.world.setModel(request)) }
  async load(ref: LmModelRef) { await this.run(() => this.world.load(ref)) }
  async unload(ref: LmModelRef) { await this.run(() => this.world.unload(ref)) }
  deployOptions(request: LmDeployOptionsRequest) { return this.run(() => this.world.deployOptions(request)) }
  deployPrepare(request: LmDeployPrepareRequest) { return this.run(() => this.world.deployPrepare(request)) }
  installTasks() { return this.run(() => this.world.installTasks()) }
  uninstall(appInstanceId: string) { return this.run(() => this.world.uninstall(appInstanceId)) }
}

let api: LocalModelsApi | null = null

export function getLocalModelsApi(): LocalModelsApi {
  if (!api) {
    api = isMockRuntime() ? new MockLocalModelsApi() : new RpcLocalModelsApi()
    // The e2e tests start a mock download as the installer would (`window.__mockLocalModels.startInstall(did)`).
    if (isMockRuntime()) (globalThis as { __mockLocalModels?: unknown }).__mockLocalModels = {
      startInstall: (did: string) => mockLocalModelsWorld().startInstall(did),
      prepared: () => mockLocalModelsWorld().preparedEngines(),
    }
  }
  return api
}
