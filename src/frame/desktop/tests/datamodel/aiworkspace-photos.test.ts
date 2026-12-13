import { fill, linkedPhotos, photoFilter, keep, summary, tilt, type Picked } from '../../src/app/aiworkspace/ui/directory/photos.ts'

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

Deno.test('A02/C01. Fixed and personal days intersect the preset, use assigned visits first and a numeric capture day including zero', () => {
  const preset = { op: 'cmp', field_id: 'added_by', operator: 'eq', value: { $viewer: true } }
  equal(photoFilter(preset, {}), preset)
  equal(photoFilter(preset, { 'rating.avg': '4' }, 0, ['I0']), { op: 'and', args: [
    preset, { op: 'cmp', field_id: 'rating.avg', operator: 'gt', value: 4 },
    { op: 'or', args: [
      { op: 'cmp', field_id: 'item', operator: 'in', value: ['I0'] },
      { op: 'and', args: [{ op: 'cmp', field_id: 'item', operator: 'is_empty' },
        { op: 'cmp', field_id: 'day', operator: 'eq', value: { $param: 'day' } }] },
    ] },
  ] })
  equal(photoFilter(undefined, {}, null), { op: 'cmp', field_id: 'day', operator: 'is_empty' })
})

Deno.test('A08/C01. Map previews follow each visible visit and never infer a different visit at the same place', () => {
  const file = (id: string, item?: string, day = 0, total = 0) => ({
    kind: 'file' as const, object_id: id, item, day, place: 'p1', rating: { total, by: {}, mine: null },
  })
  const members = { later: file('a', 'i7', 1), today: file('b', 'i2', 0), elsewhere: file('c', 'i8'), unassigned: file('d', undefined, 0, 5) }
  const pin = 'places/p1'
  const targets = new Map([['i2', pin], ['i7', pin]])
  equal(linkedPhotos(members, targets, 'places', 2, 'D0').get(pin)?.map(f => f.key), ['unassigned', 'later'])
  equal(linkedPhotos(members, new Map([['i2', 'i2']]), null, 3).get('i2')?.map(f => f.key), ['today'])
  equal(linkedPhotos(members, new Map(), 'places', 2, 'D1').size, 0)
})
