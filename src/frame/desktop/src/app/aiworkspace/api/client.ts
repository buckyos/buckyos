/* Typed client for the kRPC methods of src/frame/aiworkspace/README.md. One method per service
 * method. Successful workspace changes tell the catalog to refresh. Retries, idempotency and the change stream live in session.ts. */

import type {
  AnnotationRead, BucketBinding, BucketDownload, ChangesPage, ClonedFrom, CollabState, CommitRequest, CommitResult, EntityEnvelope, ExportResult, AclChange, AclEntryList, AclGroup, ListAnnotationsParams, LockInfo, PrepareResult, StagedAsset,
  QueryPage, QueryParams, ReadResult, Result, RunView, SqlParams, SqlResult, Selector, WorkspaceInfo, WorkspaceSummary, Json,
  UserPrefsRead, WorkspaceListItem,
  DerivedRecord, FreshnessInfo, Operation, MediaMoments, RelationsInfo, Subject, VersionInfo, WishRollbackResult, WishRunView,
  ShowCommand, ShowLockInfo, ShowNotes, ShowStart, ShowState, ShowWatch, ShareEntry, EntryJoin, WishClaim, WishToolAnswer, WishStageFiles, Publication, Referrer,
  ExtAddFromTemplateResult, TemplateThemeRequest, TemplateThemeResult, ExtBuildResult, ExtExportResult, ExtMigration, ExtPackResult, LibraryPackage, TemplateSchemaInfo, TemplateSpec,
  AclAuditItem, AclCanvasView, AclEntityView, AclExplain, AclSubjectView,
  MapLocation, MapLocations, PresenceList, WorkLogFilter, WorkLogPage,
} from './types'
import { commitWithParts, parseAccessDenial, type AccessDenial } from 'buckyos'
import type { PrintPackageParams, PrintPackageResult } from '@print/package'
import { testHooks } from './testHooks'
import type { Transport } from './transport'

import { WORKSPACES_CHANGED } from './events'
export { WORKSPACES_CHANGED }

const workspaceChanges = new Set(['ws.create', 'ws.clone', 'ws.import', 'ws.delete', 'ws.join_entry', 'ext.create_from_template'])

type Ws = { workspace_id: string }

export class AiwsClient {
  readonly transport: Transport
  constructor(transport: Transport) {
    this.transport = transport
  }

  private call<T>(method: string, params: Record<string, unknown>, signal?: AbortSignal): Promise<T> {
    const result = this.transport.call<T>(method, params, signal)
    if (!workspaceChanges.has(method)) return result
    return result.then(value => {
      if ((value as { ok?: boolean })?.ok && typeof window !== 'undefined') window.dispatchEvent(new Event(WORKSPACES_CHANGED))
      return value
    })
  }

  // ---- workspaces
  wsCreate(title: string) { return this.call<Result<WorkspaceSummary>>('ws.create', { title }) }
  /** The caller's Workspaces with what the home page's cards show (UI 框架 PRD §9.2, K6). */
  wsList(avatars = false) { return this.call<Result<{ workspaces: WorkspaceListItem[]; avatars?: Record<string, string> }>>('ws.list', avatars ? { avatars: true } : {}) }
  wsListJoined() { return this.call<Result<{ joined?: WorkspaceListItem[]; unavailable_zones?: number }>>('ws.list', { joined_zones: true }) }
  /** `recordOpen`: a Workspace session opening — the service records when the caller opened it (`opened_at`, K6). */
  wsGetInfo(ws: Ws, opts?: { recordOpen?: boolean }) { return this.call<Result<WorkspaceInfo>>('ws.get_info', { ...ws, ...(opts?.recordOpen ? { record_open: true } : {}) }) }
  // ---- the caller's own preferences across Workspaces (UI 框架 PRD §4.6, K4): never part of a Workspace
  userGetPrefs() { return this.call<Result<UserPrefsRead>>('user.get_prefs', {}) }
  /** `merge`: top-level keys (null removes one); `prefs`: the whole object. `expect`: the revision read (REVISION_CONFLICT when it moved). */
  userSetPrefs(change: { merge: Record<string, Json | null> } | { prefs: Record<string, Json> }, expect?: number) {
    return this.call<Result<UserPrefsRead>>('user.set_prefs', { ...change, ...(expect !== undefined ? { expect } : {}) })
  }
  wsDelete(ws: Ws) { return this.call<Result<object>>('ws.delete', ws) }
  wsClone(ws: Ws) { return this.call<Result<{ workspace_id: string; epoch: string; content_root: string; cloned_from: ClonedFrom; excluded_entities: number }>>('ws.clone', ws) }
  // permissions (README “Permissions”, 权限需求 §4): entries by path, logical groups, anonymous access
  aclSet(ws: Ws, changes: AclChange[]) { return this.call<Result<{ acl_rev: number }>>('acl.set', { ...ws, changes }) }
  aclQueryAll(ws: Ws) { return this.call<Result<AclEntryList>>('acl.query', { ...ws, by: 'all' }) }
  /** §4.4 by entity (`manage` on the resource): each subject with entries along its chain, refusals and what they override. */
  aclQueryEntity(ws: Ws, resource: string, expand = false) { return this.call<Result<AclEntityView>>('acl.query', { ...ws, by: 'entity', resource, ...(expand ? { expand } : {}) }) }
  /** §4.4 by subject: its entries; a group's members, a single caller's judgment (anyone about itself, `manage` about others). */
  aclQuerySubject(ws: Ws, subject?: string) { return this.call<Result<AclSubjectView>>('acl.query', { ...ws, by: 'subject', ...(subject ? { subject } : {}) }) }
  /** §4.4 explain: each capability of `principal` (default: the caller) on the resource and the entry deciding it. */
  aclExplain(ws: Ws, resource: string, principal?: string) { return this.call<Result<AclExplain>>('acl.query', { ...ws, by: 'explain', resource, ...(principal ? { principal } : {}) }) }
  /** What sharing only a canvas takes (`manage` on it): its content folder and what it shows from elsewhere. */
  aclQueryCanvas(ws: Ws, resource: string) { return this.call<Result<AclCanvasView>>('acl.query', { ...ws, by: 'canvas', resource }) }
  aclGroups(ws: Ws) { return this.call<Result<{ groups: AclGroup[]; complete: boolean; anonymous: boolean }>>('acl.groups', ws) }
  aclSetGroup(ws: Ws, group_id: string, title?: string, description?: string) {
    return this.call<Result<{ group: { group_id: string; title: string; description: string }; created: boolean; acl_rev: number }>>('acl.set_group', { ...ws, group_id, ...(title !== undefined ? { title } : {}), ...(description !== undefined ? { description } : {}) })
  }
  aclDeleteGroup(ws: Ws, group_id: string) { return this.call<Result<{ group_id: string; acl_rev: number }>>('acl.delete_group', { ...ws, group_id }) }
  aclMembers(ws: Ws, group_id: string, add: string[], remove: string[] = []) { return this.call<Result<{ added: number; removed: number; acl_rev: number }>>('acl.members', { ...ws, group_id, add, remove }) }
  aclSetAnonymous(ws: Ws, enabled: boolean) { return this.call<Result<{ anonymous: boolean; acl_rev: number }>>('acl.set_anonymous', { ...ws, enabled }) }
  /** §4.5: the macro of a wish runs with its triggerer's permissions ∪ / ∩ the group's (`group_id: null` unbinds). */
  aclBindMacro(ws: Ws, wish: string, group_id: string | null, mode: 'union' | 'intersection' = 'union') {
    return this.call<Result<{ wish_id: string; binding: { group_id: string; mode: 'union' | 'intersection' } | null; acl_rev: number; warning?: string }>>('acl.bind_macro', { ...ws, wish, group_id, mode })
  }
  /** R19: the operation record, oldest first, after `after` (a `seq`). */
  aclAudit(ws: Ws, after = 0, limit = 200) { return this.call<Result<{ items: AclAuditItem[] }>>('acl.audit', { ...ws, after, limit }) }
  wsListSubjects(ws: Ws) { return this.call<Result<{ subjects: Subject[] }>>('ws.list_subjects', ws) }
  // ---- publication by path (内核架构改进 D26)
  wsPublish(ws: Ws, entity_id: string, name?: string) { return this.call<Result<Publication>>('ws.publish', { ...ws, entity_id, ...(name ? { name } : {}) }) }
  wsUnpublish(ws: Ws, entity_id: string) { return this.call<Result<{ removed: number }>>('ws.unpublish', { ...ws, entity_id }) }
  wsListPublications(ws: Ws) { return this.call<Result<{ publications: Publication[] }>>('ws.list_publications', ws) }
  wsListReferrers(ws: Ws, entity_id: string) { return this.call<Result<{ referrers: Referrer[] }>>('ws.list_referrers', { ...ws, entity_id }) }
  // extension controls (扩展控件 P0, README “Extension controls”): the Workspace's definitions and the caller's library
  extBuild(ws: Ws, params: Record<string, unknown>) { return this.call<Result<ExtBuildResult>>('ext.build', { ...ws, ...params }) }
  extExport(ws: Ws, entity_ids: string[], purpose: 'package' | 'pull' = 'package') { return this.call<Result<ExtExportResult>>('ext.export', { ...ws, entity_ids, purpose }) }
  extImport(ws: Ws, items: { pkg_id: string; ident: string }[]) { return this.call<Result<ExtBuildResult>>('ext.import', { ...ws, items }) }
  extInstallFrom(ws: Ws, entity_ids: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) {
    return this.call<Result<{ pkg_id: string; version: string; action: string }>>('ext.install', { from: { ...ws, entity_ids, ...(templates?.length ? { templates } : {}) }, package: pkg })
  }
  /** P2 (Q30): rebuild definitions from the version of their package in the caller's library, with a migration. */
  extUpgrade(ws: Ws, items: { def_entity_id: string; pkg_id?: string }[], opts: { migration?: Record<string, ExtMigration>; force?: boolean; dry_run?: boolean }) {
    return this.call<Result<ExtBuildResult>>('ext.upgrade', { ...ws, items, ...opts })
  }
  /** The files of library controls (base64), e.g. to compare a newer version's interface. */
  extLibraryBundle(pkg_id: string, idents?: string[]) {
    return this.call<Result<{ manifest: Json; controls: { ident: string; files: { name: string; size: number; obj_id: string; base64: string }[] }[] }>>('ext.library_bundle', { pkg_id, ...(idents ? { idents } : {}) })
  }
  /** P3 (Q32): a template of chosen Surfaces (its manifest item, the definitions it needs, its files). */
  extExportTemplate(ws: Ws, spec: TemplateSpec) {
    return this.call<Result<{ template: Json; controls: Json[]; files: { path: string; size: number; base64: string }[] }>>('ext.export_template', { ...ws, ...spec })
  }
  /** A new Workspace from a template of the caller's library; a scene template takes its `data` (refused with every
   * problem, `INVALID_SCHEMA` / `TEMPLATE_DATA_INVALID`, when it does not fit its schema). */
  extCreateFromTemplate(pkg_id: string, template_id: string, title?: string, params?: Record<string, Json>, data?: Json) {
    return this.call<Result<{ workspace_id: string; title: string; epoch: string; template_data?: { schema: string; obj_id: string } }>>('ext.create_from_template', { pkg_id, template_id, ...(title ? { title } : {}), ...(params ? { params } : {}), ...(data !== undefined ? { data } : {}) })
  }
  /** What a scene template's data is: its schema (expanded, and its documents), the wizard, the bindings. */
  extTemplateSchema(pkg_id: string, template_id: string) { return this.call<Result<TemplateSchemaInfo>>('ext.template_schema', { pkg_id, template_id }) }
  /** The Zone's accounts and system groups, without a Workspace (the people a scene template's wizard offers). */
  zoneSubjects() { return this.call<Result<{ subjects: Subject[] }>>('ws.list_subjects', {}) }
  extListLibrary() { return this.call<Result<{ packages: LibraryPackage[] }>>('ext.list_library', {}) }
  /** P1 (Q20): the service packs the definitions (and what they build on) as an `aiws` .pikg in the caller's `exports` bucket. */
  extPack(ws: Ws, entity_ids: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) { return this.call<Result<ExtPackResult>>('ext.pack', { ...ws, entity_ids, package: pkg, ...(templates?.length ? { templates } : {}) }) }
  extTemplateTheme(ws: Ws, params: TemplateThemeRequest) {
    return this.call<Result<TemplateThemeResult>>('ext.add_from_template', { ...ws, ...params })
  }
  /** A package leaves the caller's library; what Workspaces imported from it stays (D4). */
  extUninstall(pkg_id: string) { return this.call<Result<{ removed: string; version: string }>>('ext.uninstall', { pkg_id }) }
  /** The Surfaces of a canvas template (category `canvas`, `paper`) added under `parent_id` of this Workspace. */
  extAddFromTemplate(ws: Ws, params: { pkg_id: string; template_id: string; parent_id: string; title?: string; params?: Record<string, Json>; id_seed?: string }) {
    return this.call<Result<ExtAddFromTemplateResult>>('ext.add_from_template', { ...ws, ...params })
  }
  // share entries (hybrid SSO contract §8.3, 权限需求 R8): links that offer sign-in methods into a logical group
  wsCreateEntry(ws: Ws, params: { group_id: string; methods: ShareEntry['methods']; expires_at?: number; max_joins?: number }) {
    return this.call<Result<{ entry: ShareEntry }>>('ws.create_entry', { ...ws, ...params })
  }
  wsIssueShare(ws: Ws, params: { request_id: string; group_id: string; methods: ShareEntry['methods']; audience: { kind: 'open' } | { kind: 'directed'; did?: string }; recipient_email?: {source_id: string; email: string}; return_path?: string; expires_at?: number; max_joins?: number }) {
    return this.call<Result<{entry: ShareEntry}>>('ws.issue_share', {...ws, ...params})
  }
  wsListEntries(ws: Ws) { return this.call<Result<{ entries: ShareEntry[] }>>('ws.list_entries', ws) }
  wsCloseEntry(ws: Ws, entry_id: string, remove_members = false) { return this.call<Result<{ entry: ShareEntry; removed_members: number }>>('ws.close_entry', { ...ws, entry_id, remove_members }) }
  wsJoinEntry(entry_id: string) { return this.call<Result<EntryJoin>>('ws.join_entry', { entry_id }) }
  wsGetUserState(ws: Ws) { return this.call<Result<{ entries: Record<string, Json>; updated_at: Record<string, string>; revisions: Record<string, number> }>>('ws.get_user_state', ws) }
  /** `expect: { key: revision }` makes a write conditional (D13): a moved revision is a REVISION_CONFLICT. */
  wsSetUserState(ws: Ws, entries: Record<string, Json | null>, expect?: Record<string, number>) { return this.call<Result<{ updated_at: string; revisions: Record<string, number> }>>('ws.set_user_state', { ...ws, entries, ...(expect ? { expect } : {}) }) }
  /** The package the caller bound into its own `exports` bucket; a successful import consumes it. */
  wsImport(pkg: BucketBinding, semantics: 'restore' | 'new', replace: boolean) {
    return this.call<Result<{ workspace_id: string; epoch: string; content_root?: string }>>('ws.import', { bucket_id: pkg.bucket_id, key: pkg.key, semantics, ...(replace ? { replace: true } : {}) })
  }

  // ---- reads
  outline(ws: Ws) { return this.call<Result<{ entities: EntityEnvelope[] }>>('doc.outline', ws) }
  read<C>(ws: Ws, entity_id: string, selector?: Selector) {
    return this.call<ReadResult<C>>('doc.read', { ...ws, entity_id, ...(selector ? { selector } : {}) })
  }
  readMany(ws: Ws, targets: { entity_id: string; selector?: Selector }[]) {
    return this.call<Result<{ results: ReadResult[] }>>('doc.read', { ...ws, targets })
  }
  listAnnotations(ws: Ws, params: ListAnnotationsParams) { return this.call<Result<{ annotations: AnnotationRead[] }>>('doc.list_annotations', { ...ws, ...params }) }
  /** `doc.query { sql }`: one SELECT over the logical tables (核心 API 调整 §3.4). */
  sql(ws: Ws, params: SqlParams) { return this.call<Result<SqlResult>>('doc.query', { ...ws, ...params }) }
  /** `doc.source_query`: the rows of a URL table, queried at its source (filter, sorts, fields, paging). */
  sourceQuery(ws: Ws, params: QueryParams) { return this.call<Result<QueryPage>>('doc.source_query', { ...ws, ...params }) }
  getCollabState(ws: Ws, entity_id: string) { return this.call<Result<CollabState>>('doc.get_collab_state', { ...ws, entity_id }) }
  freshness(ws: Ws, entity_ids: string[]) { return this.call<Result<{ items: FreshnessInfo[]; head_seq: number }>>('doc.freshness', { ...ws, entity_ids }) }
  /** The video a Block shows and what belongs to its moments, of what this caller may read (`media.moments`). */
  mediaMoments(ws: Ws, entity_id: string) { return this.call<Result<MediaMoments>>('media.moments', { ...ws, entity_id }) }
  relations(ws: Ws, entity_id: string) { return this.call<Result<RelationsInfo>>('doc.relations', { ...ws, entity_id }) }
  listVersions(ws: Ws, entity_id: string) { return this.call<Result<{ versions: VersionInfo[]; content_rev: number }>>('doc.list_versions', { ...ws, entity_id }) }
  restoreVersion(ws: Ws, entity_id: string, content_rev: number) { return this.call<Result<{ operations: Operation[]; derived: DerivedRecord | null }>>('doc.restore_version', { ...ws, entity_id, content_rev }) }

  // ---- writes
  /** One Commit whatever its size: a large one is sent in parts (`doc.stage`) and assembled by the service. */
  commit(request: CommitRequest, onPart?: (part: number, total: number) => void) {
    return commitWithParts<CommitResult>((method, params) => this.call(method, params), request as unknown as Record<string, unknown>, { onPart, partBytes: testHooks()?.commitPartBytes })
  }
  prepare(request: CommitRequest) {
    return commitWithParts<PrepareResult>((method, params) => this.call(method, params), request as unknown as Record<string, unknown>, { method: 'doc.prepare' })
  }
  getSubmission(ws: Ws, epoch: string, idempotency_key: string) {
    return this.call<Result<{ status: 'accepted' | 'not_found'; result?: CommitResult }>>('doc.get_submission', { ...ws, epoch, idempotency_key })
  }
  undo(ws: Ws, params: { epoch: string; commit_id: string; idempotency_key: string; session_id: string; mode?: 'all_or_nothing' | 'partial'; plan_digest?: string }) {
    return this.call<CommitResult>('doc.undo', { ...ws, ...params })
  }

  // ---- change stream
  getChanges(ws: Ws, epoch: string, after_seq: number, limit = 200, notifyPrivate = false) {
    return this.call<Result<ChangesPage>>('doc.get_changes', { ...ws, epoch, after_seq, limit,
      ...(notifyPrivate ? { filter: { notify_private: true } } : {}) })
  }
  /** A Range-playable address of an asset (控件机制 TODO G17, H6): media play while they load. */
  assetStreamUrl(ws: Ws, object_id: string) { return this.call<Result<{ url: string }>>('asset.stream_url', { ...ws, object_id }) }
  /** Assets handed to the caller's App session for their renditions (Preview 用途档 TODO 第二期): `repr` by `obj_id`. */
  assetGrantPreview(ws: Ws, object_ids: string[]) {
    return this.call<Result<{ granted: string[]; refused: string[]; holder: boolean }>>('asset.grant_preview', { ...ws, object_ids })
  }
  /** A ticket for one file into a directory (目录控件 TODO §3.2): `endpoint` (below this origin) is where it is sent —
   * an NDM upload, or for a mounted directory (`mode: 'nfs'`) a tus upload at `<endpoint>/nfs`. */
  assetBeginUpload(ws: Ws, params: { entity_id: string; name: string; size: number; media_type?: string; object_id?: string; content?: string; replace?: boolean }) {
    return this.call<Result<{ already: string; object_id?: string } | { ticket: string; endpoint: string; mode: 'ndm' | 'nfs'; max_bytes: number; expires_at: string }>>('asset.begin_upload', { ...ws, ...params })
  }
  assetFinishUpload(ws: Ws, ticket: string, link?: Json) {
    return this.call<Result<{ name: string; already?: string; object_id?: string }>>('asset.finish_upload', { ...ws, ticket, ...(link && { link }) })
  }
  /** The service's clock (控件机制 TODO G16): unix ms when it answered. */
  wsTime() { return this.call<Result<{ server_ms: number }>>('ws.time', {}) }
  /** `after_acl_rev`: wake also once the permissions moved past it (权限需求 R4); the answer carries `acl_rev`. */
  private ratingCursors = new Map<string, number>()
  async waitChanges(ws: Ws, epoch: string, after_seq: number, timeout_ms: number, signal?: AbortSignal, after_acl_rev?: number) {
    const answer = await this.call<Result<{ rating_seq?: number; events?: { type: string; entity_id: string; names: string[] }[]; epoch: string; head_seq: number; timed_out: boolean; show_lock?: ShowLockInfo | null; server_ms?: number; acl_rev?: number }>>('doc.wait_changes', { ...ws, epoch, after_seq, timeout_ms, after_rating: this.ratingCursors.get(ws.workspace_id) ?? 0, ...(after_acl_rev !== undefined ? { after_acl_rev } : {}) }, signal)
    if (answer.ok && answer.rating_seq !== undefined) {
      this.ratingCursors.set(ws.workspace_id, answer.rating_seq)
      for (const event of answer.events ?? []) if (event.type === 'dir.rated' && typeof window !== 'undefined') {
        window.dispatchEvent(new CustomEvent('aiws-dir-rated', { detail: { ...ws, ...event } }))
      }
    }
    return answer
  }

  // ---- packages
  checkpoint(ws: Ws) { return this.call<Result<{ content_root: string; snapshot: string }>>('doc.checkpoint', ws) }
  export(ws: Ws, mode: 'share' | 'personal_backup', self_contained: boolean, include_notes?: boolean) {
    return this.call<Result<ExportResult>>('doc.export', { ...ws, mode, self_contained, ...(include_notes === undefined ? {} : { include_notes }) })
  }

  // ---- printing (打印 TODO T7): one canvas as a print package the caller holds, for `media.page`
  printPackage(params: PrintPackageParams, signal?: AbortSignal) { return this.call<Result<Omit<PrintPackageResult, 'ok'>>>('print.package', { ...params }, signal) }

  // ---- shows (第三期规划 §11.3): the stage's calls; a prompter uses `prompterCall` with the show's token
  showStart(ws: Ws, path_id: string, live: boolean) { return this.call<Result<ShowStart>>('show.start', { ...ws, path_id, live }) }
  showHeartbeat(ws: Ws, show_id: string) { return this.call<Result<{ expires_at: string }>>('show.heartbeat', { ...ws, show_id }) }
  showPublish(ws: Ws, show_id: string, seq: number, state: ShowState) { return this.call<Result<{ seq: number }>>('show.publish', { ...ws, show_id, seq, state }) }
  showCommand(ws: Ws, show_id: string, command: ShowCommand) { return this.call<Result<{ cursor: number; duplicate: boolean }>>('show.command', { ...ws, show_id, command }) }
  showWatch(ws: Ws, show_id: string, params: { after_seq?: number; after_command?: number; timeout_ms?: number }, signal?: AbortSignal) {
    return this.call<Result<ShowWatch>>('show.watch', { ...ws, show_id, ...params }, signal)
  }
  showNotes(ws: Ws, show_id: string) { return this.call<Result<ShowNotes>>('show.notes', { ...ws, show_id }) }
  showEnd(ws: Ws, show_id: string) { return this.call<Result<object>>('show.end', { ...ws, show_id }) }

  // ---- presence and the work log (UI 框架 PRD K2, K3): presence is in memory on the service, never a Commit
  /** Register or renew this window (`conn_id`), on `surface_id`; a guest gives the name it chose. Answers the members. */
  presenceHeartbeat(ws: Ws, conn_id: string, surface_id: string | null, name?: string) {
    return this.call<Result<PresenceList>>('presence.heartbeat', { ...ws, conn_id, ...(surface_id ? { surface_id } : {}), ...(name ? { name } : {}) })
  }
  presenceLeave(ws: Ws, conn_id: string) { return this.call<Result<{ removed: boolean }>>('presence.leave', { ...ws, conn_id }) }
  presenceList(ws: Ws) { return this.call<Result<PresenceList>>('presence.list', ws) }
  mapLocations(ws: Ws, entity_id: string) { return this.call<Result<MapLocations>>('map.locations', { ...ws, entity_id }) }
  setMapLocation(ws: Ws, entity_id: string, location: MapLocation | null) {
    return this.call<Result<MapLocations>>('map.set_location', { ...ws, entity_id, location })
  }
  /** The point a Google Maps link names, or null when the link does not say. */
  mapResolveLink(url: string) { return this.call<Result<{ geo: { lat: number; lon: number } | null }>>('map.resolve_link', { url }) }
  /** The timeline, newest first: entries older than `before` (the previous page's `next_before`). */
  workLog(ws: Ws, params: { before?: string | null; limit?: number; filter?: WorkLogFilter } = {}) {
    return this.call<Result<WorkLogPage>>('ws.work_log', { ...ws, ...(params.before ? { before: params.before } : {}), ...(params.limit ? { limit: params.limit } : {}), ...(params.filter ? { filter: params.filter } : {}) })
  }

  // ---- offline replica (design §6.2)
  replicaBootstrap(ws: Ws) {
    return this.call<Result<{ replica_id: string; epoch: string; head_seq: number; principal: string; prepared_at: string; download: BucketDownload }>>('replica.bootstrap', ws)
  }

  // ---- assets: uploaded through NDM, then taken over into the Workspace owner's `assets` bucket
  /** `aspect` (`W:H`): a generated picture more than 5% off it comes back as its centred crop, `original` naming it. */
  assetImportObject(ws: Ws, source: { obj_id: string; aspect?: string } | BucketBinding) {
    return this.call<Result<StagedAsset>>('asset.import_object', { ...ws, ...source })
  }

  // ---- processing runs other than a wish's (a data source's refresh)
  procStart(ws: Ws, program: string, params: Record<string, Json>, idempotency_key: string) {
    return this.call<Result<RunView>>('proc.start', { ...ws, program, params, idempotency_key })
  }
  procGet(ws: Ws, run_id: string) { return this.call<Result<RunView>>('proc.get', { ...ws, run_id }) }
  procCancel(ws: Ws, run_id: string) { return this.call<Result<{ state: string; already_applied: boolean; commit_id?: string }>>('proc.cancel', { ...ws, run_id }) }

  // ---- wish runs (wish.xllm@1, 许愿格 §13.1): a stage writes its product when it ends; a record of it can be rolled back
  wishStart(ws: Ws, program: string, params: Record<string, Json>, idempotency_key: string) {
    return this.call<Result<WishRunView>>('proc.start', { ...ws, program, params, idempotency_key })
  }
  wishGet(ws: Ws, run_id: string) { return this.call<Result<WishRunView>>('proc.get', { ...ws, run_id }) }
  wishList(ws: Ws, wish_id: string, limit: number) { return this.call<Result<{ runs: WishRunView[] }>>('proc.list', { ...ws, wish_id, limit }) }
  procRollback(ws: Ws, run_id: string, confirm: boolean, session_id: string) {
    return this.call<Result<WishRollbackResult>>('proc.rollback', { ...ws, run_id, ...(confirm ? { confirm: true } : {}), session_id })
  }

  // ---- the executor protocol of a run outside the service (内核架构改进 T3-2, T3-4)
  procClaim(ws: Ws, run_id: string, claim_token: string, executor: Json) { return this.call<Result<WishClaim>>('proc.claim', { ...ws, run_id, claim_token, executor }) }
  procHeartbeat(ws: Ws, run_id: string, attempt: number, progress?: Json) { return this.call<Result<{ lease_until: string }>>('proc.heartbeat', { ...ws, run_id, attempt, ...(progress ? { progress } : {}) }) }
  procReport(ws: Ws, run_id: string, attempt: number, body: Record<string, Json>) { return this.call<Result<WishRunView>>('proc.report', { ...ws, run_id, attempt, ...body }) }
  procTool(ws: Ws, run_id: string, attempt: number, name: string, args: Json) { return this.call<Result<WishToolAnswer>>('proc.tool', { ...ws, run_id, attempt, name, args }) }
  procProgram(ws: Ws, run_id: string, attempt: number, body: { source: string; results: Json | null; log: string; files: Json }) { return this.call<Result<WishToolAnswer>>('proc.program', { ...ws, run_id, attempt, ...body }) }
  procFiles(ws: Ws, run_id: string, attempt: number) { return this.call<Result<WishStageFiles>>('proc.files', { ...ws, run_id, attempt }) }

  // ---- write locks
  lockAcquire(ws: Ws, entity_ids: string[], session_id: string) {
    return this.call<Result<{ locks: { entity_id: string; lock_id: string; expires_at: string }[] }>>('lock.acquire', { ...ws, entity_ids, session_id })
  }
  lockRenew(ws: Ws, lock_ids: string[]) {
    return this.call<Result<{ locks: { entity_id: string; lock_id: string; expires_at: string }[] }>>('lock.renew', { ...ws, lock_ids })
  }
  lockRelease(ws: Ws, lock_ids: string[]) { return this.call<Result<object>>('lock.release', { ...ws, lock_ids }) }
  lockBreak(ws: Ws, entity_id: string) { return this.call<Result<object>>('lock.break', { ...ws, entity_id }) }
  lockList(ws: Ws) { return this.call<Result<{ locks: LockInfo[] }>>('lock.list', ws) }
}

/** Unwrap `{ ok: true, ... }`; a business error becomes a thrown ServiceFailure the UI can display. */
export class ServiceFailure extends Error {
  readonly code: string
  readonly subCode?: string
  readonly data?: Record<string, unknown>
  readonly retryable: boolean
  /** Why access was refused (D-4), when it was: the reason and who can change it. */
  readonly denial: AccessDenial | null
  constructor(error: { code: string; detail?: string; sub_code?: string; data?: Record<string, unknown>; retryable?: boolean; denial?: unknown }) {
    super(`${error.code}${error.sub_code ? `/${error.sub_code}` : ''}${error.detail ? `: ${error.detail}` : ''}`)
    this.name = 'ServiceFailure'
    this.code = error.code
    this.subCode = error.sub_code
    this.data = error.data
    this.retryable = error.retryable ?? false
    this.denial = parseAccessDenial(error.denial)
  }
}

export function unwrap<T>(result: Result<T>): { ok: true } & T {
  if (result && result.ok) return result
  throw new ServiceFailure(result?.error ?? { code: 'UNKNOWN', detail: 'malformed response' })
}
