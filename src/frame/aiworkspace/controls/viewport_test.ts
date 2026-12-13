import cases from '../fixtures/viewport/allowed.json' with { type: 'json' }
import { assert, assertEquals } from './test_assert.ts'
import { adjustViewport, anchored, arrangeViewport } from './viewport.ts'
import { viewportAllowed, withViewport } from './placement.ts'

const safe = { x: 0, y: 0, w: 1000, h: 700 }
const bar = { anchor: 'bottom-left' as const, dx: 16, dy: 12, w: 336, h: 56 }
Deno.test('CSS corners, inset boundaries, and the saved geometry survive a round trip', () => {
  assertEquals(anchored(bar, safe), { x: 16, y: 632, w: 336, h: 56 })
  assertEquals(anchored({ ...bar, anchor: 'top-left' }, safe), { x: 16, y: 12, w: 336, h: 56 })
  assertEquals(anchored({ ...bar, anchor: 'top-right' }, safe), { x: 648, y: 12, w: 336, h: 56 })
  assertEquals(anchored({ ...bar, anchor: 'bottom-right' }, safe), { x: 648, y: 632, w: 336, h: 56 })
  assertEquals(anchored(bar, { x: 10, y: 40, w: 320, h: 260 }), { x: 10, y: 232, w: 320, h: 56 })
  assertEquals(adjustViewport(bar, -30, -7), { ...bar, dx: 0, dy: 19 })
  const world = { x: 420, y: 160, w: 360, h: 480, rotation: 20 }
  assertEquals(withViewport(withViewport(world, bar)!, null), world)
  assertEquals(withViewport({ viewport: bar }, null), null)
  assert(viewportAllowed({ type_id: 'buckyos.container', kind: 'composite' }))
  assert(!viewportAllowed({ type_id: 'buckyos.cell', view_type: 'connector' }))
})
Deno.test('horizontal tie, toolbar priority, reverse sibling order, shrinking and automatic collapse', () => {
  const v = { anchor: 'top-left' as const, w: 100, h: 50 }
  const items = [{ id: 'high', viewport: { ...v, role: 'toolbar' as const } }, { id: 'a', viewport: v }, { id: 'b', viewport: v }]
  const boxes = arrangeViewport(items, safe, [{ x: 0, y: 0, w: 40, h: 40 }])
  assertEquals([...boxes.keys()], ['high', 'b', 'a'])
  assertEquals(boxes.get('high'), { x: 48, y: 0, w: 100, h: 50 })
  const small = arrangeViewport(items, { ...safe, w: 88, h: 50 }, [])
  assertEquals([...small.keys()], ['high'])
  assertEquals(small.get('high')?.w, 88)
  assertEquals(arrangeViewport(items, { ...safe, h: 15 }, []).size, 0)
  assertEquals([...arrangeViewport(items.slice(1), { ...safe, w: 100, h: 50 }, []).keys()], ['b'])
  const staggered = [{ id: 'low', viewport: v }, { id: 'top', viewport: { ...v, dx: 32 } }]
  assertEquals(arrangeViewport(staggered, { ...safe, w: 132, h: 50 }, []).size, 2)
})

Deno.test('supported viewport roots match the kernel', () => {
  for (const [type_id, kinds] of Object.entries(cases)) {
    for (const [kind, expected] of Object.entries(kinds)) {
      assertEquals(viewportAllowed({ type_id, kind, view_type: kind }), expected)
    }
  }
})
