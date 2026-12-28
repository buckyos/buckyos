import { assert, assertEquals } from './test_assert.ts'
import { placeAction, placeDetailConfig, placePresentation, type Ref } from './placeDetail.ts'

const ref = (entity_id: string, record_id: string): Ref => ({ entity_id, selector: { kind: 'table_record', record_id } })
const place = ref('stations', 'north')
const visit = ref('inspections', 'gate')
const route = ref('inspections', 'inbound')
const context = { mapId: 'floor', place, records: [visit], routes: [route] }
const report = { id: 'report', icon: 'clipboard', label: 'Report', targets: [{ label: 'Gate', record: visit }] }

Deno.test('place detail mapping accepts declared fields, local entities and a complete album destination', () => {
  const raw = {
    presenter: { entity_id: 'inspector' }, actions: ['report'], images: ['sign'], cover: 'image',
    album: { page: { entity_id: 'safety' }, cell: { entity_id: 'photos' } },
    overview: { description: 'instructions', attachments: ['manual'], links: ['website'] },
  }
  assertEquals(placeDetailConfig(raw), raw)
  assertEquals(placeDetailConfig({ presenter: { ...raw.presenter, workspace_id: 'outside' }, album: { page: raw.album.page }, cover: 3 }), {})
  const data = placePresentation({
    titleLines: [123, '  ', 'Inspector'], html: '<iframe>', badge: { text: '42', color: 'red' },
    cornerImage: { field: 'sign', angle: 90 }, photos: ['a.jpg', 'a.jpg', 1], onMore: true,
  }, context, raw)
  assertEquals(data, { titleLines: ['Inspector'], cornerImage: { field: 'sign', angle: 45 }, photos: ['a.jpg'], onMore: true })
  assertEquals(placePresentation({ cornerImage: { field: 'other' }, onMore: true }, context, raw).cornerImage, undefined)
  assertEquals(placePresentation({ onMore: true }, context, {}).onMore, undefined)
})

Deno.test('extension actions are scoped to the selected place and its authorized records', () => {
  const raw = { actions: [report, report, { ...report, id: 'unknown' }, { ...report, id: 'read', disabled: true }] }
  const config = { actions: ['report', 'read'] }
  const data = placePresentation(raw, context, config)
  assertEquals(data.actions?.map(a => a.id), ['report', 'read'])
  assertEquals(placeAction(context, data, 'report', visit), { mapId: context.mapId, place, action: 'report', target: visit })
  assert(!placeAction(context, data, 'read', visit))
  assert(!placeAction(context, data, 'report'))
  assert(!placeAction(context, data, 'report', place))
  assert(!placeAction(context, data, 'report', ref('another-table', visit.selector.record_id)))
  assertEquals(placePresentation(raw, context, {}).actions, [])
  assertEquals(placePresentation({ actions: [{ ...report, disabled: 'true' }] }, context, config).actions, [])
  for (const record of [route, { ...visit, workspace_id: 'elsewhere' }, { ...visit, version: { mode: 'fixed' } }, ref(visit.entity_id, 'closed')]) {
    const bad = { ...report, targets: [...report.targets, { label: 'Other', record }] }
    assertEquals(placePresentation({ actions: [bad] }, context, config).actions, [])
  }
})

Deno.test('place detail tabs preserve multiple visits, filter route and row references and keep Overview reserved', () => {
  const rows = [
    { title: 'Correct', route, record: { ...visit, version: { mode: 'live_head' } } },
    { title: 'Unknown route', route: visit }, { title: 'Another table', record: ref('cross', 'gate') },
    { title: 'Later', record: visit, active: true },
  ]
  const tab = { id: 'log', title: 'Inspection log', rows }
  const data = placePresentation({ tabs: [tab, { ...tab, id: 'overview' }, tab, { ...tab, id: 'empty', rows: [] }] }, context, {})
  assertEquals(data.tabs, [{ id: 'log', title: tab.title, rows: [
    { title: 'Correct', record: visit, route, active: false },
    { title: 'Later', record: visit, active: true },
  ] }])
})
