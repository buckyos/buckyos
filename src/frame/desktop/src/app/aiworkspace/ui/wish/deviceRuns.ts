import { ServiceFailure } from '../../api/client'
import { deviceCodeText, osText } from '../../api/deviceText'
import type { BoundDevice, DeviceMacroAction, DeviceMacroParam, DeviceRunStep, DeviceTools, Json, PreparedDeviceRun, WishProgram, WishRunView } from '../../api/types'
import { aiwsT } from '../../i18n'
import { Emitter, perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'

export interface DeviceTrial { bindings: Record<string, { runtime_id: string; root?: string }[]>; agent?: string; confirm_buckyos: string[]; draft_digest?: string | null }
export interface DeviceRunOptions { cellId?: string; event?: Json; idempotencyKey?: string }
export interface DeviceRunRequest {
  id: number
  wishId: string
  options: DeviceRunOptions
  params: Record<string, Json>
  prepared: PreparedDeviceRun | null
  trial?: DeviceTrial
  started: (run: WishRunView) => void
  closed: () => void
}

interface DeviceDialogs { run: DeviceRunRequest | null; publish: string | null; changes: number; emitter: Emitter }
export const deviceDialogsOf = perWorkspace((): DeviceDialogs => ({ run: null, publish: null, changes: 0, emitter: new Emitter() }))

let requests = 0

export function onDevices(program: WishProgram | null | undefined): boolean {
  const targets = (program?.manifest as { targets?: unknown } | null | undefined)?.targets
  return Boolean(targets && typeof targets === 'object')
}

export function openPublish(store: WorkspaceStore, wishId: string | null) {
  const dialogs = deviceDialogsOf(store)
  dialogs.publish = wishId
  dialogs.emitter.emit()
}

export function macroChanged(store: WorkspaceStore) {
  const dialogs = deviceDialogsOf(store)
  dialogs.changes += 1
  dialogs.emitter.emit()
}

function openRun(store: WorkspaceStore, request: DeviceRunRequest | null) {
  const dialogs = deviceDialogsOf(store)
  dialogs.run?.closed()
  dialogs.run = request
  dialogs.emitter.emit()
}

export function closeRun(store: WorkspaceStore) { openRun(store, null) }

function givenParams(program: WishProgram | null | undefined, event: Json | undefined): Record<string, Json> {
  const declared = (program?.manifest as { params?: Record<string, Json> } | null | undefined)?.params ?? {}
  const given = (event as { params?: Record<string, Json> } | null | undefined)?.params ?? {}
  return Object.fromEntries(Object.entries(given).filter(([name, value]) => Object.hasOwn(declared, name) && value !== null && value !== undefined))
}

function preferred(event: Json | undefined): Json | undefined {
  const device = (event as { params?: Record<string, Json> } | null | undefined)?.params?.device
  return typeof device === 'string' && device ? device : undefined
}

export function prepareRun(store: WorkspaceStore, request: Pick<DeviceRunRequest, 'wishId' | 'options' | 'trial'>, params: Record<string, Json>, targets: Record<string, string>, refresh = false): Promise<PreparedDeviceRun> {
  return store.session.deviceMacro('macro.prepare', {
    wish_id: request.wishId, params, targets, session_id: store.session.sessionId,
    location: store.wish.location(request.wishId, request.options.cellId) as unknown as Json,
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC',
    ...(request.options.event ? { event: request.options.event } : {}),
    ...(preferred(request.options.event) ? { prefer: preferred(request.options.event) } : {}),
    ...(request.trial ? { trial: request.trial as unknown as Json } : {}),
    ...(refresh ? { refresh: true } : {}),
  })
}

export async function runOnDevices(store: WorkspaceStore, wishId: string, program: WishProgram | null | undefined, options: DeviceRunOptions): Promise<WishRunView | null> {
  const params = givenParams(program, options.event)
  const asks = (program?.manifest as { confirm?: boolean } | null | undefined)?.confirm === true
  const prepared = asks ? null : await prepareRun(store, { wishId, options }, params, {}).catch((e: unknown) => {
    if (e instanceof ServiceFailure) return null
    throw e
  })
  if (prepared?.confirm_token && !prepared.release.confirm && !prepared.running) return store.wish.startOnDevices(wishId, prepared.confirm_token, options.idempotencyKey)
  return new Promise((resolve) => openRun(store, { id: ++requests, wishId, options, params, prepared, started: resolve, closed: () => resolve(null) }))
}

export function tryOnDevices(store: WorkspaceStore, wishId: string, trial: DeviceTrial) {
  openRun(store, { id: ++requests, wishId, options: {}, params: {}, prepared: null, trial, started: () => undefined, closed: () => undefined })
}

export function deviceLine(device: Pick<BoundDevice, 'os' | 'arch'>): string {
  return [osText(device.os), device.arch].filter(Boolean).join(' · ')
}

export function toolsText(tools: DeviceTools | undefined): string {
  return Object.entries(tools ?? {}).map(([name, tool]) => (tool.present ? (tool.version?.includes(name) ? tool.version : [name, tool.version].filter(Boolean).join(' ')) : aiwsT('aiworkspace.devicerun.toolAbsent', { tool: name }))).join(' · ')
}

export function argvText(action: DeviceMacroAction, os: string | undefined): string {
  const argv = Array.isArray(action.argv) ? action.argv : (action.argv as Record<string, Json> | null)?.[os ?? ''] ?? Object.values((action.argv as Record<string, Json> | null) ?? {})[0]
  return (Array.isArray(argv) ? argv : []).map((a) => String(a)).map((a) => (/^[\w@%+=:,./{}-]+$/.test(a) ? a : `'${a.replaceAll("'", "'\\''")}'`)).join(' ')
}

export function paramLabel(param: Pick<DeviceMacroParam, 'name' | 'title'>): string { return param.title || param.name }

export function valueText(value: Json | undefined): string {
  if (value === null || value === undefined) return ''
  if (Array.isArray(value)) return value.map((v) => valueText(v)).filter(Boolean).join(', ')
  return typeof value === 'object' ? JSON.stringify(value) : String(value)
}

export function problemText(problem: { code?: string; detail?: string; tools?: string[]; param?: string; system?: string } | null | undefined): string {
  if (!problem) return ''
  return deviceCodeText(problem.code, problem as Record<string, unknown>) ?? problem.detail ?? problem.code ?? ''
}

const STEP_TEXT: Record<DeviceRunStep['kind'], string> = {
  exec: 'aiworkspace.devicerun.step.exec', write: 'aiworkspace.devicerun.step.write', read: 'aiworkspace.devicerun.step.read', copy: 'aiworkspace.devicerun.step.copy',
}
export function stepText(step: DeviceRunStep): string {
  return aiwsT(STEP_TEXT[step.kind], { name: step.title || (step.action ?? ''), device: step.device || step.target })
}

export type StepState = 'done' | 'failed' | 'running' | 'unknown'
export function stepState(step: DeviceRunStep): StepState {
  if (step.state === 'unknown') return 'unknown'
  if (step.state !== 'done') return 'running'
  return step.error || (step.exit_code ?? 0) !== 0 ? 'failed' : 'done'
}
