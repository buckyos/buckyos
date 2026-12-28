/* `auto` placement components (脑图方案 §5.1, R5/R19): each of x, y, w, h is a number (the user's, pinned) or the
 * literal "auto" (computed when shown by the control laying the Block out, never stored). */

export type Axis = number | 'auto'
import contract from './core.json' with { type: 'json' }

export interface ViewportPlacement {
  anchor: 'top-left' | 'top-right' | 'bottom-left' | 'bottom-right'
  dx?: number
  dy?: number
  w: number
  h: number
  device?: 'desktop' | 'phone'
  fill?: 'primary' | 'alternate'
  phone?: Partial<Pick<ViewportPlacement, 'anchor' | 'dx' | 'dy' | 'w' | 'h'>>
  role?: 'block' | 'toolbar'
}
export type StoredPlacement =
  | { x: Axis; y: Axis; w: Axis; h: Axis; rotation?: number; slot_hint?: string; viewport?: ViewportPlacement }
  | { x?: never; y?: never; w?: never; h?: never; rotation?: never; viewport: ViewportPlacement; slot_hint?: never }

export function viewportAllowed(e: { type_id: string; view_type?: string | null; kind?: string | null }): boolean {
  return (e.type_id === 'buckyos.cell' && contract.viewport_views.includes(e.view_type ?? ''))
    || (e.type_id === 'buckyos.container' && contract.viewport_containers.includes(e.kind ?? ''))
}

export type ViewportDevice = 'desktop' | 'phone' | 'print'

export function viewportFor(v: ViewportPlacement | undefined, device: ViewportDevice) {
  if (!v) return
  if (device === 'print') return v.role === 'toolbar' || (!v.device && !v.fill) ? v : undefined
  if (v.device && v.device !== device) return
  return device === 'phone' && v.phone ? { ...v, ...v.phone } : v
}

export function floatingOn(v: ViewportPlacement | undefined, device: ViewportDevice, fullscreen: boolean) {
  const mode = viewportFor(v, device)
  return Boolean(mode && (!mode.fill || fullscreen))
}

export function withViewport(p: StoredPlacement | undefined, viewport: ViewportPlacement | null): StoredPlacement | null {
  if (viewport) return p ? { ...p, viewport } : { viewport }
  if (p?.x === undefined) return null
  const { viewport: _, ...world } = p
  return world
}

export const AUTO = 'auto' as const
export const ALL_AUTO = { x: AUTO, y: AUTO, w: AUTO, h: AUTO }

export const isAuto = (v: unknown): v is 'auto' => v === AUTO
export const num = (v: Axis | undefined): number | undefined => (typeof v === 'number' && Number.isFinite(v) ? v : undefined)

/** Any component computed by a layout. */
export function hasAuto(p: Partial<StoredPlacement> | null | undefined): boolean {
  return !!p && (isAuto(p.x) || isAuto(p.y) || isAuto(p.w) || isAuto(p.h))
}

/** Is the position pinned (a free topic, R16)? Either coordinate written as a number. */
export function isPinned(p: Partial<StoredPlacement> | null | undefined): boolean {
  return !!p && (num(p.x) !== undefined || num(p.y) !== undefined)
}

/** The placement when every component is a number (a Block outside any control, or pinned all over), else undefined. */
export function fixed(p: Partial<StoredPlacement> | null | undefined): { x: number; y: number; w: number; h: number; rotation?: number } | undefined {
  const x = num(p?.x), y = num(p?.y), w = num(p?.w), h = num(p?.h)
  if (x === undefined || y === undefined || w === undefined || h === undefined) return undefined
  return { x, y, w, h, ...(p?.rotation ? { rotation: p.rotation } : {}) }
}
