import { createHash, randomUUID } from 'node:crypto'
import { mkdtempSync, readFileSync, rmSync, writeFileSync } from 'node:fs'
import { tmpdir } from 'node:os'
import { join } from 'node:path'
import { expect, type Page } from '@playwright/test'
import { core } from '../aiworkspace/fixtures'
import { acceptance, at, config, confirm, devicesOf, dialog, fault, gh, grant, keep, lastOf, onSchedule, open, progress, publish as publishMany, read, repoPath, rows, run, runsOf, settled, started, state, test, write, type Actor, type Json } from './aiworkspace.devices.fixtures'

const field = (field_id: string, name: string) => ({ field_id, name, type: 'text' })
const TASKS = [field('no', '编号'), field('title', '标题'), field('state', '状态'), field('note', '备注')]
const ISSUES = [field('key', '来源'), field('title', '标题'), field('run', '运行')]
const todo = { type: 'record', input: 'tasks', show: ['标题', '状态'], title: '任务' }
const gate = { confirm: true, exclusive: 'todo' }

const operation = (id: string) => ({ id, resource: id.startsWith('github.') ? 'github' : 'dev', version: 1, max_calls: 1 })
const verify = ['github.prepare', 'github.bundle', 'coding.verify'].map(operation)
const check = `const branch = RUN + '/check-' + aiws.request.run_id
  const { sha: head } = await aiws.buckyos.command('github.prepare', { resource: 'github', repo: REPO, base: BASE, branch })
  const branches = [{ branch, head }]
  const { sha, artifact } = await aiws.buckyos.command('github.bundle', { resource: 'github', repo: REPO, base: BASE, branches })
  if (head !== sha || artifact.id !== artifact.sha256) throw Error('提交或摘要不一致')
  const checked = await aiws.buckyos.command('coding.verify', { resource: 'dev', repos: [{ name: 'sdk', repo: REPO, base: BASE, sha, branches, artifact }], primary: 'sdk' })
  if (checked.status !== 'passed' || !checked.report.includes(sha)) throw Error(checked.report)`
const complete = `aiws.result.rows('tasks', 'tasks', [{ 编号: aiws.request.params.todo, 状态: '完成' }], { key: ['编号'], fields: ['编号', '状态'] })`
const taskResult = { tasks: ['编号', '状态'] }

const MACROS: Record<string, { title: string; declare: Json; results: Record<string, Json>; body: string }> = {
  status: {
    title: '检查仓库基线',
    declare: { params: { todo }, commands: verify, ...gate },
    results: { ...taskResult, report: null },
    body: `${check}
  ${complete}
  aiws.result.text('report', ['设备 ' + checked.device, '分支 ' + BASE, '提交 ' + sha, '验证 ' + checked.status].join('\\n\\n'), { title: '报告' })`,
  },
  ood: {
    title: '检查 OOD1',
    declare: { commands: [operation('github.status'), ...verify], confirm: true },
    results: { report: null },
    body: `const status = await aiws.buckyos.command('github.status', { resource: 'github', repo: REPO, base: BASE })
  const reason = { no_tools: '缺工具', login: '未登录', account: '账号不可见', hidden: '仓库无权' }
  const lines = ['节点 ' + status.device, '账号 ' + (status.account || '无'), '状态 ' + (reason[status.problem] || '正常')]
  if (!status.problem) {
    ${check}
    if (sha !== status.base_sha) throw Error('基线已变化')
    lines.push('摘要 一致 ' + artifact.sha256, checked.report)
  }
  aiws.result.text('report', lines.join('\\n\\n'), { title: '报告' })`,
  },
  long: {
    title: '长任务',
    declare: { params: { todo }, commands: verify, ...gate },
    results: taskResult,
    body: `${check}
  ${complete}`,
  },
  slow: {
    title: '会超时的任务',
    declare: { params: { todo }, commands: [...verify, operation('github.status')], ...gate },
    results: taskResult,
    body: `${check}
  await aiws.buckyos.command('github.status', { resource: 'github', repo: REPO, base: BASE })
  ${complete}`,
  },
  collect: {
    title: '采集 Issue',
    declare: { commands: [operation('github.issues')] },
    results: { issues: ['来源', '标题', '运行'] },
    body: `const seen = await aiws.buckyos.command('github.issues', { resource: 'github', repo: REPO })
  const known = new Set(aiws.input('issues').rows().map((row) => row.来源))
  const rows = seen.items.filter((one) => !one.pull && one.state === 'open').map(({number, title}) => ({ 来源: REPO + '#' + number, 标题: title, 运行: aiws.request.run_id })).filter((row) => !known.has(row.来源))
  aiws.result.rows('issues', 'issues', rows, { key: ['来源'], fields: ['来源', '标题', '运行'] })`,
  },
}

function delayVerification(kind: 'long' | 'slow', seconds: number) {
  const branch = run + '/k03-' + kind
  const repo = repoPath(config, 'sdk')
  const dir = mkdtempSync(join(tmpdir(), 'aiws-k03-'))
  try {
    gh.clone(repo, dir)
    const base = 'origin/' + config.github.repos.sdk.base
    const existing = gh.git(dir, ['for-each-ref', '--format=%(objectname)', 'refs/remotes/origin/' + branch])
    const script = '.aiws/verify.sh'
    if (existing) {
      expect(gh.git(dir, ['rev-parse', existing + '^'])).toBe(gh.git(dir, ['rev-parse', base]))
      expect(gh.git(dir, ['diff', '--name-only', base, existing])).toBe(script)
      expect(gh.git(dir, ['show', existing + ':' + script])).toBe('sleep ' + seconds + '\n' + gh.git(dir, ['show', base + ':' + script]))
      keep({ [kind + '_sha']: existing })
      return
    }
    gh.git(dir, ['checkout', '--quiet', '-b', branch, base])
    const path = join(dir, script)
    writeFileSync(path, 'sleep ' + seconds + '\n' + readFileSync(path, 'utf8'))
    gh.git(dir, ['add', '.aiws/verify.sh'])
    gh.git(dir, ['-c', 'user.name=K03', '-c', 'user.email=k03@example.invalid', 'commit', '-m', 'Delay verification for ' + run])
    gh.push(repo, dir, branch)
    keep({ [kind + '_sha']: gh.git(dir, ['rev-parse', 'HEAD']).trim() })
  } finally {
    rmSync(dir, { recursive: true, force: true })
  }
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
  const info = await owner.client.info({ workspace_id: config.workspaces.devices, epoch: '' })
  keep({ workspace_id: config.workspaces.devices, epoch: info.epoch, rehearsal: config.rehearsal?.note ?? null, started_by: owner.userId })
  const wishes: Json[] = []
  const sha = (value: string) => createHash('sha256').update(value).digest('hex')
  for (const [i, [id, one]] of Object.entries(MACROS).entries()) {
    const declared = one.declare
    const alias = id === 'collect' ? 'app' : 'sdk'
    const base = ['long', 'slow'].includes(id) ? run + '/k03-' + id : config.github.repos[alias].base
    const table = (name: string) => (name === 'issues' ? ISSUES : TASKS)
    const names = [...new Set([...(declared.params?.todo ? ['tasks'] : []), ...Object.keys(one.results).filter((name) => one.results[name])])]
    const manifest = {
      ...declared, confirm: declared.confirm ?? false,
      inputs: Object.fromEntries(names.map((name) => [name, { entity_id: name + '-data', type_id: 'buckyos.table-source', fields: table(name) }])),
      results: Object.fromEntries(Object.entries(one.results).map(([name, fields]) => [name, fields ? { type: 'table_rows', input: name, fields: table(name).filter((f) => fields.includes(f.name)) } : { type: 'richtext' }])),
    }
    const source = `const RUN = ${JSON.stringify(run)}\nconst REPO = ${JSON.stringify(repoPath(config, alias))}\nconst BASE = ${JSON.stringify(base)}\nconst DECLARED = ${JSON.stringify({ ...declared, inputs: Object.fromEntries(names.map((name) => [name, table(name).map((f) => f.name)])) })}\nexport default async function main(aiws) {\n  aiws.declare(DECLARED)\n  ${one.body}\n}\n`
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
  // Results are keyed by 编号 = the selected record ID. Editing the selected row
  // itself would revoke the confirmation before the command finishes.
  tasks.find((row) => row.record_id === 't7')!.values.no = 't7-input'
  tasks.push({ record_id: 't7-out', values: { no: 't7', title: '写回冲突结果', state: '待执行' } })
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
const publish = (owner: Actor, id: string, subjects = [config.zone.developer.user]) => publishMany(owner, [id], subjects)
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

test('K01 a member verifies the repository baseline on the approved Linux machine', async ({ as }) => {
  const owner = await as('owner')
  await build(owner)
  await grant(owner)
  await open(owner, 'sf')
  await card(owner.page, 'status').getByTestId('aiws-wish-tab-macro').click()
  await card(owner.page, 'status').getByTestId('aiws-device-open-publish').first().click()
  await expect(owner.page.locator('[data-kind="device-publish"] [data-command="coding.verify"]')).toContainText(config.devices.linux.runtime)
  await owner.page.getByTestId('aiws-device-add-runner').selectOption(config.zone.developer.user)
  await owner.page.getByTestId('aiws-device-add-runner-ok').click()
  await owner.page.getByTestId('aiws-device-publish').click()
  await expect(owner.page.locator('[data-kind="device-publish"]')).toHaveCount(0)
  await card(owner.page, 'status').getByTestId('aiws-wish-tab-macro').click()
  await expect(card(owner.page, 'status').getByTestId('aiws-device-macro').first()).toHaveAttribute('data-version', '1', { timeout: 60_000 })

  const developer = await as('developer')
  const { page } = developer
  await open(developer, 'sf')
  await ask(page, 'status', 't1')
  await expect(dialog(page).locator('[data-command="coding.verify"][data-resource="dev"]')).toBeVisible()
  await expect(dialog(page)).not.toContainText(config.devices.linux.runtime)
  await dialog(page).getByTestId('aiws-device-cancel').click()
  expect(await runsOf(owner, 'status')).toEqual([])

  await ask(page, 'status', 't1')
  await confirm(page)
  const last = await lastOf(owner, 'status')
  expect(devicesOf(last).dev.runtime_id).toBe(config.devices.linux.runtime)
  const [step] = started(last, 'coding.verify')
  expect(step.state).toBe('done')
  expect(step.error).toBeFalsy()
  const canvas = page.getByTestId('aiws-canvas-view')
  for (const part of ['设备 ' + step.device, '分支 ' + config.github.repos.sdk.base, '验证 passed', /提交 [a-f0-9]{40}/]) await expect(canvas).toContainText(part)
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
    expect(devicesOf(last).github.runtime_id).toBe(config.devices.ood1.runtime)
    const [login] = started(last, 'github.status')
    expect(login.error).toBeFalsy()
    expect(started(last, 'coding.verify')).toHaveLength(parts.includes('状态 正常') ? 1 : 0)
    const canvas = page.getByTestId('aiws-canvas-view')
    for (const part of [...parts, '节点 ' + devicesOf(last).github.name]) await expect(canvas).toContainText(part)
    expect(JSON.stringify(last)).not.toMatch(/gh[pousr]_|github_pat_|Token:/)
    return last
  }
  fault('signed-out', 'on')
  try {
    await report('状态 未登录', '账号 无')
  } finally {
    fault('signed-out', 'off')
  }
  fault('denied', repoPath(config, 'sdk'), 'on')
  try {
    await report('状态 仓库无权')
  } finally {
    fault('denied', repoPath(config, 'sdk'), 'off')
  }
  await report('状态 正常', '摘要 一致')
})

test('K03 who may not run, runs nothing; what runs, runs once', async ({ as }) => {
  const owner = await as('owner')
  const developer = await as('developer')
  const observer = await as('observer')
  const { page } = developer
  const { workspace_id } = state
  test.setTimeout(8_000_000)
  delayVerification('long', 40)
  delayVerification('slow', 3700)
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
  await expect(progress(page).locator('[data-action="coding.verify"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await page.goto('https://' + config.zone.host + '/')
  await page.waitForTimeout(3000)
  await open(developer, 'sf')
  await ended(owner, 'long', 1)
  expect((await task(owner, 't2')).状态).toBe('完成')
  expect(started(await lastOf(owner, 'long'), 'coding.verify')).toHaveLength(1)

  await ask(page, 'long', 't3')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="coding.verify"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await page.context().setOffline(true)
  await page.waitForTimeout(15_000)
  await page.context().setOffline(false)
  await expect(progress(page)).toHaveAttribute('data-state', 'succeeded', { timeout: 180_000 })
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect((await task(owner, 't3')).状态).toBe('完成')
  expect(started(await lastOf(owner, 'long'), 'coding.verify')).toHaveLength(1)

  await publish(owner, 'slow')
  await ask(page, 'slow', 't4')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page)).toHaveAttribute('data-state', /^(failed|interrupted)$/, { timeout: 3_900_000 })
  const slow = await lastOf(owner, 'slow')
  const [timed] = started(slow, 'coding.verify')
  expect(timed.error?.code ?? slow.error?.sub_code).toMatch(/TIME|INTERRUPT|UNKNOWN/)
  expect(started(slow, 'github.status')).toEqual([])
  if (slow.state === 'interrupted') await dialog(page).getByTestId('aiws-device-run-abandon').click()
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect((await task(owner, 't4')).状态).toBe('待执行')

  const count = async () => (await runsOf(owner, 'long')).length
  await ask(page, 'long', 't5')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="coding.verify"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-run-cancel').click()
  await settled(page, 'cancelled')
  expect((await task(owner, 't5')).状态).toBe('待执行')

  await ask(page, 'long', 't7')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="coding.verify"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  await write(owner, 'tasks', 't7-out', { 状态: '别人写的' })
  await expect(dialog(page).getByTestId('aiws-device-run-rewrite')).toBeVisible({ timeout: 180_000 })
  expect((await task(owner, 't7-out')).状态).toBe('别人写的')
  const beforeRetry = await lastOf(owner, 'long')
  expect(beforeRetry.retry_write).toBe(true)
  await dialog(page).getByTestId('aiws-device-run-overwrite').click()
  await settled(page)
  expect((await task(owner, 't7-out')).状态).toBe('完成')
  const conflicted = await lastOf(owner, 'long')
  expect(conflicted.run_id).toBe(beforeRetry.run_id)
  expect(started(conflicted, 'coding.verify')).toHaveLength(1)
  expect(started(conflicted, 'coding.verify')[0].op_id).toBe(started(beforeRetry, 'coding.verify')[0].op_id)

  await ask(page, 'long', 't6')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled({ timeout: 60_000 })
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(progress(page).locator('[data-action="coding.verify"]')).toHaveAttribute('data-state', 'running', { timeout: 60_000 })
  const data = await owner.client.ok<Json>('macro.commands', { workspace_id })
  const grants = data.grants.filter((one: Json) => one.id !== 'coding.verify')
  const revokedGrants = await owner.client.ok<Json>('macro.grant', { workspace_id, grants, revision: data.revision })
  keep({ approvals: [...state.approvals, { at: new Date().toISOString(), revision: revokedGrants.revision, before: data.grants, after: revokedGrants.grants }] })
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
  let key = ''
  const collected = async () => (await rows(owner, 'issues')).filter((row) => row.来源 === key).length
  try {
    await owner.page.goto('https://' + config.zone.host + '/')
    const repo = repoPath(config, 'app')
    const title = `[${run}] 关窗后新增`
    const url = gh.issues(repo).find((one) => one.title === title)?.url ?? gh.write(repo, ['issue', 'create', '--title', title], 'K04\n')
    key = repo + '#' + url.split('/').at(-1)
    await expect.poll(collected, { timeout: round, intervals: [10_000] }).toBe(1)
    await owner.client.ok('macro.schedule', { workspace_id, wish_id: 'macro-collect', every_secs })
    await expect.poll(async () => (await runsOf(owner, 'collect')).length, { timeout: 2 * round, intervals: [10_000] }).toBeGreaterThan(2)
  } finally {
    await owner.client.ok('macro.schedule', { workspace_id, wish_id: 'macro-collect', every_secs: null })
  }
  await ended(owner, 'collect', (await runsOf(owner, 'collect')).length)
  const seen = await Promise.all((await runsOf(owner, 'collect')).map((one) => read(owner, one.run_id)))
  expect(seen.every((one) => one.state === 'succeeded' && onSchedule(one) && devicesOf(one).github.runtime_id === config.devices.ood1.runtime)).toBe(true)
  expect(new Set(seen.map((one) => one.params.request.trigger.schedule)).size).toBe(seen.length)
  expect(await collected()).toBe(1)
  await owner.page.waitForTimeout(round)
  expect(await runsOf(owner, 'collect')).toHaveLength(seen.length)
})
