import { reference, richtext } from './blocks.mjs'

export const PLAN_COLUMNS = [
  ['title', 200],
  ['repo', 76],
  ['branch', 160],
  ['status', 84],
  ['environment', 96],
  ['run_state', 100],
  ['checks', 170],
  ['prompt', 170],
]

export function needPage({ need, title, order, panel }) {
  const id = 'req-' + need
  const create = (entity_id, type_id, parent_id, order_key, payload) => ({ op: 'entity.create', entity_id, type_id, parent_id, order_key, payload })
  return [
    create(id + '-content', 'buckyos.container', 'canvas-content', order, { kind: 'folder', title, system: 'surface_content', surface_id: id }),
    create(id, 'buckyos.container', 'current', order, {
      kind: 'surface',
      title,
      layout: { mode: 'flow' },
      content_folder_id: id + '-content',
      config: { interactive: true, instance: { seed: id, definition: panel.def_ref } },
    }),
    create(id + '-work', 'buckyos.cell', id, 'a', { ...panel, title: '需求进展', view: { type: 'html' } }),
    create(id + '-doc', 'buckyos.cell', id, 'b', { title: '需求文档', view: { type: 'richtext' }, source_ref: { entity_id: 'doc-' + need } }),
    create(id + '-plan', 'buckyos.cell', id, 'c', {
      title: '开发计划',
      view: { type: 'table' },
      source_ref: { entity_id: 'plan-data' },
      fields: PLAN_COLUMNS.map(([field_id, width]) => ({ field_id, width })),
      filter: { op: 'and', args: [{ op: 'cmp', field_id: 'need', operator: 'eq', value: need }] },
    }),
  ]
}

export function needDoc({ need, title, body, sources = [], order }) {
  const doc = richtext(body)
  if (sources.length) {
    doc.content.push({
      type: 'paragraph',
      attrs: { block_id: 'sources' },
      content: [{ type: 'text', text: '来源　', marks: [{ type: 'strong' }] }, ...sources.flatMap(([id, label], i) => [...(i ? [{ type: 'text', text: '　' }] : []), reference(id, label)])],
    })
  }
  return { op: 'entity.create', entity_id: 'doc-' + need, type_id: 'buckyos.richtext', parent_id: 'req-docs', order_key: order, name: title, payload: { content: doc } }
}
