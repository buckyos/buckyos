import { createContext, useContext, useSyncExternalStore } from 'react'
import type { Json } from '../../api/types'
import { Emitter } from '../../state/emitter'

type OutlineRow = {
  id: string
  title: string
  subtitle?: string
  badge?: string
  color?: string
  icon?: 'route' | 'calendar'
  selected: boolean
  depth: number
  branch: boolean
}

function parseOutline(spec: Json) {
  const ids = new Set<string>()
  const rows: OutlineRow[] = []
  const walk = (nodes: Json, depth: number) => {
    if (!Array.isArray(nodes) || depth > 32) throw new Error('Invalid outline nodes')
    for (const node of nodes) {
      if (!node || typeof node !== 'object' || Array.isArray(node)) throw new Error('Invalid outline node')
      const { id, title, subtitle, badge, color, icon, selected, children } = node
      if (typeof id !== 'string' || !id || ids.has(id) || typeof title !== 'string' || !title.trim()) {
        throw new Error('Each outline node needs a unique id and title')
      }
      ids.add(id)
      rows.push({
        id, title, depth, selected: selected === true, branch: Array.isArray(children) && children.length > 0,
        subtitle: typeof subtitle === 'string' ? subtitle : undefined,
        badge: typeof badge === 'string' ? badge : undefined,
        color: typeof color === 'string' && /^#[\da-f]{6}$/i.test(color) ? color : undefined,
        icon: icon === 'route' || icon === 'calendar' ? icon : undefined,
      })
      if (children != null) walk(children, depth + 1)
    }
  }
  if (!spec || typeof spec !== 'object' || Array.isArray(spec)) throw new Error('Invalid outline')
  walk(spec.nodes, 0)
  if (!rows.length) throw new Error('Empty outline')
  return { title: typeof spec.title === 'string' ? spec.title : '', rows }
}

type Registration = ReturnType<typeof parseOutline> & { activate(id: string): void }

export class CanvasOutline {
  readonly surfaceId: string
  constructor(surfaceId: string) { this.surfaceId = surfaceId }

  private readonly events = new Emitter()
  private current: Registration | null = null
  readonly subscribe = this.events.subscribe
  readonly snapshot = () => this.current

  set(spec: Json, notify: (id: string) => void) {
    const entry: Registration = {
      ...parseOutline(spec),
      activate: id => { if (this.current === entry) notify(id) },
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
