/* Wire types of the aiworkspace service (see src/frame/aiworkspace/README.md and the detailed design §2–§5).
 * Only what the Desktop app reads is typed; unknown keys are preserved as `unknown`. */

import type { StoredPlacement } from '@controls/placement'
import type { OnBindStep, OnInitStep } from 'buckyos'
import type { ContentSelector } from 'buckyos/content'
import type { Composition } from '@controls/composite'

export const PROTOCOL_VERSION = '1.5'

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }

export type Capability = 'read' | 'append' | 'update' | 'delete' | 'structure' | 'comment' | 'export' | 'manage' | 'run'

export interface ServiceError {
  code: string
  retryable?: boolean
  detail?: string
  sub_code?: string
  data?: Record<string, unknown>
  /** An access refusal's D-4 denial (`AccessDenial` of the WebSDK), validated by ServiceFailure. */
  denial?: unknown
}

/** `{ ok: true, ... } | { ok: false, error }` — every non-commit method. */
export type Result<T> = ({ ok: true } & T) | { ok: false; error: ServiceError }

export interface WorkspaceSummary {
  workspace_id: string
  title: string
  epoch: string
  head_seq: number
  capabilities: Capability[]
  /** The caller has the Workspace owner's effective access. */
  owner?: boolean
}

export interface ClonedFrom {
  workspace_id: string
  snapshot: string
}

/** One card of the home page (`ws.list`, UI 框架 PRD §9.2, K6). The caller's role follows from `capabilities`
 * (`roleOf` in state/settings.ts). */
export interface WorkspaceListItem extends WorkspaceSummary {
  zone_host?: string
  owner_avatar?: string | null
  cover_preview?: string | null
  name?: string
  /** Who owns it (a principal). */
  owner_principal?: string | null
  /** The last accepted Commit (else the creation), UTC `YYYY-MM-DDTHH:MM:SS.mmmZ`. */
  updated_at?: string | null
  /** When the caller last opened it (a Workspace session started, `ws.get_info { record_open }`), or null. */
  opened_at?: string | null
  /** Reachable without being named: `anonymous` (anonymous access with something granted to `@guest`) or `published` by path. */
  public?: boolean
  anonymous?: boolean
  published?: boolean
  /** Live presentation sessions of it as courseware. */
  live_sessions?: number
  /** The card's cover (the Workspace's settings, Q37), or null: the card draws its placeholder. */
  tags?: string[]
  cover?: HomeCover | null
  /** What can be shared with it from another App of the device: the entries the caller may add to. */
  share_targets?: ShareTarget[]
}

/** A home card's cover (UI 框架 PRD §9.2, Q37): the picture the Workspace's managers chose in its settings (a public
 * class: its courseware's). The bytes are the asset route's, `asset/<workspace_id>/<object_id>`. */
export interface HomeCover { workspace_id: string; object_id: string; media_type: string }

/** The Workspace's cover as its settings hold it (`config.cover` on the root): an uploaded picture, its media type and
 * size from the verified bytes. */
export type WorkspaceCover = { object_id: string; media_type: string; size: number }

/** What the Workspace takes when its user shares something with BuckyOS from another App (`config.share_targets` on the
 * root, at most 8). `fields` (a table's): each field's value as a JSON Pointer into the shared item, or a constant. */
export type ShareTarget = { id: string; title: string; selectors: ContentSelector[]; to: 'table' | 'directory'; target: { entity_id: string }; fields?: Record<string, string | { const: null | boolean | number | string }> }

/** The Workspace's shared settings (UI 框架 PRD §4.6, K4): the root's `config`, read in `ws.get_info`, written by
 * `manage`. The keys are the client's — `toolbar` is the shared toolbar layer of the Workspace, `fonts` the families a
 * print maps `sans` / `serif` / `mono` to (打印 TODO Q17, read through `@print/fonts` `readFontSettings`) — but
 * `cover`, which the service checks (an uploaded picture, Q37). */
export interface WorkspaceSettings { tags?: string[]; default_surface?: string; toolbar?: Json; cover?: WorkspaceCover; fonts?: Record<string, string>; [key: string]: Json | undefined }

/** The caller's own preferences across Workspaces (`user.get_prefs` / `user.set_prefs`, K4): top-level keys merge. */
export interface UserPrefsRead { prefs: Record<string, Json>; revision: number; updated_at: string | null }

export interface WorkspaceInfo extends WorkspaceSummary {
  did?: string | null
  footprint_version?: number
  postcard_version?: number
  order_version?: number
  format_version: string
  protocol_version: string
  head_commit_id: string | null
  cloned_from: ClonedFrom | null
  /** The template of a library package this Workspace was created from (M18; it does not follow later versions). */
  from_template?: { pkg_id: string; template_id: string; version: string } | null
  /** Made from a scene template: the schema of its data and the ObjId of the instance it keeps. */
  template_data?: { schema: string; obj_id: string } | null
  /** The show presenting this Workspace (第三期规划 §8.1): document writes are closed until it ends. */
  show_lock?: ShowLockInfo | null
  /** `show` for the temporary clone of a show (§8.3). */
  purpose?: string | null
  /** Who the service takes the caller for (a guest of a public link only learns its principal here). */
  principal?: string
  /** Where wish runs execute by default (内核架构改进 D14; 浏览器优先): this browser or the viewer's own Agent. */
  wish_execution?: { default: WishExecutionMode }
  /** The Workspace's own origin for publication links (D21), `null` when the deployment has no host. */
  public_base?: string | null
  /** Bytes this Workspace's Sources fetched (D24). */
  traffic?: number
  /** The permissions' revision (权限需求 R4): it moves with every entry, group, member, anonymous or binding change. */
  acl_rev?: number
  /** Anonymous access is on: `@guest` exists here (§4.2). */
  anonymous?: boolean
  /** Who the caller is judged as (an Agent nobody configured here: its owner, R16). */
  judged_as?: string
  /** The Workspace's shared settings (the root's `config`, K4) and the version a conditional write expects. */
  settings?: WorkspaceSettings
  settings_rev?: number
}

/** Where a sourced entity's content comes from (内核架构改进 D12); such an entity is read-only for people and Blocks. */
export interface EntitySource {
  kind: 'url' | 'workspace' | 'session' | 'zone' | 'builtin'
  provider?: 'contacts' | null
  mode: 'live' | 'fixed'
  /** A session feed (第四期规划 §5.3): which of the seven. */
  feed?: SessionFeed | null
  url?: string | null
  workspace_id?: string | null
  entity_id?: string | null
  zone?: string | null
  refresh?: { interval_s: number } | null
  auth_mode?: 'none' | 'hosted'
}

/** The feeds of a presentation session (第四期规划 §5.3, Q19): Tables a Block binds to, written by the session. */
export type SessionFeed = 'participants' | 'stage' | 'tasks' | 'my_responses' | 'responses' | 'results' | 'reactions'

/** A published data entity (D26): its link is the URL projection of the reference. */
export interface Publication { entity_id: string; name: string; path: string; url?: string; reference: Reference; published_at: string; published_by: string; referrers: number; current?: boolean }
export interface Referrer { referrer: { zone?: string | null; workspace_id?: string; entity_id?: string | null; principal?: string | null }; registered_at: string }

/** Where a wish run executes (内核架构改进 §9, D14; 浏览器优先): this browser, or the starter's own Agent (2026-11-16). */
export type WishExecutionMode = 'local' | 'hosted'
export type WishRunMode = WishExecutionMode | 'delegated'

/** Whose AICC a run uses: the starter's own, wherever it executes. */
export type WishAiccMode = 'current_user'
/** Whose AICC a run uses, fixed when it was accepted: `user_id` pays, `operator_id` started it. */
export interface WishRunAicc { mode: WishAiccMode; user_id: string; operator_id?: string }

export interface ShowLockInfo { show_id: string; presenter: string; started_at: string }

export type TypeId =
  | 'buckyos.container'
  | 'buckyos.record'
  | 'buckyos.richtext'
  | 'buckyos.table-source'
  | 'buckyos.cell'
  | 'buckyos.asset-ref'
  | 'buckyos.dir'
  | 'buckyos.annotation'
  | 'buckyos.wish'
  | 'buckyos.block-def'
  | 'buckyos.viewport'
  | 'buckyos.show-path'

/** Fixed ids of the two trees (phase two §4): data tree root, Surface collection, canvas content area. */
export const ROOT_ID = 'root'
export const DATA_ID = 'data'
export const SURFACES_ID = 'surfaces'
export const CANVAS_CONTENT_ID = 'canvas-content'
/** The system folder of presentation paths and Viewports (第三期规划 §6.2). */
export const SHOWS_ID = 'shows'
export const SYSTEM_IDS: ReadonlySet<string> = new Set([ROOT_ID, DATA_ID, SURFACES_ID, CANVAS_CONTENT_ID, SHOWS_ID])

/** Free-layout placement relative to the parent container; stacking order is the sibling `order_key`. */
/** `rotation`: degrees clockwise about the centre, `[0, 360)`, absent = 0 (标准对象的交互改进 §7.1). */
export interface Placement { x: number; y: number; w: number; h: number; rotation?: number }
/** A placement as stored (脑图方案 §5.1): inside a control a component may be `"auto"`, computed when shown. Read laid-out
 * rectangles for geometry; only a Block outside any control has a plain `Placement`. */
export type { StoredPlacement, Axis } from '@controls/placement'

/** Container kinds of phase two: `folder` (data tree), `surface`, `group` (BlockTree); `root` / `data` / `surfaces` are system nodes;
 * a Block-control's kind is its control id (`mindmap`, 脑图方案 §6.2). */
export type ContainerKind = 'root' | 'data' | 'surfaces' | 'folder' | 'surface' | 'group' | 'mindmap' | 'sticky-note-wall'

/** Generation dependency record of a result entity (phase two §7.3). */
export interface DerivedInput {
  entity_id: string
  selector?: Selector
  version: { mode: 'follow' | 'fixed'; rev?: number; hash?: string }
  label?: string
}
export interface DerivedRecord {
  wish_id: string
  run_id: string
  executor: string
  inputs: DerivedInput[]
  generated_rev: number
  at?: string
  output_mode?: 'overwrite' | 'new'
  group?: string
  stale_at_import?: boolean
  /** The user kept their manual version against a later run: it stands for that run's inputs. */
  kept_manual?: boolean
  config_digest?: string
  result_key?: string
  approach?: 'program' | 'direct'
  program_digest?: string
  model_judgment?: boolean
  external_data?: boolean
  mode?: 'code' | 'run'
}

export interface LockHolder {
  principal: string
  session_id?: string
  acquired_at?: string
  expires_at?: string
  lock_id?: string
}

export interface EntityEnvelope {
  created_seq?: number
  created_by?: string
  created_at?: number | null
  resolution_by?: string
  resolution_at?: number
  entity_id: string
  type_id: TypeId | string
  schema_version: number
  name: string | null
  title?: string | null
  kind?: ContainerKind | string
  layout?: { mode: 'flow' | 'free' | 'tree' } | null
  /** A control's attributes, or the appearance used to lay out and draw a label or mindnode. */
  config?: Record<string, Json> | null
  /** A data control's or a composite's bound data, by binding name: one id, or a list for a `many` binding (控件机制 TODO
   * G2; 控件 on_bind TODO Q2). */
  bindings?: Record<string, string | string[]> | null
  binding_selectors?: Record<string, Selector>
  /** The business schema an entity follows (`buckyos.todo@1`, `buckyos.calendar@1`). */
  schema_id?: string | null
  /** Folders: `canvas_content` (the area), `surface_content` (one Surface's folder) or `shows` (presentation paths). */
  system?: 'canvas_content' | 'surface_content' | 'shows' | null
  /** A content folder's Surface; a Surface's content folder. */
  surface_id?: string | null
  content_folder_id?: string | null
  /** A Surface's preset icon id (UI improvement §5.1); absent means the default of its layout. */
  icon?: string | null
  /** A canvas its members took out of the canvas navigation (`config.unlisted`): links, search and "show all" open it. */
  unlisted?: boolean | null
  /** A Block or group the user locked (标准对象的交互改进 §7.2): the client does not move, resize or delete it. */
  locked?: boolean | null
  /** A connector's geometry keys as the outline projects them (连接线实现方案 §9.2; `config` is not projected). */
  connector?: ConnectorProjection | null
  /** An ink segment's logical stroke (手写笔 TODO D0): the segments of one stroke act as one. */
  ink_stroke?: string | null
  parent_id?: string
  order_key?: string
  /** A path node of the outline: the caller cannot read it and sees it only because something below it is readable
   * (UI 框架 PRD §4.1.1). It has only its id, type, a container's kind, parent and order; `OutlineModel` keeps it out of
   * `get`, `all` and `childrenOf` — the trees reach it through `node` and `treeChildrenOf`. */
  path_only?: boolean
  placement?: StoredPlacement
  scope: string
  deleted: boolean
  content_rev: number
  meta_rev: number
  life_rev: number
  struct_rev?: number
  write_policy: 'open' | 'lock_required'
  lock_holder?: LockHolder | null
  capabilities: Capability[]
  degraded?: string
  derived?: DerivedRecord | null
  /** Cells (outline only). */
  view_type?: string | null
  view_version?: number | null
  source_id?: string | null
  def_id?: string | null
  /** A Block's role name inside its control (R22) and a mind map node's layout hints (`config.side`, `config.branch_color`). */
  slot?: string | null
  side?: 'left' | 'right' | null
  branch_color?: string | null
  /** Wishes / definitions / annotations / assets (outline only). */
  executor?: string | null
  /** Set on a sourced entity (D12). */
  source?: EntitySource | null
  output_mode?: string | null
  def_kind?: string | null
  /** A control definition's identity `<author_did>#<name>`, manifest version, build revision, package and source
   * snapshot directory (扩展控件 P0; outline only). */
  ident?: string | null
  manifest_version?: number | null
  def_version?: number | null
  provenance_pkg?: string | null
  source_dir_id?: string | null
  /** The identities a definition builds on, a composite's composition and its config defaults (扩展控件 P1). */
  deps?: string[] | null
  composition?: Composition | null
  config_defaults?: Record<string, Json> | null
  /** A composite definition's declared actions (manifest 4, 控件机制 TODO H2). */
  def_actions?: Json[] | null
  /** The events a definition declares and the events an instance binds (扩展控件 P2; outline only). */
  def_events?: string[] | null
  on_events?: string[] | null
  target_id?: string | null
  annotation_kind?: string | null
  media_type?: string | null
  /** A Block that may be operated on stage (`presentation.live`, 第三期规划 §10.2; outline only). */
  live?: boolean | null
  /** A Viewport's navigation point (outline only, §5.1). */
  viewport?: { surface_id: string | null; center: { x: number; y: number } | null; zoom: number | null } | null
  /** A presentation path (outline only, §6.1): its purpose, stage size and number of steps. */
  show_path?: { purpose: ShowPurpose | null; stage: StageSize | null; steps: number } | null
}

// ---- presentation (第三期规划 §4–§6)

export type ShowPurpose = 'presentation' | 'guide'
export interface StageSize { w: number; h: number }
export type StepTransition = 'auto' | 'fly' | 'fade' | 'cut'
/** One step of a presentation path: a Frame or a Viewport, referenced, never copied. */
export interface ShowStep {
  id: string
  target: { kind: 'frame' | 'viewport'; entity_id: string }
  title?: string
  enabled?: boolean
  transition?: StepTransition
  /** Cells hidden while this step is shown (shows only). */
  hide?: string[]
}
export interface ShowPathPayload { title?: string; purpose: ShowPurpose; stage: StageSize; background?: string; steps: ShowStep[] }
export interface ViewportPayload { title?: string; surface_ref: { entity_id: string }; center: { x: number; y: number }; zoom: number; notes?: string; caption?: string }
/** A Cell's `presentation`: `live` on any Block; the rest on a Frame. */
export interface PresentationProps { live?: boolean; background?: string; notes?: string; caption?: string }

export interface Selector {
  kind: string
  cell_id?: string
  filter?: FilterNode | null
  tree?: boolean
  sorts?: SortSpec[]
  params?: Record<string, Json>
  surface_id?: string
  record_id?: string
  field_id?: string
  block_id?: string
  key?: string
}

export interface Reference {
  entity_id: string
  version?: { mode: string }
  selector?: Selector
  workspace_id?: string
}

export type FieldType = 'text' | 'number' | 'decimal' | 'date' | 'datetime' | 'boolean' | 'select' | 'multi_select' | 'object_ref' | 'person' | 'currency' | 'json'

/** `color` (`#rrggbb` or a theme colour) and `icon` (a built-in name, or an image of the Workspace): how the option
 * looks wherever the table is shown (待办与日历 TODO T2). */
export interface OptionDef { option_id: string; label: string; color?: string; icon?: string | { entity_id: string } }

/** `record`: a record of `ref_table` (树形表格 TODO H1: a tree's parent field refers to its own table). */
export type ReferencePurpose = 'image' | 'canvas' | 'record'

/** A table's tree declaration (树形表格 TODO H1). */
export interface TreeDecl { parent_field: string; order_field?: string }
/** Where a row sits in the tree a view shows (`context`: an ancestor shown only as the path of a match). */
export interface RowTree { depth: number; has_children: boolean; context?: boolean }
/** A table's base date as its reader has it (待办与日历 TODO R2): `date: null` — declared, not known. */
export interface TableBase { date: string | null; tz?: string; name?: string }
export interface BaseDateDecl { date?: string | null; ref?: Reference; name?: string; tz?: string }

export interface FieldDef {
  ref_purpose?: ReferencePurpose
  /** With `ref_purpose: 'record'`: the table whose records the field refers to. */
  ref_table?: string
  /** A `person` field that holds several people. */
  multiple?: boolean
  target_types?: string[]
  field_id: string
  name: string
  type: FieldType
  required?: boolean
  nullable?: boolean
  unique?: boolean
  scale?: number
  options?: OptionDef[]
  /** A currency field's default currency (ISO 4217); its values are `{ amount, currency }`. */
  currency?: string
  description?: string
  maintained_by?: 'human' | 'program'
  order_key?: string
  /** A text field the service fills with the submitter (one per table; each person writes only their own record, G20). */
  submitter?: boolean
  once?: boolean
  /** A `multi_select` holds at most this many options (G20). */
  max_items?: number
  /** What a new record holds when its insert does not give this field (UI 框架 PRD §7.3); the service fills it in. */
  default?: Json
  def_rev: number
  type_rev: number
  values_rev: number
}

/** A table's view part (Table 内核与扩展 TODO P0.1): the tables it reads (`tables`: alias → table, with the columns it
 * names: column → field), and either columns computed per record of its own (`columns`: field → SQL expression over `self` and the
 * aliases) or — a table without records of its own, `data_mode: "view"` — the SELECT that gives its rows (`sql`, with
 * `row_key`: the result columns that identify a row). `options`: the select field of a bound table whose options a
 * computed select column shows. */
export interface TableViewPart {
  tables?: Record<string, { entity_id: string; columns?: Record<string, string> }>
  columns?: Record<string, string>
  sql?: string
  row_key?: string[]
  options?: Record<string, { table: string; field_id: string }>
}

export interface TableSourceContent {
  fields: FieldDef[]
  key_revs: Record<string, number>
  members_rev: number
  /** `data_mode`: `embedded` (records of its own; the default), `url_query` (rows at a data source) or `view` (rows are
   * the result of `view.sql`: read-only). */
  payload: { title_field_id?: string; description?: string; data_mode?: string; tree?: TreeDecl; base_date?: BaseDateDecl; view?: TableViewPart; config?: Record<string, Json> }
  record_count: number
  /** Present when the table declares a base date. */
  base?: TableBase
}

export interface Diagnostic { key: string; code: string; field_id?: string; option_id?: string }

export type FilterNode =
  | { op: 'and' | 'or'; args: FilterNode[]; when?: { $param: string } }
  | { op: 'not'; arg: FilterNode }
  | { op: 'cmp'; field_id: string; operator: string; value?: Json }

export interface SortSpec { field_id: string; direction: 'asc' | 'desc' }

export type BlockSnapshot = { object_id: string; media_type: string; size: number }

/** The connector keys of a Cell with `view.type = connector` (连接线实现方案 §4.2). */
export interface ConnectorProjection {
  start: ConnectorEnd | null
  end: ConnectorEnd | null
  flip?: { h?: boolean; v?: boolean }
  route?: 'straight' | 'elbow' | 'curve'
  controls?: { u: number; v: number; dx?: number; dy?: number }[]
  label?: { t: number; offset?: number }
}
export interface ConnectorEnd { entity_id: string; anchor: { kind: 'named'; id: string } }

export type RowOrder = Record<string, string>

export interface CellPayload {
  /** Absent on a pure UI Block (frame, shape…). */
  source_ref?: Reference
  /** Renderer id and version (D6: the backend checks the format only; the registry decides support). */
  view: { type: string; version?: number }
  row_order?: RowOrder
  title?: string
  fields?: { field_id: string; width?: number }[]
  filter?: FilterNode | null
  sorts?: SortSpec[]
  group?: { field_id: string } | null
  /** `false`: a tree table is listed flat in this view (树形表格 TODO H4). */
  tree?: boolean
  options?: Record<string, Json>
  /** Renderer configuration (≤ 64 KiB). */
  config?: Record<string, Json> & { snapshot?: BlockSnapshot }
  /** A Block definition entity this Block uses (blocks its deletion). */
  def_ref?: Reference
  /** Named data bindings (`aiws` v2): `source_ref` is the binding called `source`. */
  bindings?: Record<string, { entity_id: string; selector?: Selector }>
  /** What a control instance does when its definition raises an event (扩展控件 P2, Q26). */
  on?: EventBindings
  /** Connector keys (only with `view.type = connector`). */
  start?: ConnectorEnd | null
  end?: ConnectorEnd | null
  flip?: ConnectorProjection['flip']
  route?: ConnectorProjection['route']
  controls?: ConnectorProjection['controls']
  label?: ConnectorProjection['label']
  /** Presentation properties (第三期规划 §4.1, §10.2). */
  presentation?: PresentationProps
  /** A Block's role name inside its control (R22). */
  slot?: string
}

export type WishExecutor = 'xllm' | 'agent-work-session'
/** A wish input: what is read (`entity`, a saved table view, a table query) and the stable name programs use (许愿格 §4.1). */
export interface WishInput { entity_id: string; selector?: Selector; version?: { mode: 'follow' | 'fixed'; rev?: number; hash?: string }; label?: string; name?: string; appended_by?: string }
export type WishResultType = 'richtext' | 'record' | 'table' | 'table_columns' | 'table_rows' | 'image' | 'asset' | 'html' | 'video' | 'control'
export interface WishView { renderer: string; config?: Record<string, Json>; title?: string; size?: { w: number; h: number } }
export interface WishContractResult { name: string; type: WishResultType; title?: string; approach: 'program' | 'direct'; key?: string[]; target?: string; views?: WishView[]; description?: string; fields?: string[] }
/** An acceptance check (许愿格交互升级 D2): the analysis gives a program check its level — `error` fails the run, `warning`
 * is written in front of the run's record; a review check may go without one. */
export interface WishCheckDef { id: string; kind: 'program' | 'review'; level?: 'error' | 'warning'; text: string }
export interface WishBlocker { code: string; message: string; input_label?: string; candidates?: string[] }
/** `wish.analysis.v3` as persisted (handles already bound to ids; `basis.digest` computed by the core); only a ready
 * analysis is written (an analysis that misses inputs fails, 许愿格交互升级 §3.3). */
export interface WishAnalysis {
  schema_version: 'wish.analysis.v3'
  status: 'ready'
  prompt: string
  context_prompt: string
  output_contract: { results: WishContractResult[]; placement?: string; dynamic?: boolean }
  checks: WishCheckDef[]
  blockers: WishBlocker[]
  warnings: string[]
  basis?: { digest?: string; reads?: DerivedInput[] }
  run_id?: string
  at?: string
  executor?: string
  summary?: string
}
export interface WishRefinement { text: string; at?: string; run_id?: string }
/** `agent`: no macro — a run is done by an Agent (or the model in this browser) from the request; `manifest.results` names
 * the rows it may write. */
export interface WishProgram { language: 'js' | 'agent'; api_version: number; source?: string; digest: string; manifest?: Json; produces: string[]; run_id?: string; edited_by?: string }
export interface WishResultBinding { type: WishResultType; entity_id: string; approach?: 'program' | 'direct'; title?: string; cells?: string[]; key?: string[]; fields?: Record<string, string>; def_id?: string; target?: string }
export interface WishCheckSummary { passed: number; failed: number; not_run: number; review: number; items: { id: string; kind: string; status: string; text: string }[] }
export interface WishLastRun {
  run_id: string
  state: 'succeeded' | 'failed' | 'cancelled'
  at?: string
  seq?: number
  mode?: 'code' | 'run'
  executor?: string
  read_set?: DerivedInput[]
  produced?: string[]
  /** Results of the previous group that were not generated this time (not deleted, §10.2). */
  missing?: string[]
  group?: string
  config_digest?: string
  program_digest?: string
  checks?: WishCheckSummary
  result_bindings?: { group?: string; folder?: string; results: Record<string, WishResultBinding> }
  error?: string
}

/** What a stage's model loop or a macro's AI calls used (许愿格交互升级 §2.9): the model actually answering, tokens in and
 * out, calls. */
export interface WishUsage { model?: string; input_tokens?: number; output_tokens?: number; calls?: number }
export type WishRecordAction = 'analyze' | 'code' | 'repair' | 'run' | 'rollback'
/** One entry of a wish's history (许愿格交互升级 §2.2, §3.4): one stage run, or one rollback. Small facts inline, the large
 * contents (the request, the task contract, the macro, its log) as asset objects of the Workspace; the text a reader
 * sees is made from these in the reader's language (`ui/wish/records.ts`). Written by the service only. */
/** A warning the service gives a run record, coded (许愿格交互升级 §2.2); see `warningText`. */
export interface WishRecordNotice { code: string; [param: string]: Json }
export type WishRecordWarning = string | WishRecordNotice

export interface WishRecord {
  /** The run id of a stage run; `rb_…` for a rollback. */
  id: string
  stage: WishStage
  action: WishRecordAction
  ok: boolean
  /** When the run started (its `created_at`). */
  at: string
  ended_at: string
  duration_ms: number
  by: string
  aicc?: { mode: WishAiccMode; user_id: string }
  /** Running: only when the macro used AI. */
  usage?: WishUsage
  /** `last_trial_error` / `said`: a coding that stopped without `finish` (`CODING_UNFINISHED`) — why its last trial run failed, and
   * what the model said when it stopped. */
  error?: { code: string; sub_code?: string; detail?: string; missing_inputs?: { label?: string; message: string; candidates?: string[]; wanted?: ExternalDataWanted }[]; last_trial_error?: string; said?: string }
  /** The important ones first: failed warning checks, overwritten manual edits, deleted rows and fields, the model's warnings.
   * The service's own are coded (`{ code, …params }`, said in the reader's language); the model's are its text. */
  warnings: WishRecordWarning[]
  checks?: { id: string; kind: 'program' | 'review'; level?: 'error' | 'warning'; status: 'passed' | 'failed' | 'not_run' | 'review'; text: string }[]
  /** The material of the summary: analyze `{ text?, results, checks }`, code `{ text?, trial: { results, checks_passed,
   * checks_total } }`, run `{ created, updated }`, rollback `{ of }`. */
  summary: {
    text?: string
    results?: number
    checks?: number
    trial?: { results?: number; checks_passed?: number; checks_total?: number }
    created?: number
    updated?: number
    of?: string
    [key: string]: Json | undefined
  }
  basis: { analysis?: string; program?: string; program_record?: string }
  inputs: { entity_id: string; name?: string; label?: string; version?: { rev?: number; hash?: string } }[]
  outputs: {
    analysis?: { results: number; checks: number }
    program?: { digest: string; ai: boolean }
    results?: { name: string; title?: string; type: WishResultType; entity_id: string; cells?: string[]; action: 'create' | 'update' }[]
  }
  /** Asset objects: the request as it was, the task contract (`{ analysis, inputs }`), the program value and its source, the
   * macro's log (readable with `update` on the wish only). */
  objects: { prompt?: string; analysis?: string; program?: string; source?: string; log?: string }
  commit_id?: string
  /** On a record that was rolled back. */
  rolled_back?: { id: string; by: string; at: string }
  /** On a rollback: the record it rolled back. */
  rollback_of?: string
}
/** A wish's history (§2.2): each stage's records newest first (at most 20 each), and how many times a run built results. */
export interface WishHistory { analyze: WishRecord[]; code: WishRecord[]; run: WishRecord[]; results_count: number }

export interface WishPayload {
  title?: string
  prompt: string
  knowledge?: string
  refinements?: WishRefinement[]
  analysis?: WishAnalysis
  inputs?: WishInput[]
  executor: WishExecutor
  output?: { container_id?: string; surface_id?: string; name: string; type?: string }
  output_mode?: 'overwrite' | 'new'
  executor_config?: Record<string, Json>
  program?: WishProgram
  last_run?: WishLastRun
  history?: WishHistory
}

// ---- wish runs on the service (proc.* with wish.xllm@1)

/** The three stages of a wish (AI Native 第一期 §2.1): the task contract, the macro (coding and its trial run), running the macro. */
export type WishStage = 'analyze' | 'code' | 'run'
/** A stage writes its product itself when it ends (许愿格交互升级 §3.3): nothing waits for a confirmation. */
export type WishRunState = 'queued' | 'snapshotting' | 'running' | 'validating' | 'applying' | 'succeeded' | 'failed' | 'cancelled' | 'interrupted'
export interface WishRunProgress {
  phase?: string
  activity?: string
  tool_calls?: number
  program_runs?: number
  waiting_model?: boolean
  model?: string
  last_tool?: string
  last_command?: string
  llm_map?: { calls: number; cached: number; items: number }
  warning?: string
}
export interface WishRunView {
  run_id: string
  program: 'wish.xllm@1'
  state: WishRunState
  stage: WishStage
  wish_id: string
  params: Record<string, Json>
  created_at: string
  updated_at: string
  warnings?: Json
  error?: (ServiceError & { data?: Json }) | null
  usage?: WishUsage | null
  progress?: WishRunProgress | null
  /** The stage's commit, once it ended and wrote (into the undo stack of the window that started it). */
  applied?: { status: 'accepted'; commit: CommitResult }
  /** The record this run wrote into the wish's history. */
  record?: WishRecord | null
  parent_run_id?: string | null
  feedback?: string | null
  program_log?: string | null
  aicc?: WishRunAicc | null
  /** The execution context the run bound (§9.6). */
  context?: Record<string, Json> | null
  /** Hosted runs: how the starter's Agent was reached; its goal and detail only for the starter and the Workspace's managers. */
  dispatch?: { status: string; at?: string; agent_id?: string; detail?: string } | null
  execution?: { mode: WishRunMode; attempt: number; lease_until?: string | null; executor?: Json }
  delegation?: CommandRunDelegation | null
  cancel?: { at: string; by?: string; reason?: { code?: string; detail?: string } } | null
  retry_write?: boolean
  steps?: CommandRunStep[]
  trial_results?: Json
  /** Once, to the browser that started a local run: what claims it. */
  claim_token?: string
}
export interface CommandRunDelegation { release_id: string; version: number; level?: number; agent_id?: string; commands?: MacroCommand[]; runtime?: AgentMachine | null; trial?: boolean; scheduled?: number }
/** One command a run started. The command line, the folder, the output and the paths are for the workspace's managers. */
export interface CommandRunStep {
  seq: number
  kind: 'command'
  /** The machine (`runtime_id`), or `zone`. */
  target: string
  /** The command's name. */
  action?: string | null
  /** The machine's name. */
  device?: string | null
  state: string
  process_state?: 'not_dispatched' | 'refused' | 'start_failed' | 'exited' | 'timed_out' | 'cancelled'
  exit_code?: number | null
  signal?: number | null
  duration_ms?: number | null
  error?: { code?: string; detail?: string } | null
  started_at?: string | null
  ended_at?: string | null
  command?: string | null
  /** The same word by word; absent when it is too much to show. */
  argv?: string[] | null
  cwd?: string | null
  account?: string | null
  op_id?: string
  store_id?: string
  stdout?: string | null
  stderr?: string | null
  stdout_truncated?: boolean
  stderr_truncated?: boolean
  /** `file.copy` */
  source_device?: string | null
  from?: string | null
  to?: string | null
  bytes_copied?: number
  size?: number
  sha256?: string
}

/** A machine of the Agent that runs the macros. */
export interface AgentMachine { runtime_id: string; name?: string | null; os?: string | null }
export interface MachineChoice { value: string; name?: string | null; os?: string | null; default?: boolean }
export interface DelegatedMacroParam {
  name: string
  type: string
  title?: string
  description?: string
  values?: Json[]
  min?: number
  max?: number
  value?: Json
  default?: Json
  optional?: boolean
  editable?: boolean
  show?: Json
  input_id?: string
  field_ids?: Record<string, string>
  input?: string
  from?: string
  /** `runtime`: only machines of this system, and the ones to choose from now. */
  os?: string
  choices?: MachineChoice[]
}
/** A command by its name and the command line it starts; a BuckyOS command (with a dot) has its name as the line. */
export interface MacroCommand { name: string; line: string }
export interface WorkspaceCommand extends MacroCommand {
  custom: boolean
  allowed: boolean
  /** The owner allowed it with another command line. */
  changed: boolean
  summary?: string | null
  macros: { wish_id: string; title?: string | null }[]
}
export interface CommandAgent { agent_id: string; did: string; read_only: boolean }
export interface WorkspaceCommands {
  revision: string
  /** 1: no background macro; 2: BuckyOS commands; 3: programs on the Agent's machines. */
  level: 1 | 2 | 3
  agent: CommandAgent | null
  agents: CommandAgent[]
  commands: WorkspaceCommand[]
  /** The custom commands as the owner entered them. */
  table: MacroCommand[]
  dev_mode: { enabled: boolean; can_enable: boolean }
  needs_consent: boolean
  macros: DelegatedMacro[]
}
export interface CommandGrantResult extends WorkspaceCommands {
  published: string[]
  failed: { wish_id: string; error: ServiceError }[]
}
export interface DelegatedMacroContract { params: DelegatedMacroParam[]; commands: MacroCommand[]; level: number; confirm: boolean; exclusive?: Json; missing?: string[] }
export interface DelegatedMacroRelease extends DelegatedMacroContract {
  can_schedule: boolean
  release_id: string
  version: number
  state: 'draft' | 'open' | 'ended' | 'trial' | string
  created_by: string
  created_at: string
  opened_at?: string | null
  limits?: { max_concurrent?: number }
}
export interface DelegatedMacroSchedule {
  release_id: string
  every_secs: number
  state: string
  params?: { params?: Record<string, Json>; runtime?: string | null; timezone?: string } | null
  /** Why the last one was skipped. */
  reason?: { code?: string; detail?: string } | null
  last_run_id?: string | null
  updated_at?: string
}
export interface DelegatedMacro {
  wish_id: string
  title?: string | null
  declared: boolean
  manage: boolean
  runner: 'owner' | 'member' | null
  agent_id?: string | null
  release?: DelegatedMacroRelease | null
  outdated?: boolean
  draft?: DelegatedMacroContract | null
  draft_digest?: string | null
  schedule?: DelegatedMacroSchedule | null
  runners?: string[]
  versions?: { release_id: string; version: number; state: string; created_at: string; opened_at?: string | null; ended_at?: string | null }[]
}
export interface CommandRunProblem { param?: string; code: string; detail?: string }
export interface PreparedCommandRun {
  release: DelegatedMacroRelease
  params: DelegatedMacroParam[]
  commands: MacroCommand[]
  agent_id?: string | null
  runtime?: AgentMachine | null
  /** The machine of the run is asked for: the ones to choose from. */
  runtimes?: MachineChoice[]
  problems: CommandRunProblem[]
  ready: boolean
  running?: { run_id: string; state: string } | null
  confirm_token?: string
  expires_at?: string
}
export interface DelegatedMacroCalls {
  'macro.get': DelegatedMacro
  'macro.list': { macros: DelegatedMacro[] }
  'macro.commands': WorkspaceCommands
  'macro.set_commands': WorkspaceCommands
  'macro.grant': CommandGrantResult
  'macro.publish': DelegatedMacro
  'macro.open': DelegatedMacro
  'macro.stop': { stopped: Json }
  'macro.schedule': { schedule: DelegatedMacroSchedule | null }
  'macro.prepare': PreparedCommandRun
  'proc.resume': WishRunView
  'proc.retry_write': WishRunView
}
export type DelegatedMacroMethod = keyof DelegatedMacroCalls
/** What a rollback would lose (许愿格交互升级 §2.1): later edits of what it puts back; entities the caller cannot read only count. */
export interface WishRollbackLoss { entity_id: string; title?: string; type_id?: string; what: 'edited' | 'deleted' }
/** `proc.rollback`: asks first when later changes would be lost, else one commit and the new `rollback` record. */
export type WishRollbackResult =
  | { ok: true; status: 'needs_confirm'; lost: WishRollbackLoss[]; hidden_lost?: number }
  | { ok: true; status: 'accepted'; commit: CommitResult; record: WishRecord }

/** What `proc.claim` opens for an executor outside the service (T3-4): a model stage, or the program to re-run. */
/** The limits a stage's executor works under (浏览器优先 T1-4, 第一期 §2.3–§2.4); a macro declares less. */
export interface WishBudget {
  iterations: number
  program_timeout_secs: number
  max_output_tokens: number
  map_model: string
  complete_model: string
  llm_map_max_items: number
  ai_max_calls: number
  ai_max_tokens: number
  sql_max_calls: number
  image_model: string
  video_model: string
  image_max_calls: number
  video_max_calls: number
  media_timeout_secs: number
}
/** What an analysis said a task needs from outside the workspace (`NEEDS_EXTERNAL_DATA`, 余下任务 B2-1). */
export interface ExternalDataWanted { meaning?: string; origin?: string; freshness?: string | { max_age_s?: number }; fields?: Array<string | { name?: string; field_id?: string }> }

export interface WishStageBrief {
  kind: 'model' | 'program'
  stage: WishStage
  system?: string
  user?: string
  tools?: { name: string; description: string; parameters: Json }[]
  model?: string
  iterations?: number
  /** The macro to start from (coding) or to run (running). */
  source?: string | null
  /** Running: the stored macro's manifest. */
  manifest?: Json
  budget?: WishBudget
}
export interface WishClaim { run_id: string; attempt: number; run_token: string; lease_until: string; lease_ms: number; stage?: WishStageBrief }
export interface WishToolAnswer { status: 'ok' | 'error'; text?: string; code?: string; [key: string]: Json | undefined }
/** `proc.files`: the stage directory, and the stage's budget and stored manifest. */
export interface WishStageFiles { files: Record<string, { text?: string; base64?: string; skipped?: string }>; stage?: { budget?: WishBudget; manifest?: Json } }
/** Why a wish's macro cannot run on its inputs as they are now (第一期 §2.7). */
export interface NeedsCodingReason { code: 'no_macro' | 'api_version' | 'input_unbound' | 'input_changed' | 'input_missing' | 'field_deleted' | 'field_type_changed' | 'program_failed'; input?: string; field_id?: string; name?: string; from?: string; to?: string; run_code?: string }
/** The one main state of a wish and its next action (PRD §5.8; core `main_status`). */
export interface WishMainStatus {
  main: 'needs_analysis' | 'needs_coding' | 'waiting_data' | 'no_access' | 'cannot_run' | 'in_progress' | 'stale' | 'current'
  next_action: 'analyze' | 'code' | 'view_inputs' | 'fix' | 'cancel' | 'run' | 'none'
  reasons: Json[]
  /** The applied results are out of date, whatever the main state says. */
  stale: boolean
}

export interface BlockDefPayload {
  def_id: string
  version?: number
  kind: 'declarative' | 'html' | 'composite'
  title?: string
  description?: string
  accepts?: string[]
  allow_no_source?: boolean
  default_size?: { w: number; h: number }
  declarative?: Record<string, Json>
  html?: { html: string; css?: string; js?: string; api_version?: number }
  /** Who vouched for the HTML code (权限需求 R37): written by the service when a holder of `manage` writes or confirms it. */
  trusted?: boolean | { by: string; rev: number }
  config_schema?: Json
  actions?: Json
  inspector?: Json
  /** Extension controls (扩展控件 P0, src/frame/aiworkspace/README.md “Extension controls”). */
  ident?: { author_did: string; name: string }
  manifest_version?: number
  source_dir?: { entity_id: string }
  bindings?: Record<string, ControlBinding>
  catalog?: { group?: string; icon?: string; description?: string }
  agent?: string
  provenance?: { pkg_id?: string; version?: string; digest?: string }
  /** P1: the definitions it builds on, and a composite's checked composition.json. */
  deps?: { ident: string; entity_id: string }[]
  composition?: Composition
  /** P2 (Q26): the events the control raises (a composite's re-raise a child's, `from`). */
  events?: Record<string, ControlEvent>
  /** (manifest 5) A composite's declared steps when placed (控件 on_bind TODO §2.6); an HTML control's `"script"` — its
   * behavior.js handles `aiws.on('bind')` / `aiws.on('init_control')` (§2.9, host API 5). */
  on_bind?: OnBindStep[] | 'script'
  on_init_control?: OnInitStep[] | 'script'
  outputs?: Record<string, ControlOutput>
}

/** An event a control declares (`component.json` `events`, a composite's `composition.json` `events`). */
export interface ControlEvent {
  title?: string
  description?: string
  params?: Record<string, { type: 'string' | 'number' | 'boolean' | 'object' | 'entity'; required?: boolean; description?: string }>
  from?: { slot?: string; event?: string; projection?: string; role?: string }
  /** (a composite's, manifest 4) what the event does when the instance binds no handler of its own. */
  on?: EventHandler | EventHandler[]
}

/** One handler of an instance's `on` (Q26). Strings may hold `{{event.<param>}}` / `{{config.<key>}}`. */
export type EventHandler =
  | { kind: 'write'; target: string; what: 'recordSet' | 'upsert' | 'setMarkdown'; args?: Record<string, Json> }
  | { kind: 'wish'; wish_id: string; inputs?: Json; ui?: UiBinding }
  | { kind: 'open'; target?: string; destination?: { entity_id: string }; surface?: { entity_id: string }; binding?: string; record?: string; reveal?: boolean; params?: Record<string, Json> }
  | { kind: 'notify'; text: string }
/** What a button gives the names of a front-end macro's contract (`aiworkspace_core::uimacro::check_ui_binding`). */
export interface UiBinding {
  blocks?: Record<string, { cell_id: string }>
  /** A Block that takes the values of this dialog; without one, the standard form. */
  dialogs?: Record<string, { cell_id: string }>
  backends?: Record<string, { wish_id: string }>
  samples?: Record<string, { entity_id: string }>
  tables?: Record<string, { entity_id: string }>
  config?: Record<string, string | number | boolean>
}
export type UiBlockKind = 'text' | 'record' | 'records' | 'form' | 'output'
export type UiFieldType = 'text' | 'line' | 'enum' | 'integer' | 'boolean' | 'time' | 'record'
export interface UiFieldSpec { type: UiFieldType; title?: string; description?: string; placeholder?: string; optional?: boolean; readonly?: boolean; values?: string[]; min?: number; max?: number; default?: string | number | boolean }
export type UiField = UiFieldSpec & { name: string }
export interface UiDialogSpec { title?: string; description?: string; submit?: string; fields: UiField[] }
/** What a front-end macro may use (`program.manifest.ui`, its source's `export const contract`). */
export interface UiContract {
  blocks?: Record<string, { kind: UiBlockKind; output?: string; title?: string; description?: string; optional?: boolean; shown?: boolean }>
  dialogs?: Record<string, UiDialogSpec>
  backends?: Record<string, { title?: string; description?: string; params?: string[] }>
  /** Canvases, or canvas folders, `ui.createPage` copies. */
  samples?: Record<string, { title?: string; description?: string; optional?: boolean }>
  /** Tables `ui.save` and `ui.createPage` write to. */
  tables?: Record<string, { title?: string; description?: string; optional?: boolean }>
  config?: Record<string, UiFieldSpec>
}
/** An output an HTML control declares (`component.json` `outputs`), read by front-end macros. */
export interface ControlOutput { type: 'text' | 'number' | 'boolean' | 'record' | 'json'; title?: string; description?: string; from?: string }
export type EventBindings = Record<string, EventHandler | EventHandler[]>

/** A named data input a control declares (its instances bind it in the Cell's `bindings`). */
export interface ControlBinding { accepts?: string[]; required?: boolean; many?: boolean; schema_id?: string; title?: string; description?: string }

/** One problem of a control's source (`ext.build`'s `BUILD_FAILED.data.diagnostics`). */
export interface BuildDiagnostic { file: string; line?: number; col?: number; severity: 'error' | 'warning'; message: string; code?: string; instances?: { entity_id: string; title?: string | null }[]; dependents?: { ident: string; def_entity_id: string }[] }

/** `ext.build` / `ext.import`: one entry per control. */
export interface ExtControlResult {
  ident: string; def_entity_id: string; dir_entity_id?: string; action: 'created' | 'rebuilt' | 'unchanged' | 'satisfied' | 'upgraded'; version?: number; def_rev?: number; dir_rev?: number
  build?: { input_digest: string; builder_version: string; built_at: string }
  /** `ext.upgrade` (扩展控件 P2, Q30): the package versions, and the instances a migration rewrote. */
  from?: string | null; to?: string | null; migrated?: string[]
}
export interface ExtBuildResult extends Partial<ExtControlResult> {
  status: 'accepted' | 'unchanged' | 'checked'; commit_id?: string; seq?: number; unchanged?: boolean; controls: ExtControlResult[]; diagnostics: BuildDiagnostic[]
  /** A dry run: the operations a migration would write per instance. */
  plan?: { instance: string; ops: Operation[] }[]
}
/** A migration of an upgrade that narrows the contract instances rely on (`schemas/migration.schema.json`). */
export interface ExtMigration {
  config?: { rename?: Record<string, string>; drop?: string[]; fill?: Record<string, Json> }
  bindings?: { rename?: Record<string, string>; drop?: string[]; fill?: Record<string, { entity_id: string }> }
  slots?: { rename?: Record<string, string>; move?: Record<string, string> }
  events?: { rename?: Record<string, string>; drop?: string[] }
}
/** A Workspace template of a library package (P3, Q32). */
export interface TemplateParam { type: 'string' | 'number' | 'boolean'; title?: string; default?: Json }
/** N2: what a template is for — a whole Workspace (with its permission design; only to create one), a canvas added to an
 * existing Workspace, or a registered standard of canvas templates (`paper`). `null`: a package older than the field. */
export type TemplateCategory = 'workspace' | 'canvas' | 'paper'
export const TEMPLATE_CATEGORIES: readonly TemplateCategory[] = ['workspace', 'canvas', 'paper']
export interface LibraryTemplate {
  id: string; title: string; description?: string | null; params?: Record<string, TemplateParam>; requires?: { host_api?: Record<string, number>; controls?: string[] }
  meta?: Record<string, Json> | null; category?: TemplateCategory | null
  /** A scene template (manifest 7): which schema its data is, by URL and title; `null` otherwise. */
  data?: { schema: string; schema_obj_id?: string | null; title?: string | null } | null
}
/** A scene template's wizard step (`data.wizard.steps[]`): fields by JSON Pointer. */
export interface SceneWizardStep { title: string; description?: string; fields: (string | { field: string; title?: string; description?: string })[] }
/** `ext.template_schema`: what a scene template's data is (README “Workspace templates”, scene templates). */
export interface TemplateSchemaInfo {
  pkg_id: string; template_id: string; version: string; params: Record<string, TemplateParam>
  data: { schema: string; schema_obj_id?: string; wizard?: { steps: SceneWizardStep[] }; bindings?: Record<string, Json>[] } | null
  schema?: { url: string; obj_id: string; obj_type: string; title: string | null; final: boolean; dereferenced: Record<string, Json>; documents: Record<string, Record<string, Json>> }
}
/** One problem of data against its schema, as the service and `buckyos/aiws_scene` name it. */
export interface SceneProblem { pointer: string; keyword: string; message: string }
/** What `ext.export_template` / `ext.pack { templates }` take for one template. */
export interface TemplateSpec {
  surfaces: string[]; data?: string[]
  template: { id: string; title: string; description?: string; params?: Record<string, TemplateParam>; reset?: { tables: string[] }; meta?: Record<string, Json>; category?: TemplateCategory }
}
/** `ext.add_from_template`: the template's Surfaces under a parent of this Workspace; `created: false` when they are here already. */
export interface TemplateThemeRequest {
  pkg_id: string; template_id: string; parent_id: 'data'; theme_only: true
  expect_theme_rev: number; dry_run?: boolean; expect_digest?: string; variant?: string
}
export interface TemplateThemeResult {
  theme: Record<string, Json>; previews?: Record<string, string>; theme_rev: number
  count: number; created: boolean; digest: string; version: string; commit_id?: string
}
export interface ExtAddFromTemplateResult {
  workspace_id: string; root_id: string; roots: string[]; ids: Record<string, string>; created: boolean; deleted?: boolean
  /** Whether the HTML controls it brought are trusted (risk low, or the caller manages the Workspace, S3). */
  trusted_html?: boolean
}
export interface ExtExportResult {
  manifest: { manifest_version: number; purpose: 'aiws'; host_api?: Record<string, number>; controls: { ident: string; name: string; kind: string; version: number; digest: string; dir: string; title?: string; deps?: string[] }[]; workspace_templates: Json[] }
  controls: { entity_id: string; ident: string; kind: string; version: number; def_rev: number; dir_rev: number; built: boolean; digest: string; dir: string; files: { name: string; obj_id?: string; size: number; text?: string }[] }[]
  files: { path: string; obj_id?: string; size: number; text?: string }[]
}
export interface LibraryControl {
  ident: string; name: string; kind: string; version: number; digest: string; dir: string; title?: string | null; description?: string | null; catalog?: Record<string, Json> | null; deps?: string[]; needs_newer?: boolean
  /** M13: the package's migrations, from one control version to another; `ext.upgrade` applies them by default. */
  migrations?: ({ from: number; to: number } & ExtMigration)[]
}
/** `ext.pack` (扩展控件 P1): the unsigned .pikg the service wrote into the caller's `exports` bucket. */
export interface ExtPackResult {
  bucket_id: string
  key: string
  obj_id: string
  size: number
  digest: string
  app_doc_object_id: string
  app_did: string
  pkg_id: string
  version: string
  payload_digest: string
  tar_digest: string
  download: { bucket_id: string; key: string; version: number; obj_id: string; token: string }
}
export type PikgSecurityLevel = 'system' | 'trusted' | 'friend' | 'self_signed' | 'stranger' | 'unsigned'
export type PikgRiskLevel = 'low' | 'medium' | 'high'
export interface LibraryPackage {
  pkg_id: string; version: string; title: string; author: string; installed_at: string; controls: LibraryControl[]
  /** Where it came from: a .pikg (the installer, or the CLI), this user's own Workspace, or the product (preinstalled). */
  origin?: 'pikg' | 'workspace' | 'system'
  /** The install record (PIKG rule 3); `null` for an entry saved from a Workspace. */
  app_doc_object_id?: string | null; pikg_digest?: string | null
  security_level?: PikgSecurityLevel | null; risk_level?: PikgRiskLevel | null; signer_did?: string | null
  approved_by?: string | null; source?: { kind: string; referrer?: string; curator?: string; note?: string } | null
  /** Q33: a package newer than this service reads is listed, marked, and cannot be imported. */
  manifest_version?: number | null; needs_newer?: boolean
  templates?: LibraryTemplate[]
}

export type FreshnessStatus = 'current' | 'stale' | 'upstream_stale' | 'unavailable' | 'unknown' | 'none'
export interface FreshnessInputLine {
  entity_id: string
  selector?: Selector
  label?: string
  mode: 'follow' | 'fixed'
  readable?: boolean
  type_id?: string
  name?: string
  reason?: string
  recorded?: Json
  current?: Json
  changed?: boolean
  newer?: boolean
}
export interface FreshnessInfo {
  entity_id: string
  status: FreshnessStatus
  inputs?: FreshnessInputLine[]
  changed_inputs?: FreshnessInputLine[]
  upstream?: { entity_id: string; status: FreshnessStatus; changed_inputs?: FreshnessInputLine[] }[]
  manual_modified?: boolean
  imported_stale?: boolean
  generated_rev?: number
  content_rev?: number
  wish_id?: string | null
  run_id?: string | null
  executor?: string | null
  /** Generated under another configuration than the wish has now. */
  config_changed?: boolean
  approach?: 'program' | 'direct' | null
  result_key?: string | null
  external_data?: boolean
  model_judgment?: boolean
  /** Wishes only. */
  wish?: boolean
  /** A front-end macro: it runs from a button, never by itself. */
  interactive?: boolean
  /** The Agent carries it out without a macro: nothing to analyse or code. */
  agent_only?: boolean
  delegated?: boolean
  needs_analysis?: boolean
  analysis_status?: 'ready' | null
  input_problems?: { entity_id: string; reason: string }[]
  last_run?: WishLastRun | null
  produced?: string[]
  /** The current result group, per logical result. */
  results?: { name: string; type: string; entity_id?: string; approach?: string | null; status: FreshnessStatus; manual_modified?: boolean; external_data?: boolean; model_judgment?: boolean }[]
  /** The stored macro does not fit its inputs as they are now: code the wish again (第一期 §2.7). */
  needs_coding?: { reasons: NeedsCodingReason[] } | null
  checks?: WishCheckSummary | null
  error?: ServiceError
}

export interface EntityBrief { entity_id: string; type_id: string; name: string | null; title?: string | null; deleted: boolean; parent_id?: string; kind?: string; view_type?: string }
export interface RelationLine { kind: string; selector: string; entity_id: string; target?: EntityBrief; source?: EntityBrief; readable?: boolean; missing?: boolean; external?: boolean; blocks_delete?: boolean; object_id?: string; workspace_id?: string }
/** `media.moments`: a video on a page and what belongs to its moments, of what this reader may read. */
export interface MediaMoments {
  media: { object_id: string; media_type: string; size: number; file_name?: string; duration_ms?: number; poster?: string }
  moments: { id: string; start_ms: number; end_ms: number; target: { entity_id: string; record_id?: string } }[]
  head_seq: number
}

export interface RelationsInfo {
  entity_id: string
  entity: EntityBrief
  outgoing: RelationLine[]
  incoming: RelationLine[]
  hidden_incoming: boolean
  blocks: EntityBrief[]
  produced: EntityBrief[]
  dependents: { kind: string; entity: EntityBrief }[]
  derived: DerivedRecord | null
  freshness?: FreshnessInfo
}

export interface VersionInfo {
  content_rev: number
  object_id: string
  derived: DerivedRecord | null
  kind: 'generated' | 'checkpoint'
  created_at: string
  commit_id?: string | null
  author?: string | null
  origin?: string | null
  run_id?: string | null
  message?: string | null
  accepted_at?: string | null
}

/** A principal or member spec `ws.list_subjects` offers: a Zone user, an Agent, an External DID, a system user group (`group:<id>`, with its `name`). */
export interface Subject { subject: string; kind: 'user' | 'agent' | 'external' | 'group' | string; name?: string }

export interface KeyedContent<P> { payload: P; key_revs: Record<string, number>; diagnostics?: Diagnostic[] }

export interface RecordPropDef { key: string; name: string; type: FieldType; required?: boolean; nullable?: boolean; scale?: number; currency?: string; options?: OptionDef[] }
export interface RecordContent { schema: { properties: RecordPropDef[] }; props: Record<string, Json>; key_revs: Record<string, number> }

/** `poster`: an image asset picturing the content (a video frame, a PDF's first page, a cover; 多媒体对象 §3). */
export interface AssetPayload {
  object_id: string; media_type?: string; size?: number; file_name?: string; image?: { width: number; height: number }
  poster?: string; duration_ms?: number; page_count?: number
}
export interface AssetContent extends KeyedContent<AssetPayload> { availability: 'available' | 'missing' | 'corrupt' }

/** A position inside an annotation's target: a built-in kind (`richtext_text`) or an application's `<app>/<name>`. */
export interface AnnotationRange { kind: string; [key: string]: Json }
export interface AnnotationQuote { exact: string; prefix?: string; suffix?: string }
export interface AnnotationContext { quote?: AnnotationQuote; label?: string }
export type NoteRef = { entity_id: string; selector: { kind: 'table_record'; record_id: string } }
export type NoteResolution = { text?: string; ref?: NoteRef }
export type NoteOption = { id: string; text: string; ref?: NoteRef }
export type NotePoll = { options: NoteOption[]; multiple?: boolean; closed?: boolean }
export type NoteItem = { id: string; text: string }
export interface AnnotationPayload {
  image_ref?: { entity_id: string }
  notify_all?: boolean
  checklist?: NoteItem[]
  like?: boolean
  reaction_order?: number
  check?: { id: string; checked: boolean }
  resolution?: NoteResolution
  poll?: NotePoll
  vote?: string[]
  target: Reference
  range?: AnnotationRange
  context?: AnnotationContext
  kind: 'note' | 'highlight'
  body: string
  style?: Record<string, Json>
  author?: string
  /** The name a guest chose to sign with (UI improvement §8.3); `author` stays the principal. */
  author_name?: string
}
/** Where an annotation can be shown now (design §3.7): resolved at the recorded depth, degraded to a coarser one, … */
export interface AnchorInfo {
  state: 'resolved' | 'degraded' | 'target_deleted' | 'unsupported'
  level: 'range' | 'target' | 'entity' | 'none'
  range_status?: 'exact' | 'relocated' | 'lost' | 'unchecked'
  position?: { block_id?: string; end_block_id?: string; text?: string }
}
export interface AnnotationContent extends KeyedContent<AnnotationPayload> { anchor?: AnchorInfo }
export type AnnotationRead = EntityEnvelope & { content: AnnotationContent }
export interface ListAnnotationsParams { target_ids?: string[]; parent_id?: string }

export interface AstNode { type: string; attrs?: Record<string, Json>; content?: AstNode[]; marks?: { type: string; attrs?: Record<string, Json> }[]; text?: string }
export interface RichTextContent { editor_schema: string; content: AstNode; content_rev?: number; blocks: Record<string, { hash: string; struct_rev: number }> }

export type ReadResult<C = unknown> = Result<EntityEnvelope & { content: C; head_seq: number }>

export interface CellMeta { derived?: { run_id?: string; program?: string; inputs?: unknown[] }; manual_override?: boolean }

export interface QueryRow {
  record_id: string
  created_seq?: number
  rev: number
  revs: Record<string, number>
  values: Record<string, Json>
  meta?: Record<string, CellMeta>
  body_ref?: Reference
  /** In a view read as a tree. */
  tree?: RowTree
}

export interface QueryParams {
  params?: Record<string, Json>
  surface_id?: string
  /** Read a tree table as its tree (a table Block does unless it says `tree: false`), or flat. */
  tree?: boolean
  row_order?: RowOrder
  view_id?: string
  source_id?: string
  filter?: FilterNode | null
  sorts?: SortSpec[]
  fields?: string[]
  limit?: number
  cursor?: string
  consistency?: 'snapshot' | 'best_effort'
  /** Counts per value of a field (a `multi_select` counts each option once; 控件机制 TODO G21). */
  group?: string
  group_order?: 'count_desc'
  group_limit?: number
}

export interface QueryPage {
  params?: Record<string, Json>
  rows: QueryRow[]
  total: number
  next_cursor?: string | null
  consistency: string
  content_rev: number
  source_id: string
  diagnostics?: Diagnostic[]
  data_mode?: string
  /** With `group`: the counts per value. */
  groups?: { key: string; count: number }[]
}

/** `doc.query { sql }` (核心 API 调整 §3.4): one SELECT over the logical tables. */
export interface SqlParams {
  sql: string
  params?: Json[]
  /** `{ alias: path | entity_id }`: the query names these tables by these aliases (and only these). */
  tables?: Record<string, string>
  max_rows?: number
  /** The reader's IANA zone (relative times without an offset or a zone of their own are its wall clock; default UTC). */
  tz?: string
  /** The head the caller's own state is at: a different head is `SNAPSHOT_EXPIRED` / `HEAD_MISMATCH`. */
  expect_head?: { epoch: string; seq: number }
}
export interface SqlResult {
  columns: string[]
  rows: Json[][]
  truncated: boolean
  read: { table: string; entity_id: string; path: string; content_rev: number | null }[]
  head_seq: number
  /** What the view parts of the tables read could not compute (a derived column whose table the reader cannot read is empty). */
  diagnostics?: Diagnostic[]
}

export interface CollabState {
  entity_id: string; lineage_id: string; engine: string; engine_version: string; encoding: string; snapshot: string; seq: number; content_rev: number
  /** Replica session only: updates of this device's still-undecided submissions (confirmed snapshot + these = working document). */
  pending_updates?: string[]
}

export interface Operation { op: string; [key: string]: unknown }

export interface Touched { entity_id: string; selector?: Selector; change: string; rev: number }

export interface ServerOp { entity_id: string; lineage_id: string; op_index: number; update: string }

export interface CommitAccepted { footprints?: { op_index: number; record_id: string; footprint_id: string }[]; status: 'accepted'; commit_id: string; seq: number; replayed: boolean; touched: Touched[]; server_ops: ServerOp[] }

export interface ConflictItem {
  code: string
  op_index?: number
  item_index?: number
  entity_id?: string
  selector?: Selector
  expected_rev?: number
  current_rev?: number
  current_value?: Json
  detail?: string
  [key: string]: unknown
}

export interface CommitConflict { status: 'conflict'; code: string; retryable: boolean; conflicts: ConflictItem[]; plan_digest?: string; [key: string]: unknown }

export interface RejectError { code: string; sub_code?: string; detail?: string; op_index?: number; path?: string; retryable?: boolean; data?: Record<string, unknown> }

export interface CommitRejected { status: 'rejected'; code: string; sub_code?: string; retryable: boolean; errors?: RejectError[]; detail?: string; request_digest?: string; [key: string]: unknown }

export type CommitResult = CommitAccepted | CommitConflict | CommitRejected

/** `unknown`: the request may or may not have been accepted and the backend could not be asked (§2.6, §6.4). */
export interface CommitUnknown { status: 'unknown'; idempotency_key: string; detail: string }

/** Replica session: the submission is durable in this device's replica database and queued for sending (§6.3). */
export interface CommitSavedLocally { status: 'saved_locally'; idempotency_key: string; provisional_seq: number }

/** Replica session: the replica database could not be written. The edit is NOT saved anywhere (§6.5). */
export interface CommitStorageFailed { status: 'storage_failed'; idempotency_key: string; detail: string }

export type CommitOutcome = (CommitResult | CommitUnknown | CommitSavedLocally | CommitStorageFailed) & { idempotency_key: string }

export interface PrepareOk { status: 'ok'; touched: Touched[]; request_digest: string; would_be_seq: number; reports?: unknown[]; [key: string]: unknown }
export type PrepareResult = PrepareOk | CommitConflict | CommitRejected

export interface CommitRequest {
  protocol_version: string
  workspace_id: string
  epoch: string
  idempotency_key: string
  session_id: string
  origin?: 'human' | 'agent' | 'program' | 'import' | 'system'
  undo_group?: string
  message?: string
  preconditions?: unknown[]
  operations: Operation[]
}

export interface CommitEvent {
  seq: number
  /** Replica session only: not a commit — the local working view changed (a submission was saved, discarded or left the view). Without `rows`; `ops` only for the structure a saved one changed. */
  local?: boolean
  /** Not a commit either: the history between what this window had and now is gone (`BASE_TOO_OLD`), and everything is read again. `touched` names every entity there is now. */
  reread?: boolean
  commit_id?: string
  origin?: string
  run_id?: string | null
  undoes?: string | null
  idempotency_key?: string
  author?: string
  accepted_at?: string
  touched?: Touched[]
  ops?: (Operation & { entity_id?: string; update?: string; server_update?: string; source_id?: string })[]
  /** The row delta replicas apply as it is (内核架构改进 D20); present whenever `ops` is. */
  rows?: Record<string, unknown>
}

/** The outline as of `head_seq`: changes up to it are in, later ones are not. */
export interface OutlineRead { head_seq: number; entities: EntityEnvelope[] }

export interface ChangesPage { epoch: string; head_seq: number; changes: CommitEvent[]; more: boolean }

export interface LockInfo { entity_id: string; lock_id?: string; principal: string; session_id?: string; acquired_at: string; expires_at: string }

export interface RunView {
  run_id: string
  program: string
  state: 'queued' | 'planning' | 'running' | 'validating' | 'applying' | 'succeeded' | 'failed' | 'cancelled' | 'interrupted'
  params: Record<string, Json>
  candidate: CommitRequest | null
  prepare: PrepareResult | null
  warnings: unknown[]
  /** The commit result of the application, or `{ error }` when the run failed before producing a candidate. */
  result: CommitResult | { error: ServiceError; status?: undefined } | null
  inputs: unknown[]
}

/** A file the service put into the owner's `exports` bucket (7 days) and the read token for that key alone. */
export interface BucketDownload { bucket_id: string; key: string; version: number; obj_id: string; token: string }
/** Where an upload is bound (`ndm` finalize `auto_bind`): the caller's own bucket of this service. */
export interface BucketBinding { bucket_id: string; key: string }
export interface StagedAsset {
  object_id: string; media_type: string; size: number; bucket_id: string; key: string; version: number; image?: { width: number; height: number }
  /** The picture as it came, when `asset.import_object { aspect }` cropped it (staged too). */
  original?: { object_id: string; media_type: string; size: number; image?: { width: number; height: number } }
}

export interface ExportResult { export_id: string; download: BucketDownload; manifest: { export_mode: string; content_root: string; self_contained: boolean; missing: unknown[]; excluded_entities: number; [key: string]: unknown } }

/** A share entry (hybrid SSO contract §8.3, 权限需求 R8): its id names the workspace (`<workspace_id>~se_…`); a visitor
 * joins `group_id`; times are unix seconds. `joined`: how many came in through it (`ws.list_entries`). */
export interface ShareEntry {
  share_url?: string | null
  entry_id: string
  workspace_id: string
  group_id: string
  methods: { guest: boolean; password: boolean; self_register: boolean; did_login: boolean; oauth?: boolean }
  state: 'active' | 'closed' | 'expired'
  expires_at: number | null
  max_joins: number | null
  created_by: string
  created_at: number
  joined?: number
}

/** `ws.join_entry`: the caller is now a member of the entry's group (`joined` false: it already was). */
export interface EntryJoin { workspace_id: string; entry_id: string; group_id: string; joined: boolean; path: string }

/** One change of `acl.set`: the subject's entry on the resource (a path or an entity id; both lists empty removes it). */
export interface AclChange { subject: string; resource?: string; allow?: Capability[]; deny?: Capability[] }
/** How the service names a subject (权限需求 §4.2): a single caller, a logical group, a fixed group, a publication. */
export type AclSubjectKind = 'single' | 'group' | 'fixed' | 'publication'
/** A resource as the ACL interfaces return it: the entity (`null`: the Workspace, `/`) and its path for the caller. */
export interface AclResource { entity_id: string | null; path: string }
/** An entry as `acl.query { by: all }` lists it (`updated_*` for managers only). */
export interface AclEntry { subject: string; kind: AclSubjectKind; resource: AclResource; allow: Capability[]; deny: Capability[]; updated_by?: string; updated_at?: string }
/** `complete`: the caller is a manager and saw every entry; otherwise only those that apply to it, and what `@guest` is
 * allowed while anonymous access is on. */
export interface AclEntryList { entries: AclEntry[]; complete: boolean; owner: string | null; principal: string; anonymous: boolean }
/** A member spec of a logical group: a principal, `group:<id>`, `contact:<did>#<tag>`, `*`; `via_entry` names the share entry it came through. */
export interface AclMember { member: string; via_entry: string | null; added_by?: string; added_at?: string }
export interface AclGroup { group_id: string; subject: string; title: string; description: string; member: boolean; created_by?: string; created_at?: string; members?: AclMember[] }
/** Who a caller is judged as on one Workspace (§4.6 step 3). */
export interface AclJudgment {
  judged_as: string
  owner: boolean
  agent_as_owner: boolean
  groups: { group_id: string; title: string | null; via: { member: string; via_entry: string | null }[] }[]
  direct: boolean
  guest: boolean
  member: boolean
}
/** One entry of a subject along a resource's chain (`acl.query { by: entity }`); a refusal lists the allowances it overrides. */
export interface AclEntityEntry {
  resource: AclResource
  source: 'direct' | 'inherited' | 'workspace'
  allow: Capability[]
  deny: Capability[]
  overrides?: { subject: string; resource: AclResource; capabilities: Capability[] }[]
}
export interface AclEntitySubject { subject: string; kind: AclSubjectKind; principal?: string | null; title?: string; effective: Capability[]; entries: AclEntityEntry[]; members?: AclMember[] }
/** A macro bound to a group with entries on the chain: whoever may change the macro (`editors`) holds the group's capabilities through it (Q10). */
export interface AclMacroSource { wish: AclResource; group_id: string; mode: 'union' | 'intersection'; capabilities: Capability[]; editors: string[] }
export interface AclEntityView { by: 'entity'; resource: AclResource; subjects: AclEntitySubject[]; macros: AclMacroSource[]; anonymous: boolean }
/** `shown`: what the canvas shows that lives outside it and its content folder — a reader of only the canvas needs `read` there. */
export interface AclCanvasView { by: 'canvas'; resource: AclResource; content: AclResource | null; shown: AclResource[] }
export interface AclSubjectView {
  by: 'subject'
  subject: string
  kind: AclSubjectKind
  entries: { resource: AclResource; allow: Capability[]; deny: Capability[]; updated_by?: string; updated_at?: string }[]
  group?: { group_id: string; title: string; description: string }
  members?: AclMember[]
  judgment?: AclJudgment
}
/** One capability of `acl.query { by: explain }`: the deciding entry, or none (the owner, or nothing mentions it). */
export interface AclDecision {
  capability: Capability
  allowed: boolean
  owner: boolean
  decided_by: { subject: string; tier: 'single' | 'group' | 'everyone'; kind: 'allow' | 'deny'; resource: AclResource } | null
}
export interface AclExplain { by: 'explain'; principal: string; resource: AclResource; capabilities: AclDecision[]; effective: Capability[]; judgment: AclJudgment }
/** One record of `acl.audit` (R19): who, judged as whom, when, what, before and after. */
export interface AclAuditItem { seq: number; at: string; actor: string; judged_as: string | null; action: string; target: Json; before: Json; after: Json }

export type WishPayloadRead = KeyedContent<WishPayload>
export type BlockDefRead = KeyedContent<BlockDefPayload>

// ---- shows (第三期规划 §11.3, §12)

/** What `show.start` answers. */
export interface ShowStart {
  show_id: string
  prompter_token: string
  clone_workspace_id: string | null
  locked: boolean
  live: boolean
  started_at: string
  expires_at: string
  lease_ms: number
}
/** A control input from any entry point (keys, the control bar, a prompter, touch). */
export interface ShowCommand { command_id: string; kind: ShowCommandKind; args?: Record<string, Json> }
export type ShowCommandKind = 'next' | 'prev' | 'goto' | 'first' | 'last' | 'black' | 'back'
/** The state the stage publishes (the prompters only show it). */
export interface ShowState {
  show_id: string
  path_id: string
  step_id: string | null
  /** Index among the steps that are shown (enabled and not dangling). */
  index: number
  count: number
  free: boolean
  black: boolean
  /** The laser pointer in stage coordinates `[0, 1]²`, or absent. */
  pointer?: { x: number; y: number } | null
  transition?: string | null
  started_at: string
}
export interface ShowWatch { state: ShowState | Record<string, never>; seq: number; commands: { cursor: number; command: ShowCommand }[]; cursor: number; path_id: string; started_at: string; expires_at: string; timed_out: boolean }
export interface ShowNotes {
  title?: string | null
  purpose?: ShowPurpose | null
  stage?: StageSize | null
  steps: { id: string; kind: 'frame' | 'viewport'; target_id: string; title: string | null; enabled: boolean; missing: boolean; notes: string | null; caption: string | null }[]
}

// ---- presence and the work log (UI 框架 PRD §4.2, §4.5, K2, K3; service README “Presence and the work log”)

/** One person who has the Workspace open (all its windows and devices together). `owner` / `groups` are present
 * only about oneself, or to a reader who manages the Workspace (Q6). */
export interface PresenceMember {
  principal: string
  self: boolean
  guest: boolean
  /** A guest's chosen name; null for an account (shown by its principal) or a guest that chose none. */
  name: string | null
  /** The canvas its most recently moved window shows, when the reader may read it. */
  surface_id: string | null
  devices: number
  since: string
  last_seen: string
  owner?: boolean
  groups?: { group_id: string; title: string }[]
}
export interface PresenceList { members: PresenceMember[]; interval_ms: number; ttl_ms: number; server_ms: number }

export interface MapLocation { lat: number; lon: number; avatar?: string | null }
export interface SharedLocation extends MapLocation { principal: string; shared_ms: number; expires_ms: number }
export interface MapLocations { locations: SharedLocation[]; can_share: boolean; server_ms: number }

export type WorkLogFilter = 'all' | 'mine' | 'automation'
export type WorkLogKind = 'commit' | 'import' | 'run' | 'acl' | 'session' | 'show'
export type WorkLogActorKind = 'person' | 'agent' | 'macro' | 'system'
/** What “locate” needs: the entity, and the canvas it is on (itself, the one above a Block, the one whose content folder holds it). */
export interface WorkLogTarget { entity_id: string; type_id?: string; name?: string | null; title?: string | null; kind?: string | null; deleted?: boolean; surface_id?: string | null }
export interface WorkLogEntry {
  /** Unique in the log: `c:<seq>`, `r:<run>:0|1`, `a:<seq>`, `s:<session>:0|1`, `h:<show>:0|1`. */
  id: string
  at: string
  kind: WorkLogKind
  /** run, session, show */
  phase?: 'start' | 'end'
  actor: string
  actor_kind: WorkLogActorKind
  mine: boolean
  target: WorkLogTarget | null
  // commits
  /** The author's own text (in the author's language). */
  message?: string | null
  origin?: string
  seq?: number
  commit_id?: string
  run_id?: string | null
  undoes?: string | null
  /** How many readable entities the Commit touched. */
  targets?: number
  // runs
  stage?: WishStage
  state?: WishRunState
  error_code?: string | null
  // permission changes
  action?: string
  detail?: Json
  // sessions
  title?: string | null
  session_id?: string | null
}
export interface WorkLogPage { entries: WorkLogEntry[]; next_before: string | null; more: boolean }
