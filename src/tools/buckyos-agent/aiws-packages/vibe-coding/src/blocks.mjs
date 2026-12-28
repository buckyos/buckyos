function create(entity_id, type_id, parent_id, order_key, payload, placement, props = {}) {
  return {
    op: 'entity.create',
    entity_id,
    type_id,
    parent_id,
    order_key,
    ...props,
    ...(placement ? { placement } : {}),
    payload,
  }
}

export function surface(id, title, mode, order_key, config = {}, parent = 'surfaces') {
  const folder = id + '-content'
  return [
    create(folder, 'buckyos.container', 'canvas-content', order_key, {
      kind: 'folder',
      title,
      system: 'surface_content',
      surface_id: id,
    }),
    create(id, 'buckyos.container', parent, order_key, {
      kind: 'surface',
      title,
      layout: { mode },
      content_folder_id: folder,
      config,
    }),
  ]
}

function cell(id, parent, order, placement, type, content, options = {}) {
  const data = id + '-data'
  const view = type === 'annotation' ? { type: 'note', version: 2 } : { type }
  return [
    create(data, 'buckyos.' + type, parent + '-content', order, content),
    create(id, 'buckyos.cell', parent, order, { view, source_ref: { entity_id: data }, ...options }, placement),
  ]
}

export function reference(entity_id, label) {
  return { type: 'object_link', attrs: { ref: { entity_id }, label } }
}

export function inline(line) {
  const tokens = line.split(/(\*\*[^*]+\*\*|`[^`]+`|\[[^\]]+\]\((?:#[a-z0-9_-]+|https?:\/\/[^\s)]+)\))/g)
  return tokens.filter(Boolean).map((token) => {
    const link = token.match(/^\[([^\]]+)\]\(([^)]+)\)$/)
    if (link) {
      if (link[2].startsWith('#')) return reference(link[2].slice(1), link[1])
      return { type: 'text', text: link[1], marks: [{ type: 'link', attrs: { href: link[2] } }] }
    }
    if (token.startsWith('**') && token.endsWith('**') && token.length > 4)
      return { type: 'text', text: token.slice(2, -2), marks: [{ type: 'strong' }] }
    if (token.startsWith('`') && token.endsWith('`') && token.length > 2)
      return { type: 'text', text: token.slice(1, -1), marks: [{ type: 'code' }] }
    return { type: 'text', text: token }
  })
}

export function richtext(markdown) {
  let seq = 0
  const block = (type, content, attrs = {}) => ({ type, attrs: { block_id: 'p' + ++seq, ...attrs }, content })
  const paragraph = (value) => block('paragraph', inline(value))
  const content = []
  let list = null
  for (const line of markdown.split(/\r?\n/)) {
    const title = line.match(/^(#{1,3})\s+(.+)$/)
    const li = line.match(/^\s*(?:[-*+]|(\d+)[.)])\s+(.+)$/)
    if (li) {
      const kind = li[1] ? 'ordered_list' : 'bullet_list'
      if (list?.type !== kind) {
        list = block(kind, [], li[1] ? { start: Math.max(1, Number(li[1])) } : {})
        content.push(list)
      }
      list.content.push(block('list_item', [paragraph(li[2])]))
    } else {
      list = null
      if (title) content.push(block('heading', inline(title[2]), { level: title[1].length }))
      else if (line.trim()) content.push(paragraph(line))
    }
  }
  if (!content.length) content.push(paragraph(''))
  return { type: 'doc', content }
}

export function text(id, parent, order_key, placement, markdown) {
  return cell(id, parent, order_key, placement, 'richtext', { content: richtext(markdown) })
}

export function link(id, parent, order_key, placement, target, title) {
  const content = {
    type: 'doc',
    content: [{ type: 'paragraph', attrs: { block_id: 'p1' }, content: [reference(target, title)] }],
  }
  return cell(id, parent, order_key, placement, 'richtext', { content }, { config: { link: '#' + target } })
}

export function note(id, parent, order_key, placement, body, look = 'sticky', color = '#fff0ac') {
  return cell(id, parent, order_key, placement, 'annotation', { kind: 'note', body, style: { look, color } })
}

export function todo(id, parent, order_key, placement, items, title = '开发计划') {
  const source = id + '-data'
  const fields = [
    { field_id: 'title', name: '任务', type: 'text', required: true },
    {
      field_id: 'status',
      name: '状态',
      type: 'select',
      required: true,
      default: 'todo',
      options: [
        { option_id: 'todo', label: '待办' },
        { option_id: 'doing', label: '进行中' },
        { option_id: 'done', label: '已完成' },
      ],
    },
    { field_id: 'due', name: '截止日期', type: 'date', nullable: true },
    { field_id: 'order', name: '顺序', type: 'text', nullable: true },
    { field_id: 'done_at', name: '完成时间', type: 'datetime', nullable: true },
    { field_id: 'ext', name: '扩展', type: 'json', nullable: true },
  ]
  const records = items.map(({ title, done, status }, i) => ({
    record_id: 't' + (i + 1),
    values: {
      title,
      status: status || (done ? 'done' : 'todo'),
      order: 'a' + String(i + 1).padStart(4, '0') + 'a',
    },
  }))
  return [
    create(
      source,
      'buckyos.table-source',
      parent + '-content',
      order_key,
      { title_field_id: 'title', fields },
      null,
      { schema_id: 'buckyos.todo@1', name: title },
    ),
    create(
      id,
      'buckyos.container',
      parent,
      order_key,
      {
        kind: 'todo',
        layout: { mode: 'data' },
        title,
        config: { mode: 'list', fit_content: true },
        bindings: { items: { entity_id: source } },
      },
      placement || { x: 0, y: 0, w: 760, h: 320 },
    ),
    ...(records.length ? [{ op: 'table.insert_records', source_id: source, records }] : []),
  ]
}
