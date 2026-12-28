import type { FrameLocator, Page } from '@playwright/test'
import { grantRows } from '../../src/app/aiworkspace/ui/wish/commandGrants'
import { Lab } from '../../../../../test/aiws_vibe_coding/rehearsal/lab.mjs'
import { asUser, expect, openWorkspacePage, test, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const ALICE = 'tok-alice'
const LIBRARY = 'vibe-coding.buckyos.bns.did-vibe-coding'

test.skip(!process.env.AIWS_E2E_PIKG?.includes('vibe-coding'), 'Set AIWS_E2E_PIKG and AIWS_E2E_PACKAGE_VERSION to preinstall the vibe-coding package')

const control = (page: Page, id: string): FrameLocator => page.getByTestId('aiws-html-active-' + id).frameLocator('iframe.aiws-html-frame')

async function shot(page: Page, name: string) {
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/vibe-${name}.png` })
}

async function create(page: Page, title: string): Promise<string> {
  await asUser(page, ALICE)
  await page.goto('/workspace')
  await page.getByTestId('aiws-new').click()
  const topic = page.getByTestId('aiws-template-category-development')
  await expect(topic).toHaveText('开发')
  await topic.click()
  const template = page.getByTestId('aiws-template-lib-' + LIBRARY)
  await expect(template).toHaveText('vibe coding工作台', { timeout: 90_000 })
  await template.click()
  await page.getByTestId('aiws-template-workspace-title').fill(title)
  await page.getByTestId('aiws-create-template').click()
  await expect(control(page, 'task-card').locator('[data-code="DEV-072"]')).toBeVisible({ timeout: 60_000 })
  return page.url()
}

async function workspaceOf(api: Api, title: string): Promise<{ workspace_id: string; epoch: string }> {
  const list = await api.rpc(ALICE, 'ws.list', {})
  return list.workspaces.find((one: Json) => one.title === title)
}

test('the template opens with its samples, and every page is legible', async ({ page, api }) => {
  test.setTimeout(240_000)
  const title = `vibe pages ${Date.now()}`
  await create(page, title)
  const ws = await workspaceOf(api, title)
  await shot(page, 'main')
  for (const id of ['settings', 'intents', 'branch', 'release', 'macros', 'records', 'history', 'req-need1', 'req-need3']) {
    await openWorkspacePage(page, ALICE, ws.workspace_id, id)
    await page.waitForTimeout(2500)
    await shot(page, id)
  }
})

const APP = 'acme/workbench-app'
const SDK = 'acme/workbench-sdk'
const MACHINES = [{ runtime_id: 'rt_ood', name: 'OOD1' }, { runtime_id: 'rt_linux', name: '工作机' }, { runtime_id: 'rt_dv', name: 'DV' }]
const ON: Record<string, string> = { github: 'rt_ood', dev: 'rt_linux', dv: 'rt_dv', box: 'rt_dv' }

test.describe('with devices', () => {
  let lab: Lab

  test.beforeEach(async ({ api }) => {
    lab = new Lab()
    const files = { 'app.txt': 'ok\n', 'version.txt': '1\n', '.aiws/verify.sh': '#!/bin/sh\nset -e\ngrep -q ok app.txt\n' }
    lab.repo(APP, 'main', { ...files, '.aiws/integration.sh': '#!/bin/sh\nset -e\n[ "$(cat version.txt)" = "$(cat ../sdk/version.txt)" ]\n' })
    lab.repo(SDK, 'dev', files)
    await lab.start({ port: process.env.AIWS_E2E_AGENT_PORT, service: api.base, token: 'tok-coder', machines: MACHINES })
  })
  test.afterEach(() => lab.close())

  const rows = async (api: Api, workspace_id: string, name: string): Promise<Json[]> => {
    const { content } = await api.read(ALICE, workspace_id, name + '-data')
    const page = await api.table(ALICE, workspace_id, { source_id: name + '-data', limit: 500 })
    return page.rows.map((row: Json) => ({ _id: row.record_id, ...Object.fromEntries(content.fields.map((f: Json) => [f.name, f.options?.find((o: Json) => o.option_id === row.values[f.field_id])?.label ?? row.values[f.field_id]])) }))
  }
  const dialog = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
  const confirm = async (page: Page, state = 'succeeded') => {
    await expect(dialog(page)).toBeVisible()
    await dialog(page).getByTestId('aiws-device-confirm').click()
    await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', state, { timeout: 60_000 })
    await dialog(page).getByTestId('aiws-device-run-done').click()
    await expect(dialog(page)).toHaveCount(0)
  }
  const publish = async (api: Api, workspace_id: string) => {
    const data = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    expect(data.ok, JSON.stringify(data)).toBe(true)
    const agent = data.agents[0].agent_id
    const grants = grantRows(data).map(({ request }) => ({ ...request, agent, binding: lab.binding(ON[request.resource], [APP, SDK]), schedule: false }))
    const approved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: data.revision })
    expect(approved.ok, JSON.stringify(approved)).toBe(true)
    for (const { wish_id, draft, draft_digest } of approved.macros) {
      if (!draft) continue
      const done = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id, draft_digest, revision: approved.revision, agent, open: true, subjects: [] })
      expect(done.release?.state, JSON.stringify(done)).toBe('open')
    }
  }

  test('one requirement goes from a note to one Issue and two pull requests', async ({ page, api }) => {
    test.setTimeout(480_000)
    const title = `vibe flow ${Date.now()}`
    await create(page, title)
    const ws = await workspaceOf(api, title)
    const id = ws.workspace_id

    await openWorkspacePage(page, ALICE, id, 'settings')
    const settings = control(page, 'settings-work')
    await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
    await expect(dialog(page).getByTestId('aiws-device-to-publish')).toBeVisible()
    await dialog(page).getByTestId('aiws-device-cancel').click()
    await publish(api, id)
    page.on('dialog', (box) => void box.accept())
    await settings.getByRole('button', { name: '清除样例' }).click()
    await expect(settings.getByText('还没有自己的仓库', { exact: false })).toBeVisible()
    for (const name of ['repos', 'inbox', 'items', 'plan']) expect(await rows(api, id, name), name).toEqual([])
    const repo = (record_id: string, alias: string, path: string, base: string, primary: boolean) => ({ record_id, values: { alias, url: 'https://github.com/' + path, base, primary } })
    const issue = { number: 7, state: 'open', updated: '2026-01-01T00:00:00Z', author: 'dev' }
    lab.github((state: Json) => {
      state.repos[APP].issues = [{ ...issue, title: '导出日志', body: '想要 CSV' }]
      state.repos[SDK].issues = [{ ...issue, title: '接口带版本号', body: '两边要一致' }]
    })
    const added = await api.commit(ALICE, ws, [
      { op: 'table.insert_records', source_id: 'repos-data', records: [repo('myapp', 'app', APP, 'main', true), repo('mysdk', 'sdk', SDK, 'dev', false)] },
      { op: 'entity.create', entity_id: 'mynote-data', type_id: 'buckyos.annotation', parent_id: 'main-content', order_key: 'n', payload: { kind: 'note', body: '导出的日志里要有版本号', style: { look: 'sticky', color: '#fff0ac' } } },
      { op: 'entity.create', entity_id: 'mynote', type_id: 'buckyos.cell', parent_id: 'main', order_key: 'n', placement: { x: 14, y: 122, w: 201, h: 139 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'mynote-data' } } },
    ])
    expect(added.status, JSON.stringify(added)).toBe('accepted')

    await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
    await expect(settings.getByText('正常', { exact: true })).toHaveCount(2, { timeout: 60_000 })
    await shot(page, 'flow-settings')
    await settings.getByRole('button', { name: '同步 Issue' }).click()
    await expect.poll(async () => (await rows(api, id, 'inbox')).map((row) => row.仓库 + row.编号).sort(), { timeout: 60_000 }).toEqual(['app7', 'sdk7'])
    const inbox = await rows(api, id, 'inbox')

    await openWorkspacePage(page, ALICE, id, 'main')
    lab.agent({ answer: { requirements: [{ title: '日志带版本号', sources: ['mynote-data', ...inbox.map((row) => row._id)], body: '导出的日志写明版本号。', acceptance: ['两个仓库的版本号一致'], questions: [] }] } })
    await control(page, 'task-card').getByRole('button', { name: '整理意图' }).click()
    await confirm(page)
    await control(page, 'task-card').getByRole('button', { name: '候选需求' }).click()
    const intents = control(page, 'intents-work')
    await expect(intents.locator('[data-candidate]')).toHaveCount(1)
    await shot(page, 'flow-intents')
    await intents.getByRole('textbox', { name: '标题' }).fill('旧标题')
    const [candidate] = await rows(api, id, 'candidates')
    const changed = await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'candidates-data', values: [{ record_id: candidate._id, field_id: 'body', value: '导出的日志写明版本号和时间。', expect: { rev: (await api.cell(ALICE, id, 'candidates-data', candidate._id, 'body')).rev } }] }])
    expect(changed.status, JSON.stringify(changed)).toBe('accepted')
    await page.waitForTimeout(1500)
    await expect(intents.getByRole('textbox', { name: '标题' })).toHaveValue('旧标题')
    await intents.getByRole('button', { name: '接受' }).click()
    await expect(intents.getByText('这条内容刚刚变了', { exact: false })).toBeVisible()
    await expect(intents.getByRole('textbox', { name: '正文' })).toHaveValue('导出的日志写明版本号和时间。')
    expect(await rows(api, id, 'items')).toEqual([])
    await intents.getByRole('button', { name: '接受' }).click()

    const [item] = await (async () => {
      await expect.poll(async () => (await rows(api, id, 'items')).length).toBe(1)
      return rows(api, id, 'items')
    })()
    const need = control(page, `req-${item._id}-work`)
    lab.agent({ answer: { plan: [{ title: '导出时写版本号', repo: 'app', branch: 'feat/version', os: 'linux' }, { title: '接口返回版本号', repo: 'sdk', branch: 'feat/version', os: 'linux' }] } })
    await need.getByRole('button', { name: '开始开发' }).click()
    await confirm(page)
    await shot(page, 'flow-plan')
    await need.getByRole('button', { name: '批准开发计划' }).click()
    await confirm(page)
    lab.agent({ run: 'sleep 60', answer: { status: 'done' } })
    await need.getByRole('button', { name: '执行下一项' }).click()
    await dialog(page).getByTestId('aiws-device-confirm').click()
    await expect(dialog(page).locator('[data-action="coding.develop"]')).toBeVisible({ timeout: 60_000 })
    await shot(page, 'flow-running')
    await dialog(page).getByTestId('aiws-device-run-cancel').click()
    await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'cancelled', { timeout: 60_000 })
    await shot(page, 'flow-cancelled')
    await dialog(page).getByTestId('aiws-device-run-done').click()
    for (const name of ['导出时写版本号', '接口返回版本号']) {
      await expect(need.locator('.box.next h3')).toHaveText(name)
      lab.agent({ files: { 'version.txt': '2\n' }, answer: { status: 'done', summary: '改好了' } })
      await need.getByRole('button', { name: '执行下一项' }).click()
      await expect(dialog(page).locator('[data-command="coding.develop"][data-resource="dev"]')).toContainText('工作机')
      await shot(page, 'flow-step')
      await confirm(page)
      await need.getByRole('button', { name: '确认完成' }).click()
    }
    await need.getByRole('button', { name: '运行 DV' }).click()
    await confirm(page)
    await need.getByRole('button', { name: '验收', exact: true }).click()
    await expect(need.locator('dialog')).toContainText(APP)
    await shot(page, 'flow-accept')
    expect(lab.github().repos[APP].pulls).toHaveLength(0)
    lab.github((state: Json) => { state.faults = [{ when: 'before', match: 'pr create -R ' + SDK, times: 1, text: 'HTTP 403: Resource not accessible by personal access token' }] })
    await need.getByRole('button', { name: '验收通过' }).click()
    await confirm(page)
    await expect(need.getByText('部分完成', { exact: true }).first()).toBeVisible()
    await shot(page, 'flow-partial')
    await need.getByRole('button', { name: '继续交付' }).click()
    await confirm(page)
    await expect(need.getByText('已交付', { exact: true }).first()).toBeVisible()
    await shot(page, 'flow-delivered')
    const { repos } = lab.github()
    expect([repos[APP].issues.filter((one: Json) => !one.pull).length, repos[APP].pulls.length, repos[SDK].pulls.length]).toEqual([2, 1, 1])

    await need.getByRole('button', { name: '← 版本主画布' }).click()
    const board = control(page, 'task-card')
    await expect(board.locator('#active .ticket')).toHaveCount(1)
    lab.github((state: Json) => { for (const path of [APP, SDK]) state.repos[path].pulls[0].draft = false })
    await board.getByRole('button', { name: '扫描 PR' }).click()
    await expect(board.locator('#reviews .ticket')).toHaveCount(2, { timeout: 60_000 })
    await shot(page, 'flow-board')
    lab.agent({ answer: { verdict: '可以合入', scope: '一处', findings: [] } })
    await board.locator('#reviews .ticket').first().getByRole('button', { name: '开始 Review' }).click()
    await confirm(page)
    const [review] = await rows(api, id, 'reviews')
    expect(review.结论).toBe('可以合入')
    const pulls = (await rows(api, id, 'items')).filter((row) => row.类型 === 'PR' && row.画布)
    expect(pulls).toHaveLength(1)
    await expect(control(page, pulls[0].画布 + '-work').getByText('可以合入', { exact: true }).first()).toBeVisible()
    await shot(page, 'flow-review')
    const reviewed = control(page, pulls[0].画布 + '-work')
    await reviewed.getByRole('button', { name: '发送到 GitHub' }).click()
    await confirm(page)
    await expect(reviewed.getByRole('button', { name: '已发送，复制链接' })).toBeVisible()
    expect([...lab.github().repos[APP].pulls, ...lab.github().repos[SDK].pulls].flatMap((one: Json) => one.reviews)).toHaveLength(1)
    await reviewed.getByRole('button', { name: '转成补充意图' }).click()
    await reviewed.locator('dialog textarea').fill('第 1 轮审查：导出文件名也要带版本号')
    await reviewed.getByRole('button', { name: '贴到主画布' }).click()
    await reviewed.getByRole('button', { name: '← 版本主画布' }).click()
    await expect(page.getByText('第 1 轮审查：导出文件名也要带版本号').first()).toBeVisible()
    await shot(page, 'flow-intent')

    await page.setViewportSize({ width: 390, height: 844 })
    await openWorkspacePage(page, ALICE, id, 'main')
    await expect(board.locator('#active .ticket')).toHaveCount(2, { timeout: 60_000 })
    await shot(page, 'phone-board')
    await openWorkspacePage(page, ALICE, id, `req-${item._id}`)
    await expect(need.getByText('已交付', { exact: true }).first()).toBeVisible()
    await shot(page, 'phone-need')
    await need.getByRole('button', { name: '添加 TODO' }).click()
    await shot(page, 'phone-todo')
  })
})
