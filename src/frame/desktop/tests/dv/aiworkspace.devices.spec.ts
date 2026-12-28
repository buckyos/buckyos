import { createHash, randomUUID } from 'node:crypto'
import { expect, type Page } from '@playwright/test'
import { core } from '../aiworkspace/fixtures'
import { acceptance, at, config, confirm, devicesOf, dialog, fault, gh, keep, lastOf, onSchedule, open, power, progress, read, repoPath, rows, run, runsOf, settled, started, state, test, write, type Actor, type Json, type Role } from './aiworkspace.devices.fixtures'

const field = (field_id: string, name: string) => ({ field_id, name, type: 'text' })
const TASKS = [field('no', '编号'), field('title', '标题'), field('state', '状态'), field('note', '备注')]
const ISSUES = [field('key', '来源'), field('title', '标题'), field('run', '运行')]
const todo = { type: 'record', input: 'tasks', show: ['标题', '状态'], title: '任务' }
const gate = { confirm: true, exclusive: 'todo' }

const MACROS: Record<string, { title: string; roles: Record<string, Role[]>; declare: () => Json; results: Record<string, Json>; body: string }> = {
  status: {
    title: '查看仓库状态',
    roles: { dev: ['linux', 'spare'] },
    declare: () => ({
      params: { todo, tool: { type: 'command', target: 'dev', values: ['codex', 'claude', 'git'], default: 'git', title: '执行器' } },
      targets: { dev: { title: '开发机', os: ['linux', 'macos'], actions: { codex: { argv: ['codex', '--version'] }, claude: { argv: ['claude', '--version'] }, git: { argv: ['git', '--version'] }, status: { argv: ['git', 'status', '--short', '--branch'], cwd: config.github.repos.app.name, title: '查看分支' } } } },
      ...gate,
    }),
    results: { tasks: ['编号', '状态'], report: null },
    body: `const dev = aiws.runtime('dev')
  const git = await dev.exec('status')
  const branch = git.stdout.split('\\n')[0].replace(/^## /, '').split('...')[0]
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: git.exit_code === 0 ? '完成' : '失败' }], { key: ['编号'], fields: ['编号', '状态'] })
  aiws.result.text('report', ['设备 ' + dev.info.name, '分支 ' + branch, '退出码 ' + git.exit_code, '输出 ' + (git.stdout || git.stderr)].join('\\n\\n'), { title: '报告' })`,
  },
  ood: {
    title: '检查 OOD1',
    roles: { ood: ['ood1'], dev: ['linux'] },
    declare: () => ({
      targets: {
        ood: { title: 'OOD1', os: ['linux'], files: { out: 'runs/{run_id}/sample.txt' }, actions: {
          version: { argv: ['gh', '--version'], title: '查看 gh 版本' }, git: { argv: ['git', '--version'], title: '查看 git 版本' },
          login: { argv: ['gh', 'auth', 'status', '--hostname', 'github.com'], quiet: true, title: '检查登录' },
          who: { argv: ['gh', 'api', 'user', '--jq', '.login'], title: '读取账号' },
          repo: { argv: ['gh', 'repo', 'view', '{repo}', '--json', 'nameWithOwner,viewerPermission'], params: { repo: 'github_repo' }, title: '读取仓库' },
          sum: { argv: ['sha256sum', '{file:out}'], title: '计算摘要' },
        } },
        dev: { title: '开发机', os: ['linux'], files: { in: 'runs/{run_id}/sample.txt' }, actions: { sum: { argv: ['sha256sum', '{file:in}'], title: '计算摘要' } } },
      },
      confirm: true,
    }),
    results: { report: null },
    body: `const ood = aiws.runtime('ood')
  const dev = aiws.runtime('dev')
  const version = await ood.exec('version')
  const git = await ood.exec('git')
  const login = version.exit_code === 0 ? await ood.exec('login') : { exit_code: -1 }
  const who = login.exit_code === 0 ? (await ood.exec('who')).stdout.trim() : ''
  const repo = login.exit_code === 0 ? await ood.exec('repo', { repo: REPO }) : null
  const state = version.exit_code !== 0 ? '缺工具' : login.exit_code !== 0 ? '未登录' : repo.exit_code !== 0 ? '仓库无权' : '正常'
  await ood.write('out', 'AIWS 跨目标文件\\n' + aiws.request.run_id + '\\n')
  await aiws.copy('ood:out', 'dev:in')
  const [from, to] = [await ood.exec('sum'), await dev.exec('sum')].map((r) => r.stdout.split(' ')[0])
  aiws.result.text('report', ['节点 ' + ood.info.name, '账号 ' + (who || '无'), 'gh 登录退出码 ' + login.exit_code, '状态 ' + state, version.stdout.split('\\n')[0], git.stdout.trim(), '摘要 ' + (from && from === to ? '一致 ' + from : '不一致')].join('\\n\\n'), { title: '报告' })`,
  },
  long: {
    title: '长任务',
    roles: { dev: ['linux'] },
    declare: () => ({
      params: { todo },
      targets: { dev: { title: '开发机', os: ['linux'], files: { log: 'k03/{run_id}.log' }, actions: { work: { argv: ['sh', '-c', 'echo started >> "$1"; sleep 40; cat "$1"', 'work', '{file:log}'], timeout_secs: 600, title: '长任务' } } } },
      ...gate,
    }),
    results: { tasks: ['编号', '状态'] },
    body: `const r = await aiws.runtime('dev').exec('work')
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: '启动 ' + r.stdout.trim().split('\\n').length + ' 次' }], { key: ['编号'], fields: ['编号', '状态'] })`,
  },
  slow: {
    title: '会超时的任务',
    roles: { dev: ['linux'] },
    declare: () => ({ params: { todo }, targets: { dev: { title: '开发机', os: ['linux'], actions: { work: { argv: ['sleep', '300'], timeout_secs: 5, title: '超时' }, never: { argv: ['git', '--version'], title: '不应执行' } } } }, ...gate }),
    results: { tasks: ['编号', '状态'] },
    body: `const dev = aiws.runtime('dev')
  await dev.exec('work')
  await dev.exec('never')
  aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: '完成' }], { key: ['编号'], fields: ['编号', '状态'] })`,
  },
  collect: {
    title: '采集 Issue',
    roles: { ood: ['ood1'] },
    declare: () => ({ targets: { ood: { title: 'OOD1', os: ['linux'], actions: { issues: { argv: ['gh', 'api', 'repos/{repo}/issues?state=open&per_page=100', '--jq', '.[] | select(.pull_request | not) | [.number, .title] | @tsv'], params: { repo: 'github_repo' }, title: '读取 Issue' } } } } }),
    results: { issues: ['来源', '标题', '运行'] },
    body: `const seen = await aiws.runtime('ood').exec('issues', { repo: REPO })
  if (seen.exit_code !== 0) throw Error(seen.stderr)
  const known = new Set(aiws.input('issues').rows().map((row) => row.来源))
  const rows = seen.stdout.trim().split('\\n').filter(Boolean).map((one) => one.split('\\t')).map(([number, title]) => ({ 来源: REPO + '#' + number, 标题: title, 运行: aiws.request.run_id })).filter((row) => !known.has(row.来源))
  aiws.result.rows('issues', 'issues', rows, { key: ['来源'], fields: ['来源', '标题', '运行'] })`,
  },
}

async function upload(actor: Actor, bytes: Buffer): Promise<string> {
  const bucket = `user/aiworkspace/${actor.userId}/assets`
  const key = `${state.workspace_id}/devices-${randomUUID()}`
  const status = await actor.page.evaluate(async ({ url, token, data }) => {
    const put = await fetch(url, { method: 'PUT', headers: { Authorization: `Bearer ${token}` }, body: Uint8Array.from(atob(data), (c) => c.charCodeAt(0)) })
    return put.ok ? '' : put.status + ' ' + (await put.text())
  }, { url: `/bucket/v1/${bucket}/${key}`, token: actor.client.token, data: bytes.toString('base64') })
  expect(status).toBe('')
  return (await actor.client.ok<{ object_id: string }>('asset.import_object', { workspace_id: state.workspace_id, bucket_id: bucket, key })).object_id
}

async function build(owner: Actor) {
  const info = await owner.client.ok<{ workspace_id: string; epoch: string }>('ws.create', { title: `设备宏 ${run}` })
  keep({ workspace_id: info.workspace_id, epoch: info.epoch, rehearsal: config.rehearsal?.note ?? null, started_by: owner.userId })
  const wishes: Json[] = []
  const sha = (value: string) => createHash('sha256').update(value).digest('hex')
  for (const [i, [id, one]] of Object.entries(MACROS).entries()) {
    const declared = one.declare()
    const table = (name: string) => (name === 'issues' ? ISSUES : TASKS)
    const names = [...new Set([...(declared.params?.todo ? ['tasks'] : []), ...Object.keys(one.results).filter((name) => one.results[name])])]
    const manifest = {
      ...declared, confirm: declared.confirm ?? false,
      inputs: Object.fromEntries(names.map((name) => [name, { entity_id: name + '-data', type_id: 'buckyos.table-source', fields: table(name) }])),
      results: Object.fromEntries(Object.entries(one.results).map(([name, fields]) => [name, fields ? { type: 'table_rows', input: name, fields: table(name).filter((f) => fields.includes(f.name)) } : { type: 'richtext' }])),
    }
    const source = `const REPO = ${JSON.stringify(repoPath(config, 'app'))}\nconst DECLARED = ${JSON.stringify({ ...declared, inputs: Object.fromEntries(names.map((name) => [name, table(name).map((f) => f.name)])) })}\nexport default async function main(aiws) {\n  aiws.declare(DECLARED)\n  ${one.body}\n}\n`
    const object = await upload(owner, Buffer.from(source))
    const prompt = one.title
    wishes.push(
      { op: 'entity.create', entity_id: 'macro-' + id, type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'w' + (i + 1), name: one.title, payload: {
        title: one.title, prompt, executor: 'xllm', output_mode: 'overwrite', output: { container_id: 'sf-content', surface_id: 'sf', name: one.title },
        inputs: names.map((name) => ({ name, entity_id: name + '-data', selector: { kind: 'entity' }, version: { mode: 'follow' } })),
        analysis: { schema_version: 'wish.analysis.v3', status: 'ready', prompt, context_prompt: prompt, output_contract: { results: Object.entries(one.results).map(([name, fields]) => (fields ? { name, type: 'table_rows', target: name } : { name, type: 'richtext', title: '报告' })) }, checks: [], blockers: [], warnings: [] },
        program: { language: 'js', api_version: 4, source: object, digest: sha(core().canonical_json(JSON.stringify({ source: sha(source), manifest }))), manifest, produces: Object.keys(one.results), size: Buffer.byteLength(source) } } },
      { op: 'entity.create', entity_id: 'cell-' + id, type_id: 'buckyos.cell', parent_id: 'sf', order_key: 'w' + (i + 1), placement: { x: (i % 3) * 400, y: Math.floor(i / 3) * 360, w: 380, h: 340 }, payload: { view: { type: 'wish' }, source_ref: { entity_id: 'macro-' + id } } },
    )
  }
  const tasks = ['查看状态', '长任务', '断网', '超时', '取消', '撤权', '写回冲突', '观察者'].map((title, i) => ({ record_id: 't' + (i + 1), values: { no: 't' + (i + 1), title, state: '待执行' } }))
  const done = await owner.client.commit(at(), [
    { op: 'entity.create', entity_id: 'sf-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 's', payload: { kind: 'folder', system: 'surface_content', surface_id: 'sf', title: '设备宏' } },
    { op: 'entity.create', entity_id: 'sf', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 's', name: '设备宏', payload: { kind: 'surface', layout: { mode: 'free' }, title: '设备宏', content_folder_id: 'sf-content' } },
    { op: 'entity.create', entity_id: 'tasks-data', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'a', name: '任务', payload: { fields: TASKS } },
    { op: 'entity.create', entity_id: 'issues-data', type_id: 'buckyos.table-source', parent_id: 'data', order_key: 'b', name: 'Issue', payload: { fields: ISSUES } },
    { op: 'table.insert_records', source_id: 'tasks-data', records: tasks },
    ...wishes,
  ] as Json)
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await owner.client.ok('acl.set', { workspace_id: state.workspace_id, changes: [{ subject: config.zone.developer.user, resource: '/', allow: ['read'] }, { subject: config.zone.observer.user, resource: '/', allow: ['read'] }] })
}

const card = (page: Page, id: string) => page.getByTestId('aiws-wish-card-macro-' + id)
const publish = async (owner: Actor, id: string, subjects = [config.zone.developer.user]) => {
  const bindings = Object.fromEntries(Object.entries(MACROS[id].roles).map(([alias, roles]) => [alias, roles.filter((role) => config.devices[role].runtime).map((role) => ({ runtime_id: config.devices[role].runtime, ...(config.devices[role].root ? { root: config.devices[role].root } : {}) }))]))
  const done = await owner.client.ok<Json>('macro.publish', { workspace_id: state.workspace_id, wish_id: 'macro-' + id, bindings, confirm_buckyos: [config.devices.ood1.runtime], open: true, subjects })
  expect(done.release?.state, JSON.stringify(done)).toBe('open')
  keep({ versions: { ...state.versions, ['macro-' + id]: done.release.version } })
}
const task = async (owner: Actor, id: string) => (await rows(owner, 'tasks')).find((row) => row._id === id)
const ask = async (page: Page, macro: string, record?: string) => {
  await expect(card(page, macro).getByTestId('aiws-wish-run')).toHaveAttribute('data-state', 'ready', { timeout: 60_000 })
  await card(page, macro).getByTestId('aiws-wish-run').click()
  await expect(dialog(page)).toBeVisible()
  if (record) await dialog(page).locator('[data-param="todo"]').getByRole('combobox').selectOption(record)
}
const stateOf = async (owner: Actor, macro: string) => (await runsOf(owner, macro)).map((one) => one.state)
const ended = (owner: Actor, macro: string, count: number) => expect.poll(async () => { const all = await stateOf(owner, macro); return all.length === count && all.every((one) => /^(succeeded|failed|cancelled|interrupted)$/.test(one)) }, { timeout: 180_000, intervals: [2000] }).toBe(true)

test.describe.configure({ mode: 'serial' })
acceptance('devices', 'devices-state.json')

test('K01 a member runs git status on the chosen Linux machine', async ({ as }) => {
  const owner = await as('owner')
  await build(owner)
  await open(owner, 'sf')
  await card(owner.page, 'status').getByTestId('aiws-device-open-publish').first().click()
  const bind = owner.page.getByTestId('aiws-device-bind-target')
  for (const role of ['linux', 'spare'] as Role[]) if (config.devices[role].runtime) await bind.locator(`[data-runtime-id="${config.devices[role].runtime}"] input[type="checkbox"]`).first().check()
  await owner.page.getByTestId('aiws-device-add-runner').selectOption(config.zone.developer.user)
  await owner.page.getByTestId('aiws-device-add-runner-ok').click()
  await owner.page.getByTestId('aiws-device-publish').click()
  await expect(card(owner.page, 'status').getByTestId('aiws-device-macro').first()).toHaveAttribute('data-version', '1', { timeout: 60_000 })

  const developer = await as('developer')
  const { page } = developer
  await open(developer, 'sf')
  await ask(page, 'status', 't1')
  const chosen = dialog(page).locator(`[data-runtime-id="${config.devices.linux.runtime}"]`)
  await dialog(page).getByTestId('aiws-device-refresh').click()
  await expect(chosen).toContainText('Linux')
  await expect(chosen.getByTestId('aiws-device-tools')).toContainText('git')
  await dialog(page).getByTestId('aiws-device-cancel').click()
  expect(await runsOf(owner, 'status')).toEqual([])

  power('linux', 'stop')
  try {
    await ask(page, 'status', 't1')
    await chosen.locator('input').check().catch(() => undefined)
    await expect.poll(async () => { await dialog(page).getByTestId('aiws-device-refresh').click({ timeout: 5000 }).catch(() => undefined); return chosen.getAttribute('data-usable') }, { timeout: 120_000, intervals: [3000] }).toBe('false')
    await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
    await dialog(page).getByTestId('aiws-device-cancel').click()
  } finally {
    power('linux', 'start')
  }
  expect(await runsOf(owner, 'status')).toEqual([])

  await ask(page, 'status', 't1')
  await expect.poll(async () => { await dialog(page).getByTestId('aiws-device-refresh').click({ timeout: 5000 }).catch(() => undefined); return chosen.getAttribute('data-usable') }, { timeout: 120_000, intervals: [3000] }).toBe('true')
  await chosen.locator('input').check()
  await confirm(page)
  const last = await lastOf(owner, 'status')
  expect(devicesOf(last).dev.runtime_id).toBe(config.devices.linux.runtime)
  const [step] = started(last, 'status')
  expect(step.exit_code).toBe(0)
  const canvas = page.getByTestId('aiws-canvas-view')
  for (const part of ['设备 ' + devicesOf(last).dev.name, '分支 ' + config.github.repos.app.base, '退出码 0', '输出 ' + step.stdout.trim().split('\n')[0]]) await expect(canvas).toContainText(part)
  expect((await task(owner, 't1')).状态).toBe('完成')
})

test('K02 the node of OOD1 tells a missing login from a repository out of reach, and a file arrives whole', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const { page } = developer
  await publish(owner, 'ood')
  await open(developer, 'sf')
  const report = async (...parts: string[]) => {
    await ask(page, 'ood')
    await confirm(page)
    const last = await lastOf(owner, 'ood')
    expect(devicesOf(last).ood.runtime_id).toBe(config.devices.ood1.runtime)
    const [login] = started(last, 'login')
    expect(login.stdout ?? '').toBe('')
    expect(login.stderr ?? '').toBe('')
    const canvas = page.getByTestId('aiws-canvas-view')
    for (const part of [...parts, '摘要 一致', '节点 ' + devicesOf(last).ood.name]) await expect(canvas).toContainText(part)
    expect(JSON.stringify(last)).not.toMatch(/gh[pousr]_|github_pat_|Token:/)
    return last
  }
  fault('signed-out', 'on')
  try {
    await report('状态 未登录', 'gh 登录退出码 1')
  } finally {
    fault('signed-out', 'off')
  }
  fault('denied', repoPath(config, 'app'), 'on')
  try {
    await report('状态 仓库无权')
  } finally {
    fault('denied', repoPath(config, 'app'), 'off')
  }
  await report('状态 正常')
})

test('K03 who may not run, runs nothing; what runs, runs once', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const observer = await as('observer')
  const { page } = developer
  const { workspace_id } = state
  const prepare = (who: Actor, macro: string, more: Json = {}) => who.client.call<Json>('macro.prepare', { workspace_id, wish_id: 'macro-' + macro, params: { todo: 't8' }, ...more })
  const start = (who: Actor, macro: string, confirm_token: string, params: Json = {}) => who.client.call<Json>('proc.start', { workspace_id, program: 'wish.xllm@1', params: { wish_id: 'macro-' + macro, stage: 'run', execution: { mode: 'delegated', confirm_token }, ...params }, idempotency_key: randomUUID() })
  await open(developer, 'sf')
  await open(observer, 'sf')
  expect((await prepare(developer, 'long')).ok).toBe(false)
  await publish(owner, 'long')
  expect((await prepare(observer, 'long')).ok).toBe(false)
  const good = await prepare(developer, 'long')
  expect(good.confirm_token, JSON.stringify(good)).toBeTruthy()
  expect((await start(observer, 'long', good.confirm_token)).ok).toBe(false)
  expect((await prepare(developer, 'long', { targets: { dev: config.devices.ood1.runtime } })).confirm_token).toBeFalsy()
  await write(owner, 'tasks', 't8', { 标题: '观察者，改过' })
  expect((await start(developer, 'long', good.confirm_token)).ok).toBe(false)
  expect(await runsOf(owner, 'long')).toEqual([])

  await ask(page, 'long', 't2')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').dblclick()
  await expect(progress(page).locator('[data-action="work"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await page.goto('https://' + config.zone.host + '/')
  await page.waitForTimeout(3000)
  await open(developer, 'sf')
  await ended(owner, 'long', 1)
  expect((await task(owner, 't2')).状态).toBe('启动 1 次')

  await ask(page, 'long', 't3')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="work"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await page.context().setOffline(true)
  await page.waitForTimeout(15_000)
  await page.context().setOffline(false)
  await expect(progress(page)).toHaveAttribute('data-state', 'succeeded', { timeout: 180_000 })
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect((await task(owner, 't3')).状态).toBe('启动 1 次')

  await publish(owner, 'slow')
  await ask(page, 'slow', 't4')
  await confirm(page, 'failed')
  const slow = await lastOf(owner, 'slow')
  expect(started(slow, 'work')[0].error?.code).toMatch(/TIME/)
  expect(started(slow, 'never')).toEqual([])
  expect((await task(owner, 't4')).状态).toBe('待执行')

  const count = async () => (await runsOf(owner, 'long')).length
  await ask(page, 'long', 't5')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="work"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-run-cancel').click()
  await settled(page, 'cancelled')
  expect((await task(owner, 't5')).状态).toBe('待执行')

  await ask(page, 'long', 't7')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="work"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await write(owner, 'tasks', 't7', { 状态: '别人写的' })
  await expect(dialog(page).getByTestId('aiws-device-run-rewrite')).toBeVisible({ timeout: 180_000 })
  expect((await task(owner, 't7')).状态).toBe('别人写的')
  await dialog(page).getByTestId('aiws-device-run-overwrite').click()
  await settled(page)
  expect((await task(owner, 't7')).状态).toBe('启动 1 次')
  const conflicted = await lastOf(owner, 'long')
  expect(started(conflicted, 'work')).toHaveLength(1)

  await ask(page, 'long', 't6')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="work"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await owner.client.ok('macro.stop', { workspace_id, wish_id: 'macro-long' })
  await ended(owner, 'long', 5)
  const revoked = await lastOf(owner, 'long')
  expect(revoked.state).not.toBe('succeeded')
  expect((await task(owner, 't6')).状态).toBe('待执行')
  expect(await count()).toBe(5)
  expect((await prepare(developer, 'long')).ok).toBe(false)
})

test('K04 a scheduled collection goes on with the window closed, one run for each round', async ({ as }) => {
  test.setTimeout(2_400_000)
  const owner = await as('owner')
  const { workspace_id } = state
  const every_secs = 300
  const round = every_secs * 1000 + 60_000
  await publish(owner, 'collect', [])
  await owner.client.ok('macro.schedule', { workspace_id, wish_id: 'macro-collect', every_secs })
  await owner.page.goto('https://' + config.zone.host + '/')
  const url = gh.write(repoPath(config, 'app'), ['issue', 'create', '--title', `[${run}] 关窗后新增`], 'K04\n')
  const key = repoPath(config, 'app') + '#' + url.split('/').at(-1)
  const collected = async () => (await rows(owner, 'issues')).filter((row) => row.来源 === key).length
  await expect.poll(collected, { timeout: round, intervals: [10_000] }).toBe(1)
  await owner.client.ok('macro.schedule', { workspace_id, wish_id: 'macro-collect', every_secs })
  await expect.poll(async () => (await runsOf(owner, 'collect')).length, { timeout: 2 * round, intervals: [10_000] }).toBeGreaterThan(2)
  await owner.client.ok('macro.schedule', { workspace_id, wish_id: 'macro-collect', every_secs: null })
  await ended(owner, 'collect', (await runsOf(owner, 'collect')).length)
  const seen = await Promise.all((await runsOf(owner, 'collect')).map((one) => read(owner, one.run_id)))
  expect(seen.every((one) => one.state === 'succeeded' && onSchedule(one) && devicesOf(one).ood.runtime_id === config.devices.ood1.runtime)).toBe(true)
  expect(new Set(seen.map((one) => one.params.request.trigger.schedule)).size).toBe(seen.length)
  expect(await collected()).toBe(1)
  await owner.page.waitForTimeout(round)
  expect(await runsOf(owner, 'collect')).toHaveLength(seen.length)
})
