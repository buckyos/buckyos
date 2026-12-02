import { isPrivilegedUserType } from '../../api/user_type'
import type { InspectSource } from './rpc'
import type { PikgLandingKind, PikgSourceRef, StagedPikg, WireInspection } from './wire'

/** A package the dialog inspected: where it is staged, what the server said about it, and where it came from. */
export interface InspectedPackage {
  source: InspectSource
  staged: StagedPikg | null
  inspection: WireInspection
  name: string
  origin: PikgSourceRef
}

export function landingKind(inspection: WireInspection): PikgLandingKind {
  if (inspection.landing?.kind) return inspection.landing.kind
  switch (inspection.plan.app_doc.app_type) {
    case 'agent': return 'agent_template'
    case 'aiws': return 'aiws'
    case 'ext_tools': return 'ext_tools'
    case 'agent_skills': return 'agent_skills'
    default: return 'app'
  }
}

/** `app_type` as people know it: a web app and an app service are both Apps. */
export function kindLabelKey(inspection: WireInspection): string {
  const kind = landingKind(inspection)
  if (kind !== 'app') return `appInstaller.kind.${kind}`
  return inspection.plan.app_doc.app_type === 'web' ? 'appInstaller.kind.web' : 'appInstaller.kind.dapp'
}

export function appIdOf(inspection: WireInspection): string {
  return inspection.plan.app_instance_id.split('@')[0] || inspection.plan.app.did
}

/**
 * Whether the caller may install: the server says so (`caller_is_admin`, the `admin_required` blocker); before it
 * does, the account type is the hint. Every landing side checks again (TODO §3.7).
 */
export function callerMayInstall(inspection: WireInspection, userType: string | null): boolean {
  if (inspection.blockers?.includes('admin_required')) return false
  if (typeof inspection.caller_is_admin === 'boolean') return inspection.caller_is_admin
  return userType === null || isPrivilegedUserType(userType)
}

/** Reasons nothing can be installed from this package, whoever asks (a version rejection names its rule). */
export function packageBlockers(inspection: WireInspection): string[] {
  // The Agent template page lists the failed package check itself.
  const reasons = new Set<string>((inspection.blockers ?? []).filter(code => code !== 'admin_required' && code !== 'version_rejected' && code !== 'package_check_failed'))
  const rejection = inspection.landing?.version_rejection
  if (rejection) reasons.add(`version_${rejection.code}`)
  else if (inspection.blockers?.includes('version_rejected')) reasons.add('version_rejected')
  if (inspection.size?.exceeded) reasons.add('size_exceeded')
  return [...reasons]
}

export function isSatisfied(inspection: WireInspection): boolean {
  return inspection.landing?.version_decision === 'satisfied' || inspection.plan.plan_use === 'SATISFIED'
}

export const newIdempotencyKey = (prefix: string) => `${prefix}-${crypto.randomUUID()}`
