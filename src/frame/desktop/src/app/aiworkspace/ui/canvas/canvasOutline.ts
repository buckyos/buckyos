import { createContext, useContext, useSyncExternalStore } from 'react'
import type { Json } from '../../api/types'
import { Emitter } from '../../state/emitter'
import type { MenuItem } from '../shell/popover'

export type OutlineImageRef = { binding: string, record: string, field: string } | { binding: string, member: string }

export type OutlineControls = {
  header?: { title: string; subtitle: string }
  menu?: MenuItem[]
  search?: string
  searchText?: Record<string, string>
  group?: {
    value: string
    options: { id: string; title: string; icon?: 'calendar' | 'place' }[]
    change(id: string): void
  }
  filters?: { id: string; title: string; icon?: 'heart' | 'user'; active: boolean; toggle(): void }[]
  summary?: string
  clear?: { title: string; run(): void }
}

type OutlineRow = {
  id: string
  title: string
  subtitle?: string
  lines?: string[]
  image?: OutlineImageRef
  mediaCard: boolean
  labels?: string[]
  tags?: string[]
  marks?: { label: string, color: string }[]
  badges?: { label: string, icon: string }[]
  disabled: boolean
  badge?: string
  color?: string
  icon?: 'route' | 'calendar'
  selected: boolean
  depth: number
  branch: boolean
}

const isLabel = (value: Json): value is string => typeof value === 'string' && !!value.trim()
const isColor = (value: Json): value is string => typeof value === 'string' && /^#[\da-f]{6}$/i.test(value)

function parseImage(image: Json): OutlineImageRef | undefined {
  if (image == null) return
  if (typeof image === 'object' && !Array.isArray(image) && isLabel(image.binding)) {
    const { binding, record, field, member } = image
    if (isLabel(member)) return { binding, member }
    if (isLabel(record) && isLabel(field)) return { binding, record, field }
  }
  throw new Error('An outline image needs a bound record field or a bound member')
}

function parseFilters(filters: Json) {
  if (filters == null) return []
  if (!Array.isArray(filters)) throw new Error('Invalid outline filters')
  return filters.map(group => {
    if (!group || typeof group !== 'object' || Array.isArray(group) || !isLabel(group.title) || !Array.isArray(group.options)) {
      throw new Error('Invalid outline filter group')
    }
    const ids = new Set<string>()
    const options = group.options.map(option => {
      if (!option || typeof option !== 'object' || Array.isArray(option) || !isLabel(option.id) || ids.has(option.id) || !isLabel(option.title)) {
        throw new Error('Each filter option needs a unique id and title')
      }
      ids.add(option.id)
      return { id: option.id, title: option.title }
    })
    return { title: group.title, options }
  })
}

function parseOutline(spec: Json, controlled: boolean) {
  const ids = new Set<string>()
  const walk = (nodes: Json, depth = 0, rows: OutlineRow[] = []) => {
    if (!Array.isArray(nodes) || depth > 32) throw new Error('Invalid outline nodes')
    for (const node of nodes) {
      if (!node || typeof node !== 'object' || Array.isArray(node)) throw new Error('Invalid outline node')
      const { id, title, subtitle, badge, color, icon, selected, children, lines } = node
      if (typeof id !== 'string' || !id || ids.has(id) || typeof title !== 'string' || !title.trim()) {
        throw new Error('Each outline node needs a unique id and title')
      }
      ids.add(id)
      const mediaCard = !controlled && !!node.image && node.layout === 'media'
      rows.push({
        id, title, depth, selected: selected === true, branch: Array.isArray(children) && children.length > 0,
        lines: Array.isArray(lines) ? lines.slice(0, 3).filter(line => typeof line === 'string') : undefined,
        image: parseImage(node.image),
        mediaCard,
        labels: mediaCard && Array.isArray(node.labels) ? node.labels.filter(isLabel) : undefined,
        badges: mediaCard && Array.isArray(node.badges) ? node.badges.slice(0, 2).flatMap(badge =>
          badge && typeof badge === 'object' && !Array.isArray(badge) && isLabel(badge.label)
            ? [{ label: badge.label, icon: isLabel(badge.icon) ? badge.icon : '' }] : []) : undefined,
        tags: Array.isArray(node.tags) ? node.tags.filter(isLabel) : undefined,
        marks: Array.isArray(node.marks) ? node.marks.flatMap(mark =>
          mark && typeof mark === 'object' && !Array.isArray(mark) && isLabel(mark.label) && isColor(mark.color)
            ? [{ label: mark.label, color: mark.color }] : []) : undefined,
        disabled: node.disabled === true,
        subtitle: typeof subtitle === 'string' ? subtitle : undefined,
        badge: typeof badge === 'string' ? badge : undefined,
        color: isColor(color) ? color : undefined,
        icon: icon === 'route' || icon === 'calendar' ? icon : undefined,
      })
      if (children != null) walk(children, depth + 1, rows)
    }
    return rows
  }
  if (!spec || typeof spec !== 'object' || Array.isArray(spec)) throw new Error('Invalid outline')
  const title = typeof spec.title === 'string' ? spec.title : ''
  const tabs = [{ id: '', title, empty: controlled && isLabel(spec.empty) ? spec.empty : '', rows: walk(spec.nodes), filters: parseFilters(null) }]
  if (Array.isArray(spec.tabs)) {
    for (const tab of spec.tabs) {
      if (!tab || typeof tab !== 'object' || Array.isArray(tab)) throw new Error('Invalid outline tab')
      const { id, title, empty, nodes } = tab
      if (typeof id !== 'string' || !id || tabs.some(t => t.id === id) || typeof title !== 'string' || !title.trim()) {
        throw new Error('Each outline tab needs a unique id and title')
      }
      tabs.push({ id, title, empty: typeof empty === 'string' ? empty : '', rows: walk(nodes), filters: parseFilters(tab.filters) })
    }
  }
  if (!controlled && tabs.length === 1 && !tabs[0].rows.length) throw new Error('Empty outline')
  return { title, tabs }
}

type Registration = ReturnType<typeof parseOutline> & {
  activate(id: string): void
  imageSource?: (name: string) => string | undefined
  controls?: OutlineControls
  selections: ReadonlyMap<string, string[]>
  filter(tab: string, values: string[]): void
}

export class CanvasOutline {
  readonly surfaceId: string
  constructor(surfaceId: string) { this.surfaceId = surfaceId }

  private readonly events = new Emitter()
  private current: Registration | null = null
  private selections = new Map<string, string[]>()
  readonly subscribe = this.events.subscribe
  readonly snapshot = () => this.current

  set(spec: Json, notify: (id: string) => void, imageSource?: Registration['imageSource'], controls?: OutlineControls) {
    let entry: Registration = {
      ...parseOutline(spec, !!controls),
      controls,
      imageSource,
      activate: id => { if (this.current === entry) notify(id) },
      selections: this.selections,
      filter: (id, values) => {
        if (this.current !== entry) return
        this.selections = new Map(this.selections).set(id, values)
        entry = { ...entry, selections: this.selections }
        this.current = entry
        this.events.emit()
      },
    }
    this.current = entry
    this.events.emit()
    return () => {
      if (this.current !== entry) return
      this.current = null
      this.events.emit()
    }
  }
}

export const CanvasOutlineContext = createContext<CanvasOutline | null>(null)

const empty = () => null
const idle = () => empty

export function useCanvasOutline() {
  const canvas = useContext(CanvasOutlineContext)
  return useSyncExternalStore(canvas?.subscribe ?? idle, canvas?.snapshot ?? empty)
}
