/**
 * What control_panel (and the other landing sides) send and take for installing a `.pikg`, as the installer dialog
 * reads it. Mirrors `buckyos_api::app_install` and `buckyos_api::pikg_trust`; fields the dialog does not use are left
 * out and kept as they came (a plan goes back to the server exactly as it was received).
 */
import type { ModelInspectInfo } from '../../app/ai-center/datamodel/local-models'

/** Where a package lands; the dialog routes to one confirmation page per kind (TODO §3.6). */
export type PikgLandingKind = 'app' | 'agent_template' | 'aiws' | 'ext_tools' | 'agent_skills'
export const PIKG_LANDING_KINDS: readonly PikgLandingKind[] = ['app', 'agent_template', 'aiws', 'ext_tools', 'agent_skills']

export type PikgSecurityLevel = 'system' | 'trusted' | 'friend' | 'self_signed' | 'stranger' | 'unsigned'
export type PikgContentClass = 'no_code' | 'agent_text' | 'sandboxed_code' | 'node_code'
export type PikgRiskLevel = 'low' | 'medium' | 'high'
export type PikgSourceKind = 'zone_file' | 'upload' | 'message' | 'link' | 'cli' | 'shelf' | 'system'

/** Where the package came from (I12): stored with the staging record and carried into the install record. */
export interface PikgSourceRef {
  kind: PikgSourceKind
  referrer?: string
  curator?: string
  note?: string
}

export interface PikgSignature {
  signer_did: string
  public_key: string
}

/**
 * Why a signature is `trusted` (Rule B): an entry of the Zone's publisher trust table, resolution evidence, or a signed
 * config_feed that carries the AppDoc (`publisher`: the DID that signed the snapshot, or `preinstalled`).
 */
export interface PikgTrustedBy {
  via: 'publisher_table' | 'resolution' | 'config_feed'
  publisher: string
  kid?: string
  origin?: 'default' | 'system' | 'local_test'
  trust?: number
  domain?: string
}

export interface PikgTrust {
  security_level: PikgSecurityLevel
  signer?: PikgSignature | null
  content_class: PikgContentClass
  risk_level: PikgRiskLevel
  source: PikgSourceKind
  /** Left out when there are none. */
  risk_items?: string[]
  trusted_by?: PikgTrustedBy | null
  /** An Agent acts and nobody here signed the package: its risk counts it as coming from outside. */
  counted_as_outside?: boolean
}

export type PikgVersionDecision = 'install' | 'satisfied' | 'upgrade' | 'dev_overwrite' | 'rollback_to_previous'
export type PikgVersionRejection =
  | { code: 'same_version_different_content'; version: string }
  | { code: 'downgrade'; installed: string; offered: string }
  | { code: 'invalid_version'; version: string }

export interface PikgLanding {
  kind: PikgLandingKind
  installed: { version: string; app_doc_object_id: string } | null
  version_decision: PikgVersionDecision | null
  version_rejection: PikgVersionRejection | null
}

/** A standard built on a type (N1/N2/N7): declared or only carried, and what it lacks (`subject`: a paper template id). */
export interface PikgStandard {
  standard: string
  declared: boolean
  missing: string[]
  subject?: string
}

/** `admin_required` and `session_not_allowed` stop the caller only; the others stop everyone. */
export type PikgBlocker = 'admin_required' | 'session_not_allowed' | 'size_exceeded' | 'version_rejected' | 'package_check_failed'

/** M8: an Agent template package run through the Loader's own checks (`skipped`: the check could not run; not a blocker). */
export interface PikgPackageCheck {
  ok: boolean
  skipped?: string
  problems: Array<{ file: string; message: string }>
}

/** `apps.staging.finalize`. */
export interface StagedPikg {
  handle: string
  pikg_digest: string
  size: number
  expires_at: number
  /** The named-store FileObject of the staged package, which other landing sides (skills) read. */
  content_obj_id?: string
  source?: PikgSourceRef
}

export type ReadinessState = 'READY' | 'NOT_READY' | 'UNKNOWN'

export interface WireReadiness {
  document_syntax: ReadinessState
  trust: ReadinessState
  package_integrity: ReadinessState
  content: ReadinessState
  target: ReadinessState
  config: ReadinessState
  install: string
}

export interface WirePermission {
  scope_path: string
  required: boolean
  actions?: string[]
  exp?: number | null
}

export type WireExposeRoute =
  | { type: 'web'; sub_hostname?: string[]; expose_uri?: string | null }
  | { type: 'port'; expose_port: number }

export interface WireServiceSetting {
  enabled: boolean
  expose?: { route: WireExposeRoute; scope?: string; allow_guest?: boolean } | null
}

export interface WireMountPoint {
  target_path: string
  access: string
}

/** `InstallParams`: what the person approving may change. */
export interface WireInstallParams {
  selected_components?: string[]
  permissions?: WirePermission[]
  data_mount_points?: Record<string, WireMountPoint>
  local_cache_mount_points?: Record<string, WireMountPoint>
  external_mount_points?: Record<string, WireMountPoint>
  service_settings?: { services?: Record<string, WireServiceSetting> }
  bash_envs?: Record<string, string>
  res_pool_id?: string | null
  auto_start?: boolean
  expected_instance_count?: number
}

export interface WireTarget {
  node_did?: string
  node_id?: string
  os: string
  arch: string
  kernel_version?: string
  runtime_version?: string
  capabilities?: Record<string, number>
}

export interface WireEndpointTip {
  protocol: 'http' | 'https' | 'tcp' | 'udp'
  inner_port: number
  required?: boolean
  description?: Record<string, string>
  expose?: { route: { type: 'web' } | { type: 'port'; preferred_port?: number }; scope?: string; allow_guest?: boolean } | null
}

export interface WireMountTip {
  mount_point_name: string
  access: string
  reason?: Record<string, string>
}

/** `BucketDecl`: storage the App has of its own. */
export interface WireBucketDecl {
  kind: 'data' | 'object'
  data_policy: string
  scope?: 'user' | 'zone'
}

export interface WireAppDoc {
  did: string
  version: string
  app_type: string
  show_name: string
  name?: string
  owner?: string
  controller?: string
  author?: string
  categories?: string[]
  pkg_list?: Record<string, { pkg_id?: string; required?: boolean; docker_image_name?: string; selector?: { os?: string; arch?: string }; source_url?: string }>
  permissions?: WirePermission[]
  presentation?: { title?: Record<string, string>; summary?: Record<string, string>; description?: Record<string, string>; icons?: Record<string, string> }
  sdk_version?: string
  req_capbilities?: Record<string, number>
  service_config_tips?: {
    service_endpoints?: Record<string, WireEndpointTip>
    data_mount_points?: Record<string, WireMountTip | null>
    local_cache_mount_points?: Record<string, WireMountTip | null>
    external_mount_points?: Record<string, WireMountTip | null>
    buckets?: Record<string, WireBucketDecl>
    bash_envs?: Record<string, { required: boolean; description?: Record<string, string> }>
    container_param?: string | null
    start_param?: string | null
    [key: string]: unknown
  }
  [key: string]: unknown
}

export type WirePlanUse = 'FRESH_INSTALL' | 'UPGRADE' | 'SATISFIED'

export interface RdbUpgradePlan {
  declaration?: { mode: 'offline' | 'progressive' } | null
  reason: string
  required_bytes: number
  available_bytes: number
  resources: Array<{
    name: string
    partition: string
    target: number
    current?: { version: number } | null
    sources: Array<{ version: number; copyId: string }>
    steps: Array<{ id: string; from: number; to: number; digest: string }>
  }>
}

export interface WireInstallPlan {
  schema_version: number
  plan_use: WirePlanUse
  task_id: string
  app_instance_id: string
  owner_user_id: string
  app: { did: string; object_id: string; show_name: string; version: string }
  app_doc: WireAppDoc
  service_spec_config?: { rdb_upgrade?: RdbUpgradePlan }
  target: WireTarget
  selected_packages: Array<{ sub_pkg_name: string; pkg_id: string; docker_image_name?: string; required: boolean }>
  install_params: WireInstallParams
  plan_fingerprint: string
  [key: string]: unknown
}

export interface WirePlanStatus {
  plan_fingerprint: string
  target_snapshot?: WireTarget
  readiness: WireReadiness
  target_issues?: string[]
  config_issues?: string[]
  permission_options?: WirePermission[]
  estimated_download_bytes?: number
  warnings?: string[]
  /** The installed App an upgrade replaces. */
  upgrade_from?: { did: string; object_id: string; show_name: string; version: string }
  /** M2: permissions this version asks for that the installed one did not. */
  new_permissions?: WirePermission[]
  /** I11: upgrading a running app service or Agent runtime stops it while the new version starts. */
  interrupts_service?: boolean
  /** A model App: download size, free disk, license and how it fits each node (`ModelInspectInfo`). */
  model?: ModelInspectInfo
}

/** `apps.inspect` / `apps.plan.recompute` (with the additions of the freeze, all optional until the server has them). */
export interface WireInspection {
  schema_version: number
  plan: WireInstallPlan
  resolution_status?: { document_status?: string }
  status: WirePlanStatus
  trust?: PikgTrust
  landing?: PikgLanding
  high_risk_params?: { container_param?: string | null; start_param?: string | null }
  standards?: PikgStandard[]
  caller_is_admin?: boolean
  package_check?: PikgPackageCheck | null
  blockers?: PikgBlocker[]
  size?: { bytes: number; limit_bytes: number; exceeded: boolean }
  /** What the confirmation page lists, read from the package: aiws controls and templates, or the ext_tools manifest. */
  contents?: AiwsPackageContents | ExtToolsManifest | null
  /** `apps.rollback` / `apps.reconfigure` plans: the package the Zone kept, staged again for this plan. */
  staging_handle?: string | null
  rollback?: { from_version: string; to_version: string; to_app_doc_object_id: string; data_rolled_back: boolean }
}

/** `contents` of an aiws package (its `aiws-manifest.json`, the fields a confirmation page shows). */
export interface AiwsPackageContents {
  controls: Array<{ ident?: string; name?: string; kind?: string; title?: string | Record<string, string>; version?: string }>
  workspace_templates: Array<{ id?: string; title?: string | Record<string, string>; category?: string }>
}

/**
 * `apps.submit`: an App task (`action` `fresh_install` | `upgrade` | `replay` with `task_id`, or `satisfied` without),
 * or what a non-App landing side answered (Agent template, AI Workspace library).
 */
export interface WireSubmitResult {
  action: string
  task_id: string | null
  app_instance_id?: string
  plan_fingerprint?: string
  template_id?: string
  pkg_id?: string
  version?: string
  controls?: unknown
  workspace_templates?: unknown
  app_doc_object_id?: string
  version_decision?: PikgVersionDecision
  /** The Repo `installed` action of an Agent template or AI Workspace install (L1); may be null. */
  proof_id?: string | null
}

export type WireTaskPhase = 'Promised' | 'Accepted' | 'Running' | 'Waiting' | 'Paused' | 'Terminal'

/**
 * `apps.install.status`, with the recovery snapshot of I5. `available_actions` are the server's (`InstallUserAction`,
 * snake_case): `confirm` while waiting for approval, `retry` only for a retryable failure, `cancel` only before the
 * commit point.
 */
export interface WireTaskStatus {
  schema_version?: number
  task_id: string
  task_type?: 'app.install' | 'app.update'
  task_phase: WireTaskPhase
  task_outcome?: 'Succeeded' | 'Failed' | 'Canceled'
  app_did?: string
  app_instance_id?: string
  app_name?: string
  app_version?: string
  stage?: string
  progress?: { message?: string; percent?: number | null } | null
  approval_request?: { plan_fingerprint: string; inspection: WirePlanStatus } | null
  warnings?: string[]
  error?: { code: string; message: string; retryable?: boolean; stage?: string; action?: string; details?: unknown } | null
  available_actions?: string[]
  retry_of?: string | null
  commit_point?: 'DesiredStateCommitted' | 'NodeConfigPublished'
  plan?: WireInstallPlan | null
  plan_status?: WirePlanStatus | null
  approval?: { plan_fingerprint: string; target: WireTarget; install_params: WireInstallParams; approved_by: string; approved_at: number; auto_confirmed: boolean } | null
  trust?: PikgTrust | null
  version_decision?: PikgVersionDecision | null
  result?: { install_record_key?: string; proof_id?: string; instance_node_id?: string; completed_at?: number } | null
  updated_at?: number
}

export interface WireCancelResult {
  task_id: string
  cleanup_pending: boolean
}

/** One device of `zone.devices.list`, as the installer's target list takes it (I2). */
export interface InstallNode {
  node_id: string
  node_did?: string
  label: string
  os: string
  arch: string
  online: boolean
  is_ood: boolean
}

export interface OwnAgent {
  agent_id: string
  agent_did: string
  display_name: string
  owner_user_id: string
  app_instance_id: string | null
}

/** `skills.install_plan` of an Agent. */
export interface SkillInstallPlan {
  package: string
  version: string
  digest?: string
  plan_digest: string
  skills: Array<{ name: string; kind?: string; description?: string; replaces?: string | null }>
  removes?: string[]
  risk?: { level: PikgRiskLevel; findings: Array<{ code: string; level: string; where: string; note: string }> }
  command_status?: Array<{ name: string; commands: string[]; status?: { missing?: string[]; providers?: Record<string, string[]> } | unknown }>
  checked_runtime_id?: string
  /** A package: its identity and the §3.13 levels (the `risk` above is what the manual text was found to contain). */
  pikg?: { app_id: string; app_doc_object_id: string; pikg_digest: string; trust: PikgTrust; source?: unknown }
  landing?: PikgLanding
  /** Version rule codes that stop the install (`same_version_different_content`, `downgrade`, `invalid_version`). */
  blockers?: string[]
}

export interface ExtToolsManifest {
  id: string
  version: string
  requires?: Array<{ id: string; version: string }>
  conflicts?: string[]
  provides?: Array<{ command: string; needs?: string[] }>
  platforms?: string[]
  size_bytes?: Record<string, number>
  desc?: string
  online?: Array<{ id: string; size_bytes?: number; desc?: string }>
}

/** A package of the ext_tools catalog; `app_id` is whose package it is. */
export interface ExtToolsCatalogEntry {
  manifest: ExtToolsManifest
  pikg_digest: string
  content_id?: string
  app_id: string
  app_doc_object_id?: string
  seed?: boolean
}

/** `ext_tools.plan`, and what enabling a package right after its import would be (`enable_plan`). */
export interface ExtToolsPlanResult {
  enable: ExtToolsCatalogEntry[]
  disable: string[]
  errors: string[]
  decisions?: Record<string, PikgVersionDecision>
  /** Another publisher's package of the same id that this one would replace: only with `replace`. */
  replaces?: Array<{ id: string; app_id: string; by_app_id: string }>
  notes?: string[]
}

/**
 * `ext_tools.import`: with `dry_run` the preview (no sudo), without it the import (admin + sudo), which also gives
 * `stored` (false when the Repo had it), `content_id` and `entry`. Another publisher's package of the same id is a
 * conflict, imported only with `confirm_conflict`; a `rejection` (rule 4) is refused.
 */
export interface ExtToolsImportResult {
  id: string
  app_id: string
  version: string
  app_doc_object_id?: string
  pikg_digest?: string
  manifest: ExtToolsManifest
  trust?: PikgTrust
  in_repo: boolean
  rejection: PikgVersionRejection | null
  conflicts: Array<{ app_id: string; versions: string[]; enabled: boolean }>
  enabled: { app_id: string; version: string } | null
  enable_plan: ExtToolsPlanResult
  ok?: boolean
  dry_run?: boolean
  stored?: boolean
  content_id?: string
  entry?: ExtToolsCatalogEntry
}
