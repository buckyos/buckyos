import { ServiceFailure } from '../../api/client'
import { commandCodeText } from '../../api/commandText'
import { describeError } from '../../api/session'
import type { DelegatedMacro, DelegatedMacroParam, CommandRunStep, Json, MachineChoice, PreparedCommandRun, WishProgram, WishRunView } from '../../api/types'
import { aiwsT } from '../../i18n'
import { Emitter, perWorkspace } from '../../state/emitter'
import type { WorkspaceStore } from '../../state/store'

export interface CommandTrial { draft_digest?: string | null }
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
  /** A run a front-end macro asked for: its window shows the request, not the workspace's. */
  ui?: {
    close: () => void
    /** Back to the form it came from, with what was typed. */
    back?: () => void
    /** False: something changed since it was read, and the call already says so. */
    check: () => Promise<boolean>
    start: (confirmToken: string) => Promise<WishRunView>
  }
}

interface CommandDialogs { run: CommandRunRequest | null; grants: boolean; changes: number; emitter: Emitter }
export const commandDialogsOf = perWorkspace((): CommandDialogs => ({ run: null, grants: false, changes: 0, emitter: new Emitter() }))

let requests = 0
export const nextRequest = () => ++requests

export function isDelegated(program: WishProgram | null | undefined): boolean {
  return Array.isArray((program?.manifest as { commands?: unknown } | null | undefined)?.commands)
}

export function openGrants(store: WorkspaceStore, open: boolean) {
  const dialogs = commandDialogsOf(store)
  dialogs.grants = open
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

const timezone = () => Intl.DateTimeFormat().resolvedOptions().timeZone ?? 'UTC'

export function prepareRun(store: WorkspaceStore, request: Pick<CommandRunRequest, 'wishId' | 'options' | 'trial'>, params: Record<string, Json>, runtime?: string | null): Promise<PreparedCommandRun> {
  return store.session.delegatedMacro('macro.prepare', {
    wish_id: request.wishId, params, session_id: store.session.sessionId,
    location: store.wish.location(request.wishId, request.options.cellId) as unknown as Json,
    timezone: timezone(),
    ...(runtime ? { runtime } : {}),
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
  return new Promise((resolve) => openRun(store, { id: nextRequest(), wishId, options, params, prepared, started: resolve, closed: () => resolve(null) }))
}

export function tryDelegated(store: WorkspaceStore, wishId: string, trial: CommandTrial) {
  openRun(store, { id: nextRequest(), wishId, options: {}, params: {}, prepared: null, trial, started: () => undefined, closed: () => undefined })
}

export function paramLabel(param: Pick<DelegatedMacroParam, 'name' | 'title'>): string { return param.title || param.name }

export const EVERY = [900, 3600, 21600, 86400]
const EVERY_TEXT: Record<number, string> = {
  900: 'aiworkspace.devicerun.every.quarter', 3600: 'aiworkspace.devicerun.every.hour', 21600: 'aiworkspace.devicerun.every.sixHours', 86400: 'aiworkspace.devicerun.every.day',
}
export const everyText = (secs: number) => aiwsT(EVERY_TEXT[secs] ?? 'aiworkspace.devicerun.every.minutes', { minutes: Math.round(secs / 60) })

/** `every`: null switches it off. */
export async function setSchedule(store: WorkspaceStore, wishId: string, every: number | null, params: Record<string, Json> = {}, runtime?: string | null) {
  await store.session.delegatedMacro('macro.schedule', { wish_id: wishId, timezone: timezone(), ...(every ? { every_secs: every, params, ...(runtime ? { runtime } : {}) } : {}) })
  macroChanged(store)
}

const OS_NAME: Record<string, string> = { linux: 'Linux', macos: 'macOS', windows: 'Windows' }
/** A machine by its name and its system. */
export function machineText(machine: Pick<MachineChoice, 'name' | 'os'> & { value?: string; runtime_id?: string }): string {
  const os = machine.os ? OS_NAME[machine.os] ?? machine.os : ''
  return [machine.name || machine.value || machine.runtime_id, os !== machine.name && os].filter(Boolean).join(' · ')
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

/** The command and the machine it ran on, `file.copy` with both of its machines. */
export function stepText(step: CommandRunStep): string {
  const machines = [step.source_device, step.device].filter(Boolean).join(' → ')
  return [step.action, machines || (step.target === 'zone' ? '' : step.target)].filter(Boolean).join(' · ')
}

export type StepState = 'done' | 'failed' | 'running' | 'unknown'
export function stepState(step: CommandRunStep): StepState {
  if (step.state === 'unknown') return 'unknown'
  if (step.state !== 'done') return 'running'
  if (step.process_state) return step.process_state === 'exited' ? 'done' : 'failed'
  return step.error || (step.exit_code ?? 0) !== 0 ? 'failed' : 'done'
}

export type Failures = Record<string, string>

/** Publish what the owner already allowed: `failures` says why one could not be, by its wish. Members who may run it keep that. */
export async function publishMacros(store: WorkspaceStore, macros: DelegatedMacro[]): Promise<Failures> {
  const failures: Failures = {}
  for (const macro of macros) {
    try {
      await store.session.delegatedMacro('macro.publish', { wish_id: macro.wish_id, draft_digest: macro.draft_digest ?? null, open: true } satisfies Record<string, Json>)
    } catch (e) {
      failures[macro.wish_id] = describeError(e)
    }
  }
  macroChanged(store)
  return failures
}
