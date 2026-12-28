import { assert, assertEquals } from './test_assert.ts'
import { wallGrid, wallLayout, wallSlots, STICKY_NOTE_WALL, WALL_NOTE_SIZE } from './stickyNoteWall.ts'
import { solveAny, type ControlEntity } from './solve.ts'
import { NodeMeasurer, approxMetrics } from './measure.ts'

function notes(): ControlEntity[] {
  return Array.from({ length: 12 }, (_, i) => ({
    entity_id: 'n' + i, type_id: 'buckyos.cell', view_type: 'note', slot: 's' + i,
    placement: { x: 'auto', y: 'auto', ...WALL_NOTE_SIZE },
  }))
}

Deno.test('a move leaves the other eleven notes where they were, and a later post keeps its slot on restore', () => {
  const [a, ...others] = notes()
  const before = wallLayout([a, ...others], 390)
  a.slot = null
  a.placement = { x: .8, y: 1.4, ...WALL_NOTE_SIZE, slot_hint: 's0' }
  const after = wallLayout([...others, a], 390)
  for (const cell of others) assertEquals(before.nodes.get(cell.entity_id), after.nodes.get(cell.entity_id))
  const b = { ...others[0], entity_id: 'new', slot: wallSlots([...others, a], 390)() }
  assertEquals(b.slot, 's0')
  assertEquals(wallSlots([...others, b], 390)('s0'), 's12')
  assertEquals(wallLayout([a, b], 390).nodes.get('n0'), after.nodes.get('n0'))
})

Deno.test('projection round trips across viewport sizes and placement skips obscured slots', () => {
  for (const width of [320, 390, 844, 1440]) {
    const grid = wallGrid(width)
    assertEquals(grid.columns, width < 690 ? 2 : width < 1020 ? 3 : 4)
    const p = grid.slot(0)
    const pin = grid.anchor(p.x, p.y)
    const projected = grid.project(pin.x, pin.y)
    assert(Math.abs(projected.x - p.x) < .001 && Math.abs(projected.y - p.y) < .001)
    const take = wallSlots([{ ...notes()[0], slot: null, placement: { ...pin, ...WALL_NOTE_SIZE } }], width)
    assertEquals(take('s0'), 's1')
    assertEquals(take('s7'), 's7')
    assertEquals(take(), 's2')
  }
})

Deno.test('layout dispatch uses only note Cells and logical pins, in stacking order', () => {
  const wall = { entity_id: 'w', type_id: 'buckyos.container', kind: STICKY_NOTE_WALL }
  const cells = notes()
  cells[0] = { ...cells[0], slot: null, placement: { ...WALL_NOTE_SIZE, x: 1, y: 7.5 } }
  const src = { get: () => wall, childrenOf: () => [...cells, { ...cells[2], entity_id: 'bad', view_type: 'asset' }] }
  const solved = solveAny(src, 'w', { measurer: new NodeMeasurer(approxMetrics) })
  assertEquals([...solved.layout.nodes.keys()], cells.map(c => c.entity_id))
  assert(solved.layout.nodes.get('n0')?.pinned)
  assert(solved.layout.bounds.h > solved.layout.nodes.get('n0')!.y)
})
