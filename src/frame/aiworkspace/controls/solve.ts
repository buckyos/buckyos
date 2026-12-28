/* Resolving a control's Blocks from the outline (脑图方案 §5.3–§5.4, R7, R24): sizes first (a number the user set, a
 * text node's title, a nested control's own box — inner controls are solved first, bottom-up), then the control's
 * layout. Only the outline is read: kind, view, title, placement, side, branch colour, a control's config. Shared by
 * the canvas, the static SVG and the exports, so every reader sees the same map. */

import { solveComposite } from './composite.ts'
import { COMPOSITE, isControlKind, isDataControl, isTextView } from './contract.ts'
import { PDF_FRAME, solvePdfFrame } from './pdfframe.ts'
import { solveWall, STICKY_NOTE_WALL } from './stickyNoteWall.ts'
import { readLabelLook } from './label.ts'
import { NODE_PAD, NodeMeasurer } from './measure.ts'
import { num, type StoredPlacement } from './placement.ts'
import { layoutTree, mindmapConfig, type LaidNode, type MindmapConfig, type Rect, type TreeLayout, type TreeNode } from './tree.ts'

/** The outline fields a control reads (an `EntityEnvelope` has them). */
export interface ControlEntity {
  entity_id: string
  type_id: string
  kind?: string | null
  view_type?: string | null
  title?: string | null
  placement?: Partial<StoredPlacement> | null
  side?: string | null
  branch_color?: string | null
  config?: unknown
  /** A composite's definition, a Block's slot in it, and a composite definition's projection (扩展控件 P1). */
  def_id?: string | null
  slot?: string | null
  composition?: unknown
  config_defaults?: unknown
}

export interface ControlSource {
  get(id: string): ControlEntity | undefined
  childrenOf(id: string): ControlEntity[]
}

export interface SolveOptions {
  measurer: NodeMeasurer
  /** The nodes the reader folded in this control (none: all expanded, as published pages, exports and Agents see). */
  collapsed?: (containerId: string) => ReadonlySet<string> | undefined
  /** The size of a Block without a numeric one (a non-text view the core would refuse, an old document). */
  fallbackSize?: (e: ControlEntity) => { w: number; h: number }
  /** How many items a composite's projection has now (the reader's data; absent: one row is reserved). */
  projectionCount?: (containerId: string, projection: string) => number | undefined
}

export interface SolvedControl {
  id: string
  config: MindmapConfig
  layout: TreeLayout
  /** Nested controls among the nodes, solved first. */
  nested: Map<string, SolvedControl>
  /** A composite's projection regions (relative to its origin), by projection name. */
  regions?: Map<string, Rect>
}

/** Is `e` a Block that belongs to the tree of a control (a Cell, or a container drawn on a canvas)? */
const isBlock = (e: ControlEntity) => e.type_id === 'buckyos.cell' || (e.type_id === 'buckyos.container' && e.kind !== 'surface' && e.kind !== 'folder')

export function solveControl(src: ControlSource, containerId: string, opts: SolveOptions): SolvedControl {
  const container = src.get(containerId)
  const config = mindmapConfig(container?.config)
  const folded = opts.collapsed?.(containerId)
  const nested = new Map<string, SolvedControl>()
  const fallback = opts.fallbackSize ?? (() => ({ w: 160, h: 90 }))
  const node = (e: ControlEntity, depth: number): TreeNode => {
    const p = e.placement ?? {}
    const pin = { ...(num(p.x) !== undefined ? { x: num(p.x) } : {}), ...(num(p.y) !== undefined ? { y: num(p.y) } : {}) }
    const side: { side?: 'left' | 'right' } = e.side === 'left' || e.side === 'right' ? { side: e.side } : {}
    if (e.type_id === 'buckyos.container') {
      if (isControlKind(e.kind)) {
        // a control inside a control (R24): its own box, already solved, is this node's size
        const inner = solveAny(src, e.entity_id, opts)
        nested.set(e.entity_id, inner)
        const b = inner.layout.bounds
        return { id: e.entity_id, w: b.w, h: b.h, offset: { x: b.x, y: b.y }, ...pin, ...side, children: [] }
      }
      const f = fallback(e)
      return { id: e.entity_id, w: num(p.w) ?? f.w, h: num(p.h) ?? f.h, ...pin, ...side, children: [] }
    }
    let w = num(p.w)
    let h = num(p.h)
    if ((w === undefined || h === undefined) && isTextView(e.view_type)) {
      const look = e.view_type === 'mindnode' || e.view_type === 'label' ? readLabelLook(e.config) : undefined
      const m = opts.measurer.measure(e.title, depth, w !== undefined ? Math.max(1, w - NODE_PAD.x * 2) : undefined, look)
      w ??= m.w
      h ??= m.h
    }
    if (w === undefined || h === undefined) {
      const f = fallback(e)
      w ??= f.w
      h ??= f.h
    }
    const kids = src.childrenOf(e.entity_id).filter(isBlock)
    return { id: e.entity_id, w, h, ...pin, ...side, collapsed: !!folded?.has(e.entity_id) && kids.length > 0, children: kids.map((c) => node(c, depth + 1)) }
  }
  const roots = src.childrenOf(containerId).filter(isBlock).map((e) => node(e, 0))
  return { id: containerId, config, layout: layoutTree(roots, config), nested }
}

/** A data control (to-do, calendar): no Blocks to lay out, its box is the size its user gave it (its own reader
 * projects the records into it). */
export function solveBox(src: ControlSource, containerId: string, opts: SolveOptions): SolvedControl {
  const container = src.get(containerId)
  const p = container?.placement ?? {}
  const f = container ? opts.fallbackSize?.(container) : undefined
  const w = num(p.w) ?? f?.w ?? 480
  const h = num(p.h) ?? f?.h ?? 360
  return { id: containerId, config: mindmapConfig(undefined), layout: { nodes: new Map(), bounds: { x: 0, y: 0, w, h } }, nested: new Map() }
}

/** Solve any control by its kind: a composite from its definition's composition, a data control by its box, a PDF
 * Frame by its page shape, a mind map as a tree. */
export function solveAny(src: ControlSource, containerId: string, opts: SolveOptions): SolvedControl {
  const kind = src.get(containerId)?.kind
  if (kind === STICKY_NOTE_WALL) return solveWall(src, containerId)
  if (kind === COMPOSITE) return solveComposite(src, containerId, opts)
  if (isDataControl(kind)) return solveBox(src, containerId, opts)
  if (kind === PDF_FRAME) return solvePdfFrame(src, containerId, opts)
  return solveControl(src, containerId, opts)
}

export interface PlacedNode extends LaidNode {
  /** The control laying this node out. */
  control: string
}

export interface PlacedControl {
  /** The control's box in the caller's coordinates. */
  box: Rect
  /** Its origin (the first root's top-left): what its stored x / y name. */
  origin: { x: number; y: number }
  solved: SolvedControl
}

/** World rectangles of a solved control placed with its origin at `origin`, nested controls included (each node
 * once, in pre-order). `out` collects nodes, `controls` every control's box. */
export function placeControl(solved: SolvedControl, origin: { x: number; y: number }, out = new Map<string, PlacedNode>(), controls = new Map<string, PlacedControl>()): { nodes: Map<string, PlacedNode>; controls: Map<string, PlacedControl> } {
  const b = solved.layout.bounds
  controls.set(solved.id, { box: { x: origin.x + b.x, y: origin.y + b.y, w: b.w, h: b.h }, origin, solved })
  for (const l of solved.layout.nodes.values()) {
    out.set(l.id, { ...l, x: origin.x + l.x, y: origin.y + l.y, control: solved.id })
    const inner = solved.nested.get(l.id)
    if (inner) placeControl(inner, { x: origin.x + l.x - inner.layout.bounds.x, y: origin.y + l.y - inner.layout.bounds.y }, out, controls)
  }
  return { nodes: out, controls }
}
