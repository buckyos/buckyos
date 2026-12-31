/* WorkspaceSession: the single interface the UI reads and writes one Workspace through.
 *
 * `OnlineWorkspaceSession` is the direct-to-backend implementation (design §6.1 "在线直连模式").
 * `ReplicaWorkspaceSession` (offline/replicaSession.ts) implements the same interface on the offline
 * replica (design §6): reads come from the Replica Worker's working view, `commit` becomes
 * "saved on this device → queued → sent". Nothing above this file talks to the client directly. */

import type { AccessDenial, AdjustLocation, DenyReason } from 'buckyos'
import { ndm } from 'buckyos'
import { AiwsClient, ServiceFailure, unwrap } from './client'
import { randomId } from './ids'
import { queryBySql, type TableQueryDeps } from './tableQuery'
import { commandCodeText } from './commandText'
import { loadCore } from './wasm'
import { TransportError } from './transport'
import { aiwsT, aiwsText, localizedLabels } from '../i18n'
import type { LocalExport, PendingMeta, PendingRow, PendingState, RichTextDraftRow } from '../offline/protocol'
import {
  PROTOCOL_VERSION,
  type CollabState, type CommitEvent, type CommitOutcome, type CommitRequest, type CommitResult, type EntityEnvelope, type Json, type OutlineRead,
  type LockInfo, type Operation, type PrepareResult, type Result, type QueryPage, type QueryParams, type RunView, type Selector, type SqlParams, type SqlResult, type WorkspaceInfo,
  type AnnotationRead, type ListAnnotationsParams, type DerivedRecord, type FreshnessInfo, type RelationsInfo, type MediaMoments,
  type Subject, type VersionInfo, type DelegatedMacroCalls, type DelegatedMacroMethod, type NeedsCodingReason, type WishRollbackResult, type WishRunView, type ShowLockInfo, type ServiceError, type WishClaim, type WishToolAnswer, type WishStageFiles, type Publication, type Referrer,
  type BucketBinding, type StagedAsset, type ExtBuildResult, type ExtExportResult, type ExtMigration, type ExtPackResult, type ExtAddFromTemplateResult, type TemplateThemeRequest, type TemplateThemeResult, type LibraryPackage, type TemplateSpec,
  type MapLocation, type MapLocations, type PresenceList, type WorkLogFilter, type WorkLogPage, type ExternalDataWanted,
} from './types'

export type SessionStatus =
  | { kind: 'connecting' }
  | { kind: 'live' }
  /** The backend cannot be reached right now; the follower keeps retrying.
   * `zoneUnreachable`: nothing in the Zone answered (as opposed to "the Zone answers, the service does not"). */
  | { kind: 'offline'; detail: string; zoneUnreachable: boolean }
  /** Synchronisation stopped for good (history replaced, access lost…): nothing is sent any more. */
  | { kind: 'stopped'; code: string; detail: string }

export interface CommitOptions {
  message?: string
  undoGroup?: string
  /** Read-set preconditions (design §2.6): the commit applies only if these version cells are unchanged. */
  preconditions?: unknown[]
  origin?: 'human' | 'agent' | 'program'
  runId?: string
  /** Label of the edit in the save-state list. */
  label?: string
  /** The key this submission uses (内核架构改进 D13 draft protocol): a form Block records it with its draft before
   * sending, so a recovery can ask `doc.get_submission` whether the commit happened. */
  idempotencyKey?: string
  /** Replica session: stored with the pending row so the edit can be shown again after a restart. */
  meta?: PendingMeta
  /** A Commit sent in several requests: told before request `part` of `total` goes out (the last one writes). Not
   * told by a replica session, which sends later. */
  onPart?: (part: number, total: number) => void
}

export type ImportedAsset = { kind: 'file'; name: string; object_id: string; size: number; media_type: string } | { kind: 'dir'; name: string; children: ImportedAsset[] }

const MEDIA_LIMIT_BYTES = 2 * 1024 * 1024 * 1024

export function uploadSizeError(file: Blob) {
  if (file.size > MEDIA_LIMIT_BYTES && /^(audio|video)\//.test(file.type)) {
    return aiwsT('aiworkspace.directory.upload.tooLargeMedia', { limit: formatBytes(MEDIA_LIMIT_BYTES), size: formatBytes(file.size) })
  }
}

function checkUploadSize(file: Blob) {
  const error = uploadSizeError(file)
  if (error) throw new Error(error)
}

/** An upload that can be followed and stopped (a directory's per-file progress, 框架 PRD §7.4): `onProgress` gets the
 * bytes sent of the bytes to send; aborting `signal` stops hashing or sending. `arrived`: all of it is sent; the file
 * is written into the directory once this resolves. */
export interface UploadControl { replace?: boolean; link?: Json; capture?: boolean; saving?: () => void; arrived?: () => Promise<void>; signal?: AbortSignal; onProgress?: (sent: number, total: number) => void }

/** One file into a Workspace (design §3.6, Durable Data Schema §3.3): uploaded through NDM and bound into the
 * caller's own `assets` bucket at finalize, then taken over by the service into the Workspace owner's bucket.
 * A caller without a bucket of its own (a guest) uploads unbound and the service binds what it may read. */
export async function uploadWorkspaceAsset(client: AiwsClient, workspaceId: string, file: File, control: UploadControl = {}): Promise<StagedAsset> {
  checkUploadSize(file)
  const options = await client.transport.importOptions()
  const own = await client.transport.ownBucket('assets')
  const { signal, onProgress } = control
  const snapshot = await ndm.importFiles([file], { ...options, mode: 'single_file', autoStartUpload: false, signal })
  const ws = { workspace_id: workspaceId }
  const sending = { signal, onProgress: onProgress && ((p: ndm.UploadProgress) => onProgress(p.uploadedBytes, p.totalBytes)) }
  try {
    if (!own) {
      await ndm.ensureUploaded(snapshot.sessionId, { ...options, ...sending })
      signal?.throwIfAborted()
      return unwrap(await client.assetImportObject(ws, { obj_id: snapshot.selection.objectId }))
    }
    const status = await ndm.ensureUploaded(snapshot.sessionId, { ...options, ...sending, bind: { bucketId: own, key: `${workspaceId}/${snapshot.selection.objectId}` } })
    signal?.throwIfAborted()
    if (!status.binding) throw new Error('the upload was not bound')
    return unwrap(await client.assetImportObject(ws, { bucket_id: status.binding.bucket_id, key: status.binding.key }))
  } finally { ndm.releaseImportSession(snapshot.sessionId) }
}

export type DirectoryUpload = { name: string; already?: string; object_id?: string; node_id?: string; etag?: string }

async function confirmDirectoryUpload(client: AiwsClient, workspaceId: string, entityId: string, done: DirectoryUpload, file: File, signal?: AbortSignal): Promise<DirectoryUpload> {
  type Member = { kind: string; object_id?: string; node_id?: string; etag?: string; size?: number }
  const listed = unwrap(await client.transport.call<Result<{ mount?: string; members: Record<string, Member> }>>('dir.list', {
    workspace_id: workspaceId, entity_id: entityId, names: [done.name],
  }, signal))
  const member = listed.members[done.name]
  const failed = () => new Error(aiwsT('aiworkspace.directory.upload.unconfirmed'))
  if (member?.kind !== 'file' || (member.size !== undefined && member.size !== file.size)) throw failed()
  if (listed.mount ? done.object_id || (done.node_id && done.node_id !== member.node_id) : !done.object_id || done.object_id !== member.object_id) throw failed()
  const path = listed.mount
    ? `mount/${workspaceId}/${[entityId, ...done.name.split('/')].map(encodeURIComponent).join('/')}`
    : `asset/${workspaceId}/${done.object_id}`
  const length = Math.min(file.size, 64 * 1024)
  const original = await client.transport.download(path, { length, size: file.size, signal })
  const actual = new Uint8Array(await original.arrayBuffer())
  const local = new Uint8Array(await file.slice(0, length).arrayBuffer())
  if (actual.length !== length || actual.some((byte, i) => byte !== local[i])) throw failed()
  signal?.throwIfAborted()
  return { ...done, etag: member.etag }
}

function captureLocation(): Promise<Json> {
  return new Promise((resolve) => {
    if (!navigator.geolocation) return resolve(null)
    navigator.geolocation.getCurrentPosition(({ coords }) => resolve({ lat: coords.latitude, lon: coords.longitude }), () => resolve(null), { timeout: 6000, maximumAge: 30000 })
  })
}

/** Bytes of a mounted directory's upload in one PATCH. */
const MOUNT_PATCH_BYTES = 8 * 1024 * 1024

/** One file into a directory through the Workspace (目录控件 TODO §3.2): every caller the same way — an External DID or a
 * Limited account included, who cannot reach the file service themselves. The ticket (`asset.begin_upload`) is the
 * credential of the upload address; the file is the caller's once `asset.finish_upload` answers. */
export async function uploadIntoDirectory(client: AiwsClient, workspaceId: string, entityId: string, name: string, file: File, control: UploadControl = {}): Promise<DirectoryUpload> {
  checkUploadSize(file)
  const { signal, onProgress } = control
  const ws = { workspace_id: workspaceId }
  const snapshot = await ndm.importFiles([file], { mode: 'single_file', endpoint: '', sessionToken: null, autoStartUpload: false, signal })
  try {
    const meta = snapshot.selection._ndnFileObject
    const begun = unwrap(await client.assetBeginUpload(ws, { entity_id: entityId, name, size: file.size, media_type: file.type,
      object_id: snapshot.selection.objectId, content: typeof meta?.content === 'string' ? meta.content : undefined, replace: control.replace }))
    if ('already' in begun) {
      control.saving?.()
      return await confirmDirectoryUpload(client, workspaceId, entityId, { ...begun, name: begun.already }, file, signal)
    }
    const geo = control.capture && !meta?.geo ? captureLocation().catch(() => null) : null
    const endpoint = (await client.transport.importOptions()).endpoint + begun.endpoint
    if (begun.mode === 'nfs') await sendToFolder(endpoint + '/nfs', file, control)
    else await ndm.ensureUploaded(snapshot.sessionId, { endpoint, sessionToken: null, signal, onProgress: onProgress && ((p: ndm.UploadProgress) => onProgress(p.uploadedBytes, p.totalBytes)) })
    const position = await geo
    signal?.throwIfAborted()
    control.saving?.()
    if (begun.mode === 'ndm') await control.arrived?.()
    signal?.throwIfAborted()
    const done = unwrap(await client.assetFinishUpload(ws, begun.ticket, position ? { ...control.link as Record<string, Json>, geo: position } : control.link))
    return await confirmDirectoryUpload(client, workspaceId, entityId, done, file, signal)
  } finally { ndm.releaseImportSession(snapshot.sessionId) }
}

/** A tus upload into the mounted folder: from where the file service has it, in parts. */
async function sendToFolder(url: string, file: File, { signal, onProgress }: UploadControl) {
  const send = async (init: RequestInit) => {
    let response: Response
    try { response = await fetch(url, { ...init, signal }) } catch (error) {
      signal?.throwIfAborted()
      throw new TransportError('network', error instanceof Error ? error.message : String(error))
    }
    if (!response.ok) {
      const body = await response.json().catch(() => null) as { error?: unknown } | null
      throw new TransportError('protocol', typeof body?.error === 'string' ? body.error : `upload answered ${response.status}`, null, response.status)
    }
    return Number(response.headers.get('Upload-Offset') ?? 'NaN')
  }
  let offset = await send({ method: 'HEAD' })
  if (!Number.isFinite(offset)) offset = 0
  onProgress?.(offset, file.size)
  while (offset < file.size) {
    const part = file.slice(offset, Math.min(offset + MOUNT_PATCH_BYTES, file.size))
    const next = await send({ method: 'PATCH', headers: { 'Upload-Offset': String(offset), 'Content-Type': 'application/offset+octet-stream' }, body: part })
    offset = Number.isFinite(next) ? next : offset + part.size
    onProgress?.(offset, file.size)
  }
}

/** A workspace package into the caller's own `exports` bucket, ready for `ws.import`. */
export async function uploadWorkspacePackage(client: AiwsClient, file: File, key = `import/${randomId()}.bcanvas`): Promise<BucketBinding> {
  const own = await client.transport.ownBucket('exports')
  if (!own) throw new Error('A workspace package is imported by a signed-in account (it is uploaded into its own bucket).')
  const options = await client.transport.importOptions()
  const snapshot = await ndm.importFiles([file], { ...options, mode: 'single_file', autoStartUpload: false })
  try {
    const status = await ndm.ensureUploaded(snapshot.sessionId, { ...options, bind: { bucketId: own, key } })
    if (!status.binding) throw new Error('the upload was not bound')
    return { bucket_id: status.binding.bucket_id, key: status.binding.key }
  } finally { ndm.releaseImportSession(snapshot.sessionId) }
}

/** How this window is connected to the Workspace (design §6.1). */
export type SessionMode =
  /** Online direct: every read and write goes to the backend. `not_holder` / `unavailable` windows are
   * read-only while the backend is unreachable. */
  | { kind: 'direct'; reason: 'not_prepared' | 'not_holder' | 'unavailable'; detail: string }
  /** This window holds the Workspace's offline replica. */
  | { kind: 'replica'; preparedAt: string; persisted: boolean }

/** A pending submission changed: saved, state change, accepted (settled by key), or discarded by the user. */
export interface SubmissionEvent {
  key: string
  state: PendingState | 'accepted' | 'discarded'
  result: Json | null
  meta: PendingMeta | null
  request: CommitRequest
  /** `accepted` only. */
  commit_id?: string
  seq?: number
}

/** What only a replica-backed session offers. */
export interface OfflineControls {
  /** Pending submissions in local order (durable rows of the replica database). */
  pending(): readonly PendingRow[]
  subscribeSubmissions(listener: (event: SubmissionEvent) => void): () => void
  /** Why the replica database is unusable right now (Worker gone, quota, transaction error), or null. */
  storageProblem(): string | null
  /** Remove a submission that was not sent yet (undo / "discard my input"). No network. Resolves with what it would
   * have done: its operations and the read-set preconditions it was to apply under (a redo submits both again). */
  discardPending(key: string, options?: { force?: boolean }): Promise<{ operations: Operation[]; preconditions?: unknown[] } | null>
  /** Put a refused submission back into the send queue unchanged (same key). */
  requeuePending(key: string): Promise<void>
  /** Pending submissions and drafts as stored in the replica database. */
  exportLocal(): Promise<LocalExport>
  /** Keep a refused rich text content in the replica database (design §6.2 `drafts`). */
  saveDraft(draft: RichTextDraftRow): Promise<void>
  /** Delete this device's replica of the Workspace (pending submissions included). */
  destroy(): Promise<void>
  /** e2e hooks (dev override only). */
  test: { failTransactions(kind: 'quota' | 'error', count: number): Promise<void>; stall(op: string, ms: number): Promise<void>; killWorker(): void } | null
}

export type ReadOk<C> = EntityEnvelope & { content: C; head_seq: number }

export interface WorkspaceSession {
  onlineSession?(): WorkspaceSession | null
  readonly workspaceId: string
  /** Per-tab session id: undo stack ownership and write-lock holder identity. */
  readonly sessionId: string
  readonly principal: string | null
  mode(): SessionMode
  /** Non-null exactly when `mode().kind === 'replica'`. */
  readonly offline: OfflineControls | null
  info(): WorkspaceInfo
  status(): SessionStatus
  /** The show presenting this workspace (第三期规划 §8.1): writes are closed until it ends. Reported with the
   * status listeners; learnt from the change-stream follower and from refused commits. */
  showLock(): ShowLockInfo | null
  noteShowLock(lock: ShowLockInfo | null): void
  subscribeStatus(listener: () => void): () => void
  /** Commit events in `seq` order, each exactly once (own commits included). */
  subscribeChanges(listener: (event: CommitEvent) => void): () => void
  /** Resolves once the change stream has been applied up to `seq`. */
  whenApplied(seq: number): Promise<void>
  /** The service's clock now (unix ms), as one round trip measures it (控件机制 TODO G16); null without the service. */
  serverTime(): Promise<{ server_ms: number; rtt_ms: number } | null>
  /** An address that plays an asset by Range (G17, H6); null where there is none (offline). */
  assetStreamUrl(objectId: string): Promise<string | null>
  /** Hands these assets to this page's content-store session (`asset.grant_preview`, Preview 用途档 TODO 第二期), so it
   * asks nfs-server for their renditions (`repr` by `obj_id`): the ids handed over. Empty where there is no such session
   * (a guest, a development backend, offline, a print page) or the call failed: the originals stand in. */
  grantPreview(objectIds: string[]): Promise<string[]>

  outline(): Promise<OutlineRead>
  read<C>(entityId: string, selector?: Selector): Promise<ReadOk<C>>
  readMany(targets: { entity_id: string; selector?: Selector }[]): Promise<(ReadOk<unknown> | { error: { code: string; detail?: string } })[]>
  /** Annotations anchored to `target_ids` and/or placed under `parent_id`, each with its anchor. */
  listAnnotations(params: ListAnnotationsParams): Promise<AnnotationRead[]>
  /** A table view's rows (`view_id` and/or `source_id`, with filter, sorts, group): evaluated on the replica when this tab
   * holds it, compiled to SQL and run by the service otherwise — the same rows either way. */
  query(params: QueryParams): Promise<QueryPage>
  /** `doc.query { sql }` (核心 API 调整 §3.4): on the service, or — a replica session — on the replica's own SQLite,
   * over what this tab shows (its unsaved changes included), offline too. */
  sql(params: SqlParams): Promise<SqlResult>
  getCollabState(entityId: string): Promise<CollabState>
  /** Dependency-based freshness of results and wishes (computed by the core, phase two §7.5). */
  freshness(entityIds: string[]): Promise<FreshnessInfo[]>
  /** What an entity references / is referenced by / was generated from (phase two §6.2). */
  mediaMoments(entityId: string): Promise<MediaMoments>
  relations(entityId: string): Promise<RelationsInfo>
  /** Addressable versions of an entity (needs the backend). */
  listVersions(entityId: string): Promise<{ versions: VersionInfo[]; content_rev: number }>
  /** The operations restoring a stored version, to be submitted as an ordinary commit (needs the backend). */
  restoreVersionPlan(entityId: string, contentRev: number): Promise<{ operations: Operation[]; derived: DerivedRecord | null }>

  /** User work state on the server (phase two §4.4): per subject, per Workspace; never a document Commit. Needs the backend. */
  getUserState(): Promise<Record<string, Json>>
  setUserState(entries: Record<string, Json | null>): Promise<void>

  /** Deployment management (online only; never queued, never undoable). The permissions themselves (`acl.*`) are
   * called through the client by ui/permissions; `subscribeAcl` tells when they moved (权限需求 R4): `info()` then
   * carries the new `acl_rev` and the caller's Workspace capabilities (a replica window follows them too). */
  subscribeAcl(listener: () => void): () => void
  listSubjects(): Promise<Subject[]>
  /** Publication by path (D26): `manage`; the link is in `url` when the deployment has a host. */
  publish(entityId: string, name?: string): Promise<Publication>
  unpublish(entityId: string): Promise<void>
  listPublications(): Promise<Publication[]>
  listReferrers(entityId: string): Promise<Referrer[]>
  /** Extension controls (扩展控件 P0, README “Extension controls”): builds, bundles, the caller's library; online only.
   * A refused build throws a ServiceFailure whose `data.diagnostics` say where. */
  extBuild(params: Record<string, Json>): Promise<ExtBuildResult>
  extExport(entityIds: string[], purpose?: 'package' | 'pull'): Promise<ExtExportResult>
  extImport(items: { pkg_id: string; ident: string }[]): Promise<ExtBuildResult>
  extInstallFrom(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]): Promise<{ pkg_id: string; version: string; action: string }>
  /** P2 (Q30): an upgrade from the library (a dry run answers the plan). */
  extUpgrade(items: { def_entity_id: string; pkg_id?: string }[], opts: { migration?: Record<string, ExtMigration>; force?: boolean; dry_run?: boolean }): Promise<ExtBuildResult>
  extLibraryBundle(pkgId: string, idents?: string[]): Promise<{ ident: string; files: { name: string; size: number; obj_id: string; base64: string }[] }[]>
  /** P3 (Q32): a template of chosen Surfaces of this Workspace. */
  extExportTemplate(spec: TemplateSpec): Promise<{ template: Json; controls: Json[]; files: { path: string; size: number; base64: string }[] }>
  extListLibrary(): Promise<LibraryPackage[]>
  /** A package leaves the caller's library; Workspaces keep what they imported. */
  extUninstall(pkgId: string): Promise<void>
  /** A canvas template of the caller's library added under `parentId` of this Workspace (one Commit). */
  extTemplateTheme(params: TemplateThemeRequest): Promise<TemplateThemeResult>
  extAddFromTemplate(params: { pkg_id: string; template_id: string; parent_id: string; title?: string; params?: Record<string, Json> }): Promise<ExtAddFromTemplateResult>
  /** P1: the service packs controls as a .pikg (Q20); `downloadPack` fetches it. A .pikg is installed only through the
   * system installer dialog (or the CLI): never by this page. */
  extPack(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]): Promise<ExtPackResult>
  downloadPack(pack: ExtPackResult): Promise<Blob>

  commit(operations: Operation[], options?: CommitOptions): Promise<CommitOutcome>
  /** Resend a submission whose result is still unknown: same key, same content. */
  retryUnknown(idempotencyKey: string): Promise<CommitOutcome>
  /** Whether a submission with this key was accepted (`doc.get_submission`, D08/D13). */
  submissionStatus(epoch: string, idempotencyKey: string): Promise<{ status: 'accepted' | 'not_found'; result?: CommitResult }>
  prepare(operations: Operation[]): Promise<PrepareResult>
  undoCommit(commitId: string, options?: { mode?: 'all_or_nothing' | 'partial'; planDigest?: string }): Promise<CommitOutcome>

  lockAcquire(entityId: string): Promise<{ lock_id: string; expires_at: string }>
  lockRenew(lockIds: string[]): Promise<void>
  lockRelease(lockIds: string[]): Promise<void>
  lockBreak(entityId: string): Promise<void>
  lockList(): Promise<LockInfo[]>

  /** A service method this interface does not wrap (a session's `session.*`, 第四期规划): raw kRPC, needs the backend. */
  call<T>(method: string, params: Record<string, unknown>): Promise<T>
  uploadAsset(file: Blob, fileName?: string, control?: UploadControl): Promise<StagedAsset>
  uploadIntoDirectory(entityId: string, name: string, file: File, control?: UploadControl): Promise<DirectoryUpload>
  /** A still of an asset made by the file service through this Workspace (`repr`, 目录控件 TODO §3.3), `edge` px on its
   * long side; `path` instead of an asset: a file of a mounted directory (`<entity>/<name>`). What a session the Preview
   * Pipeline cannot serve (a guest, a Limited account, an External DID) and a picture this browser cannot decode show.
   * Null where there is none: offline, a print page, a kind the service does not convert, not yet made. */
  serviceStill(target: { objectId: string } | { path: string }, edge: number): Promise<Blob | null>
  /** A guest, a Limited account or an External DID: no content-store session and no Files of its own in this Zone, so
   * stills come from `serviceStill` and nothing is saved into "My Files". */
  outsider(): Promise<boolean>
  /** A file of a mounted directory (`<entity>/<name>`), read through the Workspace. */
  fetchMountedFile(path: string): Promise<Blob>
  /** A file into the content store only (not a Workspace asset, no bucket binding): the uploader holds it for a day,
   * long enough for a conversion (`repr`) to read it by `object_id`; nothing references it afterwards (Office 导入 Q14). */
  uploadTransient(file: Blob, fileName: string): Promise<{ object_id: string }>
  /** The content server (nfs_server) the uploads go to, and the token they go with: conversions of an upload
   * (`repr`) are asked of the same server as the same principal. */
  contentServer(): Promise<{ endpoint: string; sessionToken: string | null }>
  importAssets(files: File[], folder: boolean, signal?: AbortSignal): Promise<ImportedAsset[]>
  fetchAsset(objectId: string): Promise<Blob>

  procStart(program: string, params: Record<string, Json>): Promise<RunView>
  procGet(runId: string): Promise<RunView>
  procCancel(runId: string): Promise<{ state: string; already_applied: boolean; commit_id?: string }>

  /** Wish runs on the service (need the backend): start a stage (it writes its product when it ends), read it, list. */
  /** `idempotencyKey`: an event's run (扩展控件 P2) is keyed like its writes, so a repeat starts nothing new. */
  wishStart(program: 'wish.xllm@1', params: Record<string, Json>, idempotencyKey?: string): Promise<WishRunView>
  wishGet(runId: string): Promise<WishRunView>
  /** The run a delegated confirmation started; `NOT_FOUND` when it started none. Starts nothing. */
  wishConfirmed(confirmToken: string): Promise<WishRunView>
  wishList(wishId: string, limit?: number): Promise<WishRunView[]>
  delegatedMacro<M extends DelegatedMacroMethod>(method: M, params: Record<string, Json>): Promise<DelegatedMacroCalls[M]>
  /** Roll a stage's current record back (许愿格交互升级 §2.1, §2.3); `confirm` accepts losing the later changes it named. */
  procRollback(runId: string, confirm?: boolean): Promise<WishRollbackResult>
  /** The executor protocol (内核架构改进 T3-4): this browser as the executor of a local run. */
  procClaim(runId: string, claimToken: string): Promise<WishClaim>
  procHeartbeat(runId: string, attempt: number, progress?: Json): Promise<void>
  procReport(runId: string, attempt: number, body: Record<string, Json>): Promise<WishRunView>
  procTool(runId: string, attempt: number, name: string, args: Json): Promise<WishToolAnswer>
  procProgram(runId: string, attempt: number, body: { source: string; results: Json | null; log: string; files: Json }): Promise<WishToolAnswer>
  procFiles(runId: string, attempt: number): Promise<WishStageFiles>
  /** A file object already in the Zone (a picture a wish macro generated) becomes a staged asset of this Workspace. */
  importObject(objId: string, aspect?: string): Promise<StagedAsset>

  /** Presence (UI 框架 PRD K2): this window (`sessionId` is its connection id) on `surfaceId`; a guest gives the name it
   * chose. In memory on the service, never a Commit, never queued: needs the backend. */
  presenceHeartbeat(surfaceId: string | null, name?: string): Promise<PresenceList>
  presenceLeave(): Promise<void>
  presenceList(): Promise<PresenceList>
  mapLocations(entityId: string): Promise<MapLocations>
  setMapLocation(entityId: string, location: MapLocation | null): Promise<MapLocations>
  /** The work log (K3): newest first, what this caller may read; `before` is the previous page's `next_before`. Needs the backend. */
  workLog(params?: { before?: string | null; limit?: number; filter?: WorkLogFilter }): Promise<WorkLogPage>

  revoke?(): void
  close(): void
  /** Resolves once a closed session released what it held exclusively (replica database, holder lock). */
  whenClosed(): Promise<void>
}

const STOP_CODES = new Set(['EPOCH_MISMATCH', 'VERSION_MISMATCH'])
const STOP_TEXT: Readonly<Record<string, string>> = localizedLabels({
  VERSION_MISMATCH: 'aiworkspace.core.session.stop.versionMismatch',
  EPOCH_MISMATCH: 'aiworkspace.core.session.stop.epochMismatch',
  PERMISSION_DENIED: 'aiworkspace.core.session.stop.permissionDenied',
  NOT_FOUND: 'aiworkspace.core.session.stop.notFound',
})

export const SESSION_STOP_CODES: ReadonlySet<string> = STOP_CODES
export const SESSION_STOP_TEXT: Readonly<Record<string, string>> = STOP_TEXT

function sleep(ms: number): Promise<void> {
  return new Promise((resolve) => window.setTimeout(resolve, ms))
}

/** What a window learns when the history before its base is gone: the Workspace as it is at `seq`. */
export function rereadEvent(seq: number, entities: readonly EntityEnvelope[]): CommitEvent {
  return { seq, local: true, reread: true, touched: entities.map(({ entity_id, life_rev }) => ({ entity_id, change: 'restored', rev: life_rev })) }
}

/** A different protocol version on the other side (标准对象的交互改进 §7.1, 连接线方案 §10.3): this page must be
 * reloaded, which is not the same as a broken replica. A refusal of a request's own version says the same. */
export function versionMismatch(info: { protocol_version?: string }): boolean {
  return Boolean(info.protocol_version) && info.protocol_version !== PROTOCOL_VERSION
}
export function refusedVersion(code: string | undefined, detail: string | undefined): boolean {
  return code === 'UNSUPPORTED_VERSION' && /protocol_version/.test(detail ?? '')
}

/** A session that follows the change stream itself and lends this one its position (the replica session). */
export interface SessionHost {
  poke(): void
  whenApplied(seq: number): Promise<void>
  onStop(code: string, detail: string): void
}

export class OnlineWorkspaceSession implements WorkspaceSession {
  readonly workspaceId: string
  readonly sessionId = randomId('s')
  readonly offline = null
  private readonly client: AiwsClient
  private readonly sessionMode: SessionMode
  private readonly host: SessionHost | null
  private wsInfo: WorkspaceInfo
  private currentStatus: SessionStatus = { kind: 'connecting' }
  private lock: ShowLockInfo | null = null
  private applied: number
  private keyCounter = 0
  private closed = false
  private waitAbort: AbortController | null = null
  private catchUpChain: Promise<void> = Promise.resolve()
  private readonly statusListeners = new Set<() => void>()
  private readonly changeListeners = new Set<(event: CommitEvent) => void>()
  private readonly aclListeners = new Set<() => void>()
  private readonly seqWaiters: { seq: number; resolve: () => void }[] = []
  /** Requests whose result is unknown, kept verbatim for a same-key resend. */
  private readonly unknown = new Map<string, { kind: 'commit'; request: CommitRequest } | { kind: 'undo'; params: Parameters<AiwsClient['undo']>[1] }>()

  private constructor(client: AiwsClient, info: WorkspaceInfo, mode: SessionMode, host: SessionHost | null) {
    this.client = client
    this.workspaceId = info.workspace_id
    this.wsInfo = info
    this.applied = info.head_seq
    this.sessionMode = mode
    this.host = host
    this.lock = info.show_lock ?? null
  }

  static async open(client: AiwsClient, workspaceId: string, mode: SessionMode = { kind: 'direct', reason: 'not_prepared', detail: aiwsT('aiworkspace.core.session.notPrepared') }): Promise<OnlineWorkspaceSession> {
    // opening a Workspace session is what the home page's "recently opened" counts (UI 框架 PRD K6)
    const info = unwrap(await client.wsGetInfo({ workspace_id: workspaceId }, { recordOpen: true }))
    if (info.principal) client.transport.learnPrincipal(info.principal)
    const session = new OnlineWorkspaceSession(client, info, mode, null)
    if (versionMismatch(info)) session.noteCode('VERSION_MISMATCH')
    else void session.follow()
    return session
  }

  /** The direct-to-backend calls of a replica session (locks, uploads, runs, commits of lock-protected
   * objects, undo): no follower of its own, the host owns the change stream. */
  static hosted(client: AiwsClient, info: WorkspaceInfo, host: SessionHost): OnlineWorkspaceSession {
    return new OnlineWorkspaceSession(client, info, { kind: 'direct', reason: 'not_prepared', detail: '' }, host)
  }

  mode() { return this.sessionMode }

  get principal(): string | null { return this.client.transport.principalHint }
  private get ws() { return { workspace_id: this.workspaceId } }
  private get epoch() { return this.wsInfo.epoch }

  private isStopped(): boolean { return this.currentStatus.kind === 'stopped' }

  /** A window that could not become the replica holder is read-only while the backend is unreachable. */
  private readOnlyNow(): boolean {
    return this.host === null && this.sessionMode.kind === 'direct' && this.sessionMode.reason !== 'not_prepared' && this.currentStatus.kind === 'offline'
  }

  info() { return this.wsInfo }

  async assetStreamUrl(objectId: string) {
    try { return unwrap(await this.client.assetStreamUrl(this.ws, objectId)).url } catch { return null }
  }

  async grantPreview(objectIds: string[]) {
    const transport = this.client.transport
    if (objectIds.length === 0 || transport.mode !== 'zone' || await transport.isGuest()) return []
    try { return unwrap(await this.client.assetGrantPreview(this.ws, objectIds)).granted } catch { return [] }
  }

  async serverTime() {
    const sent = performance.now()
    try {
      const r = unwrap(await this.client.wsTime())
      const rtt = performance.now() - sent
      return { server_ms: r.server_ms, rtt_ms: rtt }
    } catch {
      return null
    }
  }
  status() { return this.currentStatus }
  showLock() { return this.lock }

  noteShowLock(lock: ShowLockInfo | null) {
    if ((lock?.show_id ?? null) === (this.lock?.show_id ?? null)) return
    this.lock = lock
    this.statusListeners.forEach((listener) => listener())
  }

  subscribeStatus(listener: () => void) {
    this.statusListeners.add(listener)
    return () => { this.statusListeners.delete(listener) }
  }

  subscribeChanges(listener: (event: CommitEvent) => void) {
    this.changeListeners.add(listener)
    return () => { this.changeListeners.delete(listener) }
  }

  subscribeAcl(listener: () => void) {
    this.aclListeners.add(listener)
    return () => { this.aclListeners.delete(listener) }
  }

  /** The permissions moved past what this window knows (R4): read the caller's Workspace capabilities again. */
  private async noteAclRev(rev: number | undefined) {
    if (rev === undefined || rev <= (this.wsInfo.acl_rev ?? 0)) return
    const info = await this.client.wsGetInfo(this.ws)
    if (!info.ok) { this.handleStreamError(info.error.code, info.error.detail); return }
    this.wsInfo = { ...this.wsInfo, capabilities: info.capabilities, acl_rev: info.acl_rev ?? rev, anonymous: info.anonymous, judged_as: info.judged_as, owner: info.owner }
    for (const listener of [...this.aclListeners]) {
      try { listener() } catch (error) { console.error('[aiworkspace] permission listener failed', error) }
    }
  }

  whenApplied(seq: number): Promise<void> {
    if (this.host) return this.host.whenApplied(seq)
    if (this.applied >= seq || this.currentStatus.kind === 'stopped') return Promise.resolve()
    this.poke()
    return new Promise((resolve) => { this.seqWaiters.push({ seq, resolve }) })
  }

  private setStatus(status: SessionStatus) {
    if (this.currentStatus.kind === 'stopped') return
    const previous = this.currentStatus
    const same = previous.kind === status.kind && (status.kind !== 'offline' || (previous.kind === 'offline' && previous.detail === status.detail && previous.zoneUnreachable === status.zoneUnreachable))
    this.currentStatus = status
    if (!same) this.statusListeners.forEach((listener) => listener())
    if (status.kind === 'stopped') {
      this.waitAbort?.abort()
      this.seqWaiters.splice(0).forEach((waiter) => waiter.resolve())
    }
  }

  /** A stop code makes every later request pointless or harmful: remember it and tell the user. */
  private noteCode(code: string | undefined, detail?: string) {
    if (refusedVersion(code, detail)) code = 'VERSION_MISMATCH'
    if (!code) return
    if (!STOP_CODES.has(code)) return
    this.setStatus({ kind: 'stopped', code, detail: STOP_TEXT[code] ?? detail ?? code })
    this.host?.onStop(code, STOP_TEXT[code] ?? detail ?? code)
  }

  private fail(error: unknown): never {
    if (error instanceof ServiceFailure) this.noteCode(error.code, error.message)
    throw error
  }

  // ---- change stream follower (design §2.8): wake-up → get_changes → apply by seq

  private async follow() {
    let backoff = 500
    while (!this.closed && !this.isStopped()) {
      try {
        // back after an outage: the service may have been upgraded meanwhile
        if (this.currentStatus.kind === 'offline') {
          const info = await this.client.wsGetInfo(this.ws)
          if (info.ok && versionMismatch(info)) { this.noteCode('VERSION_MISMATCH'); break }
        }
        await this.catchUp()
        if (this.closed || this.isStopped()) break
        this.setStatus({ kind: 'live' })
        backoff = 500
        this.waitAbort = new AbortController()
        const woke = await this.client.waitChanges(this.ws, this.epoch, this.applied, 25000, this.waitAbort.signal, this.wsInfo.acl_rev)
        if (!woke.ok) this.handleStreamError(woke.error.code, woke.error.detail)
        else {
          this.noteShowLock(woke.show_lock ?? null)
          await this.noteAclRev(woke.acl_rev)
        }
      } catch (error) {
        if (this.closed || this.isStopped()) break
        if (!(error instanceof TransportError)) throw error
        this.setStatus({ kind: 'offline', detail: error.message, zoneUnreachable: error.kind === 'network' })
        await sleep(backoff)
        backoff = Math.min(backoff * 2, 8000)
      }
    }
  }

  private handleStreamError(code: string, detail?: string) {
    if (STOP_CODES.has(code)) { this.noteCode(code, detail); return }
    if (code === 'PERMISSION_DENIED' || code === 'NOT_FOUND') {
      this.setStatus({ kind: 'stopped', code, detail: STOP_TEXT[code] })
      return
    }
    throw new TransportError('protocol', `${code}${detail ? `: ${detail}` : ''}`)
  }

  private poke() {
    if (this.host) { this.host.poke(); return }
    void this.catchUp().catch(() => { /* the follower loop reports connectivity */ })
  }

  private catchUp(): Promise<void> {
    const run = this.catchUpChain.then(() => this.catchUpNow())
    this.catchUpChain = run.catch(() => undefined)
    return run
  }

  private advance(event: CommitEvent) {
    this.applied = event.seq
    this.wsInfo = { ...this.wsInfo, head_seq: Math.max(this.wsInfo.head_seq, event.seq) }
    for (const listener of [...this.changeListeners]) {
      try { listener(event) } catch (error) { console.error('[aiworkspace] change listener failed', error) }
    }
  }

  private async catchUpNow() {
    for (;;) {
      if (this.closed || this.isStopped()) return
      const page = await this.client.getChanges(this.ws, this.epoch, this.applied, 200, { detail: 'ops', notify_private: this.wsInfo.order_version === 1 })
      if (!page.ok && page.error.code === 'BASE_TOO_OLD') {
        // away for longer than the history is kept
        const read = await this.client.outline(this.ws)
        if (!read.ok) { this.handleStreamError(read.error.code, read.error.detail); return }
        this.advance(rereadEvent(read.head_seq, read.entities))
        continue
      }
      if (!page.ok) { this.handleStreamError(page.error.code, page.error.detail); return }
      for (const event of page.changes) if (event.seq > this.applied) this.advance(event) // not a duplicate delivery
      for (let i = this.seqWaiters.length - 1; i >= 0; i--) {
        if (this.seqWaiters[i].seq <= this.applied) this.seqWaiters.splice(i, 1)[0].resolve()
      }
      if (!page.more) return
    }
  }

  // ---- reads

  async outline() {
    try { return unwrap(await this.client.outline(this.ws)) } catch (error) { return this.fail(error) }
  }

  async read<C>(entityId: string, selector?: Selector) {
    try { return unwrap(await this.client.read<C>(this.ws, entityId, selector)) as ReadOk<C> } catch (error) { return this.fail(error) }
  }

  async readMany(targets: { entity_id: string; selector?: Selector }[]) {
    try {
      const { results } = unwrap(await this.client.readMany(this.ws, targets))
      // entries of a batch read are bare envelopes or `{ error }` (no `ok` flag per entry)
      return (results as unknown[]).map((result) => {
        const entry = result as { error?: { code: string; detail?: string } }
        return entry.error ? { error: entry.error } : (result as ReadOk<unknown>)
      })
    } catch (error) { return this.fail(error) }
  }

  async listAnnotations(params: ListAnnotationsParams) {
    try { return unwrap(await this.client.listAnnotations(this.ws, params)).annotations } catch (error) { return this.fail(error) }
  }

  /** A table view's rows: compiled to SQL by the core and run by the service (核心 API 调整 §3.5). */
  async query(params: QueryParams) {
    try {
      const core = await loadCore()
      return await queryBySql({
        read: async (ids) => unwrap(await this.client.readMany(this.ws, ids.map((entity_id) => ({ entity_id })))).results as unknown as Awaited<ReturnType<TableQueryDeps['read']>>,
        sql: async (p) => unwrap(await this.client.sql(this.ws, p)),
        sourceQuery: async (p) => unwrap(await this.client.sourceQuery(this.ws, p)),
        readView: async (sourceId, { view_id, ...p }) => {
          delete p.source_id
          const tz = Intl.DateTimeFormat().resolvedOptions().timeZone
          const selector = view_id ? { ...p, tz, kind: 'table_view', cell_id: view_id } : { ...p, tz, kind: 'table_query' }
          return (await this.read<QueryPage>(sourceId, selector)).content
        },
        viewSql: (table, fields, view, projection) => core.view_sql(table, fields, view, projection),
        tz: Intl.DateTimeFormat().resolvedOptions().timeZone,
        fail: (e) => new ServiceFailure(e),
      }, params)
    } catch (error) { return this.fail(error) }
  }

  async sql(params: SqlParams) {
    try { return unwrap(await this.client.sql(this.ws, params)) } catch (error) { return this.fail(error) }
  }

  async getCollabState(entityId: string) {
    try { return unwrap(await this.client.getCollabState(this.ws, entityId)) } catch (error) { return this.fail(error) }
  }

  async freshness(entityIds: string[]) {
    if (entityIds.length === 0) return []
    try { return unwrap(await this.client.freshness(this.ws, entityIds)).items } catch (error) { return this.fail(error) }
  }

  async mediaMoments(entityId: string) {
    try { return unwrap(await this.client.mediaMoments(this.ws, entityId)) } catch (error) { return this.fail(error) }
  }

  async relations(entityId: string) {
    try { return unwrap(await this.client.relations(this.ws, entityId)) } catch (error) { return this.fail(error) }
  }

  async listVersions(entityId: string) {
    try { const r = unwrap(await this.client.listVersions(this.ws, entityId)); return { versions: r.versions, content_rev: r.content_rev } } catch (error) { return this.fail(error) }
  }

  async restoreVersionPlan(entityId: string, contentRev: number) {
    try { const r = unwrap(await this.client.restoreVersion(this.ws, entityId, contentRev)); return { operations: r.operations, derived: r.derived } } catch (error) { return this.fail(error) }
  }

  async getUserState() {
    try { return unwrap(await this.client.wsGetUserState(this.ws)).entries } catch (error) { return this.fail(error) }
  }

  async setUserState(entries: Record<string, Json | null>) {
    try { unwrap(await this.client.wsSetUserState(this.ws, entries)) } catch (error) { return this.fail(error) }
  }

  async listSubjects() {
    try { return unwrap(await this.client.wsListSubjects(this.ws)).subjects } catch (error) { return this.fail(error) }
  }
  async publish(entityId: string, name?: string) { try { return unwrap(await this.client.wsPublish(this.ws, entityId, name)) } catch (error) { return this.fail(error) } }
  async unpublish(entityId: string) { try { unwrap(await this.client.wsUnpublish(this.ws, entityId)) } catch (error) { return this.fail(error) } }
  async listPublications() { try { return unwrap(await this.client.wsListPublications(this.ws)).publications } catch (error) { return this.fail(error) } }
  async listReferrers(entityId: string) { try { return unwrap(await this.client.wsListReferrers(this.ws, entityId)).referrers } catch (error) { return this.fail(error) } }
  async extBuild(params: Record<string, Json>) { try { return unwrap(await this.client.extBuild(this.ws, params)) } catch (error) { return this.fail(error) } }
  async extExport(entityIds: string[], purpose: 'package' | 'pull' = 'package') { try { return unwrap(await this.client.extExport(this.ws, entityIds, purpose)) } catch (error) { return this.fail(error) } }
  async extImport(items: { pkg_id: string; ident: string }[]) { try { return unwrap(await this.client.extImport(this.ws, items)) } catch (error) { return this.fail(error) } }
  async extInstallFrom(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) { try { return unwrap(await this.client.extInstallFrom(this.ws, entityIds, pkg, templates)) } catch (error) { return this.fail(error) } }
  async extListLibrary() { try { return unwrap(await this.client.extListLibrary()).packages } catch (error) { return this.fail(error) } }
  async extPack(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) { try { return unwrap(await this.client.extPack(this.ws, entityIds, pkg, templates)) } catch (error) { return this.fail(error) } }
  async extUpgrade(items: { def_entity_id: string; pkg_id?: string }[], opts: { migration?: Record<string, ExtMigration>; force?: boolean; dry_run?: boolean }) { try { return unwrap(await this.client.extUpgrade(this.ws, items, opts)) } catch (error) { return this.fail(error) } }
  async extLibraryBundle(pkgId: string, idents?: string[]) { try { return unwrap(await this.client.extLibraryBundle(pkgId, idents)).controls } catch (error) { return this.fail(error) } }
  async extExportTemplate(spec: TemplateSpec) { try { return unwrap(await this.client.extExportTemplate(this.ws, spec)) } catch (error) { return this.fail(error) } }
  async downloadPack(pack: ExtPackResult) { return this.client.transport.fetchDownload(pack.download) }
  async extUninstall(pkgId: string) { try { unwrap(await this.client.extUninstall(pkgId)) } catch (error) { return this.fail(error) } }
  async extTemplateTheme(params: TemplateThemeRequest) {
    try { return unwrap(await this.client.extTemplateTheme(this.ws, params)) } catch (error) { return this.fail(error) }
  }
  async extAddFromTemplate(params: { pkg_id: string; template_id: string; parent_id: string; title?: string; params?: Record<string, Json> }) {
    try { return unwrap(await this.client.extAddFromTemplate(this.ws, params)) } catch (error) { return this.fail(error) }
  }

  // ---- writes (design §2.6)

  private nextKey() {
    this.keyCounter += 1
    return `${this.sessionId}/${this.keyCounter}`
  }

  private refused(key: string): CommitOutcome | null {
    const status = this.currentStatus
    if (status.kind !== 'stopped') return null
    return { status: 'rejected', code: status.code, retryable: false, detail: status.detail, errors: [{ code: status.code, detail: status.detail }], idempotency_key: key }
  }

  private request(operations: Operation[], key: string, options?: CommitOptions): CommitRequest {
    return {
      protocol_version: PROTOCOL_VERSION,
      workspace_id: this.workspaceId,
      epoch: this.epoch,
      idempotency_key: key,
      session_id: this.sessionId,
      origin: options?.origin ?? 'human',
      ...(options?.undoGroup ? { undo_group: options.undoGroup } : {}),
      ...(options?.message ? { message: options.message } : {}),
      ...(options?.preconditions && options.preconditions.length > 0 ? { preconditions: options.preconditions } : {}),
      operations,
    }
  }

  commit(operations: Operation[], options?: CommitOptions): Promise<CommitOutcome> {
    const key = options?.idempotencyKey ?? this.nextKey()
    const refused = this.refused(key)
    if (refused) return Promise.resolve(refused)
    if (this.readOnlyNow()) {
      // design §6.1: a window without the replica does not edit while the backend is unreachable
      const detail = aiwsT('aiworkspace.core.session.readOnlyUnsaved')
      return Promise.resolve({ status: 'rejected', code: 'BACKEND_UNREACHABLE', retryable: true, detail, errors: [{ code: 'BACKEND_UNREACHABLE', detail }], idempotency_key: key })
    }
    const request = this.request(operations, key, options)
    return this.deliver(key, () => this.client.commit(request, options?.onPart), { kind: 'commit', request })
  }

  undoCommit(commitId: string, options?: { mode?: 'all_or_nothing' | 'partial'; planDigest?: string }): Promise<CommitOutcome> {
    const key = this.nextKey()
    const refused = this.refused(key)
    if (refused) return Promise.resolve(refused)
    const params = {
      epoch: this.epoch, commit_id: commitId, idempotency_key: key, session_id: this.sessionId,
      ...(options?.mode ? { mode: options.mode } : {}), ...(options?.planDigest ? { plan_digest: options.planDigest } : {}),
    }
    return this.deliver(key, () => this.client.undo(this.ws, params), { kind: 'undo', params })
  }

  retryUnknown(idempotencyKey: string): Promise<CommitOutcome> {
    const pending = this.unknown.get(idempotencyKey)
    if (!pending) return Promise.resolve({ status: 'unknown', idempotency_key: idempotencyKey, detail: aiwsT('aiworkspace.core.session.nothingToResend') })
    const refused = this.refused(idempotencyKey)
    if (refused) return Promise.resolve(refused)
    return this.deliver(idempotencyKey, () => (pending.kind === 'commit' ? this.client.commit(pending.request) : this.client.undo(this.ws, pending.params)), pending)
  }

  /** Send; on a transport failure the result is unknown → `doc.get_submission` → resend the same key. */
  private async deliver(
    key: string,
    send: () => Promise<CommitResult>,
    keep: { kind: 'commit'; request: CommitRequest } | { kind: 'undo'; params: Parameters<AiwsClient['undo']>[1] },
  ): Promise<CommitOutcome> {
    let lastError = ''
    for (let attempt = 0; attempt < 3; attempt++) {
      let result: CommitResult | null = null
      try {
        result = await send()
      } catch (error) {
        if (!(error instanceof TransportError)) throw error
        lastError = error.message
        try {
          const submission = await this.client.getSubmission(this.ws, this.epoch, key)
          if (!submission.ok) {
            this.noteCode(submission.error.code, submission.error.detail)
            const refused = this.refused(key)
            if (refused) return refused
          } else if (submission.status === 'accepted' && submission.result) {
            result = submission.result
          } else {
            continue // not_found: the backend never accepted this key in this epoch → resend as is
          }
        } catch {
          break // the backend cannot even be asked: stay unknown
        }
      }
      if (result) {
        this.unknown.delete(key)
        if (result.status === 'rejected' && result.code === 'SHOW_LOCKED') this.noteShowLock((result.errors?.[0]?.data as ShowLockInfo | undefined) ?? null)
        if (result.status === 'accepted') this.poke()
        else this.noteCode(result.code, STOP_TEXT[result.code] ?? result.detail)
        const refused = result.status !== 'accepted' ? this.refused(key) : null
        return refused ?? { ...result, idempotency_key: key }
      }
    }
    this.unknown.set(key, keep)
    return { status: 'unknown', idempotency_key: key, detail: lastError || aiwsT('aiworkspace.core.session.unreachable') }
  }

  async prepare(operations: Operation[]) {
    return this.client.prepare(this.request(operations, this.nextKey()))
  }

  // ---- write locks (design §2.11)

  async lockAcquire(entityId: string) {
    const result = unwrap(await this.client.lockAcquire(this.ws, [entityId], this.sessionId))
    const lock = result.locks.find((item) => item.entity_id === entityId)
    if (!lock) throw new ServiceFailure({ code: 'LOCK_NOT_REQUIRED', detail: 'the entity does not require a write lock' })
    return { lock_id: lock.lock_id, expires_at: lock.expires_at }
  }

  async lockRenew(lockIds: string[]) { unwrap(await this.client.lockRenew(this.ws, lockIds)) }
  async lockRelease(lockIds: string[]) { unwrap(await this.client.lockRelease(this.ws, lockIds)) }
  async lockBreak(entityId: string) { unwrap(await this.client.lockBreak(this.ws, entityId)) }
  async lockList() { return unwrap(await this.client.lockList(this.ws)).locks }

  // ---- assets (design §3.6): verified bytes first, then the reference is committed by the caller

  async uploadAsset(file: Blob, fileName?: string, control?: UploadControl) {
    const source = file instanceof File ? file : new File([file], fileName ?? 'asset', { type: file.type })
    return uploadWorkspaceAsset(this.client, this.workspaceId, source, control)
  }

  async uploadIntoDirectory(entityId: string, name: string, file: File, control?: UploadControl) {
    return uploadIntoDirectory(this.client, this.workspaceId, entityId, name, file, control)
  }

  async serviceStill(target: { objectId: string } | { path: string }, edge: number): Promise<Blob | null> {
    const path = 'objectId' in target ? `repr/${this.workspaceId}/${target.objectId}` : `mount/${this.workspaceId}/${target.path.split('/').map(encodeURIComponent).join('/')}`
    return queueStill(() => this.client.transport.download(path + '?edge=' + edge))
  }

  async outsider() {
    const transport = this.client.transport
    return await transport.isGuest() || await transport.restricted()
  }

  fetchMountedFile(path: string) {
    return this.client.transport.download(`mount/${this.workspaceId}/${path.split('/').map(encodeURIComponent).join('/')}`)
  }

  contentServer() { return this.client.transport.importOptions() }

  async uploadTransient(file: Blob, fileName: string) {
    const options = await this.client.transport.importOptions()
    const snapshot = await ndm.importFiles([file instanceof File ? file : new File([file], fileName, { type: file.type })], { ...options, mode: 'single_file', autoStartUpload: false })
    try {
      await ndm.ensureUploaded(snapshot.sessionId, options)
      return { object_id: snapshot.selection.objectId }
    } finally { ndm.releaseImportSession(snapshot.sessionId) }
  }

  async importAssets(files: File[], folder: boolean, signal?: AbortSignal): Promise<ImportedAsset[]> {
    files.forEach(checkUploadSize)
    const options = await this.client.transport.importOptions()
    const snapshot = await ndm.importFiles(files, { ...options, mode: folder ? 'single_dir' : 'multi_file', autoStartUpload: false, signal })
    try {
      await ndm.ensureUploaded(snapshot.sessionId, { ...options, signal })
      const stage = async (item: ndm.ImportedFileObject | ndm.ImportedDirObject): Promise<ImportedAsset> => {
        signal?.throwIfAborted()
        if (item.kind === 'dir') {
          const children: ImportedAsset[] = []
          for (const child of item.children ?? []) children.push(await stage(child))
          return { kind: 'dir', name: item.name, children }
        }
        const asset = unwrap(await this.client.assetImportObject(this.ws, { obj_id: item.objectId }))
        return { kind: 'file', name: item.name, object_id: asset.object_id, size: asset.size, media_type: asset.media_type }
      }
      const items: ImportedAsset[] = []
      for (const item of snapshot.items) items.push(await stage(item))
      return items
    } finally { ndm.releaseImportSession(snapshot.sessionId) }
  }

  fetchAsset(objectId: string) {
    return this.client.transport.download(`asset/${this.workspaceId}/${objectId}`)
  }

  call<T>(method: string, params: Record<string, unknown>): Promise<T> {
    return this.client.transport.call<T>(method, params)
  }

  // ---- processing runs (design §7)

  async procStart(program: string, params: Record<string, Json>) {
    return unwrap(await this.client.procStart(this.ws, program, params, `${this.sessionId}/run/${randomId()}`))
  }
  async procGet(runId: string) { return unwrap(await this.client.procGet(this.ws, runId)) }
  async procCancel(runId: string) { return unwrap(await this.client.procCancel(this.ws, runId)) }

  async wishStart(program: 'wish.xllm@1', params: Record<string, Json>, idempotencyKey?: string) {
    return unwrap(await this.client.wishStart(this.ws, program, params, idempotencyKey ?? `${this.sessionId}/wish/${randomId()}`))
  }
  async wishConfirmed(confirmToken: string) { return unwrap(await this.client.wishConfirmed(this.ws, confirmToken)) }
  async wishGet(runId: string) {
    const run = unwrap(await this.client.wishGet(this.ws, runId))
    // the stage committed on the service: follow it at once
    if (run.applied?.status === 'accepted') this.poke()
    return run
  }
  async wishList(wishId: string, limit = 10) { return unwrap(await this.client.wishList(this.ws, wishId, limit)).runs }
  async delegatedMacro<M extends DelegatedMacroMethod>(method: M, params: Record<string, Json>) { return unwrap(await this.client.delegatedMacro(this.ws, method, params)) as DelegatedMacroCalls[M] }
  async procRollback(runId: string, confirm = false) {
    const result = unwrap(await this.client.procRollback(this.ws, runId, confirm, this.sessionId))
    if (result.status === 'accepted') this.poke()
    return result
  }
  async submissionStatus(epoch: string, idempotencyKey: string) { try { return unwrap(await this.client.getSubmission(this.ws, epoch, idempotencyKey)) } catch (error) { return this.fail(error) } }
  async procClaim(runId: string, claimToken: string) { return unwrap(await this.client.procClaim(this.ws, runId, claimToken, { kind: 'browser', session_id: this.sessionId })) }
  async procHeartbeat(runId: string, attempt: number, progress?: Json) { unwrap(await this.client.procHeartbeat(this.ws, runId, attempt, progress)) }
  async procReport(runId: string, attempt: number, body: Record<string, Json>) { return unwrap(await this.client.procReport(this.ws, runId, attempt, body)) }
  async procTool(runId: string, attempt: number, name: string, args: Json) { return unwrap(await this.client.procTool(this.ws, runId, attempt, name, args)) }
  async procProgram(runId: string, attempt: number, body: { source: string; results: Json | null; log: string; files: Json }) { return unwrap(await this.client.procProgram(this.ws, runId, attempt, body)) }
  async procFiles(runId: string, attempt: number) { return unwrap(await this.client.procFiles(this.ws, runId, attempt)) }
  async importObject(objId: string, aspect?: string) { return unwrap(await this.client.assetImportObject(this.ws, { obj_id: objId, ...(aspect ? { aspect } : {}) })) }
  async presenceHeartbeat(surfaceId: string | null, name?: string) { return unwrap(await this.client.presenceHeartbeat(this.ws, this.sessionId, surfaceId, name)) }
  async presenceLeave() { unwrap(await this.client.presenceLeave(this.ws, this.sessionId)) }
  async presenceList() { return unwrap(await this.client.presenceList(this.ws)) }
  async mapLocations(entityId: string) { return unwrap(await this.client.mapLocations(this.ws, entityId)) }
  async setMapLocation(entityId: string, location: MapLocation | null) { return unwrap(await this.client.setMapLocation(this.ws, entityId, location)) }
  async workLog(params: { before?: string | null; limit?: number; filter?: WorkLogFilter } = {}) { return unwrap(await this.client.workLog(this.ws, params)) }

  revoke() {
    this.setStatus({ kind: 'stopped', code: 'PERMISSION_DENIED', detail: STOP_TEXT.PERMISSION_DENIED })
  }

  close() {
    this.closed = true
    this.waitAbort?.abort()
    this.statusListeners.clear()
    this.changeListeners.clear()
    this.seqWaiters.splice(0).forEach((waiter) => waiter.resolve())
  }

  whenClosed() { return Promise.resolve() }
}

/** The D-4 denial behind a failure (a business refusal or a refused session), its cause included. */
export function denialOf(error: unknown): AccessDenial | null {
  const cause = error instanceof Error && error.cause ? error.cause : null
  for (const e of [error, cause]) {
    if ((e instanceof ServiceFailure || e instanceof TransportError) && e.denial) return e.denial
  }
  return null
}

/** What a denial means to the person who met it (contract §4.2): the category for everyone; who can change it and
 * where only for a caller who is not a visitor (a visitor — guest, Limited account, External DID — is told whom to
 * contact, never where the setting lives). */
export function describeDenial(denial: AccessDenial, visitor: boolean): string {
  const text = aiwsT(DENIAL_TEXT[denial.reason])
  const where = denial.adjust.location ? ADJUST_TEXT[denial.adjust.location] : undefined
  return visitor || !where ? text : aiwsT('aiworkspace.core.denial.withAdjust', { text, where: aiwsT(where) })
}

const DENIAL_TEXT: Readonly<Record<DenyReason, string>> = {
  session_kind_not_allowed: 'aiworkspace.core.denial.sessionKindNotAllowed',
  session_ceiling_exceeded: 'aiworkspace.core.denial.sessionCeilingExceeded',
  resource_grant_missing: 'aiworkspace.core.denial.resourceGrantMissing',
  entry_unavailable: 'aiworkspace.core.denial.entryUnavailable',
  zone_method_disabled: 'aiworkspace.core.denial.zoneMethodDisabled',
  account_state: 'aiworkspace.core.denial.accountState',
  credential_state: 'aiworkspace.core.denial.credentialState',
  source_revoked: 'aiworkspace.core.denial.sourceRevoked',
  authorization_unavailable: 'aiworkspace.core.denial.authorizationUnavailable',
}

/** Where a manager changes the outcome (`reauth` / `credential` are the visitor's own steps). */
const ADJUST_TEXT: Readonly<Partial<Record<AdjustLocation, string>>> = {
  share_panel: 'aiworkspace.core.denial.adjustSharePanel',
  'cp:sso_settings': 'aiworkspace.core.denial.adjustSsoSettings',
  'cp:users': 'aiworkspace.core.denial.adjustUsers',
  'cp:exclusive_invites': 'aiworkspace.core.denial.adjustExclusiveInvites',
}

/** A wish run refused under the AI quota or resource policy (§7.4), or because no model takes its request, by its
 * sub-code: the run's own payer learns it is their quota; anyone else only that the block is limited. `undefined` for
 * other failures. */
export function aiRefusalText(subCode: string | undefined, data: Record<string, unknown> | undefined): string | undefined {
  const aicc = (data?.aicc ?? {}) as { user_id?: string; operator_id?: string; mode?: string }
  const own = aicc.user_id !== undefined && aicc.user_id === aicc.operator_id
  switch (subCode) {
    case 'AI_QUOTA_EXHAUSTED': return aiwsT(own ? 'aiworkspace.wish.aicc.quotaOwn' : 'aiworkspace.wish.aicc.quotaOther')
    case 'AI_CREDIT_INSUFFICIENT': return aiwsT(own ? 'aiworkspace.wish.aicc.creditOwn' : 'aiworkspace.wish.aicc.quotaOther')
    case 'AI_RESOURCE_NOT_PERMITTED': return aiwsT(own ? 'aiworkspace.wish.aicc.notPermittedOwn' : 'aiworkspace.wish.aicc.notPermittedOther')
    case 'AI_ATTRIBUTION_UNAVAILABLE': return aiwsT(aicc.mode === 'current_user' ? 'aiworkspace.wish.aicc.noOwnResources' : 'aiworkspace.wish.aicc.noAttribution')
    case 'AI_NO_CANDIDATE_MODEL': return aiwsT('aiworkspace.wish.aicc.noCandidate')
    case 'AI_UNSUPPORTED_OPERATION': return aiwsT('aiworkspace.wish.aicc.unsupported')
    case 'AI_POLICY_DENIED': return aiwsT('aiworkspace.wish.aicc.policyDenied')
    case 'AI_UNAVAILABLE': return aiwsT('aiworkspace.wish.error.aiUnavailable')
    default: return undefined
  }
}

/** Why a wish's macro does not fit its inputs (AI Native 第一期 §2.7), one reason as a short line. */
export function needsCodingReasonText(reason: NeedsCodingReason): string {
  const vars = { input: reason.input ?? '', field: reason.name ?? reason.field_id ?? '', from: reason.from ?? '', to: reason.to ?? '', code: reason.run_code ?? '' }
  switch (reason.code) {
    case 'no_macro': return aiwsT('aiworkspace.wish.reason.noMacro')
    case 'api_version': return aiwsT('aiworkspace.wish.reason.apiVersion')
    case 'input_unbound': return aiwsT('aiworkspace.wish.reason.inputUnbound', vars)
    case 'input_changed': return aiwsT('aiworkspace.wish.reason.inputChanged', vars)
    case 'input_missing': return aiwsT('aiworkspace.wish.reason.inputMissing', vars)
    case 'field_deleted': return aiwsT('aiworkspace.wish.reason.fieldDeleted', vars)
    case 'field_type_changed': return aiwsT('aiworkspace.wish.reason.fieldTypeChanged', vars)
    case 'program_failed': return aiwsT('aiworkspace.wish.reason.programFailed', vars)
    default: return String(reason.code)
  }
}

/** Wish runs refused or failed because of the macro or the place it runs (第一期 §2.1, §2.5; 浏览器优先 Q6), or because
 * of what a stage found (许愿格交互升级 §2.4–§2.5: inputs it could not find, error-level checks that failed), and a rollback
 * of a record that is no longer the current one — by sub-code, or by code where the code is the reason. */
/** The data a `NEEDS_EXTERNAL_DATA` failure names: the run's blockers (`data.blockers`, `code: external_data`) or its
 * record's `missing_inputs`. */
export function externalDataWanted(data: Record<string, unknown> | undefined): { message?: string; wanted?: ExternalDataWanted }[] {
  const blockers = Array.isArray(data?.blockers) ? (data.blockers as { code?: string; message?: string; wanted?: ExternalDataWanted }[]).filter((b) => b.code === 'external_data') : []
  const missing = Array.isArray(data?.missing_inputs) ? (data.missing_inputs as { message?: string; wanted?: ExternalDataWanted }[]) : []
  return blockers.length ? blockers : missing
}

export function wishRunCodeText(subCode: string | undefined, data: Record<string, unknown> | undefined): string | undefined {
  switch (subCode) {
    case 'NEEDS_INPUT': {
      const missing = Array.isArray(data?.missing_inputs) ? (data.missing_inputs as { label?: string; message?: string }[]) : []
      const names = missing.map((m) => m.label || m.message || '').filter(Boolean)
      return names.length ? aiwsT('aiworkspace.wishcard.error.needsInputNamed', { inputs: aiwsText().list(names) }) : aiwsT('aiworkspace.wishcard.error.needsInput')
    }
    case 'NEEDS_EXTERNAL_DATA': {
      // 余下任务 B2-1: this browser cannot create a data source; an Agent executor can, or the owner prepares it
      const what = externalDataWanted(data).map((b) => b.wanted?.meaning || b.message || '').filter(Boolean)
      return aiwsT(what.length ? 'aiworkspace.wishcard.error.needsExternalDataNamed' : 'aiworkspace.wishcard.error.needsExternalData', { data: aiwsText().list(what) })
    }
    case 'CHECKS_FAILED': return aiwsT('aiworkspace.wishcard.error.checksFailed')
    case 'CODING_UNFINISHED': {
      const parts = [aiwsT('aiworkspace.wishcard.error.codingUnfinished')]
      if (typeof data?.last_trial_error === 'string' && data.last_trial_error) parts.push(aiwsT('aiworkspace.wishcard.error.lastTrial', { error: data.last_trial_error }))
      if (typeof data?.said === 'string' && data.said) parts.push(aiwsT('aiworkspace.wishcard.error.modelSaid', { text: data.said }))
      return parts.join(' ')
    }
    case 'RESULTS_MISSING': return aiwsT('aiworkspace.wish.agentOnly.resultsMissing')
    case 'NOT_CURRENT_RECORD': return aiwsT('aiworkspace.wishcard.error.notCurrentRecord')
    case 'NEEDS_CODING': {
      const reasons = Array.isArray(data?.reasons) ? (data.reasons as NeedsCodingReason[]) : []
      return reasons.length ? aiwsT('aiworkspace.wish.error.needsCoding', { reasons: aiwsText().clauses(reasons.map(needsCodingReasonText)) }) : aiwsT('aiworkspace.wish.error.needsCodingNoMacro')
    }
    case 'MACRO_CODE_CHANGED': return aiwsT('aiworkspace.wish.error.macroCodeChanged')
    case 'MACRO_CANNOT_WRITE': return aiwsT(data?.group_id ? 'aiworkspace.wish.error.macroCannotWriteGroup' : 'aiworkspace.wish.error.macroCannotWrite', { group: String(data?.group_id ?? '') })
    case 'SNAPSHOT_TOO_LARGE': return aiwsT('aiworkspace.wish.error.snapshotTooLarge', { size: formatBytes(Number(data?.bytes ?? 0)), limit: formatBytes(Number(data?.limit ?? 0)) })
    default: return commandCodeText(subCode, data)
  }
}

/** The reserved codes of 内核架构改进 D09 as the user reads them; `undefined` for every other code (its detail is shown). */
export function errorCodeText(code: string | undefined, data: Record<string, unknown> | undefined): string | undefined {
  const bytes = (k: string) => Number(data?.[k] ?? 0)
  switch (code) {
    case 'QUOTA_EXCEEDED': return aiwsT(bytes('reclaimable_bytes') >= bytes('needed_bytes') ? 'aiworkspace.core.error.quotaExceededReclaimable' : 'aiworkspace.core.error.quotaExceeded', { needed: formatBytes(bytes('needed_bytes')), reclaimable: formatBytes(bytes('reclaimable_bytes')) })
    case 'QUOTA_LIMIT': return aiwsT('aiworkspace.core.error.quotaLimit')
    case 'VERSION_NOT_RETAINED': return aiwsT('aiworkspace.core.error.versionNotRetained')
    case 'RESOURCE_RECLAIMED': return aiwsT('aiworkspace.core.error.resourceReclaimed')
    case 'EXECUTION_CONTEXT_MISSING': return aiwsT('aiworkspace.core.error.executionContextMissing')
    case 'DELEGATION_STALE': return aiwsT('aiworkspace.core.error.delegationStale')
    case 'RUN_REVOKED': return aiwsT('aiworkspace.core.error.runRevoked')
    default: return undefined
  }
}

function formatBytes(n: number): string {
  if (!Number.isFinite(n) || n <= 0) return '0 B'
  const units = ['B', 'KiB', 'MiB', 'GiB']
  let i = 0
  let v = n
  while (v >= 1024 && i < units.length - 1) { v /= 1024; i += 1 }
  return `${i === 0 ? v : v.toFixed(1)} ${units[i]}`
}

/** The failure of a run as shown to its viewer. */
export function runErrorText(error: (ServiceError & { data?: unknown; missing_inputs?: unknown; last_trial_error?: unknown; said?: unknown }) | null | undefined): string | undefined {
  if (!error) return undefined
  const data = { ...(error.missing_inputs ? { missing_inputs: error.missing_inputs } : {}), ...(error.last_trial_error ? { last_trial_error: error.last_trial_error } : {}),
    ...(error.said ? { said: error.said } : {}), detail: error.detail, ...(error.data as Record<string, unknown> | undefined) }
  return aiRefusalText(error.sub_code, data) ?? wishRunCodeText(error.sub_code, data) ?? wishRunCodeText(error.code, data) ?? errorCodeText(error.code, data) ?? error.detail
}

export function describeError(error: unknown): string {
  if (error instanceof ServiceFailure) {
    const data = { detail: error.detail, ...error.data }
    return aiRefusalText(error.subCode, data) ?? wishRunCodeText(error.subCode, data) ?? wishRunCodeText(error.code, data) ?? errorCodeText(error.code, data) ?? error.message
  }
  if (error instanceof TransportError) return aiwsT(error.kind === 'network' ? 'aiworkspace.core.session.zoneUnreachable' : 'aiworkspace.core.session.cannotConnect', { error: error.message })
  return error instanceof Error ? error.message : String(error)
}

type StillRequest = { fetch: () => Promise<Blob>; resolve: (blob: Blob | null) => void; tries: number; due: number }
const stillQueue: StillRequest[] = []
let runningStills = 0
let stillTimer: number | undefined
function pumpStills() {
  window.clearTimeout(stillTimer)
  stillQueue.sort((a,b) => a.due - b.due)
  while (runningStills < 6 && stillQueue.length) {
    const delay = stillQueue[0].due - Date.now()
    if (delay > 0) { stillTimer = window.setTimeout(pumpStills, delay); return }
    const job = stillQueue.shift()!
    runningStills++
    void job.fetch().then((blob) => {
      const retry = (blob as Blob & { retryAfter?: number }).retryAfter
      if (retry && job.tries++ < 8) {
        job.due = Date.now() + retry
        stillQueue.push(job)
      } else job.resolve(blob.size ? blob : null)
    }, () => job.resolve(null)).finally(() => { runningStills--; pumpStills() })
  }
}
export function queueStill(fetch: () => Promise<Blob>): Promise<Blob | null> {
  return new Promise((resolve) => { stillQueue.push({ fetch, resolve, tries: 0, due: Date.now() }); pumpStills() })
}
