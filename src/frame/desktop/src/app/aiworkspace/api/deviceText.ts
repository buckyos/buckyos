import { aiwsT } from '../i18n'

const OS_TEXT: Record<string, string> = { linux: 'Linux', macos: 'macOS', windows: 'Windows' }
export const osText = (os: string | undefined) => (os ? OS_TEXT[os] ?? os : '')

const TEXT: Record<string, string> = {
  NOT_PUBLISHED: 'aiworkspace.devicerun.error.notPublished',
  NOT_RUNNER: 'aiworkspace.devicerun.error.notRunner',
  OWNER_ONLY: 'aiworkspace.devicerun.error.ownerOnly',
  RUNS_ON_DEVICES: 'aiworkspace.devicerun.error.runsOnDevices',
  NEEDS_PERSON: 'aiworkspace.devicerun.error.needsPerson',
  AGENT_UNAVAILABLE: 'aiworkspace.devicerun.error.agentUnavailable',
  NOT_DISPATCHED: 'aiworkspace.devicerun.error.agentUnavailable',
  CONFIRMATION_STALE: 'aiworkspace.devicerun.error.confirmationStale',
  RELEASE_REVOKED: 'aiworkspace.devicerun.error.releaseRevoked',
  REPUBLISHED: 'aiworkspace.devicerun.error.republished',
  STOPPED: 'aiworkspace.devicerun.error.releaseRevoked',
  PARAM_MISSING: 'aiworkspace.devicerun.error.paramMissing',
  PARAM_REFUSED: 'aiworkspace.devicerun.error.paramRefused',
  RECORD_UNAVAILABLE: 'aiworkspace.devicerun.error.recordUnavailable',
  TARGET_REQUIRED: 'aiworkspace.devicerun.error.targetRequired',
  SYSTEM_NOT_BOUND: 'aiworkspace.devicerun.error.systemNotBound',
  TARGET_NOT_ALLOWED: 'aiworkspace.devicerun.error.targetNotAllowed',
  TARGET_NOT_FOUND: 'aiworkspace.devicerun.error.targetNotFound',
  TARGET_CHANGED: 'aiworkspace.devicerun.error.targetChanged',
  TARGET_OFFLINE: 'aiworkspace.devicerun.error.targetOffline',
  TARGET_BUSY: 'aiworkspace.devicerun.error.targetBusy',
  TARGET_REVOKED: 'aiworkspace.devicerun.error.targetRevoked',
  TARGET_REFUSED: 'aiworkspace.devicerun.error.targetRefused',
  TARGET_UNAVAILABLE: 'aiworkspace.devicerun.error.targetUnavailable',
  EXEC_NOT_GRANTED: 'aiworkspace.devicerun.error.execNotGranted',
  ROOT_UNAVAILABLE: 'aiworkspace.devicerun.error.rootUnavailable',
  TOOL_MISSING: 'aiworkspace.devicerun.error.toolMissing',
  TOOLS_UNKNOWN: 'aiworkspace.devicerun.error.toolsUnknown',
  CONFIRM_BUCKYOS_HOST: 'aiworkspace.devicerun.error.confirmBuckyosHost',
  COMMAND_TIMED_OUT: 'aiworkspace.devicerun.error.commandTimedOut',
  COMMAND_INTERRUPTED: 'aiworkspace.devicerun.error.commandInterrupted',
  COMMAND_FAILED: 'aiworkspace.devicerun.error.commandFailed',
  OUTCOME_UNKNOWN: 'aiworkspace.devicerun.error.outcomeUnknown',
  STEP_UNVERIFIED: 'aiworkspace.devicerun.error.outcomeUnknown',
  INTERRUPTED: 'aiworkspace.devicerun.error.interrupted',
  REPLAY_DIVERGED: 'aiworkspace.devicerun.error.replayDiverged',
  RUN_HALTED: 'aiworkspace.devicerun.error.runHalted',
  FILE_NOT_FOUND: 'aiworkspace.devicerun.error.fileNotFound',
  FILE_FAILED: 'aiworkspace.devicerun.error.fileFailed',
  FILE_TOO_LARGE: 'aiworkspace.devicerun.error.fileTooLarge',
  RUN_CANCELLED: 'aiworkspace.devicerun.error.runCancelled',
}

export function deviceCodeText(code: string | undefined, data?: Record<string, unknown> | null): string | undefined {
  if (!code || !Object.hasOwn(TEXT, code)) return undefined
  const tools = Array.isArray(data?.tools) ? data.tools.join(', ') : ''
  return aiwsT(TEXT[code], { tools, param: String(data?.param ?? ''), detail: String(data?.detail ?? ''), system: osText(data?.system as string | undefined) }).trim()
}
