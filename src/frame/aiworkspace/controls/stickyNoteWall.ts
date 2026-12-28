import type { ControlDescriptor } from './catalog.ts'
import { num, type StoredPlacement } from './placement.ts'
import type { ControlEntity, ControlSource, SolvedControl } from './solve.ts'
import { DEFAULT_CONFIG, type LaidNode } from './tree.ts'

export const STICKY_NOTE_WALL = 'sticky-note-wall'
export const WALL_NOTE_SIZE = { w: 176, h: 192 }
export const WALL_SIZE = { w: 720, h: 580 }
export const WALL_CONTROL: ControlDescriptor = {
  kind: STICKY_NOTE_WALL, title: 'Sticky note wall', formats: [],
  summary: 'A responsive pinboard of explicit note Blocks with stable gaps and draggable pins.',
  when: 'Use for discussions people can browse, post and arrange together.',
  agent: `Use doc.commit to create a buckyos.container with payload {"kind":"sticky-note-wall","layout":{"mode":"free"}}.
Only direct buckyos.cell children with view {"type":"note","version":2} are allowed. Create the buckyos.annotation in the surface content folder, then reference its entity_id in the Cell payload.source_ref. A source may appear once per wall. Reuse the source across walls. Replies, votes, likes, check marks and recommendations are never Blocks.
Set payload.slot to the earliest available s0, s1, … and placement to {"x":"auto","y":"auto","w":176,"h":192}. Retry SLOT_CONFLICT after rereading the wall. Do not renumber existing notes. For a pin use tree.move with the same parent, slot:null, order_key and expect.rev = struct_rev. Use numeric x (fraction of horizontal travel), y (row units), and optional placement.slot_hint (the former slot). Later moves use tree.place. Restore with tree.move and an available slot. Never move the discussion anchor to position a note.
A surface may set config.default_note_wall to {"entity_id":"wall-id"} to direct note shortcuts there. Use a phone viewport with fill "primary" on the wall to open it full-screen.`,
}

const clamp = (v: number, low: number, high: number) => Math.max(low, Math.min(high, v))

export function wallGrid(width: number) {
  const columns = width >= 1020 ? 4 : width >= 690 ? 3 : 2
  const gap = clamp(width * .052, 14, 50)
  const pad = Math.max(clamp(width * .05, 14, 44), (width - 1280) / 2)
  const w = clamp(Math.floor((width - 2 * pad - (columns - 1) * gap) / columns), 1, 290)
  const h = Math.round(Math.max(173, Math.min(w * 1.12, w * .84 + 53)))
  const left = (width - columns * w - (columns - 1) * gap) / 2
  const row = h + clamp(width * .084, 27, columns === 2 ? 39 : 53)
  const travel = Math.max(1, width - w - 16)
  const slot = (index: number) => {
    const offset = [0, .045, -.014, .05, .02, -.02, .04, 0][index % 8]
    return { x: left + index % columns * (w + gap), y: Math.round((Math.floor(index / columns) + offset) * row) + 6 }
  }
  const project = (x: number, y: number) => ({ x: 8 + clamp(x, 0, 1) * travel, y: clamp(y, 0, 10000) * row })
  const anchor = (x: number, y: number) => ({ x: clamp((x - 8) / travel, 0, 1), y: clamp(y / row, 0, 10000) })
  return { columns, w, h, row, slot, project, anchor }
}

export function wallSlot(value?: string | null) {
  return value && /^s(0|[1-9]\d{0,4})$/.test(value) ? Number(value.slice(1)) : undefined
}

export function wallPin(placement?: Partial<StoredPlacement> | null) {
  const x = num(placement?.x), y = num(placement?.y)
  if (x !== undefined && y !== undefined) return { x, y }
}

export function wallSlots(cells: ControlEntity[], width: number) {
  const grid = wallGrid(width)
  const taken = new Set(cells.map(c => wallSlot(c.slot)))
  for (const cell of cells) {
    const pin = wallPin(cell.placement)
    if (!pin) continue
    const pos = grid.project(pin.x, pin.y)
    const row = Math.floor(pos.y / grid.row)
    for (let i = Math.max(0, row - 1) * grid.columns; i < (row + 2) * grid.columns; i++) {
      const p = grid.slot(i)
      if (Math.abs(p.x - pos.x) < grid.w * .67 && Math.abs(p.y - pos.y) < grid.h * .67) taken.add(i)
    }
  }
  let next = 0
  return (hint?: string) => {
    const preferred = wallSlot(hint)
    while (taken.has(next)) next++
    const index = preferred !== undefined && !taken.has(preferred) ? preferred : next
    if (index > 99999) throw new RangeError('No free wall slots')
    taken.add(index)
    return 's' + index
  }
}

export function wallLayout(cells: ControlEntity[], width: number) {
  const grid = wallGrid(width)
  const nodes = new Map<string, LaidNode>()
  let height = 0
  for (const cell of cells) {
    if (cell.type_id !== 'buckyos.cell' || cell.view_type !== 'note') continue
    const pin = wallPin(cell.placement)
    const index = wallSlot(cell.slot)
    if (!pin && index === undefined) continue
    const point = pin ? grid.project(pin.x, pin.y) : grid.slot(index!)
    nodes.set(cell.entity_id, {
      ...point, id: cell.entity_id, w: grid.w, h: grid.h, pinned: !!pin, depth: 0,
      grow: 'down', parent: null, hasChildren: false, collapsed: false,
    })
    height = Math.max(height, point.y + grid.h)
  }
  return { nodes, bounds: { x: 0, y: 0, w: width, h: Math.ceil(height + 24) } }
}

export function solveWall(src: ControlSource, id: string): SolvedControl {
  const placement = src.get(id)?.placement
  const layout = wallLayout(src.childrenOf(id), num(placement?.w) ?? WALL_SIZE.w)
  layout.bounds.h = Math.max(layout.bounds.h, num(placement?.h) ?? WALL_SIZE.h)
  return { id, config: DEFAULT_CONFIG, layout, nested: new Map() }
}
