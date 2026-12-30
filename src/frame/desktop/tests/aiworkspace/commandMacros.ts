/* A background macro (`w`) over a small task table, with its Block on a canvas: what the delegated-macro specs start from. */

import { createHash } from 'node:crypto'
import { core, expect, type Api } from './fixtures'

export const ALICE = 'tok-alice'
export const BOB = 'tok-bob'

const text = (field_id: string, name: string) => ({ field_id, name, type: 'text' })
const body = (command: typeof system, args: object) => `
export default async function main(aiws) {
  aiws.declare({ inputs: { tasks: ['编号', '标题', '状态'] }, params, commands, confirm, exclusive })
  const response = await aiws.buckyos.command(${JSON.stringify(command.id)}, ${JSON.stringify({ resource: command.resource, ...args })})
  const version = response.version ?? response.sha ?? response.html_url ?? response.state
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: version ? '完成' : '失败' }], { key: ['编号'], fields: ['编号', '状态'], title: '任务' })
  aiws.result.text('report', version, { title: '报告' })
}
`
export const system = { id: 'system.info', resource: 'zone', max_calls: 1, version: 1 }
export const task = { id: 'task.get', resource: 'transcode', max_calls: 1, version: 1 }
type Params = Record<string, Record<string, unknown>>
function manifest(confirm: boolean, extra: Params) {
  const fields = [text('no', '编号'), text('title', '标题'), text('state', '状态')]
  return {
    inputs: { tasks: { entity_id: 'tasks', type_id: 'buckyos.table-source', fields } },
    results: { tasks: { type: 'table_rows', input: 'tasks', fields: [fields[0], fields[2]] }, report: { type: 'richtext' } },
    params: confirm ? { ...extra, todo: { type: 'record', input: 'tasks', show: ['标题', '状态'], title: '任务' } } : { todo: { type: 'id', default: 't1' } },
    commands: [system],
    confirm, exclusive: confirm ? 'todo' : null,
  }
}

const sha = (value: string) => createHash('sha256').update(value).digest('hex')

export async function programFor(api: Api, workspace_id: string, confirm: boolean, commands = [system], args = {}, extra: Params = {}) {
  const m = { ...manifest(confirm, extra), commands }
  if (!confirm) delete (m as { exclusive?: unknown }).exclusive
  const source = `const params = ${JSON.stringify(m.params)}\nconst commands = ${JSON.stringify(m.commands)}\nconst confirm = ${confirm}\nconst exclusive = ${JSON.stringify(m.exclusive ?? null)}\n${body(commands[0], args)}`
  const uploaded = await api.uploadAsset(ALICE, workspace_id, new TextEncoder().encode(source))
  const digest = sha(core().canonical_json(JSON.stringify({ source: sha(source), manifest: m })))
  return { language: 'js', api_version: 4, source: uploaded.object_id, digest, manifest: m, produces: ['tasks', 'report'], size: Buffer.byteLength(source) }
}

export async function workspace(api: Api, title: string, confirm = true, command = system, args = {}, extra: Params = {}) {
  const ws = await api.rpc(ALICE, 'ws.create', { title }) as { workspace_id: string; epoch: string }
  const row = (id: string, name: string) => ({ record_id: id, values: { no: id, title: name, state: '待开发' } })
  const done = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'sf-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 's', payload: { kind: 'folder', system: 'surface_content', surface_id: 'sf', title: '看板' } },
    { op: 'entity.create', entity_id: 'sf', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 's', name: '看板', payload: { kind: 'surface', layout: { mode: 'free' }, title: '看板', content_folder_id: 'sf-content' } },
    { op: 'entity.create', entity_id: 'tasks', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '任务', payload: { fields: [text('no', '编号'), text('title', '标题'), text('state', '状态')] } },
    { op: 'table.insert_records', source_id: 'tasks', records: [row('t1', '登录'), row('t2', '注销')] },
    { op: 'entity.create', entity_id: 'w', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'w', name: '查看状态', payload: {
      title: '查看状态', prompt: '读取系统版本', executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'sf-content', surface_id: 'sf', name: '结果' },
      inputs: [{ name: 'tasks', entity_id: 'tasks', selector: { kind: 'entity' }, version: { mode: 'follow' } }],
      analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt: '读取系统版本', context_prompt: '查看状态', output_contract: { results: [{ name: 'tasks', type: 'table_rows', target: 'tasks' }, { name: 'report', type: 'richtext', title: '报告' }] }, checks: [], blockers: [], warnings: [] },
      program: await programFor(api, ws.workspace_id, confirm, [command], args, extra) } },
    { op: 'entity.create', entity_id: 'cell-w', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'd', placement: { x: 0, y: 0, w: 520, h: 420 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'w' } } },
  ])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await api.rpc(ALICE, 'acl.set', { workspace_id: ws.workspace_id, changes: [{ subject: 'bob', resource: '/', allow: ['read'] }] })
  return ws
}

export async function publish(api: Api, { workspace_id }: { workspace_id: string }, subjects = ['bob'], schedule = false) {
  const data = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(data.ok, JSON.stringify(data)).toBe(true)
  const agent = data.agents[0].agent_id
  const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [{ ...system, agent, binding: {}, schedule }] })
  expect(saved.ok, JSON.stringify(saved)).toBe(true)
  const result = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: 'w', agent, revision: saved.revision, open: true, subjects })
  expect(result.release?.state, JSON.stringify(result)).toBe('open')
}

export const runs = async (api: Api, ws: { workspace_id: string }) => (await api.rpc(ALICE, 'proc.list', { workspace_id: ws.workspace_id, wish_id: 'w', limit: 50 })).runs.length as number
export const stateOf = async (api: Api, ws: { workspace_id: string }, record: string) => (await api.cell(ALICE, ws.workspace_id, 'tasks', record, 'state')).value

export const HINT = { hint: { type: 'text', title: '附加意图', optional: true, max: 2000 } }

export const RUN_CONTRACT = {
  blocks: { list: { kind: 'record', title: '任务列表' }, goal: { kind: 'text', title: '目标', optional: true } },
  dialogs: { ask: { title: '执行任务', submit: '下一步', fields: [
    { name: 'todo', type: 'record', title: '任务', readonly: true },
    { name: 'goal', type: 'text', title: '目标', readonly: true, optional: true },
    { name: 'hint', type: 'text', title: '附加意图', max: 200, placeholder: '例如：先看日志' },
  ] } },
  backends: { execute: { title: '执行' } },
  config: { hint: { type: 'line', title: '默认附加意图' }, skip: { type: 'boolean', title: '跳过弹窗', default: false } },
}
export const RUN_MAIN = `
export default async function main(ui) {
  const todo = await ui.block('list').selectedRecord()
  if (!todo) return ui.notice('请先选择一条任务')
  const goal = await ui.block('goal').text()
  let hint = ui.config.hint ?? ''
  if (!ui.config.skip) {
    const answer = await ui.dialog('ask', { todo, goal: goal ?? '', hint })
    if (answer.cancelled) return
    hint = answer.values.hint
  }
  return ui.callBackend('execute', { todo: todo.record_id, hint })
}
`

/** A front-end macro as `NewMacroDialog` saves it. */
export async function frontWish(api: Api, workspace_id: string, id: string, title: string, contract: object = RUN_CONTRACT, main = RUN_MAIN) {
  const source = main.includes('export const contract') ? main : `export const contract = ${JSON.stringify(contract)}\n${main}`
  const m = { inputs: {}, results: {}, ui: contract }
  const uploaded = await api.uploadAsset(ALICE, workspace_id, new TextEncoder().encode(source))
  return { op: 'entity.create', entity_id: id, type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: id, name: title, payload: {
    title, prompt: title, executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'sf-content', surface_id: 'sf', name: `${title}结果` },
    analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt: title, context_prompt: title, output_contract: { results: [], dynamic: true }, checks: [], blockers: [], warnings: [] },
    program: { language: 'js', api_version: 5, source: uploaded.object_id, digest: sha(core().canonical_json(JSON.stringify({ source: sha(source), manifest: m }))), manifest: m, produces: [], size: Buffer.byteLength(source) } } }
}

/** Two views of the tasks, the goal, and a button whose front-end macro runs `w` for the row picked in `list`. */
export async function buttonPage(api: Api, title: string, { layout = 'free', ui = {}, contract, main, more = [] }: { layout?: 'free' | 'flow'; ui?: object; contract?: object; main?: string; more?: object[] } = {}) {
  const ws = await workspace(api, title, true, system, {}, HINT)
  const at = (x: number, y: number, w: number, h: number) => (layout === 'free' ? { placement: { x, y, w, h } } : {})
  const surface = layout === 'free' ? 'sf' : 'page'
  const ops = [
    ...(layout === 'free' ? [] : [
      { op: 'entity.create', entity_id: 'page-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 't', payload: { kind: 'folder', system: 'surface_content', surface_id: 'page', title: '页面' } },
      { op: 'entity.create', entity_id: 'page', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 't', name: '页面', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '页面', content_folder_id: 'page-content' } },
    ]),
    { op: 'entity.create', entity_id: 'goal-text', type_id: 'buckyos.richtext', parent_id: 'sf-content', order_key: 'g', name: '目标', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'b1' }, content: [{ type: 'text', text: '发布 0.8' }] }] } } },
    await frontWish(api, ws.workspace_id, 'front', '执行任务', contract, main),
    { op: 'entity.create', entity_id: 'list', type_id: 'buckyos.cell', parent_id: surface, order_key: 'e', ...at(560, 0, 480, 220), payload: { title: '全部任务', view: { type: 'table' }, source_ref: { entity_id: 'tasks' } } },
    { op: 'entity.create', entity_id: 'list2', type_id: 'buckyos.cell', parent_id: surface, order_key: 'f', ...at(560, 260, 480, 220), payload: { title: '另一个视图', view: { type: 'table' }, source_ref: { entity_id: 'tasks' } } },
    { op: 'entity.create', entity_id: 'goal', type_id: 'buckyos.cell', parent_id: surface, order_key: 'g', ...at(560, 500, 320, 120), payload: { title: '目标', view: { type: 'richtext' }, source_ref: { entity_id: 'goal-text' } } },
    { op: 'entity.create', entity_id: 'btn', type_id: 'buckyos.cell', parent_id: surface, order_key: 'h', ...at(560, 640, 240, 60), payload: { title: '执行', view: { type: 'button' },
      on: { click: { kind: 'wish', wish_id: 'front', ui: { blocks: { list: { cell_id: 'list' }, goal: { cell_id: 'goal' } }, backends: { execute: { wish_id: 'w' } }, ...ui } } } } },
    ...more,
  ]
  const done = await api.commit(ALICE, ws, ops)
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await publish(api, ws)
  return ws
}
