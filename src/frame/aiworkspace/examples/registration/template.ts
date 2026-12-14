export const registration = { id: 'sessions', title: '城市讲堂', category: 'workspace' }
const ref = (entity_id: string) => ({ entity_id })
const slots = [{ option_id: 'matinee', label: '午场' }, { option_id: 'late', label: '夜场' }]
const source = ref('talks')
const stop_fields = { title: 'subject', place: 'room' }

export function sessions(definition: string, placeFields: unknown[]) {
  return [
    { op: 'entity.set_props', entity_id: 'root', key: 'config', props: { default_surface: 'free', theme: {
      note_look: 'ink', styles: { ink: { for: 'note', title: '讲堂', background: '#eef2ff', color: '#272562' } },
    } } },
    { op: 'entity.set_props', entity_id: 'free', key: 'config', props: {
      interactive: true, context_actions: { record: { instance: ref('seats'), source } },
      params: { embedded: true, definitions: [
        { id: 'session', type: 'select', title: '场次', default: 'matinee', options: slots.map(s => s.option_id), expose: true },
        { id: 'organizer', type: 'text', title: '组织方', default: '剧场' },
      ] },
    } },
    { op: 'entity.create', entity_id: 'venues', type_id: 'buckyos.table-source', schema_id: 'buckyos.place@1', parent_id: 'free-content',
      order_key: 'a', name: '讲堂', payload: { title_field_id: 'title', fields: placeFields } },
    { op: 'entity.create', entity_id: 'talks', type_id: 'buckyos.table-source', parent_id: 'free-content', order_key: 'b', name: '讲座',
      payload: { title_field_id: 'subject', fields: [
        { field_id: 'subject', name: '议题', type: 'text', required: true },
        { field_id: 'slot', name: '场次', type: 'select', options: slots, required: true },
        { field_id: 'room', name: '会场', type: 'object_ref', ref_purpose: 'record', ref_table: 'venues' },
        { field_id: 'remaining', name: '剩余名额', type: 'number', required: true },
      ] } },
    { op: 'table.insert_records', source_id: 'venues', records: [
      { record_id: 'east', values: { title: '东馆', lat: 35.16, lon: 136.9 } },
      { record_id: 'west', values: { title: '西馆', lat: 35.15, lon: 136.85 } },
    ] },
    { op: 'table.insert_records', source_id: 'talks', records: slots.map(({ option_id }, i) => ({
      record_id: 'talk-' + option_id, values: { subject: i ? '星空摄影' : '水彩写生', slot: option_id, remaining: 1,
        room: { entity_id: 'venues', version: { mode: 'live_head' }, selector: { kind: 'table_record', record_id: i ? 'west' : 'east' } } },
    })) },
    { op: 'entity.create', entity_id: 'agenda', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'b', placement: { x: 20, y: 150, w: 540, h: 395 },
      payload: { view: { type: 'table' }, title: '场次表', source_ref: source,
        filter: { op: 'cmp', field_id: 'slot', operator: 'eq', value: { $param: 'session' } } } },
    { op: 'entity.create', entity_id: 'halls', type_id: 'buckyos.container', parent_id: 'free', order_key: 'c', placement: { x: 580, y: 150, w: 460, h: 395 },
      payload: { kind: 'map', title: '会场', layout: { mode: 'data' }, config: { stop_fields },
        bindings: { places: [ref('venues')], stops: { ...source, selector: { kind: 'table_view', cell_id: 'agenda' } } } } },
    { op: 'entity.create', entity_id: 'seats', type_id: 'buckyos.cell', parent_id: 'free', order_key: 'a', placement: { x: 20, y: 20, w: 1020, h: 106 },
      payload: { view: { type: 'html' }, title: '活动报名', def_ref: ref(definition), bindings: { program: source },
        on: { detail: { kind: 'open', destination: ref('agenda'), surface: ref('free'), binding: 'program', record: '{{event.record}}' } } } },
  ]
}
