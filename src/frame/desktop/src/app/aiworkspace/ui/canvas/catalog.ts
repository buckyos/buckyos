/* The insert catalog's entries (UI improvement §6.3, §7.1): built from the BlockRegistry (definitions
 * that carry `catalog` information), the Block-controls (a mind map: its container and a root, 脑图 TODO M2) and the
 * workspace's readable `buckyos.block-def` entities. The menus, the object toolbar, the context menu and the
 * catalog dialog all read this one list. */

import { CalendarDays, CalendarRange, Frame, Image, LetterText, ListChecks, ListTodo, Map as MapIcon, MousePointerClick, Network, PanelTopBottomDashed, Shapes, Sparkles, Spline, StickyNote, Table, Type, type LucideIcon } from 'lucide-react'
import type { EntityEnvelope, Json } from '../../api/types'
import { aiwsText } from '../../i18n'
import type { WorkspaceStore } from '../../state/store'
import { blockRegistry, type BlockDefinition, type CatalogGroup, type CatalogInfo, type CatalogVariant } from '../blocks/registry'
import { controlRegistry, type ContainerDefinition } from '../controls/registry'
import type { MediaFacts } from '../media/poster'

export interface CatalogEntry {
  /** `block:<type>` for a registered definition (`block:<type>:<variant>` for a variant), `def:<entity id>` for a workspace definition. */
  key: string
  /** A variant's id (its preset `config` and `size` below). */
  variant?: string
  config?: Record<string, Json>
  size?: { w: number; h: number }
  options?: CatalogVariant['options']
  definition: BlockDefinition
  catalog: CatalogInfo
  title: string
  group: CatalogGroup
  /** The workspace definition entity of an extension entry. */
  defEntity?: EntityEnvelope
}

export const STANDARD_ORDER = ['richtext', 'shape:text', 'note', 'sticky-note-wall', 'shape', 'connector', 'frame', 'mindmap', 'todo', 'calendar', 'map', 'table', 'asset', 'wish', 'button', 'label', 'pdf-frame']

/** A control as an insertable entry: its definition creates the container and the first Block (selected and edited). */
const controlEntries = new Map<string, BlockDefinition>()
function controlEntry(def: ContainerDefinition): BlockDefinition {
  let entry = controlEntries.get(def.kind)
  if (!entry) {
    entry = {
      type: def.kind, version: def.version, get title() { return def.title }, accepts: [], allowNoSource: true, pureUi: true,
      defaultSize: def.defaultSize ?? { w: 120, h: 44 }, cost: { editor: false, html: false }, Static: () => null, create: def.create,
      // a data control (to-do, calendar, map) is selected after insertion, not edited: it is used right away
      catalog: { group: def.catalogGroup ?? (def.sizing === 'box' ? 'data' : 'layout'), get description() { return def.agent.summary }, needs: 'none', editAfterInsert: def.sizing !== 'box', standard: true },
    }
    controlEntries.set(def.kind, entry)
  }
  return entry
}

/** A composite definition as an insertable entry (扩展控件 P1): the host creates the container and its slots' first
 * Blocks; the container is selected, nothing is edited. */
let composite: BlockDefinition | undefined
function compositeEntry(): BlockDefinition | undefined {
  const def = controlRegistry.get('composite')
  if (!def) return undefined
  composite ??= { ...controlEntry(def), type: 'composite', catalog: { group: 'extension', get description() { return def.agent.summary }, needs: 'none', editAfterInsert: false } }
  return composite
}

/** An entry's id in test ids and menu ids: the type, or `type-variant`. */
export const entryId = (entry: CatalogEntry) => (entry.variant ? `${entry.definition.type}-${entry.variant}` : entry.definition.type)

/** The icons of the standard entries (object toolbar, insert catalog), by `entryId`. */
export const ENTRY_ICONS: Record<string, LucideIcon> = {
  richtext: LetterText, 'shape-text': Type, note: StickyNote, shape: Shapes, connector: Spline, frame: Frame, mindmap: Network, table: Table, asset: Image, wish: Sparkles, button: MousePointerClick,
  todo: ListTodo, calendar: CalendarDays, map: MapIcon, 'table-todo': ListChecks, 'table-calendar': CalendarRange, 'pdf-frame': PanelTopBottomDashed,
}
/** The size an insertion of the entry takes. */
export const entrySize = (entry: CatalogEntry) => entry.size ?? entry.definition.defaultSize

/** Registered definitions offered for insertion; the HTML / declarative hosts are reached through workspace definitions. */
export function registryEntries(): CatalogEntry[] {
  const out: CatalogEntry[] = []
  for (const definition of blockRegistry.list()) {
    const catalog = definition.catalog
    if (!catalog || !definition.create || catalog.needs === 'definition') continue
    if (out.some((entry) => entry.definition.type === definition.type)) continue
    const latest = blockRegistry.get(definition.type) ?? definition
    out.push({ key: `block:${latest.type}`, definition: latest, catalog, title: latest.title, group: catalog.group })
    for (const v of catalog.variants ?? []) {
      out.push({
        key: `block:${latest.type}:${v.id}`, variant: v.id, config: v.config, size: v.size, options: v.options, definition: latest, title: v.title, group: v.group,
        catalog: { group: v.group, description: v.description, needs: 'none', editAfterInsert: v.editAfterInsert, standard: v.standard },
      })
    }
  }
  for (const def of controlRegistry.list()) {
    // composite instances are inserted from their definitions (the extension entries), never as a bare host
    if (def.kind === 'composite') continue
    const definition = controlEntry(def)
    out.push({ key: `control:${def.kind}`, definition, catalog: definition.catalog!, title: definition.title, group: definition.catalog!.group })
  }
  const rank = (entry: CatalogEntry) => { const i = STANDARD_ORDER.indexOf(entry.variant ? `${entry.definition.type}:${entry.variant}` : entry.definition.type); return i < 0 ? 100 : i }
  const { compare } = aiwsText()
  return out.sort((a, b) => rank(a) - rank(b) || compare(a.title, b.title))
}

/** The workspace's Block definitions (extensions), as insertable entries. */
export function extensionEntries(store: WorkspaceStore): CatalogEntry[] {
  const out: CatalogEntry[] = []
  for (const entity of store.outline.all()) {
    if (entity.deleted || entity.type_id !== 'buckyos.block-def') continue
    const host = entity.def_kind === 'composite' ? compositeEntry() : entity.def_kind ? blockRegistry.get(entity.def_kind) : undefined
    if (!host?.catalog || !host.create) continue
    out.push({ key: `def:${entity.entity_id}`, definition: host, catalog: host.catalog, title: entity.title ?? entity.name ?? entity.entity_id, group: 'extension', defEntity: entity })
  }
  const { compare } = aiwsText()
  return out.sort((a, b) => compare(a.title, b.title))
}

export function allEntries(store: WorkspaceStore): CatalogEntry[] {
  return [...registryEntries(), ...extensionEntries(store)]
}

/** What one insertion carries besides the definition. */
export interface InsertRequest {
  entry: CatalogEntry
  title?: string
  /** Existing data the new Block shows (needs `data`, or an extension that binds data). */
  sourceId?: string
  /** The file to upload first (needs `file`). */
  file?: File
  /** What is already known of `file` (its poster, size, length; 多媒体对象 §3), else worked out on insertion. */
  facts?: MediaFacts
  config?: Record<string, Json>
  /** A control instance's named data bindings (`bindings` of the new Cell; 扩展控件 P0). */
  bindings?: Record<string, string>
  /** Handed over from elsewhere ("Import to AI Workspace…"): a phone, which views a free canvas, takes it as it takes
   * handwriting there — by the right to add, not by the mode. */
  handover?: boolean
}

/** Data entities of the data tree a definition can show (for "needs data" and "add existing data"). */
export function dataFor(store: WorkspaceStore, accepts: string[] | null): EntityEnvelope[] {
  return store.outline.all().filter((e) => !e.deleted && e.type_id !== 'buckyos.cell' && e.type_id !== 'buckyos.container' && e.type_id !== 'buckyos.block-def'
    && (!accepts || accepts.includes(e.type_id)) && store.outline.ancestors(e.entity_id).includes('data'))
}

/** Why an entry cannot be inserted without a further step (its needs), or null when it can be inserted at once. */
export function pendingNeed(entry: CatalogEntry): 'data' | 'file' | null {
  if (entry.catalog.needs === 'data') return 'data'
  if (entry.catalog.needs === 'file') return 'file'
  return null
}
