/* BlockRegistry (phase two §10.1, D6): the front end is the authority on which Renderer shows which
 * data. A Cell records `view.type` + `view.version`; the registry resolves them to a BlockDefinition
 * or says why it cannot (unknown renderer, unsupported version, data type not accepted), and the
 * BlockHost falls back to the generic read-only view. Registering a new definition touches nothing
 * else: no Shell, no gestures, no commit path, no backend.
 *
 * Mode × state are orthogonal (§10.2): the host hands every Renderer the canvas sub-mode, the view
 * (canvas / data source), selection, hover, editor activation, capabilities, the read-only reason and
 * the data availability. A definition may give edit- and view-mode specific implementations; what it
 * does not give falls back to its static renderer — never to another mode's write behaviour. */

import type { ComponentType, ReactNode } from 'react'
import type { LucideIcon } from 'lucide-react'
import { z } from 'zod'
import type { CapturedAnchor } from '../../anchors/registry'
import type { BlockDefPayload, Capability, CellPayload, EntityEnvelope, Json, Operation, Placement } from '../../api/types'
import type { WorkspaceStore } from '../../state/store'
import type { AnchorDef, Shape } from '../canvas/connectors/anchors'
import { aiwsT, aiwsText, localizedLabels } from '../../i18n'
import { htmlApiOf } from '../extensions/htmlRuntime'

/** `show` is not a sub-mode the user picks: it is the stage of a show (第三期规划 §10.1); nor is `print`, the pages of a
 * printed PDF (打印 TODO §3.2), rendered in the print package. */
export type CanvasMode = 'edit' | 'view' | 'presentation_edit' | 'show' | 'print'
export const CANVAS_MODES: CanvasMode[] = ['edit', 'view', 'presentation_edit']
export const CANVAS_MODE_LABEL = localizedLabels<CanvasMode>({
  edit: 'aiworkspace.blocks.mode.edit', view: 'aiworkspace.blocks.mode.view', presentation_edit: 'aiworkspace.blocks.mode.presentationEdit', show: 'aiworkspace.blocks.mode.show',
  print: 'aiworkspace.printrender.mode',
})

export type DataState = 'ready' | 'missing' | 'unreadable' | 'degraded' | 'none'

/** What the host gives a Renderer / Editor / Inspector. Renderers never touch the client or storage. */
export interface RenderContext {
  cell: EntityEnvelope
  payload: CellPayload
  /** Version cells of the Cell's keys as last read (for `expect` on configuration writes). */
  keyRevs: Record<string, number>
  /** The bound data entity's envelope (undefined for a pure UI Block or a missing source). */
  source: EntityEnvelope | undefined
  definition: BlockDefinition
  documentDefinition?: BlockDefPayload
  depth: number
  mode: CanvasMode
  /** Where the Block is shown: on a canvas, or as the detail of the data-source view. */
  view: 'canvas' | 'source'
  selected: boolean
  hovered: boolean
  editorActive: boolean
  capabilities: Capability[]
  /** Why writes are refused right now (mode policy, capability, lock, offline…), or null. */
  readOnlyReason: string | null
  dataState: DataState
  size: { w: number; h: number }
  zoom: number
  /** The canvas runs this Block (扩展控件 P2, Q27): a declarative `button` is enabled, an HTML Block runs (in view mode
   * by itself, else on a click), events run their handlers. False in design mode and on stages that do not run. */
  interactive: boolean
  /** Explicit activation ("edit content" / double-click in edit mode); the host mounts the Editor. */
  activateEditor: () => void
  selectBlock?: () => void
  deactivateEditor: () => void
  /** Open another entity (data-source detail or canvas focus). */
  openEntity: (entityId: string) => void
  /** An Editor hands its format tools to the near toolbar (null removes them); without a near toolbar
   * (flow page, data-source view) the call does nothing and the Editor shows its own tools. */
  setEditorToolbar: (items: ToolbarItem[] | null) => void
  pointerType: 'mouse' | 'touch'
  /** Start an annotation (null without the `comment` capability); show the annotations targeting an entity. */
  annotate: ((anchor: CapturedAnchor) => void) | null
  showAnnotations: (targetId: string, record?: string, tool?: string) => void
  /** One file from the system file picker (the Zone, or this device), as for `<input accept>`; null when cancelled. */
  pickFile: (accept?: string) => Promise<File | null>
}

/** One control of the near toolbar (标准对象的交互改进 §5.4). `disabled` is the reason, shown as the tooltip.
 * `panel` opens a popover with its own content (link search, lock state). */
export type ToolbarItem =
  | { kind: 'button'; id: string; /** Without an icon the label is shown (an extension's actions until it declares tools). */ icon?: LucideIcon; label: string; key?: string; active?: boolean; disabled?: string | false; ai?: boolean; run: () => void }
  | { kind: 'menu'; id: string; icon?: LucideIcon; label: string; value?: string; items: { value: string; label: string; icon?: LucideIcon; disabled?: string | false }[]; onPick: (value: string) => void; disabled?: string | false }
  /** `extras`: special values offered before the palette, e.g. `none` (no fill) or `auto` (the theme's colour).
   * `choices`: named colours offered in place of a palette, each shown in `color`; no colour of one's own then.
   * `icon`: what the button shows, over a line in the current colour, in place of a swatch. */
  | { kind: 'color'; id: string; icon?: LucideIcon; label: string; value: string | undefined; palette?: 'fill' | 'ink'; extras?: { value: string; label: string }[]; choices?: { value: string; label: string; color: string }[]; onPick: (hex: string) => void; disabled?: string | false }
  | { kind: 'panel'; id: string; icon: LucideIcon; label: string; active?: boolean; disabled?: string | false; render: (close: () => void) => ReactNode }
  | { kind: 'separator'; id: string }

/** What hovering a Block floats next to it (§4.2): a name label or an icon button, placed by the host. */
export interface HoverAffordance {
  id: string
  kind: 'label' | 'button'
  /** Outside above the left edge / inside the top-right corner / outside below the middle / inside the bottom-right corner. */
  at: 'top-left-out' | 'top-right-in' | 'bottom-out' | 'bottom-right-in'
  label: string
  icon?: LucideIcon
  /** Show this entity's freshness badge after the label. */
  freshness?: string
  /** A BlockAction id, or `run`. */
  action?: string
  run?: (context: RenderContext) => void
  /** Sub-modes where it shows; edit only by default. */
  modes?: CanvasMode[]
}

/** One thing a Block type can do (UI 框架 PRD §10.1). Where it shows is decided by `primary` alone: a primary action is an
 * icon button of the Block toolbar (the flow title row, the phone's context window); every action is in the Block's
 * menu (the context menu and the toolbar's "more"), primary ones first. The stable id is `block.<type>.<id>`
 * (`actionStableId`); `id` stays the test id (`aiws-near-<id>`, `aiws-menu-<id>`). The action bound to Enter is the
 * type's "edit content" (the menu's "open" group). */
export interface BlockAction {
  id: string
  label: string
  /** The label as the Block is now ("run" / "run again"), where it differs from `label`. */
  labelFor?: (context: RenderContext, store: WorkspaceStore) => string
  /** The toolbar button's icon (without one the label is shown). */
  icon?: LucideIcon
  primary?: boolean
  /** Marked as an AI action (the toolbar draws it as such). */
  ai?: boolean
  /** Sub-modes where the action is offered; the policy of the mode still applies (§10.2). */
  modes: CanvasMode[]
  /** Both canvas and source views unless narrowed. */
  views?: ('canvas' | 'source')[]
  /** Available with these capabilities on the Block (and its source when `onSource`). */
  needs?: Capability[]
  onSource?: boolean
  when?: (context: RenderContext, store: WorkspaceStore) => boolean
  /** Why it cannot run right now (offered disabled, with the reason), or false. */
  disabled?: (context: RenderContext, store: WorkspaceStore) => string | false
  /** Shown pressed (a panel it opens is open, a node is folded). */
  active?: (context: RenderContext, store: WorkspaceStore) => boolean
  run: (context: RenderContext, store: WorkspaceStore) => void | Promise<void>
  /** Shown as a keyboard hint; the host binds it while the Block is selected. */
  key?: string
  /** The menu group: `open` for the type's "edit content" (by default the action bound to Enter), else the type's own. */
  group?: 'type' | 'open'
}

/** The stable action id (PRD §3.3): `block.<type>.<name>`; an id that already names its namespace is kept. */
export function actionStableId(type: string, id: string): string {
  if (id.includes('.')) return id
  return `block.${type}.${id.startsWith(`${type}-`) ? id.slice(type.length + 1) : id}`
}

/** What a flow page and the canvas host ask of a type (PRD §10.1: declared by the type, not listed by name in the host). */
export interface BlockTraits {
  /** A selected Block of this type starts its editor when a letter is typed (§4.4). */
  typeToEdit?: boolean
  /** A flow page shows no heading line for it (the content carries its own: text, pictures, notes, shapes, frames). */
  flowUntitled?: boolean
  /** It is not offered by a flow page's ＋ (canvas-only objects). */
  flowInsertable?: false
}

/** Insert catalog groups (UI improvement §6.3): standard objects, samples kept apart, workspace extensions. */
export type CatalogGroup = 'text' | 'data' | 'layout' | 'ai' | 'sample' | 'extension'
export const CATALOG_GROUP_LABEL = localizedLabels<CatalogGroup>({
  text: 'aiworkspace.blocks.catalogGroup.text', data: 'aiworkspace.blocks.catalogGroup.data', layout: 'aiworkspace.blocks.catalogGroup.layout',
  ai: 'aiworkspace.blocks.catalogGroup.ai', sample: 'aiworkspace.blocks.catalogGroup.sample', extension: 'aiworkspace.blocks.catalogGroup.extension',
})

export interface CatalogInfo {
  group: CatalogGroup
  description: string
  /** Other words the insert catalog finds it by. */
  keywords?: string
  /** What insertion needs first: nothing (the definition creates its own data, or is pure UI), existing data of
   * an accepted type, a file, or a workspace Block definition (`buckyos.block-def`). */
  needs: 'none' | 'data' | 'file' | 'definition'
  /** Inserted without a title prompt, then the editor opens at once (text, notes, wishes). */
  editAfterInsert?: boolean
  /** Offered in the quick insert lists (context menu, flow page insert, slash menu). The object toolbar has its own
   * fixed layout (`ObjectToolbar.tsx` `OBJECTS`). */
  standard?: boolean
  /** Further entries of the same definition with preset configuration (a shape's "text"). */
  variants?: CatalogVariant[]
  /** Its place in the tool picker of the left tool area (§4.3): entries with it form the default list, in this order
   * (ObjectToolbar reads it; none: reached through "insert…" only). */
  toolPicker?: number
}

/** A catalog entry of a definition with a preset `config` (and its own size, group, text). */
export interface CatalogVariant {
  id: string
  title: string
  group: CatalogGroup
  description: string
  config: Record<string, Json>
  size?: { w: number; h: number }
  editAfterInsert?: boolean
  standard?: boolean
  /** Choices the insert catalog offers before inserting (merged into `config`). */
  options?: { key: string; label: string; choices: { value: string; label: string }[] }[]
  /** Its place in the tool picker (see `CatalogInfo.toolPicker`). */
  toolPicker?: number
}

export interface BlockDefinition {
  /** Stable renderer id (`view.type`), e.g. `table`, `frame`, `acme.kpi`. */
  type: string
  version: number
  title: string
  /** Data types this Renderer accepts; `[]` with `allowNoSource` for pure UI Blocks. */
  accepts: string[]
  allowNoSource: boolean
  defaultSize: { w: number; h: number }
  /** Declared cost: the host limits how many editors / HTML runtimes are mounted at once (§9.3 rule 8). */
  cost: { editor: boolean; html: boolean }
  /** Static content (required): no media playback, no code, no wish execution; updates with the data. */
  Static: ComponentType<RenderContext>
  /** Low-detail rendering when the Block is small on screen (§9.3 rule 7); the host draws a placeholder otherwise. */
  Simplified?: ComponentType<RenderContext>
  /** View-mode specific reading interaction (links, previews, reading focus). */
  View?: ComponentType<RenderContext>
  /** Mounted only after explicit activation in edit mode, or directly in the data-source view. */
  Editor?: ComponentType<RenderContext>
  /** A section of the properties panel the type draws itself (§10.2); the host places it among the type's sections. */
  Inspector?: ComponentType<RenderContext>
  /** The title of that drawn section (default: the type's title). */
  inspectorTitle?: string
  /** The type's icon (flow title row, the properties panel's heading). */
  icon?: LucideIcon
  /** The sections of the type's own properties, in order (`ConfigField.section` names one; default one section). */
  sections?: { id: string; label: string }[]
  traits?: BlockTraits
  actions?: BlockAction[]
  /** Pure UI Blocks live in the BlockTree only (frame, shape); content Blocks pair with a data entity (§4.2). */
  pureUi?: boolean
  /** How "insert" creates this Block (data entity + Cell in one commit, or the Cell alone). */
  create?: (args: CreateArgs) => Operation[]
  /** The type's properties (§10.1): the properties panel shows all of them, the Block toolbar the ones marked `quick`.
   * One declaration serves both: the same value, the same write. */
  configFields?: ConfigField[]
  configSchema?: Json
  definitionKind?: BlockDefPayload['kind']
  /** Listed by the insert catalog (and the toolbars built on it); a definition without it is not offered for insertion. */
  catalog?: CatalogInfo
  /** The host frame draws nothing (§4.1); `clip` (default) cuts off and scrolls content larger than the Block,
   * `none` lets it draw outside (titles, shadows). */
  chrome?: 'none' | 'clip'
  /** The outline the hover state follows and connector ends meet (连接线实现方案 §4.3); a function reads the
   * Cell's payload only, so the canvas can resolve a target that is not mounted. */
  shape?: Shape | ((payload: CellPayload) => Shape)
  noteSpot?: { right: number; top: number } | ((payload: CellPayload) => { right: number; top: number })
  /** The anchors line ends attach to (连接线实现方案 §4.3); without it, the outline's 16 compass anchors. Ids must
   * stay stable: a line stores the id. A function reads the Cell's payload only, like `shape`. */
  anchors?: readonly AnchorDef[] | ((payload: CellPayload) => readonly AnchorDef[])
  /** `locked`: corner handles keep the proportions (Shift frees them); `free`: Shift keeps them. */
  resize?: { aspect?: 'free' | 'locked' }
  /** Hover affordances (§4.2); without it a Block with data shows the data's name. Each button names one of the type's
   * actions (`action`), so a touch reaches it from the toolbar, the menu and the phone's context window (PRD §10.1). */
  hover?: (context: RenderContext, store: WorkspaceStore) => HoverAffordance[]
}

/** One property of a type (§10.1, §10.2): its control, default, where it shows. Without `get` it reads `config.<key>` of
 * the Cell; it writes `config.<key>` (the default value stored as absent), or the config `patch` it gives, or the
 * operations of `ops` — each one undoable commit, and with several Blocks selected one commit for all of them (§10.2).
 * `set` is for a writer that cannot be one of those (it is then not offered for several Blocks at once). */
export interface ConfigField {
  key: string
  label: string
  kind: 'text' | 'textarea' | 'number' | 'select' | 'boolean' | 'color'
  options?: { value: string; label: string; icon?: LucideIcon }[]
  /** The tool id (`aiws-near-<id>`); default `<type>-<key>` with `_` as `-`. */
  id?: string
  /** The section of the properties panel: `common` (the first one), or one of the type's `sections` (default: the first). */
  section?: string
  /** Also on the Block toolbar (a colour, a menu, a toggle, a size). */
  quick?: boolean
  /** Of the whole Block's text: off the Block toolbar while the Block's Editor has its tools there, which format what is
   * selected (富文本 §2.1). */
  selectedOnly?: boolean
  /** Quick properties shown together behind one toolbar button (the shape's line tools). */
  quickGroup?: { id: string; label: string; icon: LucideIcon }
  icon?: LucideIcon
  palette?: 'fill' | 'ink'
  /** Special colour values before the palette (`none`, `auto`). */
  extras?: { value: string; label: string }[]
  default?: Json
  min?: number
  max?: number
  /** A number's toolbar choices (font sizes); the panel keeps the number field. */
  presets?: number[]
  /** Shown only for some states (a line has no fill). */
  when?: (context: RenderContext, store: WorkspaceStore) => boolean
  get?: (context: RenderContext, store: WorkspaceStore) => Json | undefined
  /** The Cell's `config` keys to write for `value` (null removes one). */
  patch?: (context: RenderContext, value: Json | null, store: WorkspaceStore) => Record<string, Json | null>
  /** The operations that write `value` (other keys, the data, another entity); none: nothing to change. */
  ops?: (context: RenderContext, store: WorkspaceStore, value: Json | null) => Promise<Operation[]>
  /** The edit history's label of a change (default "<label> → <value>"). */
  editLabel?: (value: Json | null) => string
  set?: (context: RenderContext, store: WorkspaceStore, value: Json | null) => void
  /** Why it cannot be changed now (default: the Block's read-only reason, and `update` in edit mode). */
  readOnly?: (context: RenderContext) => string | false
  /** Drawn by the toolbar as a panel with this picker instead of a menu (the shape kinds). */
  picker?: (props: { value: string; pick: (value: string) => void }) => ReactNode
}

export interface CreateArgs {
  store: WorkspaceStore
  surfaceId: string
  contentFolderId: string
  cellId: string
  dataId: string
  parentId: string
  orderKey: string
  dataOrderKey: string
  placement: Placement
  title?: string
  /** For "add existing data to the canvas": no data entity is created. */
  existingSourceId?: string
  config?: Record<string, Json>
}

export type Resolution =
  | { ok: true; definition: BlockDefinition; warning?: string }
  | { ok: false; reason: 'unknown_renderer' | 'unsupported_version' | 'type_not_accepted' | 'source_required' | 'definition_missing' | 'invalid_definition' | 'unsupported_api' | 'invalid_config' | 'data_unavailable'; detail: string; definition?: BlockDefinition }

export class BlockRegistry {
  private readonly defs = new Map<string, Map<number, BlockDefinition>>()
  private readonly listeners = new Set<() => void>()
  private version = 0

  subscribe = (listener: () => void) => {
    this.listeners.add(listener)
    return () => { this.listeners.delete(listener) }
  }
  snapshot = () => this.version

  private changed() {
    this.version += 1
    for (const listener of [...this.listeners]) listener()
  }

  register(definition: BlockDefinition): () => void {
    let versions = this.defs.get(definition.type)
    if (!versions) { versions = new Map(); this.defs.set(definition.type, versions) }
    versions.set(definition.version, definition)
    this.changed()
    return () => this.unregister(definition.type, definition.version)
  }

  unregister(type: string, version: number) {
    const versions = this.defs.get(type)
    if (!versions?.delete(version)) return
    if (versions.size === 0) this.defs.delete(type)
    this.changed()
  }

  get(type: string, version?: number): BlockDefinition | undefined {
    const versions = this.defs.get(type)
    if (!versions) return undefined
    if (version !== undefined) return versions.get(type === 'note' && version === 1 ? 2 : version)
    let best: BlockDefinition | undefined
    for (const def of versions.values()) if (!best || def.version > best.version) best = def
    return best
  }

  list(): BlockDefinition[] {
    const out: BlockDefinition[] = []
    for (const versions of this.defs.values()) for (const def of versions.values()) out.push(def)
    return out.sort((a, b) => a.type.localeCompare(b.type) || a.version - b.version)
  }

  /** Definitions that can show a data entity of `typeId` (for "add to canvas" / "add a view"). */
  forSource(typeId: string): BlockDefinition[] {
    return this.list().filter((def) => def.accepts.includes(typeId))
  }

  /** Resolve what a Cell asks for. A version the registry lacks is never silently replaced (§10.3). */
  resolve(payload: CellPayload, sourceType: string | undefined, documentDefinition?: BlockDefPayload): Resolution {
    const versions = this.defs.get(payload.view.type)
    if (!versions) return { ok: false, reason: 'unknown_renderer', detail: aiwsT('aiworkspace.blocks.resolve.unknownRenderer', { type: payload.view.type }) }
    const wanted = payload.view.version ?? 1
    let definition = this.get(payload.view.type, wanted)
    if (!definition) {
      const latest = this.get(payload.view.type)
      const text = aiwsText()
      const detail = latest
        ? text.t('aiworkspace.blocks.resolve.unsupportedVersionAvailable', { type: payload.view.type, version: wanted, versions: text.list([...versions.keys()].map(String)) })
        : text.t('aiworkspace.blocks.resolve.unsupportedVersion', { type: payload.view.type, version: wanted })
      return { ok: false, reason: 'unsupported_version', detail, definition: latest }
    }
    if (definition.definitionKind) {
      if (!documentDefinition) return { ok: false, reason: 'definition_missing', detail: aiwsT('aiworkspace.blocks.resolve.definitionMissing') }
      if (documentDefinition.kind !== definition.definitionKind) return { ok: false, reason: 'invalid_definition', detail: aiwsT('aiworkspace.blocks.resolve.definitionKind', { kind: definition.definitionKind }) }
      // a definition newer than this host is shown as its snapshot with what it needs (Q33), never run
      if (documentDefinition.kind === 'html' && htmlApiOf(documentDefinition.html) === null) {
        return { ok: false, reason: 'unsupported_api', detail: aiwsT('aiworkspace.blocks.resolve.htmlApi', { version: String(documentDefinition.html?.api_version) }) }
      }
      definition = {
        ...definition,
        title: documentDefinition.title ?? definition.title,
        accepts: documentDefinition.accepts ?? definition.accepts,
        allowNoSource: documentDefinition.allow_no_source ?? definition.allowNoSource,
        defaultSize: documentDefinition.default_size ?? definition.defaultSize,
        configSchema: documentDefinition.config_schema,
      }
    }
    if (definition.configSchema !== undefined) {
      try {
        const schema = definition.configSchema
        if (schema === null || Array.isArray(schema) || (typeof schema !== 'object' && typeof schema !== 'boolean')) throw new Error(aiwsT('aiworkspace.blocks.resolve.schemaShape'))
        const { snapshot: _snapshot, ...config } = payload.config ?? {}
        void _snapshot
        const parsed = z.fromJSONSchema(schema).safeParse(config)
        if (!parsed.success) {
          const text = aiwsText()
          return { ok: false, reason: 'invalid_config', detail: text.t('aiworkspace.blocks.resolve.invalidConfig', { issues: text.clauses(parsed.error.issues.map((i) => `${i.path.join('.')}: ${i.message}`)) }) }
        }
      } catch (error) {
        return { ok: false, reason: 'invalid_definition', detail: aiwsT('aiworkspace.blocks.resolve.schemaUnreadable', { error: error instanceof Error ? error.message : String(error) }) }
      }
    }
    if (!payload.source_ref) {
      if (!definition.allowNoSource) return { ok: false, reason: 'source_required', detail: aiwsT('aiworkspace.blocks.resolve.sourceRequired', { title: definition.title }), definition }
      return { ok: true, definition }
    }
    if (sourceType && !definition.accepts.includes(sourceType)) {
      return { ok: false, reason: 'type_not_accepted', detail: aiwsT('aiworkspace.blocks.resolve.typeNotAccepted', { title: definition.title, type: sourceType }), definition }
    }
    return { ok: true, definition }
  }
}

export const blockRegistry = new BlockRegistry()

/** Mode policy (§10.2): what each canvas sub-mode allows, regardless of which buttons are shown. */
export interface ModePolicy {
  select: boolean
  layout: boolean
  editContent: boolean
  insert: boolean
  annotate: boolean
  readingInteraction: boolean
  /** Document writes allowed at all (besides annotations in view mode, and run-mode writes with `update`, Q27). */
  writes: boolean
  /** Design / run mode (扩展控件 P2, Q27): `design` / `run` are the defaults the ▶ / ✎ switch starts from, `live`
   * runs only the Blocks marked operable on stage, `off` never runs (and cannot be switched). */
  events: 'design' | 'run' | 'live' | 'off'
}

export function modePolicy(mode: CanvasMode): ModePolicy {
  switch (mode) {
    case 'edit':
      return { select: true, layout: true, editContent: true, insert: true, annotate: true, readingInteraction: false, writes: true, events: 'design' }
    case 'view':
      return { select: true, layout: false, editContent: false, insert: false, annotate: true, readingInteraction: true, writes: false, events: 'run' }
    case 'presentation_edit':
      return { select: false, layout: false, editContent: false, insert: false, annotate: false, readingInteraction: false, writes: false, events: 'off' }
    // only Blocks marked "operable on stage" take input (the host checks `presentation.live`, §10.2)
    case 'show':
      return { select: false, layout: false, editContent: true, insert: false, annotate: false, readingInteraction: true, writes: true, events: 'live' }
    // a page of a printed PDF: nothing is selected, edited, written, played or run (打印 TODO §3.2)
    case 'print':
      return { select: false, layout: false, editContent: false, insert: false, annotate: false, readingInteraction: false, writes: false, events: 'off' }
  }
}
