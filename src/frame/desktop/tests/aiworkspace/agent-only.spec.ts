/* A wish the Agent carries out without a macro (notepads/aiws-vibe-coding-console-todo.md P1, Agent Only Wish): switched on
 * in the properties, run from its card in two steps, run again under a changed request without analysis or coding. */

import { expect, openProperties, openWorkspacePage, setCanvasMode, test, wishCard, wishRun, wishStep, type Api } from './fixtures'

const ALICE = 'tok-alice'
// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const text = (field_id: string, name: string) => ({ field_id, name, type: 'text' })

async function topics(api: Api, workspaceId: string): Promise<Json[]> {
  const { rows } = await api.table(ALICE, workspaceId, { source_id: 'topics' })
  return rows.map((r: Json) => ({ id: r.record_id, name: r.values.name, from: r.values.from, note: r.values.note ?? null }))
}

test('Agent Only: a wish updates its topics from issues and notes — two steps on its card, no analysis or coding when the request changes, the same thing keeps its row and what a person wrote', async ({ page, api }) => {
  test.slow()
  const ws = await api.rpc(ALICE, 'ws.create', { title: `agent-only ${Date.now()}` }) as { workspace_id: string; epoch: string }
  const cell = (id: string, order_key: string, y: number, payload: object) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'page', order_key, placement: { x: 40, y, w: 720, h: 300 }, payload })
  const done = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 'a', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '未规划' } },
    { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 'a', name: '未规划', payload: { kind: 'surface', layout: { mode: 'free' }, title: '未规划', content_folder_id: 'page-content' } },
    { op: 'entity.create', entity_id: 'issues', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: 'Issue', payload: { fields: [text('no', '编号'), text('title', '标题')] } },
    { op: 'table.insert_records', source_id: 'issues', records: [{ record_id: 'i1', values: { no: '#1', title: '登录失败' } }, { record_id: 'i2', values: { no: '#2', title: '无法登录' } }] },
    { op: 'entity.create', entity_id: 'topics', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'b', name: '主题', payload: { fields: [text('name', '主题'), text('from', '来源'), text('note', '备注')] } },
    { op: 'entity.create', entity_id: 'tidy', type_id: 'buckyos.wish', parent_id: 'data', order_key: 'c', name: '整理意图', payload: {
      title: '整理意图', executor: 'xllm', output_mode: 'overwrite', prompt: '把 Issue 整理成主题 #rows=[{"主题":"登录","来源":"#1 #2"}]',
      inputs: [{ entity_id: 'issues', label: 'Issue', version: { mode: 'follow' } }, { entity_id: 'topics', label: '主题', version: { mode: 'follow' } }],
    } },
    cell('wish', 'a', 40, { title: '整理意图', view: { type: 'wish' }, source_ref: { entity_id: 'tidy' } }),
    cell('list', 'b', 400, { title: '主题', view: { type: 'table' }, source_ref: { entity_id: 'topics' } }),
  ]) as Json
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await setCanvasMode(page, 'edit')
  const card = wishCard(page, 'tidy')
  await expect(card.getByTestId('aiws-wish-next')).toHaveAttribute('data-action', 'analyze')

  // switched on in the properties: which table, which columns, what tells one thing from another
  await card.getByTestId('aiws-wish-title').click()
  await openProperties(page)
  await expect(page.getByTestId('aiws-wish-agent-only')).toHaveAttribute('data-on', 'false')
  await page.getByTestId('aiws-wish-agent-only-toggle').check()
  await expect(page.getByTestId('aiws-wish-agent-only')).toHaveAttribute('data-on', 'true')
  await page.getByTestId('aiws-wish-agent-write-topics').check()
  await expect(page.getByTestId('aiws-wish-agent-key-topics')).toHaveValue('name')
  await page.getByTestId('aiws-wish-agent-write-issues').uncheck()
  await expect(page.getByTestId('aiws-wish-agent-key-issues')).toHaveCount(0)
  await page.getByTestId('aiws-wish-agent-field-note').uncheck()
  await expect(page.getByTestId('aiws-wish-agent-field-note')).not.toBeChecked()
  const programOf = async () => (await api.read(ALICE, ws.workspace_id, 'tidy')).content.payload.program
  await expect.poll(async () => (await programOf())?.manifest.results.input2?.fields.map((f: Json) => f.name)).toEqual(['主题', '来源'])
  expect(await programOf()).toMatchObject({ language: 'agent', produces: ['input2'], manifest: { inputs: { input2: { entity_id: 'topics' } }, results: { input2: { type: 'table_rows', key: ['主题'] } } } })

  // two steps: the request, and what came of it
  await expect(card.getByTestId('aiws-wish-tab-analysis')).toHaveCount(0)
  await expect(card.getByTestId('aiws-wish-tab-macro')).toHaveCount(0)
  await expect(card.getByTestId('aiws-wish-run')).toHaveAttribute('data-ai', 'true')
  const first = await wishStep(page, api, ALICE, ws.workspace_id, 'tidy', 'run')
  expect(first).toMatchObject({ ok: true, summary: { text: '读了输入，交了 1 行。' } })
  expect(first.usage.model).toMatch(/@mock-llm$/)
  await expect(card).toHaveAttribute('data-tab', 'results')
  await expect(card.getByTestId('aiws-wish-record-summary')).toHaveText('读了输入，交了 1 行。')
  const [login] = await topics(api, ws.workspace_id)
  expect(login).toMatchObject({ name: '登录', from: '#1 #2' })

  // a person writes a note; the request changes: it runs right away, the row stays the same one
  const r = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'topics', values: [{ record_id: login.id, field_id: 'note', value: '我来跟', expect: { rev: 0 } }] }]) as Json
  expect(r.status, JSON.stringify(r)).toBe('accepted')
  await card.getByTestId('aiws-wish-tab-prompt').click()
  const prompt = card.getByTestId('aiws-wish-prompt')
  await prompt.fill('把 Issue 和便签整理成主题 #rows=[{"主题":"登录","来源":"#1 #2 便签"},{"主题":"升级","来源":"便签"}]')
  await prompt.blur()
  await expect(page.getByTestId('aiws-wish-invalidate')).toHaveCount(0)
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'tidy')).content.payload.prompt).toContain('便签整理成主题')
  await wishRun(page, api, ALICE, ws.workspace_id, 'tidy')
  const now = await topics(api, ws.workspace_id)
  expect(now.map((x) => x.name).sort()).toEqual(['升级', '登录'])
  expect(now.find((x) => x.name === '登录')).toEqual({ id: login.id, name: '登录', from: '#1 #2 便签', note: '我来跟' })
  await wishRun(page, api, ALICE, ws.workspace_id, 'tidy')
  expect(await topics(api, ws.workspace_id)).toEqual(now)

  // nothing handed in: the run says so, the table stays
  await card.getByTestId('aiws-wish-tab-prompt').click()
  await prompt.fill('只看看 #rows=none')
  await prompt.blur()
  await expect.poll(async () => (await api.read(ALICE, ws.workspace_id, 'tidy')).content.payload.prompt).toContain('none')
  expect((await wishRun(page, api, ALICE, ws.workspace_id, 'tidy')).ok).toBe(false)
  await expect(card.getByTestId('aiws-wish-status')).toContainText('没有交结果')
  expect(await topics(api, ws.workspace_id)).toEqual(now)
})
