import { ServiceFailure } from '../../api/client'
import { commandCodeText } from '../../api/commandText'
import type { DelegatedMacroParam, CommandRunStep, Json, PreparedCommandRun, WishProgram, WishRunView } from '../../api/types'
import { aiwsT } from '../../i18n'
import { Emitter, perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'

export interface CommandTrial { agent?: string; revision: string; draft_digest?: string | null }
export interface CommandRunOptions { cellId?: string; event?: Json; idempotencyKey?: string }
export interface CommandRunRequest {
  id: number
  wishId: string
  options: CommandRunOptions
  params: Record<string, Json>
  prepared: PreparedCommandRun | null
  trial?: CommandTrial
  started: (run: WishRunView) => void
  closed: () => void
}

interface CommandDialogs { run: CommandRunRequest | null; publish: string | null; grants: { repos: string[]; wishId?: string } | null; changes: number; emitter: Emitter }
export const commandDialogsOf = perWorkspace((): CommandDialogs => ({ run: null, publish: null, grants: null, changes: 0, emitter: new Emitter() }))

let requests = 0

export function isDelegated(program: WishProgram | null | undefined): boolean {
  return Array.isArray((program?.manifest as { commands?: unknown } | null | undefined)?.commands)
}

export function openPublish(store: WorkspaceStore, wishId: string | null) {
  const dialogs = commandDialogsOf(store)
  dialogs.publish = wishId
  dialogs.emitter.emit()
}

export function openGrants(store: WorkspaceStore, open: boolean, repos: string[] = [], wishId?: string) {
  const dialogs = commandDialogsOf(store)
  dialogs.grants = open ? { repos, wishId } : null
  dialogs.emitter.emit()
}

export function macroChanged(store: WorkspaceStore) {
  const dialogs = commandDialogsOf(store)
  dialogs.changes += 1
  dialogs.emitter.emit()
}

function openRun(store: WorkspaceStore, request: CommandRunRequest | null) {
  const dialogs = commandDialogsOf(store)
  dialogs.run?.closed()
  dialogs.run = request
  dialogs.emitter.emit()
}

export function closeRun(store: WorkspaceStore) { openRun(store, null) }

async function givenParams(store: WorkspaceStore, wishId: string, event?: Json): Promise<Record<string, Json>> {
  const given = (event as { params?: Record<string, Json> } | null | undefined)?.params
  if (!given) return {}
  const { release } = await store.session.delegatedMacro('macro.get', { wish_id: wishId })
  const names = new Set(release?.params.map((p) => p.name))
  return Object.fromEntries(Object.entries(given).filter(([name, value]) => names.has(name) && value !== null && value !== undefined))
}

export function prepareRun(store: WorkspaceStore, request: Pick<CommandRunRequest, 'wishId' | 'options' | 'trial'>, params: Record<string, Json>): Promise<PreparedCommandRun> {
  return store.session.delegatedMacro('macro.prepare', {
    wish_id: request.wishId, params, session_id: store.session.sessionId,
    location: store.wish.location(request.wishId, request.options.cellId) as unknown as Json,
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC',
    ...(request.options.event ? { event: request.options.event } : {}),
    ...(request.trial ? { trial: request.trial as unknown as Json } : {}),
  })
}

export async function runDelegated(store: WorkspaceStore, wishId: string, options: CommandRunOptions): Promise<WishRunView | null> {
  const params = await givenParams(store, wishId, options.event)
  const prepared = await prepareRun(store, { wishId, options }, params).catch((e: unknown) => {
    if (e instanceof ServiceFailure) return null
    throw e
  })
  if (prepared?.confirm_token && !prepared.release.confirm && !prepared.running) return store.wish.startDelegated(wishId, prepared.confirm_token, options.idempotencyKey)
  return new Promise((resolve) => openRun(store, { id: ++requests, wishId, options, params, prepared, started: resolve, closed: () => resolve(null) }))
}

export function tryDelegated(store: WorkspaceStore, wishId: string, trial: CommandTrial) {
  openRun(store, { id: ++requests, wishId, options: {}, params: {}, prepared: null, trial, started: () => undefined, closed: () => undefined })
}

export function paramLabel(param: Pick<DelegatedMacroParam, 'name' | 'title'>): string { return param.title || param.name }

export function effectText(effect?: string): string {
  switch (effect) {
    case 'read': return aiwsT('aiworkspace.devicerun.effect.read')
    case 'write': return aiwsT('aiworkspace.devicerun.effect.write')
    case 'execute': return aiwsT('aiworkspace.devicerun.effect.execute')
    default: return effect ?? ''
  }
}

export function valueText(value: Json | undefined): string {
  if (value === null || value === undefined) return ''
  if (Array.isArray(value)) return value.map((v) => valueText(v)).filter(Boolean).join(', ')
  return typeof value === 'object' ? JSON.stringify(value) : String(value)
}

export function problemText(problem: { code?: string; detail?: string; param?: string } | null | undefined): string {
  if (!problem) return ''
  return commandCodeText(problem.code, problem as Record<string, unknown>) ?? problem.detail ?? problem.code ?? ''
}

const STEP_TEXT: Record<CommandRunStep['kind'], string> = {
  command: 'aiworkspace.devicerun.step.command', exec: 'aiworkspace.devicerun.step.exec', write: 'aiworkspace.devicerun.step.write', read: 'aiworkspace.devicerun.step.read', copy: 'aiworkspace.devicerun.step.copy',
}
export function stepText(step: CommandRunStep): string {
  return aiwsT(STEP_TEXT[step.kind], { name: step.title || step.action || '', version: step.version ?? '', device: step.kind === 'command' ? [step.target, step.device].filter(Boolean).join(' · ') : step.device || step.target })
}

export type StepState = 'done' | 'failed' | 'running' | 'unknown'
export function stepState(step: CommandRunStep): StepState {
  if (step.state === 'unknown') return 'unknown'
  if (step.state !== 'done') return 'running'
  if (step.process_state) return step.process_state === 'exited' ? 'done' : 'failed'
  return step.error || (step.exit_code ?? 0) !== 0 ? 'failed' : 'done'
}
