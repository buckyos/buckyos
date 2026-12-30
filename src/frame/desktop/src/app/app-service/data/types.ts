/* What App Service manages on an installed App besides installing it (TODO U0, U5, U12): the view types of the
 * management operations, the same for the Zone (`real.ts`) and the prototype (`mock.ts`). */

export type LifecycleVerb = 'start' | 'stop' | 'restart'

/** What happens to an App's data when it is uninstalled (`apps.uninstall` `data_disposition`). */
export type DataDisposition = 'retain' | 'delete'

/** The sudo session token a call is made with; null in the prototype. */
export interface Authorization {
  sessionToken: string | null
}

/** Actions on one installed App. Upgrade, uninstall, rollback and reconfigure are for administrators (§3.7). */
export type ManagementAction = LifecycleVerb | 'upgrade' | 'uninstall' | 'rollback' | 'reconfigure'

export const ADMIN_ACTIONS: readonly ManagementAction[] = ['upgrade', 'uninstall', 'rollback', 'reconfigure']

/** `AppUpdateState` of `apps.upgrade.check`. */
export type UpgradeState =
  | 'UP_TO_DATE'
  | 'UPDATE_AVAILABLE'
  | 'INCOMPATIBLE_TARGET'
  | 'PERMISSION_RECONFIRM_REQUIRED'
  | 'TRUST_RESOLUTION_REQUIRED'
  | 'IDENTITY_REVOKED'
  | 'UNKNOWN'

export interface PermissionRequest {
  scopePath: string
  actions: string[]
  required: boolean
}

export interface UpgradeCheck {
  state: UpgradeState
  installedVersion: string | null
  availableVersion: string | null
  /** What the new version asks for that the installed one did not (M2): confirmed in the installer dialog. */
  permissionsAdded: PermissionRequest[]
  checkedAt: number
}

/** Where one node is with the App's current deployment (I6). */
export interface DeploymentNode {
  nodeId: string
  /** The node's own word for its state (`started`, `stopped`, `deploying`, …), shown as it is. */
  state: string
  healthy: boolean | null
  error: string | null
}

/** The three steps of a deployment, apart (I6): `null` is not known. A stopped App is not asked to be healthy. */
export interface DeploymentState {
  upgrade?: {
    targetVersion: string
    servingVersion: string | null
    activeVersion: string | null
    phase: 'preparing' | 'serving' | 'migrating' | 'failed'
    progress: string | null
    retainedBytes: number | null
    error: string | null
  }
  configPublished: boolean | null
  deployed: boolean | null
  healthy: boolean | null
  stopped: boolean
  nodes: DeploymentNode[]
}

/** The App's document as last checked (M5): a revoked one is only shown, the App is not stopped. */
export type DocState = 'active' | 'revoked' | 'unknown'

/** What App Service knows about managing one installed App, beyond its runtime evidence. */
export interface AppManagementState {
  /** Actions the Zone offers on this App for the caller, before the admin rule of the page. */
  actions: ManagementAction[]
  /** The kept previous version "back to previous version" returns to (I9); null when there is none. */
  rollbackVersion: string | null
  deployment: DeploymentState | null
  docState: DocState
  /** AppDoc `app_type` (`dapp`, `web`, …). */
  appType: string | null
  /** A running app service or Agent runtime stops while it is upgraded (I11). */
  upgradeInterruptsService: boolean
  /** AppDoc `categories`: `garden` marks a secret garden (M7). */
  categories: string[]
}

export type AppTaskKind = 'install' | 'update' | 'uninstall' | 'lifecycle' | 'batch' | 'other'

export type AppTaskState = 'running' | 'waiting' | 'succeeded' | 'failed' | 'canceled' | 'unknown'

/** One App task for the task bar of the home page. */
export interface AppTaskView {
  taskId: string
  kind: AppTaskKind
  /** The App's name when known, else the task's own name. */
  title: string
  ownerUserId: string | null
  state: AppTaskState
  updatedAt: number
  /** The installer dialog follows install and update tasks; the others open in Task Center. */
  followInInstaller: boolean
}

/** The result of a management call that started a task. */
export interface StartedTask {
  taskId: string
}

/** What the installer dialog opens on for an upgrade: the Zone's waiting upgrade task, or (prototype) an identifier. */
export type UpgradeLaunch = { taskId: string } | { identifier: string }

/** What starting an upgrade gave: something for the installer dialog to confirm, or why there is nothing to upgrade. */
export type UpgradeStart = { launch: UpgradeLaunch } | { check: UpgradeCheck }

/** One package the caller put on the Zone's shelf (L2): `apps.shelf.list`. */
export interface ShelfItem {
  appId: string
  name: string
  version: string
  appType: string
  size: number | null
  publishedAt: number | null
  publishedBy: string | null
  appDocObjectId: string | null
  contentId: string
  /** The App DID this Zone published names this version: the one other Zones see. */
  didCurrent: boolean
}

/** Why `apps.shelf.publish` put a package on the shelf without publishing its App DID (`app_did_not_published`). */
export type DidNotPublishedReason =
  | 'not_in_zone'
  | 'owner_mismatch'
  | 'older_than_published'
  | 'conflicts_with_published'
  | 'exp_not_standard'
  | 'signer_unavailable'
  | 'write_failed'

/** The App DID part of a publish: whether other Zones can now check who published the package. */
export interface DidPublication {
  appDid: string
  published: boolean
  reason: DidNotPublishedReason | string | null
}

export interface ShelfPublishResult {
  item: ShelfItem | null
  did: DidPublication | null
}

export interface ShelfShare {
  shareId: string
  status: 'active' | 'stopped' | 'expired'
  createdAt: number
  expiresAt: number
  url: string | null
}

/** A `.pikg` from the Zone, staged and checked, ready to be put on the shelf. */
export interface StagedPackage {
  handle: string
  fileName: string
  size: number | null
  name: string
  version: string
  appType: string | null
  /** `PikgSecurityLevel` of the package, when the Zone reports it. */
  securityLevel: string | null
  /** The App DID is a child name of this Zone and the AppDoc's owner is the Zone: publishing also publishes the DID. */
  publishesDid: boolean
}

/** A Zone file chosen with the system picker. */
export interface ZoneFile {
  path: string
  objId?: string
  name: string
  size: number | null
}

export interface SystemServiceSetting {
  serviceId: string
  enabled: boolean
}

export interface AppManagementOps {
  systemServices: {
    list(): Promise<SystemServiceSetting[]>
    setEnabled(serviceId: string, enabled: boolean, auth: Authorization): Promise<void>
  }
  state(appInstanceId: string): Promise<AppManagementState>
  lifecycle(appInstanceId: string, verb: LifecycleVerb, auth: Authorization): Promise<StartedTask | null>
  /** Whether a lifecycle, uninstall or rollback task is still going, and how it ended. */
  taskState(taskId: string): Promise<AppTaskState>
  checkUpgrade(appInstanceId: string): Promise<UpgradeCheck>
  /**
   * Starts the upgrade of an installed App from its catalog (DID): one task that waits for the user's confirmation
   * (with sudo) in the installer dialog. Administrators only, no sudo here; the same key on a retry replays the task.
   */
  upgrade(appInstanceId: string, idempotencyKey: string): Promise<UpgradeStart>
  uninstall(appInstanceId: string, disposition: DataDisposition, auth: Authorization): Promise<StartedTask>
  /** The prototype's rollback; on a Zone the installer dialog plans and confirms it (`{ rollback }`). */
  rollback(appInstanceId: string, auth: Authorization): Promise<StartedTask>
  tasks(): Promise<AppTaskView[]>
  shelf: {
    list(): Promise<ShelfItem[]>
    stage(file: ZoneFile): Promise<StagedPackage>
    release(handle: string): Promise<void>
    publish(handle: string, auth: Authorization): Promise<ShelfPublishResult>
    unpublish(item: ShelfItem, auth: Authorization): Promise<void>
    listShares(contentId: string): Promise<ShelfShare[]>
    createShare(contentId: string, expiresIn: number, auth: Authorization): Promise<ShelfShare>
    revokeShare(contentId: string, shareId: string, auth: Authorization): Promise<void>
  }
}
