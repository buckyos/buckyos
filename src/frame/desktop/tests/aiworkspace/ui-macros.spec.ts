/* Front-end macros (notepads/aiws-vibe-coding-console-todo.md P0): a button reads the Blocks it is bound to, asks in a
 * dialog, and starts one background macro. The acceptance cases A1–A6, and the two workspaces built from nothing. */

import { readFileSync } from 'node:fs'
import { resolve } from 'node:path'
import { pathToFileURL } from 'node:url'
import type { Locator, Page } from '@playwright/test'
import { CommandAgent } from './commandAgent'
import { ALICE, BOB, buttonPage, frontWish, HINT, publish, RUN_CONTRACT, runs, stateOf, workspace } from './commandMacros'
import { expect, openCanvas, openProperties, openWorkspacePage, setCanvasMode, test, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any

const block = (page: Page, id: string) => page.locator(`[data-block-id="${id}"], [data-cell-id="${id}"]`).first()
const button = (page: Page, id = 'btn') => block(page, id).getByTestId('aiws-macro-button')
const row = (page: Page, view: string, id: string) => block(page, view).locator(`[data-testid="aiws-row"][data-record-id="${id}"]`)
const pick = async (page: Page, view: string, id: string) => {
  await row(page, view, id).getByRole('gridcell').first().click()
  await expect(row(page, view, id)).toHaveAttribute('data-picked', 'true')
}
const win = (page: Page, kind: string) => page.locator(`[data-testid="aiws-wish-dialog"][data-kind="${kind}"]`)
const form = (page: Page) => win(page, 'ui-form')
const confirmation = (page: Page) => win(page, 'device-run')
const note = (page: Page) => page.getByTestId('aiws-ui-note')
const field = (page: Page, name: string) => form(page).getByTestId(`aiws-ui-field-${name}`)
const record = (page: Page) => form(page).getByTestId('aiws-ui-record')
const last = (page: Page, id = 'btn') => block(page, id).getByTestId('aiws-front-run')

async function shot(page: Page, name: string) {
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/${name}.png` })
}
async function open(page: Page, who: string, ws: { workspace_id: string }) {
  await openCanvas(page, who, ws.workspace_id)
  await setCanvasMode(page, 'view')
}
const bound = async (api: Api, ws: { workspace_id: string }, id: string): Promise<Json> => (await api.read(ALICE, ws.workspace_id, id)).content.payload.on.click

let agent: CommandAgent
test.beforeEach(async ({ api }) => { agent = await new CommandAgent(api).listen() })
test.afterEach(async () => { await agent.close() })

test('A1 on a flow page the open question keeps the row it was asked for, and a changed row is shown again before it runs', async ({ page, api }) => {
  const ws = await buttonPage(api, `ui flow ${Date.now()}`, { layout: 'flow' })
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'page')
  await page.getByTestId('aiws-run-toggle').click()
  await expect(page.getByTestId('aiws-run-toggle')).toHaveAttribute('data-interactive', 'true')
  await pick(page, 'list', 't1')
  await button(page).click()
  await expect(record(page)).toHaveAttribute('data-record-id', 't1')
  await field(page, 'hint').getByRole('textbox').fill('只看日志')
  await row(page, 'list', 't2').getByRole('gridcell').first().dispatchEvent('click')
  await expect(record(page)).toHaveAttribute('data-record-id', 't1')
  // somebody edits the row meanwhile: it is looked at again, what was typed stays
  const { rev } = await api.cell(ALICE, ws.workspace_id, 'tasks', 't1', 'title')
  const edited = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'tasks', values: [{ record_id: 't1', field_id: 'title', value: '登录页', expect: { rev } }] }])
  expect(edited.status, JSON.stringify(edited)).toBe('accepted')
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(win(page, 'ui-changed').getByTestId('aiws-ui-changed')).toContainText('任务列表')
  expect(await runs(api, ws)).toBe(0)
  await win(page, 'ui-changed').getByTestId('aiws-ui-again').click()
  await expect(record(page)).toContainText('登录页')
  await expect(field(page, 'hint').getByRole('textbox')).toHaveValue('只看日志')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  expect(await stateOf(api, ws, 't2')).toBe('待开发')
  expect(agent.params).toEqual([{ todo: 't1', hint: '只看日志' }])
})

/** An HTML control used as the dialog: big buttons instead of a form. */
const ASK_CARD = {
  'component.json': { manifest_version: 3, ident: { author_did: 'did:bns:alice', name: 'ask-card' }, kind: 'html', host_api: 3, title: '选择方式', allow_no_source: true, default_size: { w: 320, h: 220 }, entry: { html: 'view.html', js: 'behavior.js' } },
  'view.html': '<div id="who"></div><p id="errors"></p><button id="fast">快速检查</button><button id="full">完整检查</button><button id="bad">乱填</button><button id="no">算了</button>',
  'behavior.js': `aiws.on('dialog', function (ask) {
    document.getElementById('who').textContent = ask.values.todo ? ask.values.todo.fields['标题'] : '';
    document.getElementById('errors').textContent = Object.values(ask.errors).join(';');
    return new Promise(function (resolve) {
      document.getElementById('fast').onclick = function () { resolve({ hint: '快速检查' }); };
      document.getElementById('full').onclick = function () { resolve({ hint: '完整检查' }); };
      document.getElementById('bad').onclick = function () { resolve({ hint: '长'.repeat(300) }); };
      document.getElementById('no').onclick = function () { resolve(null); };
    });
  });
  aiws.ready();`,
}

test('A2 two buttons share a macro: one asks in a control of the user\'s, the other goes straight on with its own preset', async ({ page, api }) => {
  const ws = await buttonPage(api, `ui presets ${Date.now()}`)
  const { def_entity_id } = await api.build(ALICE, ws.workspace_id, ASK_CARD)
  const click = await bound(api, ws, 'btn')
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'ask', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'k', placement: { x: 900, y: 500, w: 320, h: 220 }, payload: { view: { type: 'html' }, def_ref: { entity_id: def_entity_id }, title: '选择方式' } },
    { op: 'entity.create', entity_id: 'btn2', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'l', placement: { x: 560, y: 720, w: 240, h: 60 }, payload: { title: '快速执行', view: { type: 'button' },
      on: { click: { ...click, ui: { ...click.ui, blocks: { list: { cell_id: 'list2' } }, config: { skip: true, hint: '预设意图' } } } } } },
    { op: 'entity.set_props', entity_id: 'btn', key: 'on', props: { click: { ...click, ui: { ...click.ui, dialogs: { ask: { cell_id: 'ask' } } } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await open(page, ALICE, ws)
  await pick(page, 'list', 't2')
  await pick(page, 'list2', 't1')
  await button(page).click()
  const card = form(page).getByTestId('aiws-ui-block')
  const frame = card.frameLocator('iframe')
  await expect(frame.locator('#who')).toHaveText('注销')
  await shot(page, 'ui-block-dialog')
  await frame.locator('#no').click()
  await expect(form(page)).toHaveCount(0)
  expect(agent.starts).toHaveLength(0)
  expect(await runs(api, ws)).toBe(0)

  await button(page).click()
  await frame.locator('#bad').click()
  await expect(frame.locator('#errors')).not.toBeEmpty()
  await frame.locator('#full').click()
  await expect(confirmation(page)).toContainText('完整检查')
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't2'), { timeout: 30_000 }).toBe('完成')
  await expect(last(page)).toHaveAttribute('data-state', 'succeeded')
  await confirmation(page).getByTestId('aiws-device-run-done').click()

  await button(page, 'btn2').click()
  await expect(confirmation(page)).toContainText('预设意图')
  await expect(confirmation(page)).toContainText('登录')
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  expect(agent.params).toEqual([{ todo: 't2', hint: '完整检查' }, { todo: 't1', hint: '预设意图' }])
  expect((await bound(api, ws, 'btn')).ui.config).toBeUndefined()
})

test('A3 filling the form in takes longer than a script may run, a refused value is corrected, and a double click starts it once', async ({ page, api }) => {
  test.slow()
  const ws = await buttonPage(api, `ui slow ${Date.now()}`)
  await open(page, ALICE, ws)
  await pick(page, 'list', 't1')
  await button(page).dblclick()
  await expect(form(page)).toHaveCount(1)
  await page.waitForTimeout(11_000)
  await field(page, 'hint').getByRole('textbox').fill('长'.repeat(201))
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(field(page, 'hint').getByTestId('aiws-ui-field-error')).toBeVisible()
  await expect(field(page, 'hint').getByRole('textbox')).toHaveValue('长'.repeat(201))
  await field(page, 'hint').getByRole('textbox').fill('改短了')
  await form(page).getByTestId('aiws-ui-submit').dblclick()
  await confirmation(page).getByTestId('aiws-device-confirm').dblclick()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  expect(await runs(api, ws)).toBe(1)
  expect(agent.starts).toHaveLength(1)
  expect(agent.commands).toHaveLength(1)
  expect(agent.params).toEqual([{ todo: 't1', hint: '改短了' }])
})

test('A4 a member who may read and run uses the button; losing the right ends the question, a new version ends the confirmation', async ({ page, api }) => {
  test.slow()
  const ws = await buttonPage(api, `ui rights ${Date.now()}`)
  await publish(api, ws, [])
  await open(page, BOB, ws)
  await expect(button(page)).toBeDisabled()
  await expect(button(page)).toHaveAttribute('title', /没有运行这个宏的权限/)
  await publish(api, ws, ['bob'])
  await expect(button(page)).toBeEnabled({ timeout: 15_000 })
  await pick(page, 'list', 't1')

  await button(page).click()
  await expect(form(page)).toBeVisible()
  await publish(api, ws, [])
  await expect(form(page)).toHaveCount(0, { timeout: 15_000 })
  await expect(note(page)).toContainText('没有运行这个宏的权限')
  await page.keyboard.press('Escape')
  await publish(api, ws, ['bob'])
  await expect(button(page)).toBeEnabled({ timeout: 15_000 })

  await button(page).click()
  await field(page, 'hint').getByRole('textbox').fill('成员执行')
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(confirmation(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  await publish(api, ws, ['bob'])
  // what the window showed was for the version before
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect(confirmation(page).getByTestId('aiws-device-error')).toBeVisible()
  expect(agent.starts).toHaveLength(0)
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  expect(agent.starts).toHaveLength(1)
  expect(agent.params).toEqual([{ todo: 't1', hint: '成员执行' }])

  // a Block this member may not read is not told about by what it holds
  const other = await buttonPage(api, `ui rights read ${Date.now()}`)
  await publish(api, other, ['bob'])
  expect((await api.rpc(ALICE, 'acl.set', { workspace_id: other.workspace_id, changes: [{ subject: 'bob', resource: 'goal-text', deny: ['read'] }] })).ok).toBe(true)
  await open(page, BOB, other)
  await pick(page, 'list', 't2')
  await button(page).click()
  await expect(note(page)).toBeVisible()
  await expect(note(page)).not.toContainText('发布 0.8')
  expect(agent.starts).toHaveLength(1)
})

test('A5 a start whose answer got lost is looked up by its confirmation, and the button shows its own run and no other', async ({ page, api }) => {
  test.slow()
  const ws = await buttonPage(api, `ui lost ${Date.now()}`)
  await open(page, ALICE, ws)
  await pick(page, 'list', 't1')
  let lost = true
  await page.route('**/kapi/aiworkspace', async (route) => {
    const { method, params } = route.request().postDataJSON() ?? {}
    if (lost && method === 'proc.start') { await route.fetch(); return route.abort('connectionreset') }
    if (lost && method === 'proc.get' && params?.confirm_token) return route.abort('connectionreset')
    return route.continue()
  })
  await button(page).click()
  await field(page, 'hint').getByRole('textbox').fill('会断线')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect(confirmation(page).getByTestId('aiws-device-error')).toContainText('核实')
  await expect(confirmation(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await shot(page, 'ui-unknown')
  await page.keyboard.press('Escape')
  await expect(confirmation(page)).toHaveCount(0)
  await expect(last(page)).toHaveAttribute('data-state', 'unknown')
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  // still out of reach: pressing the button again does not start another one
  await button(page).click()
  await expect(note(page)).toContainText('核实')
  expect(await runs(api, ws)).toBe(1)

  const mine = agent.starts[0]
  const prepared = await api.rpc(ALICE, 'macro.prepare', { workspace_id: ws.workspace_id, wish_id: 'w', params: { todo: 't2' } })
  const other = await api.rpc(ALICE, 'proc.start', { workspace_id: ws.workspace_id, program: 'wish.xllm@1', params: { wish_id: 'w', stage: 'run', execution: { mode: 'delegated', confirm_token: prepared.confirm_token } }, idempotency_key: 'another' })
  expect(other.run_id, JSON.stringify(other)).toBeTruthy()
  await expect.poll(() => stateOf(api, ws, 't2'), { timeout: 30_000 }).toBe('完成')

  lost = false
  await open(page, ALICE, ws)
  await expect(last(page)).toHaveAttribute('data-state', 'unknown', { timeout: 30_000 })
  await last(page).click()
  await page.getByTestId('aiws-front-verify').click()
  await expect(last(page)).toHaveAttribute('data-run-id', mine, { timeout: 15_000 })
  await expect(last(page)).toHaveAttribute('data-state', 'succeeded')
  expect(await runs(api, ws)).toBe(2)
  expect(agent.starts).toHaveLength(2)
  await open(page, ALICE, ws)
  await expect(last(page)).toHaveAttribute('data-run-id', mine, { timeout: 30_000 })
  await expect(last(page)).toHaveAttribute('data-state', 'succeeded')
})

test('A5 a run that fails is not shown as done, and closing the window does not stop it', async ({ page, api }) => {
  const ws = await buttonPage(api, `ui failed ${Date.now()}`)
  await open(page, ALICE, ws)
  await pick(page, 'list', 't1')
  agent.hold = true
  await button(page).click()
  await field(page, 'hint').getByRole('textbox').fill('一')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect(confirmation(page).getByTestId('aiws-device-run')).toBeVisible()
  await page.keyboard.press('Escape')
  await expect(confirmation(page)).toHaveCount(0)
  await expect(last(page)).toHaveAttribute('data-state', /queued|running/)
  agent.release()
  await expect(last(page)).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  expect(await stateOf(api, ws, 't1')).toBe('完成')
  agent.startError = 'no room'
  await button(page).click()
  await field(page, 'hint').getByRole('textbox').fill('二')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect(last(page)).toHaveAttribute('data-state', 'failed', { timeout: 30_000 })
})

async function selectBlocks(page: Page, ids: string[]) {
  for (const [i, id] of ids.entries()) await block(page, id).click({ position: { x: 4, y: 4 }, modifiers: i ? ['Shift'] : [] })
}

test('A6 copies follow the Blocks copied with them and keep the others; a deleted Block is named and can be chosen again', async ({ page, api, context }) => {
  test.slow()
  await context.grantPermissions(['clipboard-read', 'clipboard-write'])
  const ws = await buttonPage(api, `ui copies ${Date.now()}`, { ui: { config: { hint: '原来的' } } })
  await openCanvas(page, ALICE, ws.workspace_id)
  const buttons = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: Json) => e.view_type === 'button' && !e.deleted)
  const before = (await buttons()).map((e: Json) => e.entity_id)
  await selectBlocks(page, ['list', 'btn'])
  await page.keyboard.press('Control+c')
  await page.keyboard.press('Control+v')
  await expect.poll(async () => (await buttons()).length).toBe(2)
  const copy = (await buttons()).find((e: Json) => !before.includes(e.entity_id))
  const outline = await api.outline(ALICE, ws.workspace_id)
  const views = outline.filter((e: Json) => e.view_type === 'table' && e.title === '全部任务').map((e: Json) => e.entity_id)
  const click = await bound(api, ws, copy.entity_id)
  expect(click.ui.blocks.list.cell_id).not.toBe('list')
  expect(views).toContain(click.ui.blocks.list.cell_id)
  expect(click.ui).toMatchObject({ blocks: { goal: { cell_id: 'goal' } }, backends: { execute: { wish_id: 'w' } }, config: { hint: '原来的' } })
  expect(click.wish_id).toBe('front')
  expect((await bound(api, ws, 'btn')).ui.blocks.list.cell_id).toBe('list')

  // the whole page
  await page.getByTestId('aiws-surface-switch').click()
  await page.getByTestId('aiws-surface-more-sf').click()
  await page.getByTestId('aiws-surface-duplicate-sf').click()
  await expect.poll(async () => (await buttons()).length).toBe(4)
  const all = await api.outline(ALICE, ws.workspace_id)
  const second = all.find((e: Json) => e.kind === 'surface' && e.entity_id !== 'sf')
  const paged = await Promise.all(all.filter((e: Json) => e.view_type === 'button' && e.parent_id === second.entity_id).map((e: Json) => bound(api, ws, e.entity_id)))
  expect(paged).toHaveLength(2)
  for (const { ui } of paged) {
    for (const { cell_id } of Object.values(ui.blocks) as { cell_id: string }[]) expect(all.find((e: Json) => e.entity_id === cell_id).parent_id).toBe(second.entity_id)
    expect(ui.backends.execute.wish_id).toBe('w')
  }

  // another workspace gets both macros and none of the approvals
  const installed = await api.rpc(ALICE, 'ext.install', {
    from: { workspace_id: ws.workspace_id, templates: [{ surfaces: ['sf'], data: ['tasks'], template: { id: 'page', title: 'Page' } }] }, package: { name: `ui-page-${Date.now()}`, version: '1.0.0' }, mode: 'dev',
  })
  expect(installed.ok, JSON.stringify(installed)).toBe(true)
  const imported = await api.rpc(ALICE, 'ext.create_from_template', { pkg_id: installed.pkg_id, template_id: 'page', title: `ui import ${Date.now()}` })
  expect(imported.ok, JSON.stringify(imported)).toBe(true)
  const there = await api.outline(ALICE, imported.workspace_id)
  const copied = there.filter((e: Json) => e.view_type === 'button')
  expect(copied).toHaveLength(2)
  for (const e of copied) {
    const { wish_id, ui } = await bound(api, imported, e.entity_id)
    for (const id of [wish_id, ui.backends.execute.wish_id, ui.blocks.list.cell_id, ui.blocks.goal.cell_id]) expect(there.some((x: Json) => x.entity_id === id), id).toBe(true)
  }
  const asked = await api.rpc(ALICE, 'macro.commands', { workspace_id: imported.workspace_id })
  expect([asked.agent, asked.commands.filter((c: { allowed: boolean }) => c.allowed)]).toEqual([null, []])

  // the Block it reads goes: the button says which, and another one can be bound
  const { life_rev } = await api.read(ALICE, ws.workspace_id, 'list')
  expect((await api.commit(ALICE, ws, [{ op: 'entity.delete', entity_id: 'list', expect: { rev: life_rev } }])).status).toBe('accepted')
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'sf')
  await setCanvasMode(page, 'view')
  await expect(button(page)).toBeDisabled()
  await expect(button(page).getByTestId('aiws-ui-unbound')).toContainText('任务列表')
  await setCanvasMode(page, 'edit')
  await block(page, 'btn').click({ position: { x: 4, y: 4 } })
  await openProperties(page)
  await expect(page.getByTestId('aiws-ui-unbound-list')).toBeVisible()
  await page.getByTestId('aiws-ui-pick-list').click()
  await expect(page.getByTestId('aiws-ui-picking')).toBeVisible()
  await block(page, 'list2').click()
  await expect.poll(async () => (await bound(api, ws, 'btn')).ui.blocks.list.cell_id).toBe('list2')
  await expect(page.getByTestId('aiws-ui-unbound-list')).toHaveCount(0)
  await shot(page, 'ui-binding')
  // none of it ran anything
  expect(agent.starts).toEqual([])
  expect(await runs(api, ws)).toBe(0)
})

test('a script gets no page, no network and nothing it did not declare; what runs without a person refuses it', async ({ page, api }) => {
  const contract = { blocks: { goal: { kind: 'text' } }, backends: { execute: {} } }
  const main = `export default async function main(ui) {
  const tried = async (f) => { try { return await f() } catch (e) { return e.code || 'thrown' } }
  return ui.notice(JSON.stringify({
    page: typeof document + '/' + typeof window + '/' + typeof localStorage,
    network: await tried(async () => { await fetch('/kapi/aiworkspace'); return 'reached' }),
    block: await tried(() => ui.block('list').selectedRecord()),
    kind: await tried(() => ui.block('goal').records()),
    dialog: await tried(() => ui.dialog('ask', {})),
    other: await tried(() => ui.callBackend('w', {})),
    param: await tried(() => ui.callBackend('execute', { nothing: 1 })),
  }))
}`
  const ws = await buttonPage(api, `ui sandbox ${Date.now()}`, { contract, main })
  const click = await bound(api, ws, 'btn')
  expect((await api.commit(ALICE, ws, [{ op: 'entity.set_props', entity_id: 'btn', key: 'on', props: { click: { ...click, ui: { blocks: { goal: { cell_id: 'goal' } }, backends: { execute: { wish_id: 'w' } } } } } }])).status).toBe('accepted')
  await open(page, ALICE, ws)
  await button(page).click()
  await expect(note(page)).toContainText('"page"')
  const got = JSON.parse((await note(page).locator('.aiws-ui-note').innerText()))
  expect(got).toMatchObject({ page: 'undefined/undefined/undefined', block: 'UNDECLARED', kind: 'UNDECLARED', dialog: 'UNDECLARED', other: 'UNDECLARED', param: 'PARAM_UNKNOWN' })
  expect(got.network).not.toBe('reached')
  const refused = await api.rpc(ALICE, 'proc.start', { workspace_id: ws.workspace_id, program: 'wish.xllm@1', params: { wish_id: 'front', stage: 'run' }, idempotency_key: 'front' })
  expect(refused.error?.sub_code, JSON.stringify(refused)).toBe('NEEDS_INTERACTION')
  expect(agent.starts).toEqual([])
})

test('a task for the person\'s Agent is shown, can be changed and goes out only when they send it', async ({ page, api }) => {
  const main = `export default async function main(ui) {
  const sent = await ui.sendToAgent('检查这台机器')
  return ui.notice(sent.cancelled ? '没有发送' : '已发给 Agent')
}`
  const ws = await buttonPage(api, `ui agent ${Date.now()}`, { contract: {}, main, ui: {} })
  await open(page, ALICE, ws)
  const panel = page.getByTestId('aiws-jarvis')
  const text = field(page, 'text').getByRole('textbox')
  await button(page).click()
  await expect(text).toHaveValue('检查这台机器')
  await form(page).getByTestId('aiws-ui-cancel').click()
  await expect(form(page)).toHaveCount(0)
  await expect(panel).toHaveCount(0)
  await button(page).click()
  await text.fill('检查这台机器，仓库在 D 盘')
  await shot(page, 'ui-agent')
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(panel.getByTestId('aiws-jarvis-conversation')).toContainText('检查这台机器，仓库在 D 盘')
  await expect(note(page)).toContainText('已发给 Agent')
  expect(agent.starts).toEqual([])
})

const TODO_FIELDS = [
  { field_id: 'title', name: '标题', type: 'text', required: true },
  { field_id: 'status', name: '状态', type: 'select', required: true, options: [{ option_id: 'todo', label: '待办' }, { option_id: 'done', label: '完成' }] },
  { field_id: 'due', name: '截止', type: 'date', nullable: true },
  { field_id: 'order', name: '顺序', type: 'text', nullable: true },
  { field_id: 'done_at', name: '完成时间', type: 'datetime', nullable: true },
  { field_id: 'ext', name: '扩展', type: 'json', nullable: true },
]

test('it reads a to-do item, a form that was not submitted, a label and what a control says; each kind names what is missing', async ({ page, api }) => {
  const contract = { blocks: { item: { kind: 'record', title: '待办' }, draft: { kind: 'form', title: '新任务' }, tag: { kind: 'text', title: '标签' }, live: { kind: 'output', output: 'level', title: '强度' }, saved: { kind: 'output', output: 'mode', title: '模式' } } }
  const main = `export default async function main(ui) {
  const tried = async (f) => { try { return await f() } catch (e) { return e.code || 'thrown' } }
  return ui.notice(JSON.stringify({
    item: await tried(() => ui.block('item').selectedRecord()), draft: await tried(() => ui.block('draft').form()),
    tag: await tried(() => ui.block('tag').text()), live: await tried(() => ui.block('live').value()), saved: await tried(() => ui.block('saved').value()),
  }))
}`
  const blocks = { item: { cell_id: 'tl' }, draft: { cell_id: 'list' }, tag: { cell_id: 'tag' }, live: { cell_id: 'dial' }, saved: { cell_id: 'dial' } }
  const ws = await buttonPage(api, `ui sources ${Date.now()}`, { contract, main, ui: { blocks, backends: {} } })
  const { def_entity_id } = await api.build(ALICE, ws.workspace_id, {
    'component.json': { manifest_version: 5, ident: { author_did: 'did:bns:alice', name: 'dial' }, kind: 'html', host_api: 5, title: '拨盘', allow_no_source: true, default_size: { w: 200, h: 100 }, entry: { html: 'view.html', js: 'behavior.js' },
      config_schema: { type: 'object', properties: { mode: { type: 'string', default: 'fast' } } }, outputs: { level: { type: 'number', title: '强度' }, mode: { type: 'text', from: 'config.mode' } } },
    'view.html': '<input id="level" type="range" min="0" max="10" value="3">',
    'behavior.js': "aiws.on('output', function (ask) { return ask.name === 'level' ? Number(document.getElementById('level').value) : aiws.context.config.mode }); aiws.ready()",
  })
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'todos', type_id: 'buckyos.table-source', schema_id: 'buckyos.todo@1', parent_id: 'data', order_key: 'b', name: '待办', payload: { title_field_id: 'title', fields: TODO_FIELDS } },
    { op: 'table.insert_records', source_id: 'todos', records: [{ record_id: 'a', values: { title: '买票', status: 'todo', order: 'b' } }, { record_id: 'b', values: { title: '订房', status: 'todo', order: 'c' } }] },
    { op: 'entity.create', entity_id: 'tl', type_id: 'buckyos.container', parent_id: 'sf', order_key: 'm', placement: { x: 1080, y: 0, w: 360, h: 300 }, payload: { kind: 'todo', layout: { mode: 'data' }, title: '待办', bindings: { items: { entity_id: 'todos' } } } },
    { op: 'entity.create', entity_id: 'tag', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'n', placement: { x: 1080, y: 340, w: 200, h: 80 }, payload: { view: { type: 'shape' }, config: { shape: 'rect', text: '紧急' } } },
    { op: 'entity.create', entity_id: 'dial', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'o', placement: { x: 1080, y: 440, w: 240, h: 100 }, payload: { view: { type: 'html' }, def_ref: { entity_id: def_entity_id }, config: { mode: 'full' } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await open(page, ALICE, ws)
  const read = async () => {
    await button(page).click()
    await expect(note(page)).toContainText('"item"')
    const got = JSON.parse(await note(page).locator('.aiws-ui-note').innerText())
    await page.keyboard.press('Escape')
    await expect(note(page)).toHaveCount(0)
    return got
  }
  await block(page, 'dial').frameLocator('iframe').locator('#level').fill('7')
  expect(await read()).toEqual({ item: null, draft: 'NO_FORM', tag: '紧急', live: 7, saved: 'full' })
  await block(page, 'tl').getByText('订房').click()
  await expect.poll(async () => (await read()).item?.record_id).toBe('b')
})

/** Fill in the starter of a new macro in the button's inspector and give it to the button. */
async function newMacro(page: Page, title: string, source: string): Promise<void> {
  await page.getByTestId('aiws-button-new-macro').click()
  const dialog = page.getByTestId('aiws-new-macro-dialog')
  await expect(dialog.getByTestId('aiws-new-macro-kind')).toHaveValue('ask')
  await expect(dialog.getByTestId('aiws-new-macro-code')).toHaveValue(/export const contract/)
  await dialog.getByTestId('aiws-new-macro-title').fill(title)
  if (source) await dialog.getByTestId('aiws-new-macro-code').fill(source)
  await dialog.getByTestId('aiws-new-macro-save').click()
  await expect(dialog).toHaveCount(0)
}
const pickFor = async (page: Page, name: string, target: Locator) => {
  await page.getByTestId(`aiws-ui-pick-${name}`).click()
  await expect(page.getByTestId('aiws-ui-picking')).toBeVisible()
  await target.click()
  await expect(page.getByTestId('aiws-ui-picking')).toHaveCount(0)
}

test('from nothing: two views, a text and a button are wired on the page, and the same background macro takes another dialog', async ({ page, api }) => {
  test.slow()
  const ws = await workspace(api, `ui blank ${Date.now()}`, { extra: HINT })
  await publish(api, ws)
  const { def_entity_id } = await api.build(ALICE, ws.workspace_id, ASK_CARD)
  const cell = (id: string, order: string, x: number, y: number, w: number, h: number, payload: object) => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.cell', parent_id: 'sf', order_key: order, placement: { x, y, w, h }, payload })
  const made = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'goal-text', type_id: 'buckyos.richtext', parent_id: 'sf-content', order_key: 'g', name: '目标', payload: { content: { type: 'doc', content: [{ type: 'paragraph', attrs: { block_id: 'b1' }, content: [{ type: 'text', text: '发布 0.8' }] }] } } },
    cell('list', 'e', 560, 0, 480, 200, { title: '开发中', view: { type: 'table' }, source_ref: { entity_id: 'tasks' } }),
    cell('list2', 'f', 560, 220, 480, 200, { title: '待测试', view: { type: 'table' }, source_ref: { entity_id: 'tasks' } }),
    cell('goal', 'g', 560, 440, 320, 100, { title: '目标', view: { type: 'richtext' }, source_ref: { entity_id: 'goal-text' } }),
    cell('ask', 'k', 900, 440, 320, 200, { title: '选择方式', view: { type: 'html' }, def_ref: { entity_id: def_entity_id } }),
    cell('btn', 'h', 560, 560, 240, 60, { title: '执行任务', view: { type: 'button' } }),
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await block(page, 'btn').click({ position: { x: 4, y: 4 } })
  await openProperties(page)
  // the example runs as it is
  await newMacro(page, '先问一句', '')
  await expect(page.getByTestId('aiws-ui-binding')).toBeVisible()
  const front = await frontWish(api, ws.workspace_id, 'unused', '未用')
  expect(front.payload.program.api_version).toBe(5)
  const source = `export const contract = ${JSON.stringify(RUN_CONTRACT, null, 2)}
export default async function main(ui) {
  const todo = await ui.block('list').selectedRecord()
  if (!todo) return ui.notice('请先选择一条任务')
  const answer = await ui.dialog('ask', { todo, goal: await ui.block('goal').text(), hint: ui.config.hint ?? '' })
  if (answer.cancelled) return
  return ui.callBackend('execute', { todo: todo.record_id, hint: answer.values.hint })
}
`
  await newMacro(page, '执行任务', source)
  await expect(page.getByTestId('aiws-ui-unbound-list')).toBeVisible()
  await pickFor(page, 'list', block(page, 'list2'))
  await pickFor(page, 'goal', block(page, 'goal'))
  await page.getByTestId('aiws-ui-bind-execute').selectOption('w')
  await expect(page.getByTestId('aiws-ui-backend-params')).toContainText('附加意图')
  await page.getByTestId('aiws-ui-preset-hint').fill('先看日志')
  await page.getByTestId('aiws-ui-preset-hint').blur()
  await expect.poll(async () => (await bound(api, ws, 'btn')).ui).toEqual({ blocks: { list: { cell_id: 'list2' }, goal: { cell_id: 'goal' } }, backends: { execute: { wish_id: 'w' } }, config: { hint: '先看日志' } })
  await shot(page, 'ui-editor')
  await page.getByTestId('aiws-props-close').click()
  expect(await runs(api, ws)).toBe(0)

  await setCanvasMode(page, 'view')
  await pick(page, 'list', 't2')
  await pick(page, 'list2', 't1')
  await button(page).click()
  await expect(record(page)).toHaveAttribute('data-record-id', 't1')
  await expect(field(page, 'goal')).toContainText('发布 0.8')
  await expect(field(page, 'hint').getByRole('textbox')).toHaveValue('先看日志')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  await confirmation(page).getByTestId('aiws-device-run-done').click()

  // the user's own control as the dialog, the same background macro
  await setCanvasMode(page, 'edit')
  await openProperties(page)
  await page.getByTestId('aiws-ui-bind-ask').selectOption('ask')
  await expect.poll(async () => (await bound(api, ws, 'btn')).ui.dialogs).toEqual({ ask: { cell_id: 'ask' } })
  await page.getByTestId('aiws-props-close').click()
  await setCanvasMode(page, 'view')
  await pick(page, 'list2', 't2')
  await button(page).click()
  const card = form(page).getByTestId('aiws-ui-block')
  await card.frameLocator('iframe').locator('#fast').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't2'), { timeout: 30_000 }).toBe('完成')
  expect(agent.params).toEqual([{ todo: 't1', hint: '先看日志' }, { todo: 't2', hint: '快速检查' }])
  expect((await api.outline(ALICE, ws.workspace_id)).some((e: Json) => String(e.ident ?? '').includes('vibe-workbench'))).toBe(false)
})

test('changing a macro several buttons share shows them first, or saves a copy for this one', async ({ page, api }) => {
  const ws = await buttonPage(api, `ui shared ${Date.now()}`)
  const click = await bound(api, ws, 'btn')
  expect((await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'btn2', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'l', placement: { x: 560, y: 720, w: 240, h: 60 }, payload: { title: '另一个按钮', view: { type: 'button' }, on: { click } } }])).status).toBe('accepted')
  await openCanvas(page, ALICE, ws.workspace_id)
  await block(page, 'btn').click({ position: { x: 4, y: 4 } })
  await openProperties(page)
  await page.getByTestId('aiws-ui-binding').getByRole('button').last().click()
  await page.getByTestId('aiws-dm-macro-page-code').click()
  const callers = page.getByTestId('aiws-ui-callers')
  await expect(callers).toHaveAttribute('data-count', '2')
  await page.getByTestId('aiws-wish-program-start-edit').click()
  await expect(callers).toContainText('另一个按钮')
  await page.getByTestId('aiws-wish-program-edit').fill(`export const contract = { config: { who: { type: 'line' } } }
export default async function main(ui) { return ui.notice('只属于一个按钮') }`)
  await shot(page, 'ui-callers')
  await page.getByTestId('aiws-wish-program-copy').click()
  const fronts = async () => (await api.outline(ALICE, ws.workspace_id)).filter((e: Json) => e.type_id === 'buckyos.wish' && e.entity_id !== 'w')
  await expect.poll(async () => (await fronts()).length).toBe(2)
  const copy = (await fronts()).find((e: Json) => e.entity_id !== 'front').entity_id
  const programOf = async (id: string) => (await api.read(ALICE, ws.workspace_id, id)).content.payload.program
  expect((await programOf(copy)).manifest.ui).toEqual({ config: { who: { type: 'line' } } })
  expect((await programOf('front')).manifest.ui).toEqual(RUN_CONTRACT)
  expect((await bound(api, ws, 'btn')).wish_id).toBe('front')

  await openCanvas(page, ALICE, ws.workspace_id)
  await block(page, 'btn').click({ position: { x: 4, y: 4 } })
  await openProperties(page)
  await page.getByTestId('aiws-button-macro').selectOption(copy)
  await expect(page.getByTestId('aiws-ui-preset-who')).toBeVisible()
  await page.getByTestId('aiws-props-close').click()
  await setCanvasMode(page, 'view')
  await button(page).click()
  await expect(note(page)).toContainText('只属于一个按钮')
  expect((await bound(api, ws, 'btn2')).wish_id).toBe('front')
})

test('the samples of examples/ui-macros run as they are: a question, a row handed to a background macro, and a control as the window', async ({ page, api }) => {
  const samples = resolve('../aiworkspace/examples/ui-macros')
  const sample = async (name: string) => ({ main: readFileSync(`${samples}/${name}`, 'utf8'), contract: (await import(pathToFileURL(`${samples}/${name}`).href)).contract as object })
  const { contract, main } = await sample('run-selected.js')
  const ask = await sample('ask.js')
  const ws = await buttonPage(api, `ui samples ${Date.now()}`, { contract, main, ui: { blocks: { list: { cell_id: 'list' } }, backends: { run: { wish_id: 'w' } } } })
  const { def_entity_id } = await api.build(ALICE, ws.workspace_id, 'ui-macros/ask-card')
  const click = await bound(api, ws, 'btn')
  const made = await api.commit(ALICE, ws, [
    await frontWish(api, ws.workspace_id, 'note', '记一句话', ask.contract, ask.main),
    { op: 'entity.create', entity_id: 'ask', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'k', placement: { x: 900, y: 500, w: 320, h: 220 }, payload: { view: { type: 'html' }, def_ref: { entity_id: def_entity_id } } },
    { op: 'entity.create', entity_id: 'btn-note', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'l', placement: { x: 560, y: 720, w: 240, h: 60 }, payload: { title: '记一句话', view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'note', ui: {} } } } },
    { op: 'entity.create', entity_id: 'btn-card', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'm', placement: { x: 560, y: 800, w: 240, h: 60 }, payload: { title: '选一种', view: { type: 'button' }, on: { click: { ...click, ui: { ...click.ui, blocks: { list: { cell_id: 'list2' } }, dialogs: { ask: { cell_id: 'ask' } } } } } } },
  ])
  expect(made.status, JSON.stringify(made)).toBe('accepted')
  await open(page, ALICE, ws)
  await button(page, 'btn-note').click()
  await field(page, 'note').getByRole('textbox').fill('周五发布')
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(note(page)).toContainText('你写的是：周五发布')
  await pick(page, 'list', 't1')
  await button(page).click()
  await field(page, 'hint').getByRole('textbox').fill('先看日志')
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  await confirmation(page).getByTestId('aiws-device-run-done').click()
  await pick(page, 'list2', 't2')
  await button(page, 'btn-card').click()
  const frame = form(page).getByTestId('aiws-ui-block').frameLocator('iframe')
  await expect(frame.locator('#what')).toHaveText('t2')
  await frame.getByText('完整检查').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't2'), { timeout: 30_000 }).toBe('完成')
  expect(agent.params).toEqual([{ todo: 't1', hint: '先看日志' }, { todo: 't2', hint: '完整检查' }])
})

test('a question offers rows of a table to choose from, and a run is opened again by the number a row keeps', async ({ page, api }) => {
  test.slow()
  const contract = {
    blocks: { list: { kind: 'records', shown: true } },
    dialogs: { ask: { title: '执行任务', fields: [{ name: 'todo', type: 'record', title: '任务' }, { name: 'after', type: 'record', title: '完成后接着做', optional: true }] } },
    backends: { execute: {} }, tables: { tasks: {} },
  }
  const main = `
export default async function main(ui) {
  const rows = await ui.block('list').records()
  const answer = await ui.dialog('ask', { todo: rows[1] }, { choices: { todo: rows, after: rows } })
  if (answer.cancelled) return
  const { todo, after } = answer.values
  const { run_id } = await ui.callBackend('execute', { todo: todo.record_id, hint: after ? after.title : '没有下一项' })
  if (run_id) await ui.save({ tasks: [{ id: 't2', fields: { 标题: run_id } }] })
}
`
  const ws = await buttonPage(api, `ui choices ${Date.now()}`, { contract, main, ui: { blocks: { list: { cell_id: 'list2' } }, backends: { execute: { wish_id: 'w' } }, tables: { tasks: { entity_id: 'tasks' } } } })
  const again = `
export default async function main(ui) {
  const row = await ui.block('list').selectedRecord()
  if (!row) return ui.notice('请先选择一行')
  const end = await ui.openRun(row.fields.标题)
  return ui.notice('看完了：' + end.state)
}
`
  const cell = { op: 'entity.create', entity_id: 'open', type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'z', placement: { x: 820, y: 640, w: 220, h: 60 }, payload: { title: '查看运行', view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'again', ui: { blocks: { list: { cell_id: 'list2' } } } } } } }
  expect((await api.commit(ALICE, ws, [await frontWish(api, ws.workspace_id, 'again', '查看运行', { blocks: { list: { kind: 'record' } } }, again), cell])).status).toBe('accepted')
  await open(page, ALICE, ws)
  await button(page).click()
  const todo = field(page, 'todo').getByRole('combobox')
  await expect(todo).toHaveValue('t2')
  await expect(field(page, 'after').getByRole('combobox')).toHaveValue('')
  await todo.selectOption({ label: 't1' })
  await form(page).getByTestId('aiws-ui-submit').click()
  await expect(confirmation(page)).toContainText('没有下一项')
  await confirmation(page).getByTestId('aiws-ui-back').click()
  // what was chosen is still chosen
  await expect(todo).toHaveValue('t1')
  await field(page, 'after').getByRole('combobox').selectOption({ label: 't2' })
  await form(page).getByTestId('aiws-ui-submit').click()
  await confirmation(page).getByTestId('aiws-device-confirm').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  await page.keyboard.press('Escape')
  await expect.poll(async () => (await api.cell(ALICE, ws.workspace_id, 'tasks', 't2', 'title')).value).toBe(agent.starts[0])

  // later, on a page that knows nothing of it
  await open(page, ALICE, ws)
  await button(page, 'open').click()
  await expect(note(page)).toContainText('请先选择一行')
  await pick(page, 'list2', 't2')
  await button(page, 'open').click()
  await expect(win(page, 'ui-run').getByTestId('aiws-device-run')).toHaveAttribute('data-run-id', agent.starts[0])
  await expect(win(page, 'ui-run').getByTestId('aiws-ui-run-given')).toContainText('t2')
  await shot(page, 'ui-open-run')
  await win(page, 'ui-run').getByTestId('aiws-ui-run-close').click()
  await expect(note(page)).toContainText('看完了：succeeded')
  await pick(page, 'list2', 't1')
  await button(page, 'open').click()
  await expect(note(page)).toContainText('run not found')
  expect(await runs(api, ws)).toBe(1)
})
