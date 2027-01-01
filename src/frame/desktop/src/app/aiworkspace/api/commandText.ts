import { aiwsT, aiwsText } from '../i18n'

const TEXT: Record<string, string> = {
  NOT_PUBLISHED: 'aiworkspace.devicerun.error.notPublished',
  NOT_RUNNER: 'aiworkspace.devicerun.error.notRunner',
  OWNER_ONLY: 'aiworkspace.devicerun.error.ownerOnly',
  GRANT_REVOKED: 'aiworkspace.devicerun.error.grantRevoked',
  COMMAND_CALLS_EXCEEDED: 'aiworkspace.devicerun.error.tooMany',
  COMMAND_UNAVAILABLE: 'aiworkspace.devicerun.unavailable',
  COMMAND_DENIED: 'aiworkspace.devicerun.error.notAllowed',
  GRANTS_CHANGED: 'aiworkspace.devicerun.error.grantsChanged',
  DEV_MODE_OFF: 'aiworkspace.devicerun.error.devModeOff',
  AGENT_REQUIRED: 'aiworkspace.devicerun.error.agentRequired',
  RUNTIME_REQUIRED: 'aiworkspace.devicerun.error.runtimeRequired',
  RUNTIME_UNAVAILABLE: 'aiworkspace.devicerun.error.runtimeUnavailable',
  NO_RUNTIME: 'aiworkspace.devicerun.error.noRuntime',
  DELEGATION_REQUIRED: 'aiworkspace.devicerun.error.delegationRequired',
  NEEDS_INTERACTION: 'aiworkspace.uimacro.error.needsInteraction',
  NEEDS_PERSON: 'aiworkspace.devicerun.error.needsPerson',
  AGENT_UNAVAILABLE: 'aiworkspace.devicerun.error.agentUnavailable',
  AGENT_MACRO_UNSUPPORTED: 'aiworkspace.devicerun.error.agentMacroUnsupported',
  AGENT_DISPATCH_REFUSED: 'aiworkspace.devicerun.error.agentDispatchRefused',
  NOT_DISPATCHED: 'aiworkspace.devicerun.error.notDispatched',
  CONFIRMATION_STALE: 'aiworkspace.devicerun.error.confirmationStale',
  RELEASE_REVOKED: 'aiworkspace.devicerun.error.releaseRevoked',
  STILL_RUNNING: 'aiworkspace.devicerun.error.stillRunning',
  REPUBLISHED: 'aiworkspace.devicerun.error.republished',
  STOPPED: 'aiworkspace.devicerun.error.releaseRevoked',
  PARAM_MISSING: 'aiworkspace.devicerun.error.paramMissing',
  PARAM_REFUSED: 'aiworkspace.devicerun.error.paramRefused',
  RECORD_UNAVAILABLE: 'aiworkspace.devicerun.error.recordUnavailable',
  TARGET_OFFLINE: 'aiworkspace.devicerun.error.targetOffline',
  TARGET_BUSY: 'aiworkspace.devicerun.error.targetBusy',
  TARGET_REFUSED: 'aiworkspace.devicerun.error.targetRefused',
  TARGET_OUTDATED: 'aiworkspace.devicerun.error.targetOutdated',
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
  const detail = String(data?.detail ?? '')
  if ((code === 'TARGET_REFUSED' || code === 'FILE_FAILED') && /\boperation ledger reached max_store_bytes\b/.test(detail)) {
    return aiwsT('aiworkspace.devicerun.error.ledgerQuota')
  }
  if (code === 'NOT_DISPATCHED' && (detail.trimEnd().endsWith('the AI Workspace service calls sync.run and sync.get of an Agent, not macro.start') ||
    /\bunknown method:?\s+`?macro\.start`?\s*$/i.test(detail))) {
    return aiwsT(TEXT.AGENT_MACRO_UNSUPPORTED)
  }
  const commands = Array.isArray(data?.commands) ? aiwsText().list(data.commands.map(String)) : ''
  if (code === 'RUNTIME_UNAVAILABLE' && data?.param) return aiwsT('aiworkspace.devicerun.error.runtimeUnavailableFor', { param: String(data.param) })
  if (code === 'COMMAND_DENIED' && !commands) return aiwsT('aiworkspace.devicerun.error.notAllowedAny')
  return aiwsT(TEXT[code], { param: String(data?.param ?? ''), detail, commands }).trim()
}
