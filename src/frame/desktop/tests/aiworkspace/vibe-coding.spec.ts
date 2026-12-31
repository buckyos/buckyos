import { createHash } from 'node:crypto'
import type { FrameLocator, Page } from '@playwright/test'
import { Lab } from '../../../../../test/aiws_vibe_coding/rehearsal/lab.mjs'
import { asUser, expect, openWorkspacePage, test, type Api } from './fixtures'

// eslint-disable-next-line @typescript-eslint/no-explicit-any
type Json = any
const ALICE = 'tok-alice'
const LIBRARY = 'vibe-coding.buckyos.bns.did-vibe-coding'

test.skip(!(process.env.AIWS_E2E_PIKG?.includes('vibe-coding') && process.env.AIWS_E2E_PACKAGE_VERSION?.startsWith('0.1.')), 'Set AIWS_E2E_PIKG and AIWS_E2E_PACKAGE_VERSION to a packed 0.1.x workbench (legacy/ of the vibe-coding package)')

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
  await expect(control(page, 'task-card').getByRole('heading', { name: '初始化工作台' })).toBeVisible({ timeout: 60_000 })
  return page.url()
}

async function workspaceOf(api: Api, title: string): Promise<{ workspace_id: string; epoch: string }> {
  const list = await api.rpc(ALICE, 'ws.list', {})
  return list.workspaces.find((one: Json) => one.title === title)
}

test('a clean workspace can be used manually without grants or an Agent', async ({ page, api }) => {
  test.setTimeout(240_000)
  const title = `vibe pages ${Date.now()}`
  await create(page, title)
  const ws = await workspaceOf(api, title)
  const board = control(page, 'task-card')
  const outline = await api.outline(ALICE, ws.workspace_id)
  expect(outline.filter((e) => e.type_id === 'buckyos.annotation' || e.parent_id === 'req-docs' || (e.kind === 'surface' && e.entity_id.startsWith('req-')))).toEqual([])
  expect(outline.some((e) => e.entity_id === 'req-docs')).toBe(true)
  for (const name of ['repos', 'items', 'inbox', 'plan', 'candidates', 'pulls']) {
    expect((await api.table(ALICE, ws.workspace_id, { source_id: name + '-data', limit: 50 })).rows).toEqual([])
  }
  await shot(page, 'setup')
  await board.getByRole('button', { name: '先手动使用' }).click()
  await expect(board.locator('.ticket')).toHaveCount(0)
  await board.getByRole('button', { name: '新建需求' }).click()
  await board.getByLabel('标题').fill('我自己的第一条需求')
  await board.getByLabel('做什么').fill('记录一条开发计划')
  await board.getByRole('button', { name: '创建需求' }).click()
  await expect.poll(async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'items-data', limit: 5 })).rows.length).toBe(1)
  const [item] = (await api.table(ALICE, ws.workspace_id, { source_id: 'items-data', limit: 5 })).rows
  const need = control(page, 'req-' + item.record_id + '-work')
  await need.getByRole('button', { name: '自己写计划' }).click()
  await need.getByLabel('任务', { exact: true }).fill('确认验收条件')
  await need.getByRole('button', { name: '保存', exact: true }).click()
  await expect.poll(async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'plan-data', limit: 5 })).rows.length).toBe(1)
  await need.getByRole('button', { name: '设置', exact: true }).click()
  await need.getByLabel('任务英文名').fill('check-acceptance')
  await need.getByRole('button', { name: '保存', exact: true }).click()
  await expect(need.locator('li').filter({ hasText: '确认验收条件' })).toContainText('check-acceptance')
  const commands = await api.rpc(ALICE, 'macro.commands', { workspace_id: ws.workspace_id })
  expect(commands.grants).toEqual([])
  expect(commands.macros.some((m: Json) => m.release)).toBe(false)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'main')
  await expect(board.locator('.ticket')).toContainText('我自己的第一条需求')
  await shot(page, 'main')
  await board.getByRole('button', { name: '设置自动化' }).click()
  await expect(board.getByRole('heading', { name: '初始化工作台' })).toBeVisible()
  for (const id of ['settings', 'intents', 'branch', 'release', 'macros', 'records', 'history']) {
    await page.getByTestId('aiws-surface-switch').click()
    await page.getByTestId('aiws-surface-item-' + id).getByRole('menuitem').click()
    await expect(page.getByTestId(id === 'macros' ? 'aiws-canvas' : 'aiws-flow')).toHaveAttribute('data-surface-id', id)
    if (id === 'macros') {
      await expect(page.getByTestId('aiws-device-macro').first()).toBeVisible()
      await expect(page.getByTestId('aiws-missing-commands')).toHaveCount(0)
      const card = page.getByTestId(/^aiws-wish-card-/).filter({ hasText: '检查 OOD1 GitHub CLI' }).first()
      await expect(card.getByTestId('aiws-wish-next')).toHaveText('设置自动化')
      await expect(card.getByTestId('aiws-wish-run')).toHaveCount(0)
      await card.getByTestId('aiws-wish-next').click()
      const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
      await expect(setup.locator('input:checked')).toHaveCount(0)
      await setup.getByRole('button', { name: '取消' }).click()
    }
    await shot(page, id)
  }
})

test('the board shows read-only Issue notes, candidate notes and their requirement documents', async ({ page, api }) => {
  const title = `vibe candidates ${Date.now()}`
  await create(page, title)
  const ws = await workspaceOf(api, title)
  const board = control(page, 'task-card')
  await board.getByRole('button', { name: '先手动使用' }).click()
  const issues = board.locator('#issues [data-issue]')
  const pending = board.locator('#candidates [data-candidate]')
  const dialog = board.locator('#dialog')
  await expect(board.locator('#board')).toBeVisible()
  await expect(issues).toHaveCount(0)
  await expect(pending).toHaveCount(0)
  const inbox = [
    { record_id: 'app-7', values: { repo: 'app', number: 7, title: '导出日志', body: '支持下载 CSV 文件。', state: 'open' } },
    { record_id: 'sdk-7', values: { repo: 'sdk', number: 7, title: '接口带版本号', state: 'open' } },
    { record_id: 'app-8', values: { repo: 'app', number: 8, title: '更换旧图标', state: 'closed' } },
    { record_id: 'sdk-9', values: { repo: 'sdk', number: 9, title: '兼容旧接口', state: 'open', handled: 'o3' } },
  ]
  const examples = [
    ['导出带版本号的日志', '在 CSV 首行写明接口版本。'],
    ['版本变更提醒', '接口版本变化时提示调用方检查兼容性。'],
    ['展示当前版本', '在接口文档顶部显示版本号。'],
    ['保留历史版本', '按版本查询最近的变更记录。'],
  ]
  const records = Array.from({ length: 39 }, (_, i) => ({
    record_id: 'candidate-' + i,
    values: {
      title: examples[i]?.[0] ?? '需求 ' + i, body: examples[i]?.[1] ?? '验证接口版本 ' + i,
      sources: i ? 'sdk-7' : 'app-7,sdk-7', kind: i === 37 ? '修订' : '新需求', decision: i === 38 ? 'o3' : 'o1',
    },
  }))
  const result = await api.commit(ALICE, ws, [
    { op: 'table.insert_records', source_id: 'inbox-data', records: inbox },
    { op: 'table.insert_records', source_id: 'candidates-data', records },
  ])
  expect(result.status).toBe('accepted')
  await expect(issues).toHaveCount(4)
  await expect(issues.filter({ hasText: 'app#8' })).toContainText('已关闭')
  await expect(issues.filter({ hasText: 'sdk#9' })).toContainText('不处理')
  await expect(pending).toHaveCount(37)
  await expect(board.locator('#drafts .ticket')).toHaveCount(0)
  await shot(page, 'pending')
  await board.locator('#issues [data-issue="app-7"]').click()
  await expect(dialog).toContainText('支持下载 CSV 文件。')
  await expect(dialog.locator('input, textarea, [contenteditable="true"]')).toHaveCount(0)
  await dialog.getByRole('button', { name: '关闭' }).click()
  const updated = await api.commit(ALICE, ws, [{
    op: 'table.set_values', source_id: 'inbox-data',
    values: [{ record_id: 'app-7', field_id: 'title', value: '导出 CSV 日志', expect: { rev: (await api.cell(ALICE, ws.workspace_id, 'inbox-data', 'app-7', 'title')).rev } }],
  }])
  expect(updated.status).toBe('accepted')
  await expect(board.locator('#issues [data-issue="app-7"]')).toContainText('导出 CSV 日志')
  await expect(issues).toHaveCount(4)
  expect((await api.outline(ALICE, ws.workspace_id)).filter((e) => e.type_id === 'buckyos.annotation')).toEqual([])
  const candidate = board.locator('#candidates [data-candidate="candidate-0"]')
  await expect(candidate).toContainText('导出带版本号的日志')
  await expect(candidate).toContainText('app#7')
  await candidate.click()
  await expect(dialog).toContainText('sdk#7')
  await expect(dialog.getByRole('textbox', { name: '正文' })).toHaveValue('在 CSV 首行写明接口版本。')
  await dialog.getByRole('button', { name: '接受' }).click()
  const items = async () => (await api.table(ALICE, ws.workspace_id, { source_id: 'items-data', limit: 5 })).rows
  await expect.poll(items).toMatchObject([{ values: { source: 'app-7,sdk-7' } }])
  const need = control(page, 'req-' + (await items())[0].record_id + '-work')
  await need.getByRole('button', { name: '← 版本主画布' }).click()
  await expect(candidate).toHaveCount(0)
  await expect(pending).toHaveCount(36)
  await expect(issues.filter({ hasText: '已规划' })).toHaveCount(2)
  await expect(board.locator('#drafts .ticket')).toContainText('导出带版本号的日志')
  const accepted = board.locator('#candidates [data-accepted]')
  await expect(accepted).toContainText('导出带版本号的日志')
  await expect(board.locator('#wires path')).not.toHaveCount(0)
  await shot(page, 'sticky-accepted')
  await accepted.click()
  await expect(need.getByRole('button', { name: '← 版本主画布' })).toBeVisible()
})

const APP = 'acme/workbench-app'
const SDK = 'acme/workbench-sdk'
const MACHINES = [{ runtime_id: 'rt_ood', name: 'OOD1' }, { runtime_id: 'rt_linux', name: '工作机' }, { runtime_id: 'rt_dv', name: 'DV' }]
const ON: Record<string, string> = { github: 'rt_ood', dev: 'rt_linux', dv: 'rt_dv', box: 'rt_dv' }

test('the board reports incomplete Issue sync per repository and clears the warning after recovery', async ({ page, api }) => {
  const title = `vibe sync ${Date.now()}`
  await create(page, title)
  const ws = await workspaceOf(api, title)
  const board = control(page, 'task-card')
  await board.getByLabel('GitHub 仓库').fill(APP)
  await board.getByLabel('仓库简称').fill('app')
  await board.getByRole('button', { name: '保存并继续' }).click()
  await expect(board.getByText(/工作区配置 → 项目与版本目录/)).toBeVisible()
  await board.getByRole('button', { name: '进入工作台' }).click()
  await expect(board.getByRole('button', { name: '准备开发目录' })).toBeVisible()
  const warning = board.getByRole('status', { name: 'Issue 同步进度' })
  const incomplete = '尚未读完，请再次同步 Issue 继续。'
  const failed = '失败，已保留上次内容'
  const issues = Array.from({ length: 47 }, (_, i) => ({ record_id: 'app-' + i, values: { repo: 'app', number: i + 1, title: '问题 ' + (i + 1), state: 'open' } }))
  const added = await api.commit(ALICE, ws, [
    { op: 'table.insert_records', source_id: 'repos-data', records: [{ record_id: 'sdk', values: { alias: 'sdk', url: 'https://github.com/' + SDK, base: 'dev' } }] },
    { op: 'table.insert_records', source_id: 'inbox-data', records: [...issues, { record_id: 'demo', values: { repo: 'app', number: 99, title: '样例', sample: true } }] },
    { op: 'table.insert_records', source_id: 'sync-data', records: [
      { record_id: 'partial', values: { repo: 'app', result: '新增 47 · 更新 0', problem: incomplete } },
      { record_id: 'error', values: { repo: 'sdk', result: failed, problem: '缺少访问权限' } },
    ] },
  ])
  expect(added.status).toBe('accepted')
  await expect(board.locator('#issues [data-issue]')).toHaveCount(47)
  await expect(warning.locator('[data-repo="app"]')).toContainText('已收录 47 条 Issue')
  await expect(warning.locator('[data-repo="app"]')).toContainText(incomplete)
  await expect(warning.locator('[data-repo="sdk"]')).toContainText('缺少访问权限')
  await shot(page, 'sync-incomplete')
  await warning.getByRole('button', { name: '核对同步设置' }).click()
  const settings = control(page, 'settings-work')
  await expect(settings.locator('#project')).toContainText('.aiws/prepare')
  await expect(settings.locator('li').filter({ hasText: incomplete })).toContainText('新增 47 · 更新 0')
  await expect(settings.locator('li').filter({ hasText: '缺少访问权限' })).toContainText(failed)
  await openWorkspacePage(page, ALICE, ws.workspace_id, 'main')
  const recover = async (record_id: string) => {
    const values = await Promise.all(['problem', 'result'].map(async (field_id) => ({
      record_id, field_id, value: field_id === 'problem' ? '' : '新增 0 · 更新 0',
      expect: { rev: (await api.cell(ALICE, ws.workspace_id, 'sync-data', record_id, field_id)).rev },
    })))
    expect((await api.commit(ALICE, ws, [{ op: 'table.set_values', source_id: 'sync-data', values }])).status).toBe('accepted')
  }
  await recover('error')
  await expect(warning.getByRole('button', { name: '继续同步' })).toBeVisible()
  await recover('partial')
  await expect(warning).toBeHidden()
  await expect(board.locator('#issues [data-issue]')).toHaveCount(47)
})

test('opting into a project retains the legacy hook and suggests only participating repositories', async ({ page, api }) => {
  const title = `vibe layout ${Date.now()}`
  await create(page, title)
  const ws = await workspaceOf(api, title)
  const id = ws.workspace_id
  const added = await api.commit(ALICE, ws, [{
    op: 'table.insert_records', source_id: 'repos-data',
    records: [{ record_id: 'app', values: { alias: 'app', url: 'https://github.com/' + APP, base: 'main', primary: true } }],
  }])
  expect(added.status).toBe('accepted')
  await openWorkspacePage(page, ALICE, id, 'settings')
  const settings = control(page, 'settings-work')
  const hook = settings.getByLabel('工作树脚本')
  const save = settings.getByRole('button', { name: '保存脚本' })
  await hook.fill('../buckyos.sh')
  await save.click()
  await expect(settings.getByText(/不要填路径/)).toBeVisible()
  await hook.fill('buckyos')
  await save.click()
  await expect(settings.getByText('已保存工作树脚本。')).toBeVisible()
  await expect(settings.getByRole('button', { name: '预览主仓入口' })).toHaveCount(0)
  await settings.getByRole('button', { name: '保存版本入口' }).click()
  await expect(hook).toHaveCount(0)
  expect((await api.cell(ALICE, id, 'policy-data', 'policy', 'worktree_hook')).value).toBe('buckyos')
  const preview = {
    version: 'main', primary: 'app', source: APP, base: 'main', entry: 'a'.repeat(40), missing: [SDK],
    repos: [{ name: 'app', repo: APP, base: 'main', role: 'write' }, { name: 'sdk', repo: SDK, base: 'dev', role: 'read' }, { name: 'extra', repo: 'acme/extra', base: 'main', role: 'skip' }],
  }
  const { rev } = await api.cell(ALICE, id, 'policy-data', 'policy', 'preview')
  const updated = await api.commit(ALICE, ws, [{
    op: 'table.set_values', source_id: 'policy-data', values: [{ record_id: 'policy', field_id: 'preview', value: JSON.stringify(preview), expect: { rev } }],
  }])
  expect(updated.status).toBe('accepted')
  await expect(settings.locator('#project')).toContainText('上次预览')
  await expect(settings.locator('#project')).toContainText('授权　' + SDK)
  await expect(settings.getByRole('button', { name: '同步当前版本' })).toHaveCount(0)
  await settings.getByRole('button', { name: '核对设备与授权' }).click()
  const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
  await setup.locator('[data-wish-id="macro-project"]').check()
  await setup.getByTestId('aiws-setup-next').click()
  await expect(setup.locator('[data-field="repos"]:visible')).toHaveValue([APP, SDK].join('\n'))
  await setup.getByRole('button', { name: '取消' }).click()
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id: id })).grants).toEqual([])
  expect((await api.table(ALICE, id, { source_id: 'repos-data', limit: 5 })).rows).toHaveLength(1)
})

async function directory(page: Page, api: Api, workspace: string, lab?: Lab) {
  const { agents: [agent] } = await api.rpc(ALICE, 'macro.commands', { workspace_id: workspace })
  const node = { kind: 'node', node_id: 'ood1', node_did: 'did:dev:ood1' }
  const bindings = lab ? MACHINES.map((m) => lab.binding(m.runtime_id, [APP, SDK])) : []
  if (lab) bindings.unshift({ ...bindings[0], runtime_id: 'rt_other', executor_id: 'exec-other', name: 'Other workspace' })
  const runtimes = lab
    ? Object.fromEntries(bindings.map((b) => [b.runtime_id, { enabled: true, target: { kind: 'executor', executor_id: b.executor_id } }]))
    : { project_host: { enabled: true, target: node } }
  const settings = { msg_tunnels: [], runtimes, configured_default_runtime_id: lab ? 'rt_linux' : null }
  const executor_devices = bindings.map((b) => ({
    executor_id: b.executor_id, name: b.name, owner_user_id: 'alice', enabled: true, expires_at_ms: null,
    profiles: { [b.profile_id]: {
      ops: ['aiws_job'], workdir_roots: ['/work'],
      env: { AIWS_WORKSPACES: b.runtime_id === 'rt_other' ? 'ws_other' : workspace, AIWS_REPOS: b.repos.join(','), AIWS_ISOLATED: b.isolated ? '1' : '0' },
    } },
  }))
  await page.evaluate((state) => {
    const key = 'buckyos.mock.control-panel.v1'
    localStorage.setItem(key, JSON.stringify({ ...JSON.parse(localStorage.getItem(key) ?? '{}'), ...state }))
  }, {
    agents: [{ agent_id: agent.agent_id, agent_did: agent.did, owner_user_id: 'alice', install: { state: 'ready' }, settings, profile: {}, template: {} }],
    runtime_offers: [{ ...node, runtime_id: 'host', device_type: 'ood', name: 'OOD1', os: 'linux', closed: false, run_as: true, workdir_roots: ['/home/developer'] }],
    executor_devices,
  })
  return agent.did as string
}

test('an assigned OOD supplies its runtime, node DID and Agent profile before review', async ({ page, api }) => {
  const title = `vibe OOD ${Date.now()}`
  await create(page, title)
  const { workspace_id } = await workspaceOf(api, title)
  const did = await directory(page, api, workspace_id)
  const board = control(page, 'task-card')
  await board.getByLabel('GitHub 仓库').fill(APP)
  await board.getByRole('button', { name: '保存并继续' }).click()
  await board.getByRole('button', { name: '设置自动化' }).click()
  const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
  const next = setup.getByTestId('aiws-setup-next')
  await setup.locator('[data-group="read"]').check()
  await next.click()
  await expect(setup.locator('[data-field="device"] option:checked')).toContainText('OOD1')
  await expect(setup.locator('[data-field="runtime_id"]:visible, [data-field="node_did"]:visible, [data-field="profile_id"]:visible')).toHaveCount(0)
  const account = setup.locator('[data-field="account"]:visible')
  await expect(account).toHaveValue('developer')
  await shot(page, 'ood')
  await account.fill('project-owner')
  await next.click()
  await expect(setup.locator('[data-command]')).toHaveCount(4)
  for (const text of ['project-owner', 'project_host', 'did:dev:ood1', 'agent-' + createHash('sha256').update(did).digest('hex').slice(0, 12)]) {
    await expect(setup).toContainText(text)
  }
  await setup.getByRole('button', { name: '取消' }).click()
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id })).grants).toEqual([])
})

for (const isolated of [false, true]) {
  test(`a newly assigned local OOD can open workspace jobs with ${isolated ? 'two accounts' : 'one account'}`, async ({ page, api }) => {
    const title = `vibe OOD permissions ${Date.now()}`
    await create(page, title)
    const ws = await workspaceOf(api, title)
    const { workspace_id } = ws
    const did = await directory(page, api, workspace_id)
    const node_did = 'did:dev:ood1'
    if (!isolated) {
      const { agents: [agent] } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
      const ownerProfile = 'agent-' + createHash('sha256').update(did).digest('hex').slice(0, 12)
      await page.route(`**/kapi/${agent.agent_id}`, async (route) => {
        const request = route.request().postDataJSON()
        if (request.method !== 'runtimes.list') return route.fallback()
        const result = [{
          runtime_id: 'project_host', name: 'OOD1', enabled: true, lifecycle: 'active', builtin: true,
          availability: 'available', connector: { type: 'node_executor', node_did, profile_id: ownerProfile },
          grant: { ops: ['exec', 'read', 'write'], roots: ['/home/lzc'] },
        }]
        await route.fulfill({ json: { result, sys: [request.sys[0]] } })
      })
    }
    const profile = (coding: boolean) => 'aiws-ws-' + createHash('sha256').update(JSON.stringify([node_did, did, workspace_id, coding])).digest('hex').slice(0, 32)
    await page.evaluate((setup) => {
      const key = 'buckyos.mock.control-panel.v1'
      const state = JSON.parse(localStorage.getItem(key)!)
      Object.assign(state.runtime_offers[0], { workdir_roots: ['/'], aiws_profiles: [], aiws_setup: setup })
      localStorage.setItem(key, JSON.stringify(state))
    }, [false, true].map((coding) => ({
      profile_id: profile(coding), account: coding && isolated ? 'builder' : 'lzc', isolated: coding && isolated, manage: true,
      repos: coding && !isolated ? [APP] : [], needs_registration: coding && !isolated,
      workdir_root: coding ? '/home/test/.buckyos-aiws/' + profile(true) : '/home/test/.buckyos-aiws/aiws-dir-' + 'f'.repeat(32), legacy: coding,
      ...(!isolated && { kind: coding ? 'coding' : 'github' }),
    })))
    const board = control(page, 'task-card')
    await board.getByLabel('GitHub 仓库').fill(APP)
    await board.getByRole('button', { name: '保存并继续' }).click()
    await board.getByRole('button', { name: '设置自动化' }).click()
    const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
    const next = setup.getByTestId('aiws-setup-next')
    if (!isolated) {
      await setup.getByTestId('aiws-setup-advanced').click()
      const command = page.locator('[data-testid="aiws-grant"][data-command="coding.develop"][data-resource="dev"]')
      await command.getByRole('checkbox').first().check()
      await command.locator('[data-field="device"]').selectOption('id:project_host:' + profile(true))
      await expect(command.locator('[data-field="account"], [data-field="isolated"]')).toHaveCount(0)
      await expect(command).toContainText('请仅运行可信代码')
      await expect(command.getByTestId('aiws-device-root')).toContainText('沿用旧根目录')
      await expect(command.getByTestId('aiws-device-root')).toContainText('/home/test/.buckyos-aiws/' + profile(true))
      const allow = command.getByRole('button', { name: '确认开通节点作业' })
      const register = command.getByTestId('aiws-node-register')
      await expect(register).toBeEnabled()
      await shot(page, 'ood-advanced')
      await register.click()
      await expect(register).toHaveCount(0)
      await expect(command).toContainText('已开通节点作业')
      await command.locator('[data-field="repos"]').fill([APP, SDK].join('\n'))
      const extend = command.getByTestId('aiws-node-extend')
      await expect(extend).toContainText(SDK)
      await extend.click()
      await expect(extend).toHaveCount(0)
      await expect(command.getByTestId('aiws-node-access')).toContainText(SDK)
      await command.getByTestId('aiws-node-access').locator('summary').click()
      await command.getByRole('button', { name: '撤销节点作业权限' }).click()
      await expect(allow).toBeEnabled()
      await page.getByTestId('aiws-wish-dialog-close').click()
      await board.getByRole('button', { name: '设置自动化' }).click()
    }
    await setup.locator('[data-group="coding:dev"]').check()
    await next.click()
    const github = setup.locator('[data-resource="github"]')
    const dev = setup.locator('[data-resource="dev"]')
    await expect(github.locator('[data-field="device"] option:checked')).toContainText('OOD1')
    await expect(next).toBeDisabled()
    await expect(dev.locator('[data-field="device"] option:checked')).toContainText('OOD1')
    await expect(setup.locator('[data-field="account"], [data-field="isolated"]')).toHaveCount(0)
    await expect(dev.getByText(/请仅运行可信代码/)).toHaveCount(isolated ? 0 : 1)
    const allow = async (resource: typeof github, revoke = false) => {
      const access = resource.getByTestId('aiws-node-access')
      if (revoke) await access.locator('summary').click()
      await expect(access).toContainText(workspace_id)
      await expect(access).toContainText(APP)
      const button = access.getByRole('button', { name: revoke ? '撤销节点作业权限' : '确认开通节点作业' })
      await expect(button).toBeEnabled()
      await button.click()
      await expect(resource.getByText(/已开通节点作业/)).toHaveCount(revoke ? 0 : 1)
    }
    if (!isolated) await shot(page, 'ood-grant-start')
    await allow(dev)
    await expect(next).toBeDisabled()
    await allow(github)
    await expect(next).toBeEnabled()
    await allow(github, true)
    await expect(next).toBeDisabled()
    await allow(github)
    await shot(page, isolated ? 'ood-grant-two' : 'ood-grant-one')
    expect((await api.rpc(ALICE, 'macro.commands', { workspace_id })).grants).toEqual([])
    await next.click()
    await expect(setup).toContainText(profile(false))
    await expect(setup).toContainText(profile(true))
    await expect(setup.getByTestId('aiws-device-root')).toHaveCount(2)
    await expect(setup).toContainText('沿用旧根目录')
    await expect(setup).toContainText('受管根目录')
    await expect(setup).not.toContainText(/\b(lzc|builder)\b/)
    await expect(setup.getByText(/请仅运行可信代码/)).toHaveCount(isolated ? 0 : 1)
    await next.click()
    await expect(setup).toHaveCount(0, { timeout: 60_000 })
    const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    expect(new Set(saved.grants.map((g: Json) => g.resource))).toEqual(new Set(['github', 'dev']))
    for (const grant of saved.grants) {
      const coding = grant.resource === 'dev'
      expect(grant.binding).toMatchObject({
        runtime_id: 'project_host', profile_id: profile(coding), node_did, account: coding && isolated ? 'builder' : 'lzc', isolated: coding && isolated,
      })
    }
    if (saved.grants.some((grant: Json) => grant.id === 'coding.project')) {
      await openWorkspacePage(page, ALICE, workspace_id, 'settings')
      const settings = control(page, 'settings-work')
      await settings.getByRole('button', { name: '保存版本入口' }).click()
      await settings.getByRole('button', { name: '预览主仓入口' }).click()
      const confirm = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')
      await expect(confirm.getByTestId('aiws-device-root')).toHaveCount(2)
      await expect(confirm).toContainText('/home/test/.buckyos-aiws/' + profile(true))
      await expect(confirm).toContainText('沿用旧根目录')
      await confirm.getByTestId('aiws-device-cancel').click()

      const paths = [APP, SDK, 'acme/gateway']
      const preview = {
        version: 'main', primary: 'workbench-app', source: APP, base: 'main', entry: 'a'.repeat(40), runtime: 'project_host', missing: paths.slice(1),
        repos: paths.map((repo, index) => ({ name: repo.split('/')[1], repo, base: 'main', role: index ? 'read' : 'write' })),
      }
      const { rev } = await api.cell(ALICE, workspace_id, 'policy-data', 'policy', 'preview')
      const updated = await api.commit(ALICE, ws, [{
        op: 'table.set_values', source_id: 'policy-data', values: [{ record_id: 'policy', field_id: 'preview', value: JSON.stringify(preview), expect: { rev } }],
      }])
      expect(updated.status).toBe('accepted')
      await settings.getByRole('button', { name: '核对设备与授权' }).click()
      const grants = page.locator('[data-kind="command-grants"]')
      for (const resource of ['dev', 'github']) {
        const row = grants.locator(`[data-resource="${resource}"]`)
        await row.getByTestId('aiws-add-repositories').click()
        const extend = row.getByTestId('aiws-node-extend')
        await expect(extend).toContainText(SDK)
        await expect(extend).toContainText('acme/gateway')
        await extend.click()
        await expect(extend).toHaveCount(0)
        await expect(row.getByTestId('aiws-node-access')).toContainText('acme/gateway')
      }
      await grants.getByTestId('aiws-grants-save').click()
      const publish = page.locator('[data-kind="device-publish"]')
      await expect(publish).toContainText('准备项目版本')
      await publish.getByTestId('aiws-device-publish').click()
      await expect(publish).toHaveCount(0, { timeout: 60_000 })
      await settings.getByRole('button', { name: '重新预览布局' }).click()
      await expect(confirm.getByTestId('aiws-device-confirm')).toBeEnabled()
      for (const resource of ['dev', 'github']) {
        const command = confirm.locator(`[data-resource="${resource}"]`)
        for (const repo of paths) await expect(command).toContainText(repo)
      }
      await confirm.getByTestId('aiws-device-cancel').click()
    }
  })
}

test('one OOD can host GitHub and isolated development on separate profiles', async ({ page, api }) => {
  const title = `vibe local OOD ${Date.now()}`
  await create(page, title)
  const { workspace_id } = await workspaceOf(api, title)
  const did = await directory(page, api, workspace_id)
  const { agents: [agent] } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const owner = 'agent-' + createHash('sha256').update(did).digest('hex').slice(0, 12)
  const node_did = 'did:dev:ood1'
  const setProfiles = (ready: boolean) => page.evaluate(({ profiles }) => {
    const key = 'buckyos.mock.control-panel.v1'
    const state = JSON.parse(localStorage.getItem(key)!)
    state.runtime_offers[0].aiws_profiles = profiles
    localStorage.setItem(key, JSON.stringify(state))
  }, { profiles: ready ? [
    { profile_id: owner, isolated: false, repos: [APP], workdir_roots: ['/home/developer'] },
    { profile_id: 'build', isolated: true, repos: [APP], workdir_roots: ['/home/builder'] },
  ] : [] })
  await setProfiles(false)
  const host = {
    runtime_id: 'project_host', name: 'OOD1', builtin: true, enabled: true, lifecycle: 'active', caps: { os: 'linux' },
    connector: { type: 'node_executor', node_did, profile_id: owner },
  }
  await page.route(`**/kapi/${agent.agent_id}`, async (route) => {
    const request = route.request().postDataJSON()
    if (request.method !== 'runtimes.list') return route.fallback()
    const result = [
      host,
      { ...host, runtime_id: 'ood_dev', name: 'OOD1 · dev', builtin: false, connector: { ...host.connector, profile_id: 'build' } },
      { ...host, runtime_id: 'disabled', name: 'Disabled', enabled: false, connector: { ...host.connector, profile_id: 'disabled' } },
    ]
    await route.fulfill({ json: { result, sys: [request.sys[0]] } })
  })
  const board = control(page, 'task-card')
  await board.getByLabel('GitHub 仓库').fill(APP)
  await board.getByRole('button', { name: '保存并继续' }).click()
  await board.getByRole('button', { name: '设置自动化' }).click()
  const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
  await setup.locator('[data-group="coding:dev"]').check()
  const next = setup.getByTestId('aiws-setup-next')
  await next.click()
  const dev = setup.locator('[data-resource="dev"]')
  await expect(dev.locator('[data-field="device"] option:checked')).toContainText('OOD1')
  await expect(dev).toContainText('aiws_job')
  await expect(dev).toContainText(workspace_id)
  await expect(dev.getByRole('link', { name: /Zone 桌面/ })).toHaveAttribute('href', new RegExp('\\?open-app=aiws-' + workspace_id.slice(3) + '$'))
  await expect(dev.locator('[data-field="executor_id"], [data-field="profile_id"]')).toHaveCount(0)
  await expect(next).toBeDisabled()
  await shot(page, 'ood-needs-grant')
  await setProfiles(true)
  await dev.getByRole('button', { name: '刷新' }).click()
  await expect(dev.locator('[data-field="device"] option:checked')).toContainText('OOD1 · dev')
  await expect(dev).not.toContainText('Disabled')
  await expect(dev.locator('[data-field="account"]')).toHaveValue('builder')
  await expect(dev.locator('[data-field="isolated"]')).not.toBeChecked()
  await expect(setup.locator('[data-resource="github"] [data-field="device"] option:checked')).toContainText('OOD1')
  await next.click()
  await expect(dev.locator('[data-field="isolated"]')).toBeVisible()
  await shot(page, 'ood-both')
  await dev.locator('[data-field="isolated"]').check()
  await next.click()
  await expect(setup).toContainText('ood_dev')
  await expect(setup).toContainText(node_did)
  await next.click()
  await expect(setup).toHaveCount(0, { timeout: 60_000 })
  const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const binding = (resource: string) => saved.grants.find((g: Json) => g.resource === resource).binding
  expect(binding('github')).toMatchObject({ node_did, runtime_id: 'project_host', profile_id: owner, account: 'developer', isolated: false })
  expect(binding('dev')).toMatchObject({ node_did, runtime_id: 'ood_dev', profile_id: 'build', account: 'builder', isolated: true })
  expect(binding('dev')).not.toHaveProperty('executor_id')
})

test('an Agent can supply device defaults when the workspace cannot read the control panel', async ({ page, api }) => {
  const title = `vibe runtimes ${Date.now()}`
  await create(page, title)
  const { workspace_id } = await workspaceOf(api, title)
  const { agents: [agent] } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const runtime = {
    runtime_id: 'remote', name: 'OOD1', enabled: true, lifecycle: 'active', caps: { os: 'linux' },
    connector: { type: 'node_executor', node_did: 'did:dev:remote', profile_id: 'project-github' },
    grant: { ops: ['aiws_job'], roots: ['/home/developer'] },
  }
  await page.route(`**/kapi/${agent.agent_id}`, async (route) => {
    const request = route.request().postDataJSON()
    if (request.method !== 'runtimes.list') return route.fallback()
    const result = [
      runtime,
      { ...runtime, runtime_id: 'blocked', name: 'Blocked', grant: { ops: ['describe'] } },
      { ...runtime, runtime_id: 'private', name: 'Private', connector: { type: 'native' } },
      { ...runtime, runtime_id: 'dev', name: 'Linux', connector: { type: 'node_executor', executor_id: 'device-1', profile_id: 'project-dev' } },
    ]
    await route.fulfill({ json: { result, sys: [request.sys[0]] } })
  })
  const board = control(page, 'task-card')
  await board.getByLabel('GitHub 仓库').fill(APP)
  await board.getByRole('button', { name: '保存并继续' }).click()
  await board.getByRole('button', { name: '设置自动化' }).click()
  const setup = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')
  await setup.locator('[data-group="read"]').check()
  await setup.locator('[data-group="coding:dev"]').check()
  const next = setup.getByTestId('aiws-setup-next')
  await next.click()
  await expect(setup.locator('[data-resource="github"] [data-field="device"] option:checked')).toContainText('OOD1')
  await expect(setup.locator('[data-resource="dev"] [data-field="device"] option:checked')).toContainText('Linux')
  await expect(setup.locator('[data-field="account"]')).toHaveValue('developer')
  await expect(setup.locator('[data-field="repos"]')).toHaveValue(APP)
  await expect(setup).not.toContainText(/Blocked|Private/)
  await shot(page, 'combined')
  const dev = setup.locator('[data-resource="dev"]')
  await dev.locator('[data-field="device"]').selectOption('id:remote')
  await expect(next).toBeDisabled()
  await expect(setup).toContainText('同一节点')
  await dev.locator('[data-field="device"]').selectOption('manual')
  await expect(dev.locator('[data-field="node_did"]')).toBeVisible()
  await dev.locator('[data-field="target"]').selectOption('executor_id')
  await expect(dev.locator('[data-field="executor_id"]')).toBeVisible()
  await dev.locator('[data-field="device"]').selectOption('id:dev')
  await setup.locator('[data-field="isolated"]').check()
  await next.click()
  await expect(setup).toContainText('project-github')
  await expect(setup).toContainText('project-dev')
  await setup.getByRole('button', { name: '上一步' }).click()
  await expect(setup.locator('[data-field="account"]')).toHaveValue('developer')
  await setup.getByRole('button', { name: '取消' }).click()
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id })).grants).toEqual([])
})

test.describe('with devices', () => {
  let lab: Lab

  test.beforeEach(async ({ api }) => {
    lab = new Lab()
    const files = { 'app.txt': 'ok\n', 'version.txt': '1\n', '.aiws/verify.sh': '#!/bin/sh\nset -e\ngrep -q ok app.txt\n' }
    const prepare = `#!/usr/bin/python3
import json, sys
request = json.load(sys.stdin)
if request['phase'] == 'plan':
    repos = request['repos'] if request.get('task') else [
        dict(name='app', repo='${APP}', base='main', role='write'),
        dict(name='sdk', repo='${SDK}', base='dev', role='read'),
    ]
    print(json.dumps(dict(cwd='.', repos=repos)))
`
    lab.repo(APP, 'main', { ...files, 'AGENTS.md': '跨仓联调时核对两个版本号。', '.aiws/prepare': prepare, '.aiws/integration.sh': '#!/bin/sh\nset -e\n[ "$(cat version.txt)" = "$(cat ../sdk/version.txt)" ]\n' })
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
  const setup = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-setup"]')

  test('project preview discovers dependencies and updates both device permissions before sync', async ({ page, api }) => {
    test.setTimeout(240_000)
    const title = `vibe project grants ${Date.now()}`
    await create(page, title)
    const { workspace_id } = await workspaceOf(api, title)
    await directory(page, api, workspace_id, lab)
    const board = control(page, 'task-card')
    await board.getByLabel('GitHub 仓库').fill(APP)
    await board.getByLabel('仓库简称').fill('app')
    await board.getByRole('button', { name: '保存并继续' }).click()
    await board.getByRole('button', { name: '工作区配置' }).click()
    const settings = control(page, 'settings-work')
    const project = settings.locator('#project')
    const policy = async () => (await rows(api, workspace_id, 'policy'))[0]
    const preview = async () => JSON.parse((await policy()).项目预览)
    await settings.getByRole('button', { name: '设置自动化' }).click()
    await setup(page).locator('[data-wish-id="macro-project"]').check()
    await setup(page).locator('[data-wish-id="macro-sync"]').check()
    const next = setup(page).getByTestId('aiws-setup-next')
    await next.click()
    await expect(setup(page).locator('[data-field="repos"]:visible')).toHaveValue(APP)
    await setup(page).locator('[data-field="account"]:visible').fill(lab.binding(ON.github, [APP]).account)
    const dev = setup(page).locator('[data-resource="dev"]')
    await expect(dev.locator('[data-field="device"] option:checked')).toContainText('工作机')
    await dev.locator('[data-field="isolated"]').check()
    await next.click()
    await expect(setup(page).locator('[data-command="coding.project"]')).toBeVisible()
    await next.click()
    await expect(setup(page)).toHaveCount(0, { timeout: 60_000 })
    const scopes = async () => {
      const { grants } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
      return Object.fromEntries(grants.map((g: Json) => [g.resource, g.binding.repos]))
    }
    expect(await scopes()).toEqual({ github: [APP], dev: [APP] })

    await project.getByRole('button', { name: '预览主仓入口' }).click()
    await confirm(page)
    const entry = (await preview()).entry
    await project.getByRole('button', { name: '信任此提交并预览布局' }).click()
    await confirm(page)
    await expect(project).toContainText(SDK)
    expect((await preview()).missing).toEqual([SDK])
    await shot(page, 'project-missing')
    await project.getByRole('button', { name: '核对设备与授权' }).click()
    const grants = page.locator('[data-kind="command-grants"]')
    await expect(grants.getByTestId('aiws-grants-save')).toBeDisabled()
    await expect(grants.locator('[data-resource="github"]')).toContainText('github.issues')
    await expect(grants.locator('[data-resource="github"]')).toContainText('同步 Issue')
    await shot(page, 'project-extend')
    for (const resource of ['github', 'dev']) {
      const add = grants.locator(`[data-resource="${resource}"]`).getByTestId('aiws-add-repositories')
      await expect(add).toContainText(SDK)
      await add.click()
    }
    await grants.getByTestId('aiws-grants-save').click()
    const publish = page.locator('[data-kind="device-publish"]')
    await expect(publish).toContainText('准备项目版本')
    expect(await scopes()).toEqual({ github: [APP, SDK], dev: [APP, SDK] })
    await publish.getByRole('button', { name: '取消' }).click()
    await project.getByRole('button', { name: '重新预览布局' }).click()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
    await expect(dialog(page).getByTestId('aiws-device-error')).toContainText('重新发布此宏')
    await shot(page, 'project-revoked')
    await dialog(page).getByTestId('aiws-device-to-publish').click()
    await expect(publish).toContainText('准备项目版本')
    for (const resource of ['github', 'dev']) {
      await expect(publish.locator(`[data-resource="${resource}"]`)).toContainText(SDK)
    }
    await publish.getByTestId('aiws-device-publish').click()
    await expect(publish).toHaveCount(0, { timeout: 60_000 })

    await expect(project).toContainText('上次预览')
    await project.getByRole('button', { name: '重新预览布局' }).click()
    await expect(dialog(page).locator('[data-param="entry"]')).toContainText(entry)
    await confirm(page)
    expect(await preview()).toMatchObject({ entry, missing: [] })
    await project.getByRole('button', { name: '同步当前版本' }).click()
    await confirm(page)
    await expect(project).toContainText('已同步的只读版本')
    const synced = JSON.parse((await policy()).版本目录)
    expect(synced.entry).toBe(entry)
    expect(synced.repos.map((r: Json) => r.repo)).toEqual([APP, SDK])
    expect(await rows(api, workspace_id, 'repos')).toHaveLength(1)

    await settings.getByRole('button', { name: '同步 Issue' }).click()
    await expect(dialog(page).getByTestId('aiws-device-error')).toContainText('重新发布此宏')
    await dialog(page).getByTestId('aiws-device-to-publish').click()
    await expect(publish).toContainText('同步 Issue')
    await publish.getByTestId('aiws-device-publish').click()
    await expect(publish).toHaveCount(0, { timeout: 60_000 })
    await settings.getByRole('button', { name: '同步 Issue' }).click()
    await expect.poll(async () => (await rows(api, workspace_id, 'sync')).length, { timeout: 60_000 }).toBe(1)
  })

  test('one requirement goes from a note to one Issue and two pull requests', async ({ page, api }) => {
    test.setTimeout(480_000)
    const title = `vibe flow ${Date.now()}`
    await create(page, title)
    const ws = await workspaceOf(api, title)
    const id = ws.workspace_id

    const start = control(page, 'task-card')
    await start.getByLabel('GitHub 仓库').fill('https://token@github.com/owner/repo')
    await start.getByRole('button', { name: '保存并继续' }).click()
    await expect(start.getByRole('alert')).toContainText('不能带账号或令牌')
    expect(await rows(api, id, 'repos')).toEqual([])
    await start.getByLabel('GitHub 仓库').fill(APP)
    await start.getByLabel('仓库简称').fill('app')
    await start.getByRole('button', { name: '保存并继续' }).click()
    await expect(start.getByText('仓库已保存。', { exact: false })).toBeVisible()
    await shot(page, 'repository')
    await start.getByRole('button', { name: '设置自动化' }).click()
    await setup(page).locator('[data-wish-id="macro-sync"]').check()
    await setup(page).getByTestId('aiws-setup-next').click()
    await expect(setup(page).locator('[data-field="repos"]:visible')).toHaveValue(APP)
    await setup(page).locator('[data-field="device"]').selectOption('manual')
    await setup(page).locator('[data-field="account"]:visible').fill('developer')
    await setup(page).locator('[data-field="runtime_id"]').fill('my_ood')
    await setup(page).locator('[data-field="node_did"]').fill('did:dev:manual')
    await setup(page).getByTestId('aiws-setup-next').click()
    await expect(setup(page).locator('[data-command="github.issues"]')).toBeVisible()
    await expect(setup(page)).toContainText('did:dev:manual')
    await setup(page).getByTestId('aiws-wish-dialog-close').click()
    expect((await api.rpc(ALICE, 'macro.commands', { workspace_id: id })).grants).toEqual([])
    await start.getByRole('button', { name: '进入工作台' }).click()
    await expect(start.locator('#board')).toBeVisible()
    expect(await rows(api, id, 'repos')).toMatchObject([{ 仓库: 'app', 目标分支: 'main', '主 Issue': true }])
    await openWorkspacePage(page, ALICE, id, 'settings')
    const settings = control(page, 'settings-work')
    await expect(settings.getByLabel('产品主仓')).toHaveValue((await rows(api, id, 'repos'))[0]._id)
    await expect(settings.getByLabel('入口分支')).toHaveValue('main')
    await expect(settings.getByLabel('版本 ID')).toHaveValue('main')
    await settings.getByLabel('版本 ID').fill('v071')
    await settings.getByRole('button', { name: '保存版本入口' }).click()
    await expect.poll(async () => (await rows(api, id, 'policy'))[0].版本ID).toBe('v071')
    const hook = settings.getByLabel('工作树脚本')
    await expect(hook).toHaveCount(0)
    await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
    await expect(dialog(page).getByTestId('aiws-device-to-publish')).toBeVisible()
    await dialog(page).getByTestId('aiws-device-cancel').click()
    const repo = (record_id: string, alias: string, path: string, base: string, primary: boolean) => ({ record_id, values: { alias, url: 'https://github.com/' + path, base, primary } })
    const issue = { number: 7, state: 'open', updated: '2026-01-01T00:00:00Z', author: 'dev' }
    lab.github((state: Json) => {
      state.repos[APP].issues = [{ ...issue, title: '导出日志', body: '想要 CSV' }]
      state.repos[SDK].issues = [{ ...issue, title: '接口带版本号', body: '两边要一致' }]
    })
    const added = await api.commit(ALICE, ws, [
      { op: 'table.insert_records', source_id: 'repos-data', records: [repo('mysdk', 'sdk', SDK, 'dev', false)] },
      { op: 'entity.create', entity_id: 'mynote-data', type_id: 'buckyos.annotation', parent_id: 'main-content', order_key: 'n', payload: { kind: 'note', body: '导出的日志里要有版本号', style: { look: 'sticky', color: '#fff0ac' } } },
      { op: 'entity.create', entity_id: 'mynote', type_id: 'buckyos.cell', parent_id: 'main', order_key: 'n', placement: { x: 14, y: 122, w: 201, h: 139 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: 'mynote-data' } } },
    ])
    expect(added.status, JSON.stringify(added)).toBe('accepted')
    await expect(settings.getByText(SDK, { exact: true })).toBeVisible()
    await directory(page, api, id, lab)
    const next = setup(page).getByTestId('aiws-setup-next')
    await settings.getByRole('button', { name: '设置自动化' }).click()
    await expect(next).toBeDisabled()
    await setup(page).locator('[data-group="read"]').check()
    await shot(page, 'features')
    await next.click()
    await expect(setup(page).getByTestId('aiws-setup-resource')).toHaveCount(1)
    await expect(setup(page).locator('[data-field="device"] option:checked')).toContainText('OOD1')
    await expect(setup(page).locator('[data-field="device"]')).not.toContainText('Other workspace')
    const reposInput = setup(page).locator('[data-field="repos"]:visible')
    await expect(reposInput).toHaveValue([APP, SDK].join('\n'))
    const account = setup(page).locator('[data-field="account"]:visible')
    const username = lab.binding(ON.github, [APP, SDK]).account
    await account.fill('root')
    await next.click()
    await expect(account).toBeVisible()
    await account.fill(username)
    await shot(page, 'binding')
    await next.click()
    await expect(setup(page).locator('[data-command]')).toHaveCount(4)
    await shot(page, 'confirm')
    expect((await api.rpc(ALICE, 'macro.commands', { workspace_id: id })).grants).toEqual([])
    await next.click()
    await expect(setup(page)).toHaveCount(0, { timeout: 60_000 })
    const initial = await api.rpc(ALICE, 'macro.commands', { workspace_id: id })
    expect(initial.grants.map((g: Json) => g.id).sort()).toEqual(['github.issues', 'github.pull', 'github.pulls', 'github.status'])
    expect(initial.macros.filter((m: Json) => m.release)).toHaveLength(3)

    await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
    await expect(settings.getByText('正常', { exact: true })).toHaveCount(2, { timeout: 60_000 })
    await shot(page, 'flow-settings')
    await settings.getByRole('button', { name: '同步 Issue' }).click()
    await expect.poll(async () => (await rows(api, id, 'inbox')).map((row) => row.仓库 + row.编号).sort(), { timeout: 60_000 }).toEqual(['app7', 'sdk7'])
    const inbox = await rows(api, id, 'inbox')
    await settings.getByRole('button', { name: '设置自动化' }).click()
    for (const key of ['workspace', 'coding:dev', 'coding:dv', 'coding:box', 'write']) await setup(page).locator('[data-group="' + key + '"]').check()
    await next.click()
    await expect(account).toHaveValue(username)
    await expect(reposInput).toHaveValue([APP, SDK].join('\n'))
    const dev = setup(page).locator('[data-testid="aiws-setup-resource"][data-resource="dev"]')
    await dev.locator('[data-field="override"]').check()
    await dev.locator('[data-field="account"]').fill('other-developer')
    await expect(account).toHaveCount(2)
    await dev.locator('[data-field="override"]').uncheck()
    await expect(account).toHaveValue(username)
    for (const name of ['dev', 'dv', 'box']) {
      const resource = setup(page).locator('[data-testid="aiws-setup-resource"][data-resource="' + name + '"]')
      const device = resource.locator('[data-field="device"]')
      await expect(device.locator('option:checked')).toContainText('工作机')
      if (name !== 'dev') await device.selectOption({ label: await device.locator('option').filter({ hasText: 'DV' }).innerText() })
      const isolated = resource.locator('[data-field="isolated"]')
      await expect(isolated).not.toBeChecked()
      await isolated.check()
    }
    await shot(page, 'devices')
    await next.click()
    await expect(setup(page).locator('[data-command="coding.develop"]')).toBeVisible()
    await expect(setup(page).locator('[data-command="coding.worktree"]')).toBeVisible()
    await next.click()
    await expect(setup(page)).toHaveCount(0, { timeout: 90_000 })
    const complete = await api.rpc(ALICE, 'macro.commands', { workspace_id: id })
    expect(complete.grants).toHaveLength(18)
    expect(complete.grants).toEqual(expect.arrayContaining(initial.grants))
    for (const grant of complete.grants) {
      const { runtime_id, executor_id, profile_id, repos, isolated } = lab.binding(ON[grant.resource], [APP, SDK])
      expect(grant.binding).toMatchObject({ runtime_id, executor_id, profile_id, repos, isolated, account: username })
    }
    expect(complete.grants.some((g: Json) => g.schedule)).toBe(false)
    expect(complete.macros.filter((m: Json) => m.release && !m.runners.length)).toHaveLength(17)
    for (const m of initial.macros.filter((m: Json) => m.release)) expect(complete.macros.find((v: Json) => v.wish_id === m.wish_id).release.release_id).toBe(m.release.release_id)

    await settings.getByRole('button', { name: '预览主仓入口' }).click()
    const projectCommand = dialog(page).locator('[data-command="coding.project"][data-resource="dev"]')
    await expect(projectCommand).toContainText('工作机')
    await confirm(page)
    const preview = async () => JSON.parse((await rows(api, id, 'policy'))[0].项目预览)
    await expect(settings.locator('#project')).toContainText('核对两个版本号')
    const entry = (await preview()).entry
    expect(entry).toMatch(/^[0-9a-f]{40}$/)
    expect((await preview()).repos).toEqual([])
    await settings.getByRole('button', { name: '信任此提交并预览布局' }).click()
    await expect(dialog(page).locator('[data-param="entry"]')).toContainText(entry)
    await confirm(page)
    await expect(settings.locator('#project')).toContainText('只读依赖')
    await expect(settings.locator('#project')).toContainText(SDK)
    await expect(settings.locator('#project').getByRole('button', { name: '核对设备与授权' })).toBeVisible()
    await settings.getByRole('button', { name: '同步当前版本' }).click()
    await confirm(page)
    await expect(settings.locator('#project')).toContainText('已同步的只读版本')
    const project = JSON.parse((await rows(api, id, 'policy'))[0].版本目录)
    expect(project.entry).toBe(entry)
    expect(project.directory).toMatch(/versions\/v071\/base$/)
    await shot(page, 'flow-project')
    await settings.getByLabel('版本 ID').fill('v072')
    await settings.getByLabel('入口分支').fill('release')
    await settings.getByRole('button', { name: '保存版本入口' }).click()
    await expect(settings.getByRole('button', { name: '切换到 v071' })).toBeVisible()
    await expect(settings.locator('#project')).not.toContainText(project.directory)
    await settings.getByRole('button', { name: '切换到 v071' }).click()
    await expect(settings.locator('#project')).toContainText(project.directory)
    await expect(settings.getByLabel('入口分支')).toHaveValue('main')

    await openWorkspacePage(page, ALICE, id, 'main')
    const board = control(page, 'task-card')
    const issues = board.locator('#issues [data-issue]')
    await expect(issues).toHaveCount(2)
    await expect(issues.filter({ hasText: 'app#7' })).toContainText('导出日志')
    await expect(issues.filter({ hasText: 'sdk#7' })).toContainText('接口带版本号')
    lab.agent({ answer: { requirements: [{ title: '日志带版本号', sources: ['mynote-data', ...inbox.map((row) => row._id)], body: '导出的日志写明版本号。', acceptance: ['两个仓库的版本号一致'], questions: [] }] } })
    await board.getByRole('button', { name: '整理意图' }).click()
    await expect(dialog(page).locator('[data-param="project"]')).toContainText(project.directory)
    await confirm(page)
    const pending = board.locator('#candidates [data-candidate]')
    await expect(pending).toContainText('日志带版本号')
    await expect(pending).toContainText('手写便签')
    await expect(issues.filter({ hasText: '已整理' })).toHaveCount(2)
    await expect(board.locator('#drafts .ticket')).toHaveCount(0)
    await shot(page, 'flow-pending')
    await board.getByRole('button', { name: '候选需求', exact: true }).click()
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
    expect(item.来源.split(',').sort()).toEqual(['mynote-data', ...inbox.map((row) => row._id)].sort())
    await expect(need.locator('.box.next')).toContainText(project.directory)
    lab.agent({ answer: { document: '导出组件版本及时间。', changes: ['明确版本信息'] } })
    await need.getByRole('button', { name: '更新需求' }).click()
    await expect(dialog(page).locator('[data-param="project"]')).toContainText(project.directory)
    await confirm(page)
    await need.getByRole('button', { name: '退回', exact: true }).click()
    lab.agent({ answer: { plan: [{ title: '导出时写版本号', task: 'export-version', repos: [{ name: 'app', role: 'write', branch: 'feat/version' }, { name: 'sdk', role: 'read' }], os: 'linux' }] } })
    await need.getByRole('button', { name: '开始开发' }).click()
    await expect(dialog(page).locator('[data-param="project"]')).toContainText(project.directory)
    await expect(projectCommand).toContainText('工作机')
    await confirm(page)
    expect(lab.calls('agent').map((call) => call.cwd)).toEqual(Array(3).fill(project.directory))
    await need.getByRole('button', { name: '设置', exact: true }).click()
    await expect(need.getByLabel('sdk 角色')).toHaveValue('read')
    await need.getByLabel('sdk 角色').selectOption('write')
    await need.getByLabel('sdk 开发分支').fill('feat/version')
    await need.getByRole('button', { name: '保存', exact: true }).click()
    await expect(need.locator('.role-write')).toHaveCount(2)
    await shot(page, 'flow-plan')
    await need.getByRole('button', { name: '批准开发计划' }).click()
    await confirm(page)
    await expect(need.locator('.box.next')).toContainText('versions/v071/tasks/export-version')
    await need.getByRole('button', { name: 'TODO 设置' }).click()
    await expect(need.getByLabel('任务英文名')).toHaveValue('export-version')
    await expect(need.getByLabel('任务英文名')).toBeDisabled()
    await expect(need.getByLabel('sdk 角色')).toBeDisabled()
    await expect(need.getByLabel('app 开发分支')).toBeDisabled()
    await need.getByRole('button', { name: '取消' }).click()
    lab.agent({ run: 'sleep 60', answer: { status: 'done' } })
    await need.getByRole('button', { name: '执行下一项' }).click()
    await dialog(page).getByTestId('aiws-device-confirm').click()
    await expect(dialog(page).locator('[data-action="coding.project"]')).toBeVisible({ timeout: 60_000 })
    await shot(page, 'flow-running')
    await dialog(page).getByTestId('aiws-device-run-cancel').click()
    await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'cancelled', { timeout: 60_000 })
    await shot(page, 'flow-cancelled')
    await dialog(page).getByTestId('aiws-device-run-done').click()
    await expect(need.locator('.box.next h3')).toHaveText('导出时写版本号')
    lab.agent({ files: { 'app/version.txt': '2\n', 'sdk/version.txt': '2\n' }, answer: { status: 'done', summary: '改好了' } })
    await need.getByRole('button', { name: '执行下一项' }).click()
    await expect(projectCommand).toContainText('工作机')
    await expect(dialog(page).locator('[data-param="todo"]')).toContainText('versions/v071/tasks/export-version')
    await shot(page, 'flow-step')
    await confirm(page)
    await need.getByRole('button', { name: '确认完成' }).click()
    await expect(need.getByRole('button', { name: '运行 DV' })).toBeVisible()
    const plan = await rows(api, id, 'plan')
    expect(plan).toHaveLength(1)
    const saved = JSON.parse(plan[0].仓库清单)
    expect(saved).toHaveLength(2)
    expect(saved.every((repo: Json) => repo.head && repo.head !== repo.sha && repo.verified)).toBe(true)
    await need.getByText('仓库与工作目录', { exact: true }).click()
    await expect(need.getByRole('button', { name: '归档并回收' })).toHaveCount(0)
    await need.getByRole('button', { name: '检查任务目录' }).click()
    await confirm(page)
    await expect(need.locator('.project-details')).toContainText('已检查')
    await expect(need.getByRole('button', { name: '归档并回收' })).toBeVisible()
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
    await expect(board.locator('#active .ticket')).toHaveCount(1)
    await expect(pending).toHaveCount(0)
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
    await need.getByRole('button', { name: '取消' }).click()
    await page.setViewportSize({ width: 1600, height: 1000 })
    await openWorkspacePage(page, ALICE, id, 'branch')
    const branch = control(page, 'branch-work')
    await expect(branch.getByRole('heading', { name: '待回收目录' })).toBeVisible()
    page.once('dialog', (question) => question.accept())
    await branch.getByRole('button', { name: '归档并回收' }).click()
    await expect(dialog(page).locator('[data-param="mode"]')).toContainText('reclaim')
    await confirm(page)
    await expect(branch.getByRole('heading', { name: '待回收目录' })).toHaveCount(0)
    expect(JSON.parse((await rows(api, id, 'plan'))[0].项目基线).reclaimed).toBe(true)
  })

  test('one sync shows all 179 open Issues across large GitHub pages', async ({ page, api }) => {
    test.setTimeout(150_000)
    const title = `vibe pagination ${Date.now()}`
    await create(page, title)
    const { workspace_id } = await workspaceOf(api, title)
    await directory(page, api, workspace_id, lab)
    const issues = Array.from({ length: 182 }, (_, index) => ({
      number: index + 1, title: '需求 ' + (index + 1), body: '详细说明'.repeat(285), author: 'dev',
      state: 'open', updated: '2026-03-01T12:00:00Z', pull: [0, 99, 100].includes(index),
    }))
    lab.github((state: Json) => { state.repos[APP].issues = issues })
    const board = control(page, 'task-card')
    await board.getByLabel('GitHub 仓库').fill(APP)
    await board.getByRole('button', { name: '保存并继续' }).click()
    await board.getByRole('button', { name: '进入工作台' }).click()
    await board.getByRole('button', { name: '设置自动化' }).click()
    await setup(page).locator('[data-wish-id="macro-sync"]').check()
    const next = setup(page).getByTestId('aiws-setup-next')
    await next.click()
    await expect(setup(page).locator('[data-field="device"] option:checked')).toContainText('OOD1')
    await setup(page).locator('[data-field="account"]:visible').fill(lab.binding(ON.github, [APP]).account)
    await next.click()
    await expect(setup(page).locator('[data-command="github.issues"]')).toBeVisible()
    await next.click()
    await expect(setup(page)).toHaveCount(0, { timeout: 60_000 })
    await board.getByRole('button', { name: '同步 Issue' }).click()
    await expect(board.locator('#issues [data-issue]')).toHaveCount(179, { timeout: 60_000 })
    await expect(board.getByRole('status', { name: 'Issue 同步进度' })).toBeHidden()
    const numbers = (await rows(api, workspace_id, 'inbox')).map((row) => row.编号)
    expect(numbers.sort((a, b) => a - b)).toEqual(issues.filter((i) => !i.pull).map((i) => i.number))
    await shot(page, 'sync-complete')
    await board.getByRole('button', { name: '准备开发目录' }).click()
    const settings = control(page, 'settings-work')
    await expect(settings.getByRole('heading', { name: '项目与版本目录' })).toBeVisible()
    await expect(settings.getByText(/新增 179 · 更新 0/)).toBeVisible()
  })
})
