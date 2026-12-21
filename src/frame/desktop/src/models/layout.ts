/**
 * Layout helper functions extracted from DesktopRoute.
 *
 * Pure functions for grid computation, layout resolution,
 * dead-zone migration, and position management.
 *
 * ## Design (proposal: desktop-grid)
 *
 * - **Slot-first**: the logical slot index (column-major on desktop,
 *   row-major on mobile) is the single source of truth.
 *   Pixel coordinates are derived from it at render time.
 * - **Page + Slot**: layout is `pages[pageIndex].slots[slotIndex]`,
 *   not a flat global array.
 * - **Tail-append, no hole-filling**: unpositioned items are appended
 *   after `maxUsedSlot + 1`; user-created gaps are preserved.
 * - **Fixed desktop cell size**: determined by density tier, not by
 *   stretching to fill the viewport.
 * - **Resize / drag separation**: resize reflow and drag collision
 *   use different rule sets (handled in the store layer).
 */
import type {
  DeadZone,
  DesktopPageState,
  FormFactor,
  LayoutItem,
  LayoutState,
  PlacementType,
  WindowAppearancePreferences,
  WindowGeometry,
} from './ui'
import {
  defaultWindowAppearancePreferences,
  windowAppearancePreferencesSchema,
} from './ui'

// ---------------------------------------------------------------------------
// Storage keys
// ---------------------------------------------------------------------------

/** Debugging only: pretends the page runs in another container. */
export const debugRuntimeContainerKey = 'buckyos.debug.runtimeContainer'
export const windowGeometryStorageKey = 'buckyos.window-geometry.desktop.v1'
export const windowAppearanceStorageKey = 'buckyos.window-appearance.v1'
export const desktopTaskbarPinnedStorageKey = 'buckyos.desktop.taskbar-pinned.v1'
/** v2: the default pins became MessageHub, AI Workspace, HomeStation and AI Center. */
export const desktopTaskbarAppsStorageKey = 'buckyos.desktop.taskbar-apps.v2'

export function layoutStorageKey(formFactor: FormFactor, userId: string) {
  return `buckyos.layout.${formFactor}.v4.${encodeURIComponent(userId)}`
}

export function deadZoneStorageKey(formFactor: FormFactor) {
  return `buckyos.dead-zone.${formFactor}.v1`
}

export function readDeviceDeadZone(formFactor: FormFactor): DeadZone | undefined {
  return readJson<DeadZone>(deadZoneStorageKey(formFactor))
    ?? readJson<LayoutState>(`buckyos.layout.${formFactor}.v3`)?.deadZone
}

// ---------------------------------------------------------------------------
// JSON helpers (localStorage)
// ---------------------------------------------------------------------------

export function readJson<T>(key: string): T | null {
  const raw = window.localStorage.getItem(key)
  if (!raw) return null
  try {
    return JSON.parse(raw) as T
  } catch {
    return null
  }
}

export function writeJson<T>(key: string, value: T) {
  window.localStorage.setItem(key, JSON.stringify(value))
}

// ---------------------------------------------------------------------------
// Window geometry helpers
// ---------------------------------------------------------------------------

// Re-export WindowGeometry from ui.ts (canonical definition)
export type { WindowGeometry } from './ui'
export type WindowGeometryMap = Record<string, WindowGeometry>

export function isFiniteNumber(value: unknown): value is number {
  return typeof value === 'number' && Number.isFinite(value)
}

export function sanitizeWindowGeometryMap(input: unknown): WindowGeometryMap {
  if (!input || typeof input !== 'object') return {}

  return Object.fromEntries(
    Object.entries(input).flatMap(([appId, geometry]) => {
      if (
        !geometry ||
        typeof geometry !== 'object' ||
        !isFiniteNumber((geometry as WindowGeometry).x) ||
        !isFiniteNumber((geometry as WindowGeometry).y) ||
        !isFiniteNumber((geometry as WindowGeometry).width) ||
        !isFiniteNumber((geometry as WindowGeometry).height)
      ) {
        return []
      }
      return [[appId, geometry as WindowGeometry]]
    }),
  )
}

export function sameWindowGeometry(
  left: WindowGeometry | undefined,
  right: WindowGeometry,
) {
  return (
    left?.x === right.x &&
    left?.y === right.y &&
    left?.width === right.width &&
    left?.height === right.height
  )
}

export function clamp(value: number, min: number, max: number) {
  return Math.min(Math.max(value, min), max)
}

// ---------------------------------------------------------------------------
// Window appearance
// ---------------------------------------------------------------------------

export function readWindowAppearancePreferences(): WindowAppearancePreferences {
  const parsed = windowAppearancePreferencesSchema.safeParse(
    readJson(windowAppearanceStorageKey),
  )
  return parsed.success ? parsed.data : { ...defaultWindowAppearancePreferences }
}

// ---------------------------------------------------------------------------
// Grid spec helpers
// ---------------------------------------------------------------------------

/** Density tier for the grid slot system. */
export type GridDensity = 'small' | 'medium' | 'large'

export const densityRowHeight: Record<GridDensity, number> = {
  small: 92,
  medium: 108,
  large: 124,
}

export const GRID_GAP = 2

/**
 * Maximum width (px) a single grid cell may occupy on desktop.
 * When the container is wide enough that cells would exceed this,
 * more columns are added to keep cells compact.
 */
export const MAX_CELL_WIDTH = 110

/** Minimum columns on desktop so the grid never looks too sparse. */
export const MIN_DESKTOP_COLS = 6

/** Compute column count so that each cell stays within MAX_CELL_WIDTH. */
export function columnsForWidth(width: number): number {
  const cols = Math.ceil((width + GRID_GAP) / (MAX_CELL_WIDTH + GRID_GAP))
  return Math.max(MIN_DESKTOP_COLS, cols)
}

/**
 * Fixed row height for desktop by density tier.
 * Desktop cells do NOT stretch — extra space becomes margin.
 */
export const desktopFixedRowHeight: Record<GridDensity, number> = {
  small: 78,
  medium: 92,
  large: 108,
}

/**
 * Minimum row height on desktop -- more compact than the density value.
 * icon-padding-top(10) + icon(48) + label-padding(4) + 1 line(16) = 78
 */
export const DESKTOP_MIN_ROW_HEIGHT = 78

/**
 * Compute how many rows fit in the available height.
 * Desktop uses fixed cell height (by density); mobile uses density row height.
 */
export function rowsForHeight(
  height: number,
  density: GridDensity,
  isMobile: boolean,
): number {
  const slotH = isMobile ? densityRowHeight[density] : desktopFixedRowHeight[density]
  const rows = Math.max(1, Math.floor((height + GRID_GAP) / (slotH + GRID_GAP)))
  if (isMobile && density !== 'large' && rows < 5 && stretchedRowHeight(height, 5) >= 90) return 5
  return rows
}

/**
 * Compute actual row height so the grid fills the entire container height evenly.
 * Used for mobile only. Desktop uses fixed row height.
 */
export function stretchedRowHeight(height: number, rows: number): number {
  if (rows <= 0) return densityRowHeight.medium
  return (height - (rows - 1) * GRID_GAP) / rows
}

/**
 * Return the fixed row height for desktop, or stretched height for mobile.
 */
export function effectiveRowHeight(
  height: number,
  rows: number,
  density: GridDensity,
  isMobile: boolean,
): number {
  if (isMobile) {
    return stretchedRowHeight(height, rows)
  }
  return desktopFixedRowHeight[density]
}

// ---------------------------------------------------------------------------
// Slot ↔ grid-coordinate conversion
// ---------------------------------------------------------------------------

export type ScanOrder = 'row-major' | 'col-major'

/**
 * Convert a linear slot index to (x, y) grid coordinates.
 *
 * - column-major (desktop): slot = col * rows + row → x=col, y=row
 * - row-major (mobile):     slot = row * cols + col → x=col, y=row
 */
export function slotToCoord(
  slot: number,
  cols: number,
  rows: number,
  order: ScanOrder,
): { x: number; y: number } {
  if (order === 'col-major') {
    const col = Math.floor(slot / rows)
    const row = slot % rows
    return { x: col, y: row }
  }
  // row-major
  const row = Math.floor(slot / cols)
  const col = slot % cols
  return { x: col, y: row }
}

/**
 * Convert (x, y) grid coordinates to a linear slot index.
 */
export function coordToSlot(
  x: number,
  y: number,
  cols: number,
  rows: number,
  order: ScanOrder,
): number {
  if (order === 'col-major') {
    return x * rows + y
  }
  return y * cols + x
}

/**
 * Page capacity = rows * cols (total number of 1×1 slots per page).
 */
export function pageCapacity(cols: number, rows: number): number {
  return cols * rows
}

// ---------------------------------------------------------------------------
// Max-used-slot & tail-append helpers
// ---------------------------------------------------------------------------

/**
 * Return the highest slot index occupied on a page, or -1 if the page is empty.
 * Uses column-major or row-major depending on scanOrder.
 */
export function getMaxUsedSlot(
  page: DesktopPageState,
  cols: number,
  rows: number,
  order: ScanOrder,
): number {
  let maxSlot = -1
  for (const item of page.items) {
    if (item.x !== undefined && item.y !== undefined) {
      // Always derive from x/y against the grid we are laying out for: a
      // stored slotIndex may have been computed for a different row count
      // (the store starts with a default grid before the container is
      // measured) and would then point at the wrong cell.
      for (let dx = 0; dx < item.w; dx++) {
        for (let dy = 0; dy < item.h; dy++) {
          const slot = coordToSlot(item.x + dx, item.y + dy, cols, rows, order)
          maxSlot = Math.max(maxSlot, slot)
        }
      }
    } else if (item.slotIndex !== undefined) {
      const endSlot = item.slotIndex + (item.w - 1) * (order === 'col-major' ? rows : 1)
        + (item.h - 1) * (order === 'col-major' ? 1 : cols)
      maxSlot = Math.max(maxSlot, endSlot)
    }
  }
  return maxSlot
}

/**
 * Recompute `slotIndex` for every positioned item against the given grid.
 * Returns the same object when nothing changed.
 */
export function refreshSlotIndexes(
  layout: LayoutState,
  cols: number,
  rows: number,
): LayoutState {
  const order: ScanOrder = layout.formFactor === 'mobile' ? 'row-major' : 'col-major'
  let anyChanged = false
  const pages = layout.pages.map((page) => {
    let pageChanged = false
    const items = page.items.map((item) => {
      if (item.x === undefined || item.y === undefined) return item
      const slot = coordToSlot(item.x, item.y, cols, rows, order)
      if (item.slotIndex === slot) return item
      pageChanged = true
      return { ...item, slotIndex: slot }
    })
    if (pageChanged) anyChanged = true
    return pageChanged ? { ...page, items } : page
  })
  return anyChanged ? { ...layout, pages } : layout
}

/** Axis-aligned cell rectangle on the grid. */
export interface GridRect {
  x: number
  y: number
  w: number
  h: number
}

export function rectsOverlap(a: GridRect, b: GridRect): boolean {
  return !(
    a.x + a.w <= b.x ||
    b.x + b.w <= a.x ||
    a.y + a.h <= b.y ||
    b.y + b.h <= a.y
  )
}

/** A resize handle: the edges it moves, -1 the left/top one, 1 the right/bottom one, 0 neither. */
export interface ResizeEdges {
  dx: -1 | 0 | 1
  dy: -1 | 0 | 1
}

/**
 * `start` with the edges of `edges` moved by `cols` × `rows` cells, kept within `min`/`max` and the grid. A moved
 * left or top edge keeps the opposite edge where it was.
 */
export function resizeGridRect(
  start: GridRect,
  edges: ResizeEdges,
  delta: { cols: number; rows: number },
  limits: { min: { w: number; h: number }; max: { w: number; h: number } },
  grid: { cols: number; rows: number },
): GridRect {
  const axis = (pos: number, size: number, edge: -1 | 0 | 1, by: number, min: number, max: number, extent: number) => {
    if (edge === 0) return { pos, size }
    // The room on the side that moves: up to the grid's far edge, or back to its start.
    const room = edge === 1 ? extent - pos : pos + size
    const next = clamp(size + edge * by, Math.min(min, room), Math.min(max, room))
    return { pos: edge === 1 ? pos : pos + size - next, size: next }
  }
  const x = axis(start.x, start.w, edges.dx, delta.cols, limits.min.w, limits.max.w, grid.cols)
  const y = axis(start.y, start.h, edges.dy, delta.rows, limits.min.h, limits.max.h, grid.rows)
  return { x: x.pos, y: y.pos, w: x.size, h: y.size }
}

// ---------------------------------------------------------------------------
// Grid slot scanning (tail-append — no hole filling)
// ---------------------------------------------------------------------------

function fits(
  page: DesktopPageState,
  x: number,
  y: number,
  w: number,
  h: number,
  cols: number,
  rows: number,
  excludeId?: string,
) {
  if (x + w > cols || y + h > rows) return false
  return !page.items.some((item) => {
    if (item.id === excludeId) return false
    if (item.x === undefined || item.y === undefined) return false
    return !(
      x + w <= item.x ||
      item.x + item.w <= x ||
      y + h <= item.y ||
      item.y + item.h <= y
    )
  })
}

/**
 * Find a slot at the tail of the page (after maxUsedSlot).
 * Implements the "tail-append, no hole-filling" policy from the proposal.
 *
 * For 1×1 items this is simply `maxUsedSlot + 1` if it's within capacity.
 * For multi-cell items we scan from that point forward.
 */
export function findTailSlot(
  page: DesktopPageState,
  w: number,
  h: number,
  cols: number,
  rows: number,
  scanOrder: ScanOrder = 'row-major',
): { x: number; y: number } | null {
  const maxSlot = getMaxUsedSlot(page, cols, rows, scanOrder)
  const cap = pageCapacity(cols, rows)
  const startSlot = maxSlot + 1

  if (startSlot >= cap && w === 1 && h === 1) return null

  // For 1×1 items, take the first free slot from startSlot on. The tail is
  // normally free by construction; the occupancy check only guards against
  // inconsistent input (e.g. positions from a differently sized grid).
  if (w === 1 && h === 1) {
    for (let slot = startSlot; slot < cap; slot++) {
      const coord = slotToCoord(slot, cols, rows, scanOrder)
      if (fits(page, coord.x, coord.y, 1, 1, cols, rows)) return coord
    }
    return null
  }

  // For multi-cell items, scan from startSlot
  if (scanOrder === 'col-major') {
    const startCol = Math.floor(startSlot / rows)
    const startRow = startSlot % rows
    for (let x = startCol; x + w <= cols; x++) {
      const sy = x === startCol ? startRow : 0
      for (let y = sy; y + h <= rows; y++) {
        if (fits(page, x, y, w, h, cols, rows)) return { x, y }
      }
    }
  } else {
    const startRow = Math.floor(startSlot / cols)
    const startCol = startSlot % cols
    for (let y = startRow; y + h <= rows; y++) {
      const sx = y === startRow ? startCol : 0
      for (let x = sx; x + w <= cols; x++) {
        if (fits(page, x, y, w, h, cols, rows)) return { x, y }
      }
    }
  }
  return null
}

// ---------------------------------------------------------------------------
// Layout resolution
// ---------------------------------------------------------------------------

/**
 * Mark positioned items as unpositioned when their position exceeds
 * the current grid bounds (slot >= pageCapacity).
 * Also marks their slotIndex as undefined and records preferredPage.
 */
export function invalidatePositions(
  layout: LayoutState,
  cols: number,
  rows: number,
): LayoutState {
  let anyChanged = false
  const cap = pageCapacity(cols, rows)
  const order: ScanOrder = layout.formFactor === 'mobile' ? 'row-major' : 'col-major'

  const pages = layout.pages.map((page, pageIdx) => {
    let pageChanged = false
    const items = page.items.map((item) => {
      if (item.x === undefined || item.y === undefined) return item
      if (item.x + item.w > cols || item.y + item.h > rows) {
        pageChanged = true
        return {
          ...item,
          x: undefined,
          y: undefined,
          slotIndex: undefined,
          preferredPage: item.preferredPage ?? pageIdx,
          placementType: 'reflow' as PlacementType,
        }
      }
      // Also check slotIndex against capacity
      const slot = coordToSlot(item.x, item.y, cols, rows, order)
      if (slot >= cap) {
        pageChanged = true
        return {
          ...item,
          x: undefined,
          y: undefined,
          slotIndex: undefined,
          preferredPage: item.preferredPage ?? pageIdx,
          placementType: 'reflow' as PlacementType,
        }
      }
      return item
    })
    if (pageChanged) anyChanged = true
    return pageChanged ? { ...page, items } : page
  })
  return anyChanged ? { ...layout, pages } : layout
}

/**
 * Resolve all unpositioned items by placing them at the tail of each page.
 * Returns a fully-positioned layout suitable for rendering.
 *
 * Unpositioned items are sorted by:
 *   1. preferredPage (try to stay on preferred page)
 *   2. original slotIndex (if available)
 *   3. seq (install order)
 */
export function resolveLayout(
  layout: LayoutState,
  cols: number,
  rows: number,
  scanOrder: ScanOrder = 'row-major',
): LayoutState {
  const unpositioned: Array<{ item: LayoutItem; sourcePageIdx: number }> = []
  const resolvedPages: DesktopPageState[] = layout.pages.map((page, pageIdx) => ({
    ...page,
    items: page.items.filter((item) => {
      if (item.x === undefined || item.y === undefined) {
        unpositioned.push({ item, sourcePageIdx: pageIdx })
        return false
      }
      return true
    }),
  }))

  if (unpositioned.length === 0) return layout

  // Sort unpositioned items for stable placement
  unpositioned.sort((a, b) => {
    const prefA = a.item.preferredPage ?? a.sourcePageIdx
    const prefB = b.item.preferredPage ?? b.sourcePageIdx
    if (prefA !== prefB) return prefA - prefB
    const slotA = a.item.slotIndex ?? Infinity
    const slotB = b.item.slotIndex ?? Infinity
    if (slotA !== slotB) return slotA - slotB
    const seqA = a.item.seq ?? Infinity
    const seqB = b.item.seq ?? Infinity
    return seqA - seqB
  })

  for (const { item } of unpositioned) {
    const preferredPage = item.preferredPage ?? 0
    let placed = false

    // The system info card's first automatic placement goes to the left column, below the widgets there.
    // An item moved to a page by hand (`manual`) takes any free room on that page, like every other item.
    if (
      layout.formFactor === 'desktop' &&
      item.type === 'widget' &&
      item.widgetType === 'system-info' &&
      (item.placementType ?? 'auto') === 'auto' &&
      item.h <= rows &&
      item.w <= cols
    ) {
      for (let pi = preferredPage; pi <= resolvedPages.length; pi++) {
        const page = resolvedPages[pi] ?? { id: `${layout.formFactor}-page-${pi + 1}`, items: [] }
        const bottom = Math.max(0, ...page.items.filter((other) => other.type === 'widget' && other.x === 0 && other.y !== undefined).map((other) => other.y! + other.h))
        const y = Array.from({ length: Math.max(0, rows - item.h - bottom + 1) }, (_, offset) => bottom + offset)
          .find((row) => fits(page, 0, row, item.w, item.h, cols, rows))
        if (y === undefined) continue
        if (!resolvedPages[pi]) resolvedPages.push(page)
        page.items.push({ ...item, x: 0, y, slotIndex: coordToSlot(0, y, cols, rows, scanOrder), preferredPage: pi, placementType: item.placementType ?? 'auto' })
        placed = true
        break
      }
      if (placed) continue
    }

    // Try from preferredPage onward
    for (let pi = preferredPage; pi < resolvedPages.length; pi++) {
      const slot = findTailSlot(resolvedPages[pi], item.w, item.h, cols, rows, scanOrder)
      if (slot) {
        const slotIdx = coordToSlot(slot.x, slot.y, cols, rows, scanOrder)
        resolvedPages[pi].items.push({
          ...item,
          x: slot.x,
          y: slot.y,
          slotIndex: slotIdx,
          placementType: item.placementType ?? 'auto',
        })
        placed = true
        break
      }
    }
    // Also try pages before preferredPage if not placed
    if (!placed) {
      for (let pi = 0; pi < preferredPage && pi < resolvedPages.length; pi++) {
        const slot = findTailSlot(resolvedPages[pi], item.w, item.h, cols, rows, scanOrder)
        if (slot) {
          const slotIdx = coordToSlot(slot.x, slot.y, cols, rows, scanOrder)
          resolvedPages[pi].items.push({
            ...item,
            x: slot.x,
            y: slot.y,
            slotIndex: slotIdx,
            placementType: item.placementType ?? 'auto',
          })
          placed = true
          break
        }
      }
    }
    if (!placed) {
      resolvedPages.push({
        id: `${layout.formFactor}-page-${resolvedPages.length + 1}`,
        items: [{ ...item, x: 0, y: 0, slotIndex: 0, placementType: item.placementType ?? 'auto' }],
      })
    }
  }
  return { ...layout, pages: resolvedPages }
}

export function keepUnshownPositions(
  saved: LayoutState,
  before: LayoutState,
  after: DesktopPageState[],
): DesktopPageState[] {
  const rect = (item: LayoutItem, page: number) => `${page}:${item.x}:${item.y}:${item.w}:${item.h}`
  const shown = new Map<string, string>()
  before.pages.forEach((page, index) => page.items.forEach((item) => shown.set(item.id, rect(item, index))))
  const kept = new Map<string, { page: number; item: LayoutItem }>()
  saved.pages.forEach((page, index) => {
    for (const item of page.items) {
      if (item.x === undefined || item.y === undefined) continue
      if (shown.get(item.id) !== rect(item, index)) kept.set(item.id, { page: index, item })
    }
  })
  const pages = after.map((page) => ({ ...page, items: [] as LayoutItem[] }))
  after.forEach((page, index) => {
    for (const item of page.items) {
      const keep = kept.get(item.id)
      if (!keep || shown.get(item.id) !== rect(item, index)) {
        pages[index].items.push(item)
        continue
      }
      while (pages.length <= keep.page) pages.push({ id: `${saved.formFactor}-page-${pages.length + 1}`, items: [] })
      pages[keep.page].items.push({ ...item, x: keep.item.x, y: keep.item.y, slotIndex: keep.item.slotIndex, preferredPage: keep.item.preferredPage, placementType: keep.item.placementType })
    }
  })
  return pages
}

// ---------------------------------------------------------------------------
// Drag collision helpers
// ---------------------------------------------------------------------------

/**
 * Find the nearest position where a `size`-shaped rect fully fits on the
 * grid without overlapping any rect in `blocked`.
 *
 * Nearest by Manhattan distance from `from` (the displaced item's current
 * top-left), tie-break by scan-order slot index.
 */
export function findNearestFittingRect(
  from: { x: number; y: number },
  size: { w: number; h: number },
  blocked: GridRect[],
  cols: number,
  rows: number,
  order: ScanOrder,
): { x: number; y: number } | null {
  const cap = pageCapacity(cols, rows)

  let best: { x: number; y: number; dist: number; slot: number } | null = null

  for (let slot = 0; slot < cap; slot++) {
    const coord = slotToCoord(slot, cols, rows, order)
    if (coord.x + size.w > cols || coord.y + size.h > rows) continue
    const rect: GridRect = { x: coord.x, y: coord.y, w: size.w, h: size.h }
    if (blocked.some((b) => rectsOverlap(rect, b))) continue
    const dist = Math.abs(coord.x - from.x) + Math.abs(coord.y - from.y)
    if (!best || dist < best.dist || (dist === best.dist && slot < best.slot)) {
      best = { x: coord.x, y: coord.y, dist, slot }
    }
  }

  return best ? { x: best.x, y: best.y } : null
}

/**
 * Reorder items within a full page: shift items between source and target
 * slots to make room. Returns a new items array with updated positions.
 *
 * - If source < target: items in (source+1..target) shift back by 1
 * - If source > target: items in (target..source-1) shift forward by 1
 */
export function reorderWithinPage(
  page: DesktopPageState,
  sourceSlot: number,
  targetSlot: number,
  cols: number,
  rows: number,
  order: ScanOrder,
): DesktopPageState {
  if (sourceSlot === targetSlot) return page

  // Build slot→item map
  const slotMap = new Map<number, LayoutItem>()
  let draggedItem: LayoutItem | undefined
  for (const item of page.items) {
    if (item.x === undefined || item.y === undefined) continue
    const slot = coordToSlot(item.x, item.y, cols, rows, order)
    if (slot === sourceSlot) {
      draggedItem = item
    } else {
      slotMap.set(slot, item)
    }
  }

  if (!draggedItem) return page

  // Shift items
  const lo = Math.min(sourceSlot, targetSlot)
  const hi = Math.max(sourceSlot, targetSlot)
  const newItems: LayoutItem[] = []

  // Items outside the range stay where they are
  for (const item of page.items) {
    if (item.x === undefined || item.y === undefined) {
      newItems.push(item)
      continue
    }
    const slot = coordToSlot(item.x, item.y, cols, rows, order)
    if (slot === sourceSlot) continue // handle separately
    if (slot < lo || slot > hi) {
      newItems.push(item)
      continue
    }
    // Item is in the shift range
    const newSlot = sourceSlot < targetSlot ? slot - 1 : slot + 1
    const coord = slotToCoord(newSlot, cols, rows, order)
    newItems.push({
      ...item,
      x: coord.x,
      y: coord.y,
      slotIndex: newSlot,
      placementType: 'manual',
    })
  }

  // Place dragged item at target
  const targetCoord = slotToCoord(targetSlot, cols, rows, order)
  newItems.push({
    ...draggedItem,
    x: targetCoord.x,
    y: targetCoord.y,
    slotIndex: targetSlot,
    placementType: 'manual',
  })

  return { ...page, items: newItems }
}

/**
 * Apply drag collision rules to a single page after a drop.
 *
 * 1. **Empty target footprint** → place the dragged item directly.
 * 2. **Occupied** → bump EVERY overlapped item to the nearest position
 *    where its full w×h footprint fits: never inside the dragged item's
 *    new footprint, never overlapping stationary or already-bumped items,
 *    never out of bounds. Displacement stays on the same page.
 * 3. **Nothing fits** → same-page reorder when dragged item and all
 *    positioned items are 1×1 (classic full icon page), otherwise revert
 *    the drop (page returned unchanged).
 */
export function applyDragCollision(
  page: DesktopPageState,
  oldItem: { i: string; x: number; y: number; w: number; h: number } | null,
  newItem: { i: string; x: number; y: number; w: number; h: number },
  cols: number,
  rows: number,
  order: ScanOrder,
): DesktopPageState {
  const targetSlot = coordToSlot(newItem.x, newItem.y, cols, rows, order)
  const newRect: GridRect = {
    x: newItem.x,
    y: newItem.y,
    w: newItem.w,
    h: newItem.h,
  }

  // A resize drops the item with a new size; a move with the one it has.
  const placeDragged = (item: LayoutItem): LayoutItem => ({
    ...item,
    x: newItem.x,
    y: newItem.y,
    w: newItem.w,
    h: newItem.h,
    slotIndex: targetSlot,
    placementType: 'manual' as PlacementType,
  })

  const occupants = page.items.filter(
    (item) =>
      item.id !== newItem.i &&
      item.x !== undefined &&
      item.y !== undefined &&
      rectsOverlap(newRect, { x: item.x, y: item.y, w: item.w, h: item.h }),
  )

  // Rule 1: empty footprint → place directly
  if (occupants.length === 0) {
    return {
      ...page,
      items: page.items.map((item) =>
        item.id === newItem.i ? placeDragged(item) : item,
      ),
    }
  }

  // Rule 2: bump every occupant to the nearest fitting spot.
  // Blocked cells = dragged item's new footprint + stationary items +
  // occupants already bumped this pass. Occupants' own old cells are NOT
  // blocked — they are all guaranteed to move (or the whole drop reverts).
  const occupantIds = new Set(occupants.map((occ) => occ.id))
  const blocked: GridRect[] = [newRect]
  for (const item of page.items) {
    if (item.id === newItem.i || occupantIds.has(item.id)) continue
    if (item.x === undefined || item.y === undefined) continue
    blocked.push({ x: item.x, y: item.y, w: item.w, h: item.h })
  }

  const bumpTargets = new Map<string, { x: number; y: number }>()
  const sortedOccupants = [...occupants].sort(
    (a, b) =>
      coordToSlot(a.x!, a.y!, cols, rows, order) -
      coordToSlot(b.x!, b.y!, cols, rows, order),
  )
  let allPlaced = true
  for (const occ of sortedOccupants) {
    const spot = findNearestFittingRect(
      { x: occ.x!, y: occ.y! },
      { w: occ.w, h: occ.h },
      blocked,
      cols,
      rows,
      order,
    )
    if (!spot) {
      allPlaced = false
      break
    }
    bumpTargets.set(occ.id, spot)
    blocked.push({ x: spot.x, y: spot.y, w: occ.w, h: occ.h })
  }

  if (allPlaced) {
    return {
      ...page,
      items: page.items.map((item) => {
        if (item.id === newItem.i) return placeDragged(item)
        const spot = bumpTargets.get(item.id)
        if (!spot) return item
        return {
          ...item,
          x: spot.x,
          y: spot.y,
          slotIndex: coordToSlot(spot.x, spot.y, cols, rows, order),
          placementType: 'manual' as PlacementType,
        }
      }),
    }
  }

  // Rule 3: reorder only in the all-1×1 world; otherwise revert the drop.
  const sourceSlot = oldItem
    ? coordToSlot(oldItem.x, oldItem.y, cols, rows, order)
    : undefined
  const all1x1 =
    newItem.w === 1 &&
    newItem.h === 1 &&
    page.items.every(
      (item) =>
        (item.w === 1 && item.h === 1) ||
        item.x === undefined ||
        item.y === undefined,
    )
  if (sourceSlot !== undefined && all1x1) {
    return reorderWithinPage(page, sourceSlot, targetSlot, cols, rows, order)
  }
  return page
}

// ---------------------------------------------------------------------------
// Lookup
// ---------------------------------------------------------------------------

export function getPageIndex(layoutState: LayoutState, itemId: string) {
  return layoutState.pages.findIndex((page) =>
    page.items.some((item) => item.id === itemId),
  )
}

// ---------------------------------------------------------------------------
// Grid ↔ layout interop
// ---------------------------------------------------------------------------

export interface GridLayoutItem {
  i: string
  x: number
  y: number
  w: number
  h: number
  static: boolean
}

export function mapPageToGrid(page: DesktopPageState): GridLayoutItem[] {
  return page.items
    .filter(
      (item): item is LayoutItem & { x: number; y: number } =>
        item.x !== undefined && item.y !== undefined,
    )
    .map((item) => ({
      i: item.id,
      x: item.x,
      y: item.y,
      w: item.w,
      h: item.h,
      static: false,
    }))
}

// ---------------------------------------------------------------------------
// Viewport progress
// ---------------------------------------------------------------------------

export function normalizeViewportProgress(
  progress: number,
  pageCount: number,
) {
  if (!Number.isFinite(progress) || pageCount <= 1) return 0
  return Math.min(Math.max(progress, 0), 1)
}

export const desktopMinCanvasSize = { width: 960, height: 720 }
