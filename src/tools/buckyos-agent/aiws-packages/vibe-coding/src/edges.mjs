const spots = {
  n: [0.5, 0],
  nne: [0.75, 0],
  ne: [1, 0],
  ene: [1, 0.25],
  e: [1, 0.5],
  ese: [1, 0.75],
  se: [1, 1],
  sse: [0.75, 1],
  s: [0.5, 1],
  ssw: [0.25, 1],
  sw: [0, 1],
  wsw: [0, 0.75],
  w: [0, 0.5],
  wnw: [0, 0.25],
  nw: [0, 0],
  nnw: [0.25, 0],
}

function endpoint(block, anchor) {
  const entity_id = block.entity_id ?? block.id
  const { x, y, w, h } = block.placement ?? block
  if (!entity_id || ![x, y, w, h].every(Number.isFinite))
    throw new Error('A connector needs a block id and placement')
  if (!Object.hasOwn(spots, anchor)) throw new Error('Unknown rectangular anchor ' + anchor)
  const [u, v] = spots[anchor]
  return { x: x + u * w, y: y + v * h, binding: { entity_id, anchor: { kind: 'named', id: anchor } } }
}

export function edge(id, parent, order, from, to, end = 'w', start = 'e') {
  const a = endpoint(from, start)
  const b = endpoint(to, end)
  const flip = { ...(a.x > b.x && { h: true }), ...(a.y > b.y && { v: true }) }
  return [
    {
      op: 'entity.create',
      type_id: 'buckyos.cell',
      entity_id: id,
      parent_id: parent,
      order_key: order,
      placement: {
        x: Math.min(a.x, b.x),
        y: Math.min(a.y, b.y),
        w: Math.abs(a.x - b.x),
        h: Math.abs(a.y - b.y),
      },
      payload: {
        view: { type: 'connector', version: 1 },
        route: 'curve',
        start: a.binding,
        end: b.binding,
        ...(flip.h || flip.v ? { flip } : {}),
        config: { stroke: '#819bb6', width: 2, dash: 'dashed', start_cap: 'none', end_cap: 'none' },
      },
    },
  ]
}
