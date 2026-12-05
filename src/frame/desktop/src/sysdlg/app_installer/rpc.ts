/**
 * Every call the installer dialog makes, in one place: control_panel's front door (`apps.staging.*`, `apps.inspect`,
 * `apps.plan.recompute`, `apps.submit`, `apps.install.*`, `apps.rollback`, `apps.reconfigure`), the Zone's devices
 * (targets, I2), the caller's Agents and their `skills.*`, and `ext_tools.*`. The dialog never builds a request
 * anywhere else, so a change of a landing side's contract is a change here.
 */
import { buckyos, ndm } from 'buckyos'
import { callRpc } from '../../api/rpc'
import type {
  ExtToolsImportResult,
  ExtToolsPlanResult,
  InstallNode,
  OwnAgent,
  PikgSourceRef,
  SkillInstallPlan,
  StagedPikg,
  WireCancelResult,
  WireInspection,
  WireInstallParams,
  WireInstallPlan,
  WireSubmitResult,
  WireTarget,
  WireTaskStatus,
} from './wire'

/** A refused or failed call, with the installer's error code when the server sent one (`InstallError.code`). */
export class InstallerCallError extends Error {
  readonly code: string
  readonly retryable: boolean
  readonly method: string
  /** `InstallError.details` when the server sent them (e.g. `package_check` of an `INVALID_PACKAGE`). */
  readonly details?: unknown
  constructor(method: string, code: string, message: string, retryable = false, details?: unknown) {
    super(message)
    this.name = 'InstallerCallError'
    this.method = method
    this.code = code
    this.retryable = retryable
    this.details = details
  }
}

function embeddedJson(text: string): Record<string, unknown> | null {
  const start = text.indexOf('{')
  const end = text.lastIndexOf('}')
  if (start < 0 || end <= start) return null
  try {
    const value = JSON.parse(text.slice(start, end + 1)) as unknown
    return value && typeof value === 'object' ? value as Record<string, unknown> : null
  } catch {
    return null
  }
}

export function toInstallerError(method: string, error: unknown): InstallerCallError {
  if (error instanceof InstallerCallError) return error
  const message = error instanceof Error ? error.message : String(error ?? `${method} returned no result`)
  const detail = embeddedJson(message)
  const wireCode = (error as { code?: unknown } | null)?.code
  // Admin and sudo refusals of the front door: `[install:admin_required]`, `[install:session_not_allowed]`, `[install:sudo_required]`.
  const tagged = /\[install:([a-z_]+)\]/.exec(message)?.[1]
  const code = tagged ? tagged.toUpperCase()
    : typeof detail?.code === 'string' ? detail.code
    : typeof wireCode === 'string' && wireCode ? wireCode
    : /permission|admin|forbidden|denied|sudo/i.test(message) ? 'ADMIN_REQUIRED'
    : 'UNKNOWN'
  const text = typeof detail?.message === 'string' ? detail.message : message.replace(/^RPC call (error|failed): /, '').replace(/\[install:[a-z_]+\]\s*/, '')
  return new InstallerCallError(method, code, text, detail?.retryable === true, detail?.details)
}

async function cp<T>(method: string, params: Record<string, unknown>, sessionToken?: string | null): Promise<T> {
  const { data, error } = await callRpc<T>(method, params, sessionToken ? { sessionToken } : {})
  if (error || !data) throw toInstallerError(method, error)
  return data
}

const localSource = (staging_handle: string) => ({ kind: 'local_pikg', staging_handle })
const identifierSource = (identifier: string, referrer?: string) => ({ kind: 'identifier', identifier, ...(referrer ? { referrer } : {}) })
export type InspectSource = { staging_handle: string } | { identifier: string; referrer?: string }
const wireSource = (source: InspectSource) => 'staging_handle' in source ? localSource(source.staging_handle) : identifierSource(source.identifier, source.referrer)

/** What the person approving chose: sent as `target`, `install_params` and `options` of the front door. */
export interface PlanInput {
  target?: WireTarget
  install_params?: WireInstallParams
  offline?: boolean
  owner_user_id?: string
}

const planParams = (input: PlanInput = {}) => ({
  ...(input.target ? { target: input.target } : {}),
  ...(input.install_params ? { install_params: input.install_params } : {}),
  ...(input.offline ? { options: { offline: true } } : {}),
  ...(input.owner_user_id ? { owner_user_id: input.owner_user_id } : {}),
})

/** A Zone file is read by the server where it is (I7): its bytes do not pass through this device. */
export function stageZoneFile(zonePath: string, source: PikgSourceRef): Promise<StagedPikg> {
  return cp<StagedPikg>('apps.staging.finalize', { zone_path: zonePath, purpose: 'inspect', source })
}

/** An object of the named store the caller can read (a message attachment made readable to them). */
export function stageNamedObject(objId: string, size: number, source: PikgSourceRef): Promise<StagedPikg> {
  return cp<StagedPikg>('apps.staging.finalize', { source_obj_id: objId, size, purpose: 'inspect', source })
}

/** A file of this device: uploaded once through NDM, then staged by its FileObject (the browser does not hash it). */
export async function stageLocalFile(
  file: File,
  source: PikgSourceRef,
  signal: AbortSignal,
  onProgress: (percent: number | null) => void,
): Promise<StagedPikg> {
  signal.throwIfAborted()
  const endpoint = new URL(buckyos.getZoneServiceURL('control-panel'), window.location.origin).origin
  const sessionToken = (await buckyos.getAccountInfo())?.session_token ?? undefined
  onProgress(null)
  const imported = await ndm.importFiles([file], { mode: 'single_file', endpoint, sessionToken, signal })
  try {
    await ndm.ensureUploaded(imported.sessionId, {
      endpoint, sessionToken, signal,
      onProgress: progress => onProgress(progress.totalBytes ? 100 * progress.uploadedBytes / progress.totalBytes : null),
    })
    signal.throwIfAborted()
    return await cp<StagedPikg>('apps.staging.finalize', { source_obj_id: imported.selection.objectId, size: file.size, purpose: 'inspect', source })
  } finally {
    ndm.releaseImportSession(imported.sessionId)
  }
}

export async function releaseStaging(handle: string): Promise<void> {
  await cp('apps.staging.release', { staging_handle: handle })
}

export function inspect(source: InspectSource, input?: PlanInput): Promise<WireInspection> {
  return cp<WireInspection>('apps.inspect', { source: wireSource(source), ...planParams(input) })
}

/** The plan again for a changed target or changed parameters, on the same source (the old plan must still be valid). */
export function recomputePlan(plan: WireInstallPlan, source: InspectSource, input: PlanInput): Promise<WireInspection> {
  return cp<WireInspection>('apps.plan.recompute', { plan, source: wireSource(source), ...planParams(input) })
}

/** Binds the displayed plan (I1) and asks for the sudo session of the approving administrator (I4). */
export function submit(
  source: InspectSource,
  plan: WireInstallPlan,
  input: PlanInput,
  idempotencyKey: string,
  sudoToken: string | null,
): Promise<WireSubmitResult> {
  return cp<WireSubmitResult>('apps.submit', {
    source: wireSource(source),
    plan,
    approved_plan_fingerprint: plan.plan_fingerprint,
    idempotency_key: idempotencyKey,
    ...planParams(input),
  }, sudoToken)
}

export function taskStatus(taskId: string): Promise<WireTaskStatus> {
  return cp<WireTaskStatus>('apps.install.status', { task_id: taskId })
}

export function cancelTask(taskId: string, force: boolean): Promise<WireCancelResult> {
  return cp<WireCancelResult>('apps.install.cancel', { task_id: taskId, force })
}

/** Failed model App installs, the newest task of each App, until retried or abandoned (admin: all; others: their own). */
export function modelInstallFailures<T>(): Promise<{ failures: T[] }> {
  return cp('apps.install.model_failures', {})
}

/** Gives up a failed install: releases the weights it downloaded unless an installed model App uses them. */
export function abandonInstall(taskId: string): Promise<{ ok: boolean; task_id: string; released: boolean }> {
  return cp('apps.install.abandon', { task_id: taskId })
}

export function retryTask(taskId: string, idempotencyKey: string, sudoToken: string | null): Promise<{ task_id: string; retry_of: string }> {
  return cp('apps.install.retry', { task_id: taskId, idempotency_key: idempotencyKey }, sudoToken)
}

/** A task waiting for approval (an upgrade that asks for new permissions, M2). */
export function confirmTask(taskId: string, planFingerprint: string, sudoToken: string | null): Promise<{ task_id: string }> {
  return cp('apps.install.confirm', { task_id: taskId, plan_fingerprint: planFingerprint }, sudoToken)
}

/**
 * I9: back to the kept previous version, the only downgrade; data stays as it is. Plan first: without a fingerprint
 * the server answers with the plan (an inspection), with the displayed plan's fingerprint it starts the task.
 */
export function rollbackPlan(appInstanceId: string): Promise<WireInspection> {
  return cp<WireInspection>('apps.rollback', { app_instance_id: appInstanceId })
}

export function rollbackApply(appInstanceId: string, plan: WireInstallPlan, idempotencyKey: string, sudoToken: string | null): Promise<WireSubmitResult> {
  return cp<WireSubmitResult>('apps.rollback', {
    app_instance_id: appInstanceId,
    plan,
    approved_plan_fingerprint: plan.plan_fingerprint,
    idempotency_key: idempotencyKey,
  }, sudoToken)
}

/**
 * M3: the installed AppDoc with new parameters (only `install_params`; the target stays). Without a fingerprint the
 * server answers with the plan (an inspection, with the `staging_handle` of the package it kept); with the displayed
 * plan, its fingerprint and the same parameters it starts the task.
 */
export function reconfigurePlan(appInstanceId: string, installParams: WireInstallParams): Promise<WireInspection> {
  return cp<WireInspection>('apps.reconfigure', { app_instance_id: appInstanceId, install_params: installParams })
}

export function reconfigureApply(appInstanceId: string, plan: WireInstallPlan, installParams: WireInstallParams, idempotencyKey: string, sudoToken: string | null): Promise<WireSubmitResult> {
  return cp<WireSubmitResult>('apps.reconfigure', {
    app_instance_id: appInstanceId,
    install_params: installParams,
    plan,
    approved_plan_fingerprint: plan.plan_fingerprint,
    idempotency_key: idempotencyKey,
  }, sudoToken)
}

/** What `apps.status` keeps of an installation: its approved parameters and the version a rollback goes back to. */
export interface InstalledAppStatus {
  app_name?: string
  app_version?: string
  install_record?: { install_params: WireInstallParams; target?: WireTarget } | null
  previous_version?: { version: string; rollback_available: boolean } | null
}

export function installedAppStatus(appInstanceId: string): Promise<InstalledAppStatus> {
  return cp<InstalledAppStatus>('apps.status', { selector: appInstanceId })
}

interface ZoneDeviceWire {
  name: string
  did?: string
  is_ood?: boolean
  online?: boolean
  os?: string | null
  arch?: string | null
  hostname?: string | null
}

/** The nodes an App can be placed on; os/arch come from the nodes' own reports (I2). */
export async function listNodes(): Promise<InstallNode[]> {
  const data = await cp<{ devices: ZoneDeviceWire[] }>('zone.devices.list', {})
  return data.devices
    .filter(device => device.os && device.arch)
    .map(device => ({
      node_id: device.name,
      ...(device.did ? { node_did: device.did } : {}),
      label: device.hostname || device.name,
      os: device.os!,
      arch: device.arch!,
      online: device.online !== false,
      is_ood: device.is_ood === true,
    }))
}

interface AgentWire {
  agent_id: string
  agent_did: string
  owner_user_id: string
  display_name?: string
  name?: string
  runtime?: { app_instance_id?: string } | null
}

/** The caller's own Agents: a skill package goes onto one of them (TODO §9.2 1: administrator and the Agent's owner). */
export async function listOwnAgents(userId: string): Promise<OwnAgent[]> {
  const data = await cp<{ agents: AgentWire[] }>('agent.list', {})
  return data.agents
    .filter(agent => agent.owner_user_id === userId)
    .map(agent => ({
      agent_id: agent.agent_id,
      agent_did: agent.agent_did,
      owner_user_id: agent.owner_user_id,
      display_name: agent.display_name || agent.name || agent.agent_id,
      app_instance_id: agent.runtime?.app_instance_id ?? null,
    }))
}

async function agentCall<T>(agentId: string, method: string, params: Record<string, unknown>): Promise<T> {
  try {
    return await buckyos.getServiceRpcClient(agentId).call<T, Record<string, unknown>>(method, params)
  } catch (error) {
    throw toInstallerError(method, error)
  }
}

/** XS1: the Agent's service reads the staged package itself. */
export interface SkillPackageRef { content_obj_id: string; pikg_digest: string }

export function skillsInstallPlan(agentId: string, pikg: SkillPackageRef): Promise<SkillInstallPlan> {
  return agentCall<SkillInstallPlan>(agentId, 'skills.install_plan', { pikg })
}

export function skillsInstall(agentId: string, pikg: SkillPackageRef, planDigest: string, replace: boolean): Promise<unknown> {
  return agentCall(agentId, 'skills.install', { pikg, plan_digest: planDigest, ...(replace ? { replace: true } : {}) })
}

/** What importing the staged package would do (manifest, conflicts, rule 4, the enable plan); needs no sudo. */
export function extToolsPreview(stagingHandle: string): Promise<ExtToolsImportResult> {
  return cp<ExtToolsImportResult>('ext_tools.import', { staging_handle: stagingHandle, dry_run: true })
}

/** Imports the staged package into the Zone's Repo; enabling it on the nodes is a second, separate step. */
export function extToolsImport(stagingHandle: string, confirmConflict: boolean, sudoToken: string | null): Promise<ExtToolsImportResult> {
  return cp<ExtToolsImportResult>('ext_tools.import', { staging_handle: stagingHandle, ...(confirmConflict ? { confirm_conflict: true } : {}) }, sudoToken)
}

/** One package of one publisher (`app_id`); `replace` when it takes the place of another publisher's enabled one. */
export interface ExtToolsTarget { id: string; version: string; app_id: string; replace: boolean }
const extToolsParams = (target: ExtToolsTarget) => ({ id: target.id, enabled: true, version: target.version, app_id: target.app_id, ...(target.replace ? { replace: true } : {}) })

export function extToolsPlan(target: ExtToolsTarget): Promise<ExtToolsPlanResult> {
  return cp<ExtToolsPlanResult>('ext_tools.plan', extToolsParams(target))
}

export function extToolsEnable(target: ExtToolsTarget): Promise<{ ok: boolean }> {
  return cp('ext_tools.set_desired', extToolsParams(target))
}
