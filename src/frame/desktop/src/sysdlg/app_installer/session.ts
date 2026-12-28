import { isPrivilegedUserType } from '../../api/user_type'
import { bestFit } from '../../app/ai-center/datamodel/local-models'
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
  const type = inspection.plan.app_doc.app_type
  return type === 'web' ? 'appInstaller.kind.web' : type === 'model' ? 'appInstaller.kind.model' : 'appInstaller.kind.dapp'
}

/** A model App (`app_type: model`): its own confirmation page, no launcher icon, managed in AI Center. */
export const isModelApp = (inspection: WireInspection) => inspection.plan.app_doc.app_type === 'model'

/** The installer marks a model App's issues with these codes at the end of its (English) text. */
const isDiskFullIssue = (issue: string) => issue.endsWith('(disk_full)')
const isModelNoFitWarning = (warning: string) => warning.endsWith('(model_no_fit)')

/**
 * Not enough free disk for the weights still to download: blocks. Only the backend's own check (`(disk_full)`, which
 * compares `model.download_bytes`) counts; the generic `size.exceeded` compares the whole package and is not used.
 */
export const modelDiskShort = (inspection: WireInspection) => isModelApp(inspection)
  && (inspection.status.target_issues ?? []).some(isDiskFullIssue)

/** No node has the memory to run it: a warning only, confirmed a second time (P4). */
export const modelNoFit = (inspection: WireInspection) => isModelApp(inspection)
  && ((inspection.status.warnings ?? []).some(isModelNoFitWarning) || bestFit(inspection.status.model?.fits ?? []) === 'no_fit')

const isNoEngineIssue = (issue: string) => issue.endsWith('(no_engine)')
const isVariantInstalledIssue = (issue: string) => issue.endsWith('(model_variant_installed)')
const isOtherNodeIssue = (issue: string) => issue.endsWith('(local_models_on_another_node)')

/** The weights would land on the Control Panel's node and the model run on another one: not supported yet, blocks. */
export const modelOnAnotherNode = (inspection: WireInspection) => isModelApp(inspection)
  && (inspection.status.target_issues ?? []).some(isOtherNodeIssue)

/**
 * Issues and warnings the model page says in its own words. The code at the end only picks the issue; what the page
 * says comes from `status.model` (`no_engine`, `variant_installed`), and without that data the raw text stays.
 */
export const modelOwnIssue = (inspection: WireInspection, text: string) => {
  if (!isModelApp(inspection)) return false
  const model = inspection.status.model
  return isDiskFullIssue(text) || isModelNoFitWarning(text) || isOtherNodeIssue(text)
    || (isNoEngineIssue(text) && Boolean(model?.no_engine?.length))
    || (isVariantInstalledIssue(text) && model?.variant_installed !== undefined)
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
  // A model App's size limit is the free disk: the model page says so itself.
  if (isModelApp(inspection)) reasons.delete('size_exceeded')
  return [...reasons]
}

export function isSatisfied(inspection: WireInspection): boolean {
  return inspection.landing?.version_decision === 'satisfied' || inspection.plan.plan_use === 'SATISFIED'
}

export const newIdempotencyKey = (prefix: string) => `${prefix}-${crypto.randomUUID()}`
