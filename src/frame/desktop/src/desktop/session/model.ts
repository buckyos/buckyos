import type { DeadZone, DesktopItemType, DesktopPageState, FormFactor, LayoutItem, LayoutState } from '../../models/ui'
import { iconSizes, sameValue, type IconSize } from '@buckyos/desktop-shared/appearance/model'
import { normalizeAccountWallpaper, type AccountWallpaper } from '@buckyos/desktop-shared/appearance/wallpaper'

export const SESSION_FORMAT = 1
export const SESSION_VALUE_LIMIT = 256 * 1024

export type SessionStateKey = 'layout' | 'taskbar' | 'appearance'
export const sessionStateKeys: readonly SessionStateKey[] = ['layout', 'taskbar', 'appearance']

export interface ArrangedItem {
  id: string
  type: DesktopItemType
  page: number
  x?: number
  y?: number
  w?: number
  h?: number
}

export interface SessionLayout {
  v: number
  reset: number
  why?: 'restore' | 'folder'
  desktop?: ArrangedItem[]
  mobile?: ArrangedItem[]
}

export interface SessionTaskbar {
  v: number
  pinned?: boolean
  apps?: string[]
}

export interface SessionAppearance {
  v: number
  iconSize?: IconSize
  wallpaper?: AccountWallpaper
}

export interface StateModel<T extends { v: number }> {
  key: SessionStateKey
  units: readonly (keyof T & string)[]
  empty: T
  read(raw: unknown): T | null
  generation?(value: T): number
}

function record(raw: unknown): Record<string, unknown> | null {
  if (!raw || typeof raw !== 'object' || Array.isArray(raw)) return null
  const value = raw as Record<string, unknown>
  return value.v === SESSION_FORMAT ? value : null
}

const whole = (value: unknown, min: number, max: number): value is number =>
  typeof value === 'number' && Number.isInteger(value) && value >= min && value <= max

function arrangement(raw: unknown): ArrangedItem[] | undefined {
  if (!Array.isArray(raw)) return undefined
  const seen = new Set<string>()
  const items: ArrangedItem[] = []
  for (const entry of raw) {
    if (!entry || typeof entry !== 'object') continue
    const { id, type, page, x, y, w, h } = entry as Record<string, unknown>
    if (typeof id !== 'string' || !id || id.length > 255 || seen.has(id)) continue
    if (type !== 'app' && type !== 'widget' && type !== 'file') continue
    if (!whole(page, 0, 99)) continue
    const item: ArrangedItem = { id, type, page }
    if (whole(x, 0, 999) && whole(y, 0, 999)) Object.assign(item, { x, y })
    if (type === 'widget') {
      if (!whole(w, 1, 99) || !whole(h, 1, 99)) continue
      Object.assign(item, { w, h })
    }
    seen.add(id)
    items.push(item)
  }
  return items
}

export const layoutModel: StateModel<SessionLayout> = {
  key: 'layout',
  units: ['desktop', 'mobile'],
  empty: { v: SESSION_FORMAT, reset: 0 },
  read(raw) {
    const value = record(raw)
    if (!value) return null
    const layout: SessionLayout = { v: SESSION_FORMAT, reset: whole(value.reset, 0, Number.MAX_SAFE_INTEGER) ? value.reset : 0 }
    if (value.why === 'restore' || value.why === 'folder') layout.why = value.why
    const desktop = arrangement(value.desktop)
    const mobile = arrangement(value.mobile)
    if (desktop) layout.desktop = desktop
    if (mobile) layout.mobile = mobile
    return layout
  },
  generation: (value) => value.reset,
}

export const taskbarModel: StateModel<SessionTaskbar> = {
  key: 'taskbar',
  units: ['pinned', 'apps'],
  empty: { v: SESSION_FORMAT },
  read(raw) {
    const value = record(raw)
    if (!value) return null
    const taskbar: SessionTaskbar = { v: SESSION_FORMAT }
    if (typeof value.pinned === 'boolean') taskbar.pinned = value.pinned
    if (Array.isArray(value.apps)) {
      taskbar.apps = [...new Set(value.apps.filter((id): id is string => typeof id === 'string' && id.length > 0 && id.length <= 255))].slice(0, 200)
    }
    return taskbar
  },
}

export const appearanceModel: StateModel<SessionAppearance> = {
  key: 'appearance',
  units: ['iconSize', 'wallpaper'],
  empty: { v: SESSION_FORMAT },
  read(raw) {
    const value = record(raw)
    if (!value) return null
    const appearance: SessionAppearance = { v: SESSION_FORMAT }
    if (iconSizes.includes(value.iconSize as IconSize)) appearance.iconSize = value.iconSize as IconSize
    if (value.wallpaper && typeof value.wallpaper === 'object') appearance.wallpaper = normalizeAccountWallpaper(value.wallpaper)
    return appearance
  },
}

export interface SessionValues {
  layout: SessionLayout
  taskbar: SessionTaskbar
  appearance: SessionAppearance
}

export const sessionModels: { [K in SessionStateKey]: StateModel<SessionValues[K]> } = {
  layout: layoutModel,
  taskbar: taskbarModel,
  appearance: appearanceModel,
}

export interface Merged<T> {
  value: T
  mine: T
  conflicts: string[]
}

function withUnit<T>(value: T, unit: keyof T, part: T[keyof T]): T {
  const next = { ...value }
  if (part === undefined) delete next[unit]
  else next[unit] = part
  return next
}

export function mergeState<T extends { v: number }>(model: StateModel<T>, base: T, local: T, remote: T): Merged<T> {
  const generation = model.generation
  if (generation) {
    if (generation(remote) > generation(base)) return { value: remote, mine: remote, conflicts: [] }
    if (generation(local) > generation(base)) return { value: local, mine: local, conflicts: [] }
  }
  let value = remote
  let mine = remote
  const conflicts: string[] = []
  for (const unit of model.units) {
    if (sameValue(local[unit], base[unit])) continue
    mine = withUnit(mine, unit, local[unit])
    if (!sameValue(remote[unit], base[unit]) && !sameValue(remote[unit], local[unit])) conflicts.push(unit)
    else value = withUnit(value, unit, local[unit])
  }
  return { value, mine, conflicts }
}

export function arrangementPositions(items: readonly ArrangedItem[] | undefined, formFactor: FormFactor, deadZone: DeadZone): LayoutState | null {
  if (!items?.length) return null
  const pages: DesktopPageState[] = []
  items.forEach((entry, seq) => {
    while (pages.length <= entry.page) pages.push({ id: `${formFactor}-page-${pages.length + 1}`, items: [] })
    const placed = entry.x !== undefined && entry.y !== undefined
    const base = {
      id: entry.id,
      x: entry.x,
      y: entry.y,
      w: entry.w ?? 1,
      h: entry.h ?? 1,
      seq,
      preferredPage: entry.page,
      placementType: placed ? ('manual' as const) : ('auto' as const),
    }
    const item: LayoutItem = entry.type === 'app'
      ? { ...base, type: 'app', appId: '' }
      : entry.type === 'widget'
        ? { ...base, type: 'widget', widgetType: '', config: {} }
        : { ...base, type: 'file', fileKind: 'file', path: '' }
    pages[entry.page].items.push(item)
  })
  return { version: 1, formFactor, deadZone, pages }
}

export function arrangementOf(layout: LayoutState, kept: readonly ArrangedItem[] = [], stillThere: (id: string) => boolean = () => true): ArrangedItem[] {
  const items: ArrangedItem[] = []
  const shown = new Set<string>()
  layout.pages.forEach((page, index) => {
    const placed = page.items.filter((item) => item.x !== undefined && item.y !== undefined)
    const flowing = page.items
      .filter((item) => item.x === undefined || item.y === undefined)
      .sort((a, b) => (a.seq ?? Infinity) - (b.seq ?? Infinity))
    for (const item of [...placed, ...flowing]) {
      const entry: ArrangedItem = { id: item.id, type: item.type, page: item.x === undefined || item.y === undefined ? (item.preferredPage ?? index) : index }
      if (item.x !== undefined && item.y !== undefined) Object.assign(entry, { x: item.x, y: item.y })
      if (item.type === 'widget') Object.assign(entry, { w: item.w, h: item.h })
      shown.add(item.id)
      items.push(entry)
    }
  })
  return [...items, ...kept.filter((entry) => !shown.has(entry.id) && stillThere(entry.id))]
}

export function valueBytes(value: unknown): number {
  return new TextEncoder().encode(JSON.stringify(value)).length
}
