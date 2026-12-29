import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, type FrameLocator } from '@playwright/test'
import { openWorkspace } from './aiworkspace.fixtures'
import {
  acceptance, AGENTS, at, box, config, confirm, control, devicesOf, dialog, EDITOR, fault, gh, grant, insert, keep, lastOf, listed, mine, onSchedule, open, PACKAGE, patience, power, publish, read, repoPath, rows, run, runsOf,
  settled, shell, started, state, tell, test, totals, write, type Alias, type Json, type Role,
} from './aiworkspace.devices.fixtures'

const line = (alias: Alias, what: string) => `${run}/${alias}-${what}`

const PLAN = () => `计划只有两项，每个仓库一项，分支名以 ${run}/ 开头：app 用 ${line('app', 'interface')}，sdk 用 ${line('sdk', 'interface')}。接口版本就是各仓库根目录的 API_VERSION 文件。导出文件第一行不变，第二行写「# interface N」，N 取自 app 自己的 API_VERSION，两边一致由联合验证保证。不新增查询命令，也不改 .aiws 里的检查脚本。`

function inRepo<T>(alias: Alias, branch: string, work: (dir: string) => T): T {
  const dir = mkdtempSync(join(tmpdir(), 'aiws-vibe-'))
  try {
    gh.clone(repoPath(config, alias), dir)
    gh.git(dir, ['checkout', '--quiet', '-B', branch, 'origin/' + branch])
    return work(dir)
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
}
const said = (alias: Alias, file: string) => inRepo(alias, config.github.repos[alias].base, (dir) => readFileSync(join(dir, file), 'utf8').trim())

test.describe.configure({ mode: 'serial' })
acceptance('flow')

test('V01 a new workspace says what OOD1 is missing and writes nothing to GitHub', async ({ as }) => {
  const owner = await as('owner')
  const { page } = owner
  const before = totals()
  const workspace_id = config.workspaces.flow
  const info = await owner.client.info({ workspace_id, epoch: '' })
  expect(info.from_template?.pkg_id).toBe(PACKAGE)
  keep({ workspace_id, epoch: info.epoch, title: info.title, package: PACKAGE, rehearsal: config.rehearsal?.note ?? null, started_by: owner.userId, before })
  await open(owner, 'main')
  await expect(control(page, 'task-card').getByRole('heading', { name: '初始化工作台' })).toBeVisible({ timeout: 30_000 })
  for (const table of ['repos', 'inbox', 'candidates', 'items', 'plan']) expect(await rows(owner, table), table).toEqual([])
  const { entities } = await owner.client.ok<{ entities: Json[] }>('doc.outline', { workspace_id })
  expect(entities.filter((one) => one.type_id === 'buckyos.annotation' || one.parent_id === 'req-docs' || (one.kind === 'surface' && one.entity_id.startsWith('req-')))).toEqual([])
  const commands = await owner.client.ok<Json>('macro.commands', { workspace_id })
  expect(commands.grants).toEqual([])
  expect(commands.macros.some((macro: Json) => macro.release)).toBe(false)
  await owner.client.ok('acl.set', { workspace_id, changes: [
    { subject: config.zone.developer.user, resource: '/', allow: EDITOR },
    { subject: config.zone.observer.user, resource: '/', allow: ['read'] },
  ] })

  await open(owner, 'settings')
  const settings = control(page, 'settings-work')
  await expect(settings.getByText('还没有自己的仓库', { exact: false })).toBeVisible()
  for (const [alias, primary] of [['app', true], ['sdk', false]] as [Alias, boolean][])
    await insert(owner, 'repos', 'repo-' + alias, { 仓库: alias, 'GitHub URL': 'https://github.com/' + repoPath(config, alias), 目标分支: config.github.repos[alias].base, '主 Issue': primary })
  const [policy] = await rows(owner, 'policy')
  const spoken = said('app', 'API_VERSION')
  expect(said('sdk', 'API_VERSION'), 'both repositories start from one interface').toBe(spoken)
  keep({ version: said('app', 'VERSION'), api: Number(spoken) + 1 })
  await write(owner, 'policy', policy._id, { 版本: state.version })

  await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible({ timeout: 30_000 })
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await dialog(page).getByTestId('aiws-device-cancel').click()
  expect(await runsOf(owner, 'gh-status')).toEqual([])

  await publish(owner)
  const check = async (wanted: Record<Alias, string>) => {
    const count = (await runsOf(owner, 'gh-status')).length
    await settings.getByRole('button', { name: '检查 OOD1 GitHub CLI' }).click()
    await expect.poll(async () => { const all = await runsOf(owner, 'gh-status'); return all.length > count && all.every((one) => ['succeeded', 'failed'].includes(one.state)) }, { timeout: 120_000 }).toBe(true)
    const last = await lastOf(owner, 'gh-status')
    expect(last.state, JSON.stringify(last.error)).toBe('succeeded')
    expect(Object.values(devicesOf(last)).map((one) => one.runtime_id)).toEqual([config.devices.ood1.runtime])
    const found = Object.fromEntries((await rows(owner, 'checks')).map((row) => [row.仓库, row.状态]))
    expect(found).toEqual(wanted)
  }
  fault('signed-out', 'on')
  try {
    await check({ app: '未登录', sdk: '未登录' })
  } finally {
    fault('signed-out', 'off')
  }
  fault('denied', repoPath(config, 'sdk'), 'on')
  try {
    await check({ app: '正常', sdk: '仓库不可见' })
  } finally {
    fault('denied', repoPath(config, 'sdk'), 'off')
  }
  await check({ app: '正常', sdk: '正常' })
  expect(totals()).toEqual(before)
})

test('V02 Issues of both repositories arrive once and become one requirement', async ({ as }, info) => {
  info.setTimeout(info.timeout + 900_000)
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const seeded = box.read('seed.json')
  const number = (url: string) => Number(url.split('/').at(-1))
  const [policy] = await rows(owner, 'policy')
  await write(owner, 'policy', policy._id, { '自动同步 Issue': false })
  await owner.client.ok('macro.schedule', { workspace_id: state.workspace_id, wish_id: 'macro-sync', every_secs: 300 })
  try {
    await page.waitForTimeout(330_000)
    expect((await runsOf(owner, 'sync')).length).toBeGreaterThan(0)
    expect(await rows(owner, 'inbox')).toEqual([])
    await write(owner, 'policy', policy._id, { '自动同步 Issue': true })
    await expect.poll(async () => (await rows(owner, 'inbox')).length, { timeout: 360_000 }).toBeGreaterThan(0)
  } finally {
    await owner.client.ok('macro.schedule', { workspace_id: state.workspace_id, wish_id: 'macro-sync', every_secs: null })
  }
  expect(onSchedule(await lastOf(owner, 'sync'))).toBe(true)

  await open(developer, 'intents')
  const intents = control(page, 'intents-work')
  const sync = async () => {
    const count = (await runsOf(owner, 'sync')).filter((one) => one.state === 'succeeded').length
    await intents.getByRole('button', { name: '同步 Issue' }).click()
    await expect.poll(async () => (await runsOf(owner, 'sync')).filter((one) => one.state === 'succeeded').length, { timeout: 240_000 }).toBeGreaterThan(count)
    return (await rows(owner, 'inbox')).map((row) => row.仓库 + '#' + row.编号).sort()
  }
  const first = await sync()
  expect(first).toEqual(expect.arrayContaining(['app#1', 'sdk#1', 'app#' + number(seeded.app_issue.url), 'sdk#' + number(seeded.sdk_issue.url)]))
  expect(await sync()).toEqual(first)
  expect(new Set(first).size).toBe(first.length)

  const inbox = await rows(owner, 'inbox')
  const sources = [inbox.find((row) => row.仓库 === 'app' && row.编号 === number(seeded.app_issue.url)), inbox.find((row) => row.仓库 === 'sdk' && row.编号 === number(seeded.sdk_issue.url))].map((row) => row._id)
  const note = 'note-' + run.slice(-6)
  const placed = await developer.client.commit(at(), [
    { op: 'entity.create', entity_id: note + '-data', type_id: 'buckyos.annotation', parent_id: 'main-content', order_key: 'n', payload: { kind: 'note', body: `${run}：两个仓库的接口版本都升到 ${state.api}，导出文件开头写明接口版本。${PLAN()}`, style: { look: 'sticky', color: '#fff0ac' } } },
    { op: 'entity.create', entity_id: note, type_id: 'buckyos.cell', parent_id: 'main', order_key: 'n', placement: { x: 14, y: 122, w: 201, h: 139 }, payload: { view: { type: 'note', version: 2 }, source_ref: { entity_id: note + '-data' } } },
  ] as Json)
  expect(placed.status, JSON.stringify(placed)).toBe('accepted')
  const wanted = [note + '-data', ...sources]
  tell('linux', { answer: { requirements: [
    { title: `${run} 导出写明接口版本`, sources: wanted.slice(0, 2), body: `导出文件开头写明接口版本。${PLAN()}`, acceptance: [`两个仓库的 API_VERSION 都是 ${state.api}`, '联合验证通过'], questions: [] },
    { title: `${run} 接口版本升到 ${state.api}`, sources: wanted.slice(2), body: `接口版本升到 ${state.api}。`, acceptance: [], questions: [] },
  ] } })
  await intents.getByRole('button', { name: '整理意图' }).click()
  await confirm(page)
  const about = (await rows(owner, 'candidates')).filter((row) => row.决定 === '待决定' && String(row.来源).split(',').some((id) => wanted.includes(id)))
  expect(about.length).toBeGreaterThan(0)
  if (about.length > 1) {
    for (const row of about) await intents.locator(`[data-candidate="${row._id}"] .pick input`).check()
    await intents.getByRole('button', { name: '合并所选' }).click()
    await expect.poll(async () => (await rows(owner, 'candidates')).filter((row) => about.some((one) => one._id === row._id) && row.决定 === '待决定').length).toBe(1)
  }
  const [chosen] = (await rows(owner, 'candidates')).filter((row) => about.some((one) => one._id === row._id) && row.决定 === '待决定')
  const cited = String(chosen.来源).split(',')
  expect(cited).toEqual(expect.arrayContaining(wanted))
  expect([note + '-data', ...inbox.map((row) => row._id)]).toEqual(expect.arrayContaining(cited))
  const card = intents.locator(`[data-candidate="${chosen._id}"]`)
  for (const [alias, url] of [['app', seeded.app_issue.url], ['sdk', seeded.sdk_issue.url]]) await expect(card).toContainText(`${alias}#${number(url)}`)
  await card.getByRole('textbox', { name: '标题' }).fill(`[${run}] 导出写明接口版本`)
  await card.getByRole('button', { name: '接受' }).click()
  await expect.poll(async () => (await rows(owner, 'items')).filter((row) => row.类型 === '需求').length).toBe(1)
  const need = (await rows(owner, 'items')).find((row) => row.类型 === '需求')
  keep({ need: need._id, requirement: need.编号 })

  await open(developer, 'req-' + need._id)
  const panel = control(page, `req-${need._id}-work`)
  tell('linux', { answer: { document: `# [${run}] 导出写明接口版本\n\n导出文件开头写明接口版本，两个仓库的接口版本都升到 ${state.api}。\n\n${PLAN()}\n\n### 验收条件\n\n- 两个仓库的 API_VERSION 都是 ${state.api}\n- 联合验证通过`, changes: ['写明两个仓库的分支'], questions: [] } })
  await panel.getByRole('button', { name: '更新需求' }).click()
  await dialog(page).locator('[data-param="hint"] textarea').fill('把计划和分支命名写清楚。' + PLAN())
  await dialog(page).locator('[data-param="hint"] textarea').blur()
  await confirm(page)
  await panel.getByRole('button', { name: '接受修订' }).click()
  await expect(panel.getByRole('button', { name: '接受修订' })).toHaveCount(0)
  expect((await rows(owner, 'items')).find((row) => row._id === need._id).来源.split(',').sort()).toEqual([...cited].sort())
  for (const alias of ['app', 'sdk'] as Alias[]) expect(mine(alias).pulls.filter((one) => one.head.startsWith(line(alias, 'interface')))).toEqual([])
})

test('V03 two repositories are developed on two systems, each step once', async ({ as }) => {
  const owner = await as('owner')
  const { page, ...developer } = await as('developer')
  await open({ page, ...developer }, 'req-' + state.need)
  const panel = control(page, `req-${state.need}-work`)
  tell('linux', { answer: { plan: [
    { title: '导出文件写明接口版本', repo: 'app', branch: line('app', 'interface'), os: 'linux', prompt: `API_VERSION 改成 ${state.api}。src/export.sh 在版本行之后加一行 # interface N，N 取自 API_VERSION，已有就不用再加。` },
    { title: `格式化接口升到 ${state.api}`, repo: 'sdk', branch: line('sdk', 'interface'), os: 'linux', prompt: `API_VERSION 改成 ${state.api}。` },
  ] } })
  await panel.getByRole('button', { name: '开始开发' }).click()
  await confirm(page)
  const planned = async () => (await rows(owner, 'plan')).filter((row) => row.需求 === state.need)
  const plan = await planned()
  expect(plan.map((row) => row.仓库 + ' ' + row.分支).sort()).toEqual([`app ${line('app', 'interface')}`, `sdk ${line('sdk', 'interface')}`])
  const [app, sdk] = ['app', 'sdk'].map((alias) => plan.find((row) => row.仓库 === alias))
  keep({ todos: { app: app._id, sdk: sdk._id } })

  const template = (await rows(owner, 'templates')).find((row) => row._id === 'step')
  await write(owner, 'templates', 'step', { 提示词: template.提示词 + '\n只对新建的 TODO 生效。' })
  expect((await planned()).map((row) => row.命令提示词).sort()).toEqual(plan.map((row) => row.命令提示词).sort())
  await write(owner, 'templates', 'step', { 提示词: template.提示词 })

  const edit = async (title: string, change: (box: ReturnType<FrameLocator['locator']>) => Promise<void>) => {
    await panel.locator('li').filter({ hasText: title }).getByRole('button', { name: '设置' }).click()
    await change(panel.locator('dialog'))
    await panel.locator('dialog').getByRole('button', { name: '保存', exact: true }).click()
    await expect(panel.locator('dialog')).not.toBeVisible()
  }
  await edit(app.任务, async (form) => { await form.getByLabel('开发环境').selectOption('') })
  await edit(sdk.任务, async (form) => {
    await form.getByLabel('开发环境').selectOption('Windows')
    await form.getByLabel('命令提示词').fill(`只改 README.md：写明这一版还说接口 ${state.api - 1}，接口版本下一步再升。不要改 API_VERSION。`)
  })
  const after = await planned()
  expect(after.find((row) => row._id === app._id).命令提示词).toBe(app.命令提示词)
  expect(after.find((row) => row._id === sdk._id).命令提示词).toContain('不要改 API_VERSION')

  await panel.getByRole('button', { name: '批准开发计划' }).click()
  await confirm(page)
  for (const row of await planned()) expect(row.基线).toMatch(/^[0-9a-f]{40}$/)
  expect(mine('app').pulls.some((one) => one.head === line('app', 'interface'))).toBe(false)

  const export_sh = '#!/bin/sh\nset -eu\nhere=$(cd "$(dirname "$0")/.." && pwd)\nformat=${WORKBENCH_FORMAT:-cat}\nprintf \'# workbench-app %s\\n\' "$(cat "$here/VERSION")"\nprintf \'# interface %s\\n\' "$(cat "$here/API_VERSION")"\n$format < "$1"\n'
  tell('linux', { files: { API_VERSION: `${state.api}\n`, 'src/export.sh': export_sh }, answer: { status: 'done', summary: '导出文件写明接口版本' } })
  tell('windows', { files: { 'README.md': `# workbench-sdk\n\nThis version still speaks interface ${state.api - 1}.\n` }, answer: { status: 'done', summary: `说明仍是接口 ${state.api - 1}` } })
  const once = async (title: string, role: Role, prompt?: string) => {
    await expect(panel.locator('.box.next h3')).toHaveText(title)
    await publish(owner, ['step'], undefined, { dev: role })
    await panel.getByRole('button', { name: '执行下一项' }).click()
    await expect(dialog(page).locator('[data-command="coding.develop"][data-resource="dev"]')).toBeVisible()
    if (prompt) {
      const area = dialog(page).locator('[data-param="prompt"] textarea')
      await area.fill((await area.inputValue()) + prompt)
      await area.blur()
    }
    await confirm(page)
    await expect(panel.getByRole('button', { name: '确认完成' })).toBeVisible({ timeout: 30_000 })
    const last = await lastOf(owner, 'step')
    expect(devicesOf(last).dev.runtime_id).toBe(config.devices[role].runtime)
    expect(started(last, ...AGENTS)).toHaveLength(1)
    await panel.getByRole('button', { name: '确认完成' }).click()
  }
  for (const row of [app, sdk].sort((a, b) => (a.顺序 < b.顺序 ? -1 : 1))) {
    if (row === sdk) {
      await once(sdk.任务, 'windows')
      continue
    }
    const count = (await runsOf(owner, 'step')).length
    await expect(panel.locator('.box.next h3')).toHaveText(app.任务)
    await panel.getByRole('button', { name: '执行下一项' }).click()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
    await expect(dialog(page).locator('[data-param="os"]')).toContainText('linux')
    await dialog(page).getByTestId('aiws-device-cancel').click()
    expect(await runsOf(owner, 'step')).toHaveLength(count)
    await once(app.任务, 'linux', '\n改动尽量少。')
  }
  const done = await planned()
  expect(done.find((row) => row._id === app._id).命令提示词).toBe(app.命令提示词)
  for (const row of done) expect(row.提交).toMatch(/^[0-9a-f]{40}$/)
  expect(await runsOf(owner, 'step')).toHaveLength(2)
  keep({ heads: Object.fromEntries(done.map((row) => [row.仓库, row.提交])) })
})

test('V04 nothing starts without an approved device, a fresh confirmation and the right to run', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const observer = await as('observer')
  const { page } = developer
  if (!state.second) {
    const need = 'mac' + run.slice(-6)
    await open(developer, 'intents')
    const intents = control(page, 'intents-work')
    await insert(developer, 'candidates', 'c' + need, { 标识: need, 标题: `[${run}] 导出命令说明用法`, 类型: '新需求', 来源: '', 正文: 'README 写明 src/export.sh 的用法。', 验收条件: 'README 有一个可以照抄的例子', 决定: '待决定', 时间: new Date().toISOString() })
    await intents.locator(`[data-candidate="c${need}"]`).getByRole('button', { name: '接受' }).click()
    await expect.poll(async () => (await rows(owner, 'items')).filter((row) => row.类型 === '需求').length).toBe(2)
    const item = (await rows(owner, 'items')).find((row) => row.标题 === `[${run}] 导出命令说明用法`)
    await open(developer, 'req-' + item._id)
    const panel = control(page, `req-${item._id}-work`)
    await panel.getByRole('button', { name: '自己写计划' }).click()
    const form = panel.locator('dialog')
    await form.getByLabel('任务').fill('README 写用法')
    await form.getByLabel('仓库').selectOption('app')
    await form.getByLabel('开发分支').fill(line('app', 'usage'))
    await form.getByLabel('开发环境').selectOption('macOS')
    await form.getByLabel('命令提示词').fill('在 README.md 末尾加一节 Usage，写 sh src/export.sh samples/app.log。只改这个文件。')
    await form.getByRole('button', { name: '保存', exact: true }).click()
    await panel.getByRole('button', { name: '批准开发计划' }).click()
    await confirm(page)
    const [planned] = (await rows(owner, 'plan')).filter((row) => row.需求 === item._id)
    keep({ second: { need: item._id, todo: planned._id } })
  }
  const { need, todo } = state.second
  await open(developer, 'req-' + need)
  const panel = control(page, `req-${need}-work`)
  const before = (await runsOf(owner, 'step')).length
  const planned = async () => (await rows(owner, 'plan')).find((row) => row._id === todo)!
  const original = await planned()

  await publish(owner, ['step'], undefined, { dev: 'macos' })
  const ready = async () => {
    await panel.getByRole('button', { name: /^(执行下一项|继续执行)$/ }).click()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
    await expect(dialog(page).locator('[data-command="coding.develop"][data-resource="dev"]')).toBeVisible()
  }
  await ready()
  await grant(owner, { dev: 'linux' })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await dialog(page).getByTestId('aiws-device-cancel').click()
  expect(await runsOf(owner, 'step')).toHaveLength(before)
  await publish(owner, ['step'], undefined, { dev: 'macos' })
  await ready()
  await write(owner, 'plan', todo, { 任务: original.任务 === 'README 写清用法' ? 'README 写用法' : 'README 写清用法' })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  expect(await runsOf(owner, 'step')).toHaveLength(before)
  await dialog(page).getByTestId('aiws-device-cancel').click()

  await ready()
  await publish(owner, ['step'], [])
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await dialog(page).getByTestId('aiws-device-cancel').click()
  expect(await runsOf(owner, 'step')).toHaveLength(before)
  await publish(owner, ['step'])

  const params = { todo: todo, os: 'macos', prompt: 'x', tool: config.devices.macos.tool }
  const asked = await developer.client.call<Json>('macro.prepare', { workspace_id: state.workspace_id, wish_id: 'macro-step', params })
  expect(asked.confirm_token, JSON.stringify(asked.problems ?? asked.error)).toBeTruthy()
  await openWorkspace(observer, at())
  expect((await observer.client.call<Json>('macro.prepare', { workspace_id: state.workspace_id, wish_id: 'macro-step', params })).ok).not.toBe(true)
  const forged = await observer.client.call<Json>('proc.start', { workspace_id: state.workspace_id, program: 'wish.xllm@1', params: { wish_id: 'macro-step', stage: 'run', execution: { mode: 'delegated', confirm_token: asked.confirm_token } }, idempotency_key: 'forged-' + run })
  expect(forged.ok, JSON.stringify(forged)).toBe(false)
  expect(await runsOf(owner, 'step')).toHaveLength(before)

  tell('macos', { run: "printf '\\n## Usage\\n\\n    sh src/export.sh samples/app.log\\n' >> README.md", answer: { status: 'done', summary: '写了用法' } })
  await ready()
  const tool = dialog(page).locator('[data-param="tool"] select')
  if ((await tool.count()) && (await tool.inputValue()) !== config.devices.macos.tool) await tool.selectOption(config.devices.macos.tool!)
  await confirm(page)
  const last = await lastOf(owner, 'step')
  expect(devicesOf(last).dev.runtime_id).toBe(config.devices.macos.runtime)
  expect(started(last, 'coding.develop')).toHaveLength(1)
  const result = await planned()
  expect(result.执行状态, result.摘要).toBe('待确认')
  expect(result.提交).toMatch(/^[0-9a-f]{40}$/)
  expect(result.提交).not.toBe(original.提交 || original.基线)
  expect(started(last, 'github.accept')).toHaveLength(1)
  expect(await runsOf(owner, 'step')).toHaveLength(before + 1)
  await panel.getByRole('button', { name: '确认完成' }).click()
})

test('V05 a mismatch is caught by the joint check, a refusal writes nothing, the second round passes', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const before = totals()
  await open(developer, 'req-' + state.need)
  const panel = control(page, `req-${state.need}-work`)
  const verify = async (wanted: string) => {
    await panel.getByRole('button', { name: /^(重新)?运行 DV$/ }).first().click()
    await confirm(page)
    const [latest] = (await rows(owner, 'verify')).filter((row) => row.需求 === state.need).sort((a, b) => (a.时间 < b.时间 ? 1 : -1))
    expect(latest.结论, latest.报告).toBe(wanted)
    return latest
  }
  const failed = await verify('失败')
  expect(failed.报告).toContain('interface mismatch')
  await expect(panel.getByRole('button', { name: '验收', exact: true })).toHaveCount(0)

  const sdk = state.todos.sdk
  await write(developer, 'plan', sdk, { 状态: '待办', 执行状态: '待确认', 命令提示词: `把 API_VERSION 改成 ${state.api}，README.md 写明这一版说接口 ${state.api}。` })
  await publish(owner, ['step'], undefined, { dev: 'windows' })
  tell('windows', { files: { API_VERSION: `${state.api}\n`, 'README.md': `# workbench-sdk\n\nThis version speaks interface ${state.api}.\n` }, answer: { status: 'done', summary: `接口升到 ${state.api}` } })
  await panel.getByRole('button', { name: '继续执行' }).click()
  await confirm(page)
  await panel.getByRole('button', { name: '确认完成' }).click()
  const heads = Object.fromEntries((await rows(owner, 'plan')).filter((row) => row.需求 === state.need).map((row) => [row.仓库, row.提交]))
  expect(heads.sdk).not.toBe(state.heads.sdk)
  expect(heads.app).toBe(state.heads.app)
  const passed = await verify('通过')
  for (const sha of Object.values(heads)) expect(passed.版本).toContain(sha as string)

  await panel.getByRole('button', { name: '验收', exact: true }).click()
  await panel.locator('dialog').getByLabel('验收说明').fill('先退回一次，确认不会写 GitHub。')
  await panel.locator('dialog').getByRole('button', { name: '退回' }).click()
  await expect(panel.getByText('验收退回', { exact: true })).toBeVisible()
  expect(totals()).toEqual(before)
  expect(await runsOf(owner, 'pr')).toEqual([])
  keep({ heads })
})

test('V06 delivery makes one main Issue and one pull request per branch, whatever fails on the way', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const deliver = async (need: string, wanted: { heads: string[]; draft: boolean }, inject?: () => void) => {
    const before = totals()
    await open(developer, 'req-' + need)
    const panel = control(page, `req-${need}-work`)
    await panel.getByRole('button', { name: '验收', exact: true }).click()
    await panel.locator('dialog').getByRole('button', { name: '验收通过' }).click()
    inject?.()
    await confirm(page)
    return { before, panel, settle: async () => {
      await expect(panel.getByText('已交付', { exact: true }).first()).toBeVisible()
      await listed()
      const [delivery] = (await rows(owner, 'deliveries')).filter((row) => row.需求 === need && row.验收 === '通过')
      const issues = mine('app').issues.filter((one) => one.url === delivery['主 Issue'])
      expect(issues).toHaveLength(1)
      const main = issues[0]
      const pulls = (['app', 'sdk'] as Alias[]).flatMap((alias) => mine(alias).pulls).filter((one) => wanted.heads.includes(one.head))
      expect(pulls.map((one) => one.head).sort()).toEqual([...wanted.heads].sort())
      for (const one of pulls) {
        expect(one.draft).toBe(wanted.draft)
        expect(main.body).toContain(one.url)
        expect(one.body).toContain(`Refs ${repoPath(config, 'app')}#${main.number}`)
      }
      const now = totals()
      expect(Object.values(now).reduce((a, b) => a + b, 0) - Object.values(before).reduce((a, b) => a + b, 0)).toBe(1 + wanted.heads.length)
      return { issue: main.url, pulls: pulls.map((one) => ({ url: one.url, sha: one.sha })) }
    } }
  }

  const [policy] = await rows(owner, 'policy')
  if (!state.delivered?.first) {
    await write(owner, 'policy', policy._id, { '草稿 PR': false })
    const first = await deliver(state.need, { heads: [line('app', 'interface'), line('sdk', 'interface')], draft: false }, () => fault('next', 'after', 'issue create -R ' + repoPath(config, 'app'), 'error connecting to api.github.com'))
    fault('clear')
    keep({ delivered: { first: await first.settle() } })
  }
  for (const { sha } of state.delivered.first.pulls) expect(Object.values(state.heads)).toContain(sha)

  const { need } = state.second
  await open(developer, 'req-' + need)
  const panel = control(page, `req-${need}-work`)
  const add = async (repo: Alias, branch: string, title: string, prompt: string) => {
    await panel.getByRole('button', { name: '添加 TODO' }).click()
    const form = panel.locator('dialog')
    await form.getByLabel('任务').fill(title)
    await form.getByLabel('仓库').selectOption(repo)
    await form.getByLabel('开发分支').fill(branch)
    await form.getByLabel('开发环境').selectOption('Linux')
    await form.getByLabel('命令提示词').fill(prompt)
    await form.getByRole('button', { name: '保存', exact: true }).click()
    await expect(form).not.toBeVisible()
  }
  await add('app', line('app', 'sample'), '多一个样例', '新增 samples/two.log，两行，格式和 samples/app.log 一样。')
  await add('sdk', line('sdk', 'usage'), '说明输入格式', '在 README.md 写明输入每行是时间、空格和内容。只改这个文件。')
  await panel.getByRole('button', { name: '批准开发计划' }).click()
  await confirm(page)
  await publish(owner, ['step'], undefined, { dev: 'linux' })
  tell('linux', { files: { 'samples/two.log': '10:01:00 opened\n10:01:05 closed\n' }, answer: { status: 'done', summary: '加了样例' } }, { files: { 'README.md': '# workbench-sdk\n\nEach input line is a time, a space and the text.\n' }, answer: { status: 'done', summary: '写了格式' } })
  for (const title of ['多一个样例', '说明输入格式']) {
    await expect(panel.locator('.box.next h3')).toHaveText(title)
    await panel.getByRole('button', { name: '执行下一项' }).click()
    await confirm(page)
    await panel.getByRole('button', { name: '确认完成' }).click()
  }
  await panel.getByRole('button', { name: '运行 DV' }).click()
  await confirm(page)
  await write(owner, 'policy', policy._id, { '草稿 PR': true })
  const second = await deliver(need, { heads: [line('app', 'usage'), line('app', 'sample'), line('sdk', 'usage')], draft: true }, () => fault('next', 'before', 'pr create -R ' + repoPath(config, 'sdk'), 'HTTP 403: Resource not accessible by personal access token'))
  await expect(second.panel.getByText('部分完成', { exact: true }).first()).toBeVisible()
  const [half] = (await rows(owner, 'deliveries')).filter((row) => row.需求 === need && row.验收 === '通过')
  expect(half['主 Issue']).toBeTruthy()
  fault('clear')
  fault('next', 'after', 'pr create -R ' + repoPath(config, 'sdk'), 'error connecting to api.github.com')
  await second.panel.getByRole('button', { name: '继续交付' }).click()
  await confirm(page)
  fault('clear')
  if (await second.panel.getByRole('button', { name: '继续交付' }).count()) {
    await second.panel.getByRole('button', { name: '继续交付' }).click()
    await confirm(page)
  }
  keep({ delivered: { ...state.delivered, second: await second.settle() } })
  await write(owner, 'policy', policy._id, { '草稿 PR': false })
})

test('V07 a pull request has one card, one page, and a report for each head', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  await publish(owner, ['audit'], undefined, { dev: 'linux' })
  const { review_pull } = box.read('seed.json')
  const number = Number(review_pull.url.split('/').at(-1))
  const cards = async () => (await rows(owner, 'items')).filter((row) => row.类型 === 'PR')
  const scan = async () => {
    const count = (await runsOf(owner, 'scan-pr')).filter((one) => one.state === 'succeeded').length
    await open(developer, 'main')
    await control(page, 'task-card').getByRole('button', { name: '扫描 PR' }).click()
    await expect.poll(async () => (await runsOf(owner, 'scan-pr')).filter((one) => one.state === 'succeeded').length, { timeout: 240_000 }).toBeGreaterThan(count)
    return (await cards()).map((row) => row.标识).sort()
  }
  const first = await scan()
  expect(await scan()).toEqual(first)
  expect(new Set(first).size).toBe(first.length)
  const card = (await cards()).find((row) => row.仓库 === 'app' && row['PR 号'] === number)
  expect(card, `PR ${number}`).toBeTruthy()

  const report = { answer: { verdict: '需要修改', scope: 'src/export.sh 一处', findings: [{ level: '高', file: 'src/export.sh', line: 5, text: '$1 没有加引号，带空格的文件名会出错' }], tests: ['空文件', '带空格的文件名'] } }
  tell('linux', report)
  await control(page, 'task-card').locator(`#reviews [data-key="${card._id}"]`).getByRole('button', { name: '开始 Review' }).click()
  await confirm(page)
  const reviews = async () => (await rows(owner, 'reviews')).filter((row) => row.PR === card.标识).sort((a, b) => a.轮次 - b.轮次)
  expect((await reviews()).map((row) => row.提交)).toEqual([review_pull.sha])
  const canvas = (await cards()).find((row) => row._id === card._id).画布
  const sheet = control(page, canvas + '-work')
  await sheet.getByRole('button', { name: '发送到 GitHub' }).click()
  await confirm(page)
  await expect(sheet.getByRole('button', { name: '已发送，复制链接' })).toBeVisible()
  await sheet.getByRole('button', { name: '转成补充意图' }).click()
  await sheet.getByRole('button', { name: '贴到主画布' }).click()
  await expect.poll(async () => {
    const { entities } = await owner.client.ok<{ entities: Json[] }>('doc.outline', { workspace_id: state.workspace_id })
    const notes = entities.filter((one) => one.type_id === 'buckyos.annotation' && one.entity_id.startsWith('note-'))
    const texts = await Promise.all(notes.map(async (one) => String((await owner.client.ok<Json>('doc.read', { workspace_id: state.workspace_id, entity_id: one.entity_id })).content.payload.body)))
    return texts.some((text) => text.includes(review_pull.url) && text.includes(review_pull.sha))
  }).toBe(true)

  inRepo('app', review_pull.head, (dir) => {
    const script = join(dir, 'src/export.sh')
    writeFileSync(script, readFileSync(script, 'utf8').replace('[ -s $1 ]', '[ -s "$1" ]'))
    gh.git(dir, ['-c', 'user.name=AIWS acceptance', '-c', 'user.email=acceptance@example.invalid', 'commit', '--quiet', '--all', '--message', 'Quote the file name'])
    gh.push(repoPath(config, 'app'), dir, review_pull.head)
  })
  await listed()
  await scan()
  await open(developer, canvas)
  await expect(sheet.getByText('下面的结论只对应旧提交', { exact: false })).toBeVisible()
  tell('linux', { answer: { verdict: '可以合入', scope: 'src/export.sh 一处', findings: [] } })
  await sheet.getByRole('button', { name: '重新 Review' }).first().click()
  await confirm(page)
  const both = await reviews()
  expect(both).toHaveLength(2)
  expect(both[0].提交).toBe(review_pull.sha)
  expect(both[1].提交).not.toBe(review_pull.sha)
  expect((await cards()).filter((row) => row.标识 === card.标识)).toHaveLength(1)
  expect(mine('app').pulls.find((one) => one.number === number)!.state).toBe('open')
  const kept = (await cards()).find((row) => row.标识 === card.标识)
  for (const [way, stage, shut] of [['close', '已关闭', true], ['reopen', kept.阶段, false]] as [string, string, boolean][]) {
    gh.write(repoPath(config, 'app'), ['pr', way, String(number)])
    await listed()
    await scan()
    const [now, ...others] = (await cards()).filter((row) => row.标识 === card.标识)
    expect(others).toEqual([])
    expect([now._id, now.画布, now.提交, now.阶段, now.关闭 === true]).toEqual([card._id, canvas, both[1].提交, stage, shut])
  }
  keep({ review: { pull: review_pull.url, canvas, heads: both.map((row) => row.提交) } })
})

test('V08 a lost window, network or device never starts the work twice', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const need = 'late' + run.slice(-6)
  await open(developer, 'intents')
  await insert(developer, 'candidates', 'c' + need, { 标识: need, 标题: `[${run}] 断线演练`, 类型: '新需求', 来源: '', 正文: 'README 各加一行。', 验收条件: '', 决定: '待决定', 时间: new Date().toISOString() })
  await control(page, 'intents-work').locator(`[data-candidate="c${need}"]`).getByRole('button', { name: '接受' }).click()
  await expect.poll(async () => (await rows(owner, 'items')).some((row) => row.标题 === `[${run}] 断线演练`)).toBe(true)
  const item = (await rows(owner, 'items')).find((row) => row.标题 === `[${run}] 断线演练`)
  await open(developer, 'req-' + item._id)
  const panel = control(page, `req-${item._id}-work`)
  const titles = ['双击和关窗', '断网', '重启执行器', '写回冲突', '取消', '撤权']
  for (const [i, title] of titles.entries()) {
    await panel.getByRole('button', { name: i ? '添加 TODO' : '自己写计划' }).click()
    const form = panel.locator('dialog')
    await form.getByLabel('任务').fill(title)
    await form.getByLabel('仓库').selectOption('app')
    await form.getByLabel('开发分支').fill(line('app', 'late-' + (i + 1)))
    await form.getByLabel('开发环境').selectOption('Linux')
    await form.getByLabel('命令提示词').fill(`先运行 sleep 45，再在 README.md 末尾加一行 "late ${i + 1}"。只改这个文件。`)
    await form.getByRole('button', { name: '保存', exact: true }).click()
    await expect(form).not.toBeVisible()
  }
  await panel.getByRole('button', { name: '批准开发计划' }).click()
  await confirm(page)
  const todo = async (title: string) => (await rows(owner, 'plan')).find((row) => row.需求 === item._id && row.任务 === title)
  const runsFor = async (id: string) => { const all = []; for (const one of await runsOf(owner, 'step')) { const full = await read(owner, one.run_id); if (full.params?.params?.todo === id || full.params?.todo === id || JSON.stringify(full.params ?? {}).includes(id)) all.push(full) } return all }
  const begin = async (title: string, double = false, seconds = 45) => {
    const i = titles.indexOf(title) + 1
    tell('linux', { ...shell(`sleep ${config.rehearsal?.delay ?? seconds}; printf 'late ${i}\\n' >> README.md`), answer: { status: 'done', summary: title } })
    await expect(panel.locator('.box.next h3')).toHaveText(title)
    await panel.getByRole('button', { name: '执行下一项' }).click()
    await expect(dialog(page).locator('[data-command="coding.develop"][data-resource="dev"]')).toBeVisible()
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
    await dialog(page).getByTestId('aiws-device-confirm').click(double ? { clickCount: 2 } : {})
    await expect(dialog(page).locator('[data-action="coding.develop"]')).toHaveAttribute('data-state', 'running', { timeout: 120_000 })
    return (await todo(title))._id as string
  }
  const ended = async (id: string, wanted = 'succeeded') => {
    await expect.poll(async () => (await runsFor(id)).map((one) => one.state), { timeout: patience, intervals: [3000] }).toEqual([wanted])
    const [one] = await runsFor(id)
    expect(started(one, ...AGENTS)).toHaveLength(1)
    return one
  }
  const finish = async () => {
    await open(developer, 'req-' + item._id)
    await panel.getByRole('button', { name: '确认完成' }).click()
    await expect(panel.getByRole('button', { name: '确认完成' })).toHaveCount(0)
  }

  await publish(owner, ['step'], undefined, { dev: 'linux' })
  const closed = await begin('双击和关窗', true)
  await page.goto('https://' + config.zone.host + '/')
  await ended(closed)
  await finish()

  await write(owner, 'plan', closed, { 状态: '待办', 执行状态: '待确认' })
  await open(developer, 'req-' + item._id)
  const on = async (role: Role, prompt: string, wanted = 'succeeded', hint = '') => {
    await publish(owner, ['step'], undefined, { dev: role })
    await panel.getByRole('button', { name: '继续执行' }).click()
    for (const [name, text] of [['prompt', prompt], ['hint', hint]]) {
      const area = dialog(page).locator(`[data-param="${name}"] textarea`)
      await area.fill(text)
      await area.blur()
    }
    await confirm(page, wanted)
    const last = await lastOf(owner, 'step')
    expect(devicesOf(last).dev.runtime_id).toBe(config.devices[role].runtime)
    return { agents: started(last, ...AGENTS), row: await todo('双击和关窗') }
  }
  const { 提交: verified } = await todo('双击和关窗')
  const ASK = '在 README.md 末尾加一行 "half"。然后停下来，用 status needs_input 问我这一行最后写什么，不要自己决定。'
  tell('spare', { run: "printf 'half\\n' >> README.md", answer: { status: 'needs_input', summary: '加了一行', questions: ['这一行最后写什么？'] } })
  const half = await on('spare', ASK)
  expect(half.agents).toHaveLength(1)
  expect(half.row).toMatchObject({ 执行状态: '等待指令', 提交: verified, 未提交: '1 个文件' })
  const refused = await on('linux', '在 README.md 末尾加一行 "other"。', 'failed')
  expect(refused.agents).toHaveLength(1)
  expect(refused.agents[0].error).toBeTruthy()
  expect(refused.row).toMatchObject({ 执行状态: '等待指令', 设备: half.row.设备, 提交: verified, 未提交: '1 个文件' })
  tell('spare', { run: "sed 's/^half$/answered/' README.md > README.new && mv README.new README.md", answer: { status: 'done', summary: '写好了' } })
  const answered = await on('spare', ASK, 'succeeded', '把这一行改成 "answered"，然后完成，status 用 done。')
  expect(answered.row).toMatchObject({ 执行状态: '待确认', 设备: half.row.设备, 未提交: '' })
  expect(answered.row.提交).not.toBe(verified)
  tell('linux', { run: "printf 'back\\n' >> README.md", answer: { status: 'done', summary: '接着做' } })
  const back = await on('linux', '在 README.md 末尾加一行 "back"。只改这个文件。')
  expect(back.row.设备).not.toBe(half.row.设备)
  expect(back.row.提交).not.toBe(answered.row.提交)
  keep({ switched: { from: verified, spare: answered.row.提交, back: back.row.提交 } })
  await finish()

  const cut = await begin('断网')
  await page.context().setOffline(true)
  await page.waitForTimeout(20_000)
  await page.context().setOffline(false)
  await ended(cut)
  await finish()

  const restarted = await begin('重启执行器')
  power('linux', 'stop')
  power('linux', 'start')
  await expect.poll(async () => (await runsFor(restarted)).map((one) => one.state), { timeout: patience, intervals: [3000] }).toEqual([expect.stringMatching(/^(succeeded|interrupted|failed)$/)])
  const [after] = await runsFor(restarted)
  expect(started(after, ...AGENTS)).toHaveLength(1)
  keep({ restarted: { run_id: after.run_id, state: after.state, error: after.error ?? null } })
  await open(developer, 'req-' + item._id)
  if (after.state === 'interrupted') {
    await owner.client.ok('proc.cancel', { workspace_id: state.workspace_id, run_id: after.run_id })
    await expect.poll(async () => (await runsFor(restarted)).map((one) => one.state)).toEqual(['cancelled'])
  }
  if (after.state !== 'succeeded') {
    tell('linux', { run: "printf 'late 3\\n' >> README.md", answer: { status: 'done', summary: '重做' } })
    await panel.getByRole('button', { name: /^(继续执行|执行下一项)$/ }).click()
    await confirm(page)
  }
  await finish()

  const written = await begin('写回冲突')
  // The selected TODO must remain unchanged for github.accept. Race the
  // workbench's log upsert using its real key, the current run ID.
  const [writing] = await runsFor(written)
  const entry = async () => (await rows(owner, 'log')).filter((row) => row.运行 === writing.run_id)
  await insert(owner, 'log', 'conflict-' + writing.run_id, { 运行: writing.run_id, 报告: '有人在运行中改了这一格' })
  await expect(dialog(page).getByTestId('aiws-device-run-rewrite')).toBeVisible({ timeout: patience })
  expect((await entry()).map((row) => row.报告)).toEqual(['有人在运行中改了这一格'])
  await dialog(page).getByTestId('aiws-device-run-overwrite').click()
  await settled(page)
  const rewritten = await ended(written)
  expect(rewritten.run_id).toBe(writing.run_id)
  expect(started(rewritten, ...AGENTS)[0].op_id).toBe(started(writing, ...AGENTS)[0].op_id)
  const log = await entry()
  expect(log).toHaveLength(1)
  expect(log[0].报告).toContain('执行后')
  await panel.getByRole('button', { name: '确认完成' }).click()

  const cancelled = await begin('取消')
  await dialog(page).getByTestId('aiws-device-run-cancel').click()
  await settled(page, 'cancelled')
  await ended(cancelled, 'cancelled')
  tell('linux', { run: "printf 'late 5\\n' >> README.md", answer: { status: 'done', summary: '重做' } })
  await panel.getByRole('button', { name: /^(继续执行|执行下一项)$/ }).click()
  await confirm(page)
  await panel.getByRole('button', { name: '确认完成' }).click()

  const revoked = await begin('撤权')
  await owner.client.ok('macro.stop', { workspace_id: state.workspace_id, wish_id: 'macro-step' })
  await expect.poll(async () => (await runsFor(revoked)).map((one) => one.state), { timeout: patience, intervals: [3000] }).not.toContain('running')
  const [stopped] = await runsFor(revoked)
  expect(stopped.state).not.toBe('succeeded')
  expect(started(stopped, ...AGENTS)).toHaveLength(1)
  await publish(owner, ['step'])
  keep({ drills: { need: item._id, stopped: { run_id: stopped.run_id, state: stopped.state } } })
})

test('V09 a release needs every platform, tested on its own machine', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const { version } = state
  const repo = repoPath(config, 'app')
  const at_ = (alias: Alias) => mine(alias).pulls.find((one) => one.head === line(alias, 'interface'))!
  for (const alias of ['sdk', 'app'] as Alias[]) if (at_(alias).state === 'open') gh.write(repoPath(config, alias), ['pr', 'merge', String(at_(alias).number), '--merge'])
  const build = async (platforms: string[]) => {
    const latest = () => (gh.json(['run', 'list', '-R', repo, '--workflow', 'candidate.yml', '--limit', '1', '--json', 'databaseId,status,conclusion,headSha']) ?? [])[0]
    const before = latest()?.databaseId ?? 0
    gh.write(repo, ['workflow', 'run', 'candidate.yml', '--ref', config.github.repos.app.base, '-f', 'platforms=' + JSON.stringify(platforms)])
    const ended = () => expect.poll(() => { const now = latest(); return Boolean(now) && now.databaseId !== before && now.status === 'completed' }, { timeout: 1_800_000, intervals: [5000, 20_000] }).toBe(true)
    await ended()
    for (let again = 0; again < 3 && latest().conclusion !== 'success'; again++) {
      const { jobs } = gh.json(['run', 'view', String(latest().databaseId), '-R', repo, '--json', 'jobs'])
      if (jobs.some((job: Json) => job.conclusion !== 'success' && job.steps.length)) break
      gh.write(repo, ['run', 'rerun', String(latest().databaseId), '--failed'])
      await page.waitForTimeout(10_000)
      await ended()
    }
    expect(latest().conclusion).toBe('success')
    return latest()
  }
  const release = async (os: string, build_id: number) => {
    const id = `${os.toLowerCase()}-${run.slice(-6)}`
    if ((await rows(owner, 'releases')).some((row) => row._id === id)) await write(owner, 'releases', id, { 'Actions 运行': build_id })
    else await insert(owner, 'releases', id, { 版本: version, 平台: os, 仓库: 'app', 'Actions 运行': build_id, 产物: 'candidate-' + os })
  }
  await open(developer, 'release')
  const panel = control(page, 'release-work')
  const pack = async () => {
    const count = (await rows(owner, 'log')).filter((row) => row.操作 === '生成交付清单').length
    await panel.getByRole('button', { name: '生成交付清单' }).click()
    await expect.poll(async () => (await rows(owner, 'log')).filter((row) => row.操作 === '生成交付清单').length, { timeout: 60_000 }).toBeGreaterThan(count)
    return (await rows(owner, 'log')).filter((row) => row.操作 === '生成交付清单').sort((a, b) => (a.时间 < b.时间 ? 1 : -1))[0]
  }
  if (!state.incomplete) {
    const partial = await build(['ubuntu-latest', 'windows-latest'])
    await release('Linux', partial.databaseId)
    await release('Windows', partial.databaseId)
    const blocked = await pack()
    expect(blocked.结果).toContain('阻断')
    expect(blocked.报告).toContain('缺少 macOS 的候选构建')
    keep({ incomplete: blocked.结果 })
  }

  const complete = await build(['ubuntu-latest', 'windows-latest', 'macos-15-intel'])
  for (const os of ['Linux', 'Windows', 'macOS']) await release(os, complete.databaseId)
  for (const [os, role] of [['Linux', 'dv'], ['Windows', 'windows'], ['macOS', 'macos']] as [string, Role][]) {
    await publish(owner, ['test'], undefined, { box: role })
    await panel.locator('.box').filter({ has: page.locator('h3', { hasText: os }) }).getByRole('button', { name: '运行发布测试' }).click()
    await confirm(page)
    const row = (await rows(owner, 'releases')).find((one) => one._id === `${os.toLowerCase()}-${run.slice(-6)}`)
    expect(row.结论, row.问题).toBe('通过')
    expect(row.依赖).toBe('通过')
    expect(row.提交).toBe(complete.headSha)
    expect(devicesOf(await lastOf(owner, 'test')).box.runtime_id).toBe(config.devices[role].runtime)
  }
  const { need } = state.drills ?? {}
  if (need) await write(owner, 'items', need, { 关闭: true })
  const full = await pack()
  expect(full.结果, full.报告).toBe('齐备')
  for (const one of ['candidate-Linux', 'candidate-Windows', 'candidate-macOS', state.delivered.first.issue]) expect(full.报告).toContain(one)
  keep({ release: { version, run: complete.databaseId, sha: complete.headSha } })
})

test('second-run repeats every step that writes and adds nothing', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  const before = { github: totals(), inbox: (await rows(owner, 'inbox')).map((row) => row.仓库 + '#' + row.编号).sort(), cards: (await rows(owner, 'items')).map((row) => row._id).sort(), agents: 0 }
  const starts = async () => { let all = 0; for (const macro of ['draft', 'plan', 'develop', 'step', 'audit']) for (const one of await runsOf(owner, macro)) all += started(await read(owner, one.run_id), ...AGENTS).length; return all }
  before.agents = await starts()
  // Navigation can interrupt a pending click. Wait for the new run, not just
  // the old terminal runs, before giving the next job to the same OOD.
  for (const [macro, surface, widget, name, action] of [
    ['sync', 'intents', 'intents-work', '同步 Issue', 'github.issues'],
    ['scan-pr', 'main', 'task-card', '扫描 PR', 'github.pulls'],
  ]) {
    const seen = new Set((await runsOf(owner, macro)).map((one) => one.run_id))
    await open(developer, surface)
    await control(page, widget).getByRole('button', { name }).click()
    const fresh = async () => (await runsOf(owner, macro)).filter((one) => !seen.has(one.run_id))
    await expect.poll(async () => (await fresh()).map((one) => one.state), { timeout: 240_000 }).toEqual(['succeeded'])
    const calls = started(await read(owner, (await fresh())[0].run_id), action)
    expect(calls).toHaveLength(2)
    for (const call of calls) expect(call.error).toBeFalsy()
  }
  const deliveries = (await rows(owner, 'deliveries')).filter((row) => row.交付状态 === '已交付')
  expect(deliveries).toHaveLength(2)
  const replays = []
  for (const { _id: delivery, 交付清单: manifest } of deliveries) {
    const count = (await runsOf(owner, 'pr')).length
    const asked = await developer.client.ok<Json>('macro.prepare', { workspace_id: state.workspace_id, wish_id: 'macro-pr', params: { delivery } })
    expect(asked.confirm_token, JSON.stringify(asked.problems)).toBeTruthy()
    const go = { workspace_id: state.workspace_id, program: 'wish.xllm@1', params: { wish_id: 'macro-pr', stage: 'run', execution: { mode: 'delegated', confirm_token: asked.confirm_token } }, idempotency_key: `again-${run}-${delivery}-${Date.now()}` }
    const one = await developer.client.ok<Json>('proc.start', go)
    const same = await developer.client.ok<Json>('proc.start', go)
    expect(same.run_id).toBe(one.run_id)
    await expect.poll(async () => (await read(owner, one.run_id)).state, { timeout: 240_000 }).toMatch(/^(succeeded|failed)$/)
    const result = await read(owner, one.run_id)
    expect(await runsOf(owner, 'pr')).toHaveLength(count + 1)
    expect(started(result, 'github.issue', 'github.propose', 'github.push')).toEqual([])
    if (state.release) {
      // V09 merged the interface branches. Both deliveries used the old app
      // base, so C07 requires a fresh DV before a new delivery can be approved.
      const app = repoPath(config, 'app')
      const base = JSON.parse(manifest).find((entry: Json) => entry.repo === app).base_sha
      expect(base).toMatch(/^[0-9a-f]{40}$/)
      expect(base).not.toBe(state.release.sha)
      const checks = started(result, 'github.status')
      expect(checks).toHaveLength(1)
      expect(checks[0].error).toBeFalsy()
      expect(result.state).toBe('failed')
      expect(result.error.sub_code).toBe('PROGRAM_FAILED')
      expect(result.error.detail).toContain(app + ' 的目标分支已变化，请重新运行 DV 并验收。')
    } else {
      expect(result.state).toBe('succeeded')
    }
    replays.push({ delivery, run_id: one.run_id, state: result.state, reason: result.error?.detail })
  }
  await listed()
  const after = { github: totals(), inbox: (await rows(owner, 'inbox')).map((row) => row.仓库 + '#' + row.编号).sort(), cards: (await rows(owner, 'items')).map((row) => row._id).sort(), agents: await starts() }
  expect(after).toEqual(before)
  keep({ again: { ...after, replays } })
})
