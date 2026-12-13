export const viewport = { anchor: 'bottom-left', dx: 16, dy: 12, w: 336, h: 56, role: 'toolbar' }
const FIELDS = [
  { field_id: 'title', name: 'Name', type: 'text', required: true },
  { field_id: 'address', name: 'Address', type: 'text', nullable: true },
  { field_id: 'lat', name: 'Latitude', type: 'number', nullable: true },
  { field_id: 'lon', name: 'Longitude', type: 'number', nullable: true },
  { field_id: 'category', name: 'Category', type: 'select', nullable: true, options: ['sight', 'food', 'lodging', 'transport', 'shop', 'other'].map((id) => ({ option_id: id, label: id[0].toUpperCase() + id.slice(1) })) },
  { field_id: 'day', name: 'Day', type: 'number', nullable: true },
  { field_id: 'date', name: 'Date', type: 'date', nullable: true },
  { field_id: 'order', name: 'Order', type: 'text', nullable: true },
  { field_id: 'note', name: 'Note', type: 'text', nullable: true },
  { field_id: 'url', name: 'Link', type: 'text', nullable: true },
  { field_id: 'ext', name: 'Extension', type: 'json', nullable: true },
]

export function floatingPage(mode: 'free' | 'flow', definition: string) {
  const places = [
    { op: 'entity.create', entity_id: 'places', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'page-content',
      order_key: 'a', name: 'Places', payload: { title_field_id: 'title', fields: FIELDS } },
    { op: 'entity.create', entity_id: 'places-map', type_id: 'buckyos.container', parent_id: 'page', order_key: 'b',
      payload: { kind: 'map', layout: { mode: 'data' }, title: 'Places', bindings: { places: [{ entity_id: 'places' }] } } },
    { op: 'entity.create', entity_id: 'places-table', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'c',
      payload: { view: { type: 'table' }, source_ref: { entity_id: 'places' }, title: 'Places' } },
    { op: 'table.insert_records', source_id: 'places', records: Array.from({ length: 36 }, (_, i) => ({
      record_id: `place-${i}`, values: { title: `Stop ${i + 1}`, lat: 34.98 + i / 1000, lon: 135.75 + i / 1000, day: 1 + Math.floor(i / 12) },
    })) },
  ]
  return [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: 'Page' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', payload: { kind: 'surface', layout: { mode }, title: 'Page', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'days', type_id: 'buckyos.cell', parent_id: 'page', order_key: 'a',
      placement: mode === 'free' ? { x: 20000, y: 30000, w: 400, h: 80, rotation: 15, viewport } : { viewport },
      payload: { title: 'Trip days', view: { type: 'html' }, def_ref: { entity_id: definition } } },
    ...(mode === 'flow' ? places : []),
    ...Array.from({ length: mode === 'flow' ? 8 : 1 }, (_, i) => ({ op: 'entity.create', entity_id: `text-${i}`, type_id: 'buckyos.cell', parent_id: 'page', order_key: `d${i}x`,
      placement: { x: 140, y: 180, w: 240, h: 80 }, payload: { view: { type: 'label' }, title: `Place ${i}` } })),
  ]
}
