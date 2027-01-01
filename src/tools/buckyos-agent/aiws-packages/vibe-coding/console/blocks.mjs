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
  return [
    create(data, 'buckyos.' + type, parent + '-content', order, content),
    create(id, 'buckyos.cell', parent, order, { view: { type }, source_ref: { entity_id: data }, ...options }, placement),
  ]
}

function reference(entity_id, label) {
  return { type: 'object_link', attrs: { ref: { entity_id }, label } }
}

function inline(line) {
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

function richtext(markdown) {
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
