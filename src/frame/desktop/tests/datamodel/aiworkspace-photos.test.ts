import { fill, keep, summary, tilt, type Picked } from '../../src/app/aiworkspace/ui/directory/photos.ts'

function equal(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(JSON.stringify({ actual, expected }))
}

const candidates = (group: string, n: number) => Array.from({ length:n }, (_, i) => ({ object_id: group + i, group }))
const manual = (object_id: string, group='a'): Picked => ({ object_id, group, manual:true })

Deno.test('Per-place targets never take extra files from another group or count the same object twice', () => {
  const photos = [...candidates('a',30),...candidates('b',2)]
  const picks = fill([], [photos[0], ...photos], 8)
  equal(picks.filter((p) => p.group === 'a').length, 8)
  equal(picks.filter((p) => p.group === 'b').length, 2)
  equal(new Set(picks.map((p) => p.object_id)).size, 10)
})

Deno.test('Manual photos and sticky notes occupy slots when filtered out and survive repeated fills', () => {
  const photos = candidates('a',30)
  const first = fill([manual('hidden')], photos, 8)
  const note = { ...first[3], note: 'Night market', frame: 'dark', manual:true }
  const pinned = keep(first, note, 8)
  const next = fill(pinned, photos.slice(10), 8)
  equal(next.length, 8)
  equal(next.slice(0,2), [manual('hidden'),note])
  equal(keep(next, manual('extra'), 8).some((p) => p.object_id === next[7].object_id), false)
  const all = photos.slice(0,8).map((p) => manual(p.object_id))
  equal(fill(keep(all,manual('ninth'),8),photos,8).length,9)
  equal(tilt('a7'), tilt('a7'))
})

Deno.test('Replacing and removing an individual rating adjusts actual counts and preserves the neutral total', () => {
  const a = summary({by:{}, total:6, mine:null}, 'a', 5)
  const b = summary(a, 'b', 4)
  equal([b.total,b.avg,b.count], [9,4.5,2])
  const changed = summary(b,'a',0)
  equal([changed.total,changed.avg,changed.count], [4,2,2])
  const empty = summary(summary(changed,'b',null),'a',null)
  equal([empty.total,empty.avg,empty.count],[6,null,0])
})
