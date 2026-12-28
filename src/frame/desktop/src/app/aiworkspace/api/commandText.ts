import { aiwsT } from '../i18n'

const TEXT: Record<string, string> = {
  NOT_PUBLISHED: 'aiworkspace.devicerun.error.notPublished',
  NOT_RUNNER: 'aiworkspace.devicerun.error.notRunner',
  OWNER_ONLY: 'aiworkspace.devicerun.error.ownerOnly',
  GRANT_REVOKED: 'aiworkspace.devicerun.error.grantRevoked',
  LEGACY_RELEASE: 'aiworkspace.devicerun.error.legacy',
  COMMAND_CALLS_EXCEEDED: 'aiworkspace.devicerun.error.tooMany',
  COMMAND_UNAVAILABLE: 'aiworkspace.devicerun.unavailable',
  COMMAND_DENIED: 'aiworkspace.devicerun.missing',
  GRANTS_CHANGED: 'aiworkspace.devicerun.error.confirmationStale',
  DELEGATION_REQUIRED: 'aiworkspace.devicerun.error.delegationRequired',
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
  TARGET_OFFLINE: 'aiworkspace.devicerun.error.targetOffline',
  TARGET_BUSY: 'aiworkspace.devicerun.error.targetBusy',
  TARGET_REFUSED: 'aiworkspace.devicerun.error.targetRefused',
  TARGET_UNAVAILABLE: 'aiworkspace.devicerun.error.targetUnavailable',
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

export function commandCodeText(code: string | undefined, data?: Record<string, unknown> | null): string | undefined {
  if (!code || !Object.hasOwn(TEXT, code)) return undefined
  return aiwsT(TEXT[code], { param: String(data?.param ?? ''), detail: String(data?.detail ?? '') }).trim()
}
