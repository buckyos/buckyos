import { SharedReads } from '../../src/app/aiworkspace/api/sharedReads.ts'
import { queryBySql, type TableQueryDeps } from '../../src/app/aiworkspace/api/tableQuery.ts'

function equal(actual: unknown, expected: unknown) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(JSON.stringify({ actual, expected }))
}

/** Calls through a `SharedReads`; `sent` holds those that really went out, answered by hand; `clock.ms` is the time. */
function service() {
  const clock = { ms: 0 }
  const sent: { method: string; answer: (value: unknown) => void; fail: (error: Error) => void }[] = []
  const reads = new SharedReads(() => clock.ms)
  const call = (method: string, params: Record<string, unknown> = {}, signal?: AbortSignal) =>
    reads.call(method, params, signal, () => new Promise<unknown>((answer, fail) => { sent.push({ method, answer, fail }) }))
  return { sent, call, clock }
}

Deno.test('The same read on its way is sent once and each reader gets its own copy', async () => {
  const { sent, call, clock } = service()
  const readers = [call('doc.query', { sql: 'a' }), call('doc.query', { sql: 'a' })]
  void call('doc.query', { sql: 'b' })
  equal(sent.length, 2)
  sent[0].answer({ rows: [1] })
  const [first, second] = await Promise.all(readers) as { rows: number[] }[]
  first.rows.push(2)
  equal(second, { rows: [1] })
  // its answer is given again for a second, untouched by the readers before
  clock.ms = 999
  equal(await call('doc.query', { sql: 'a' }), { rows: [1] })
  equal(sent.length, 2)
  clock.ms = 1000
  void call('doc.query', { sql: 'a' })
  equal(sent.length, 3)
})

Deno.test('A read after a write never gets an answer from before it', async () => {
  const { sent, call } = service()
  const before = call('doc.read')
  sent[0].answer('old')
  await before
  const late = call('doc.read', { late: true })
  const write = call('doc.commit')
  void call('doc.read')
  equal(sent.map((s) => s.method), ['doc.read', 'doc.read', 'doc.commit', 'doc.read'])
  sent[3].answer('maybe old')
  sent[2].answer({})
  await write
  // sent before the write, answered after it: not kept either
  sent[1].answer('old')
  await late
  void call('doc.read', { late: true })
  void call('doc.read')
  equal(sent.length, 6)
})

Deno.test('News from the change stream ends the joining, presence does not', async () => {
  const { sent, call } = service()
  void call('doc.read')
  void call('presence.heartbeat')
  void call('doc.read')
  equal(sent.map((s) => s.method), ['doc.read', 'presence.heartbeat'])
  const changes = call('doc.get_changes')
  sent[2].answer({})
  await changes
  void call('doc.read')
  equal(sent.length, 4)
})

Deno.test('A failure reaches every reader and is not kept; a read with a signal goes alone', async () => {
  const { sent, call } = service()
  const readers = [call('doc.read'), call('doc.read')]
  sent[0].fail(new Error('down'))
  equal((await Promise.allSettled(readers)).map((r) => r.status), ['rejected', 'rejected'])
  void call('doc.read')
  void call('doc.read', {}, new AbortController().signal)
  equal(sent.length, 3)
})

/** A tree table whose page has `rows` rows, the first `context` of them shown only for their children. */
function table(rows: number, total: number, context = 0) {
  const asked: string[] = []
  const source = { type_id: 'buckyos.table-source', content_rev: 1, content: { payload: { tree: { parent_field: 'p' } }, fields: [] } }
  const deps = {
    read: async () => [source],
    fail: (error: { code: string }) => new Error(error.code),
    viewSql: () => JSON.stringify({ sql: 'ROWS', count_sql: 'COUNT', params: [] }),
    sql: async (p: { sql: string }) => {
      asked.push(p.sql.split(' ')[0])
      return p.sql === 'COUNT' ? { rows: [[total]] } : { rows: Array.from({ length: rows }, (_, i) => [JSON.stringify({ record_id: `r${i}` }), 0, 0, i < context ? 1 : 0]) }
    },
  } as unknown as TableQueryDeps
  return { asked, deps }
}

Deno.test('A page that holds the whole view is its own count', async () => {
  const whole = table(3, 99)
  equal((await queryBySql(whole.deps, { source_id: 's', limit: 100 })).total, 3)
  equal(whole.asked, ['ROWS'])
  // the ancestors of a match are on the page, not in the count
  const tree = await queryBySql(table(3, 99, 2).deps, { source_id: 's', limit: 100, tree: true })
  equal([tree.rows.length, tree.total], [3, 1])
})

Deno.test('A full, a later or a short page asks for the count', async () => {
  const full = await queryBySql(table(100, 250).deps, { source_id: 's', limit: 100 })
  equal([full.total, full.next_cursor], [250, '100'])
  const later = await queryBySql(table(5, 105).deps, { source_id: 's', limit: 100, cursor: '100' })
  equal([later.total, later.next_cursor], [105, null])
  equal((await queryBySql(table(1, 46).deps, { source_id: 's', limit: 1 })).total, 46)
})
