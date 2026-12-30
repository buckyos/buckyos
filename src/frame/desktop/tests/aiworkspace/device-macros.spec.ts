import type { Page } from '@playwright/test'
import { CommandAgent } from './commandAgent'
import { expect, mainMenu, openCanvas, openWorkspacePage, setCanvasMode, test } from './fixtures'
import { ALICE, BOB, buttonPage, programFor, publish, runs, stateOf, system, task, workspace } from './commandMacros'

const card = (page: Page) => page.getByTestId('aiws-wish-card-w')
const dialog = (page: Page) => page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-run"]')

async function shot(page: Page, name: string) {
  if (process.env.AIWS_SHOTS) await page.screenshot({ path: `${process.env.AIWS_SHOTS}/${name}.png` })
}

let agent: CommandAgent
test.beforeEach(async ({ api }) => { agent = await new CommandAgent(api).listen() })
test.afterEach(async () => { await agent.close() })

test('the owner approves a command, tries the draft without writing anything, then opens it to one member', async ({ page, api }) => {
  const ws = await workspace(api, `device publish ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  const section = card(page).getByTestId('aiws-device-macro')
  await expect(section).toHaveAttribute('data-runner', 'owner')
  await expect(section).toHaveAttribute('data-version', '')
  await section.getByTestId('aiws-device-open-publish').click()
  const form = page.locator('[data-testid="aiws-wish-dialog"][data-kind="device-publish"]')
  await expect(form.getByTestId('aiws-device-publish')).toBeDisabled()
  await form.getByTestId('aiws-open-grants').click()
  const grant = page.getByTestId('aiws-grant')
  await expect(grant).toContainText('system.info')
  await grant.getByRole('checkbox').check()
  await expect(grant.getByTestId('aiws-grant-calls')).toHaveValue('1')
  await expect(grant.getByTestId('aiws-grant-schedule')).not.toBeChecked()
  await page.getByTestId('aiws-grants-save').click()
  await expect(form.getByTestId('aiws-device-publish')).toBeEnabled()
  await shot(page, 'publish')
  await form.getByTestId('aiws-device-trial').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  await expect(dialog(page).getByTestId('aiws-device-trial-results')).toContainText('完成')
  expect(await stateOf(api, ws, 't1')).toBe('待开发')
  await dialog(page).getByTestId('aiws-device-run-done').click()

  await form.getByTestId('aiws-device-add-runner').selectOption('bob')
  await form.getByTestId('aiws-device-add-runner-ok').click()
  await expect(form.locator('[data-testid="aiws-device-runner"][data-subject="bob"]')).toBeVisible()
  await form.getByTestId('aiws-device-publish').click()
  await expect(form).toHaveCount(0)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await expect(section).toHaveAttribute('data-version', /\d+/)
  await expect(section.getByTestId('aiws-device-runners')).toContainText('bob')
  const got = await api.rpc(ALICE, 'macro.get', { workspace_id: ws.workspace_id, wish_id: 'w' })
  expect(got.runners).toEqual(['bob'])
  expect(got.release.state).toBe('open')
})

test('workspace settings aggregate commands, preserve other grants and let only the owner change the scope', async ({ page, api }) => {
  const ws = await workspace(api, `command grants ${Date.now()}`)
  const { workspace_id } = ws
  await publish(api, ws)
  const { content } = await api.rpc(ALICE, 'doc.read', { workspace_id, entity_id: 'w' })
  const { title, prompt, executor, output_mode, output, inputs, analysis } = content.payload
  const program = await programFor(api, workspace_id, true, [system, task])
  const done = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'w2', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'x', name: '转码进度', payload: { title, prompt, executor, output_mode, output, inputs, analysis, program } }])
  expect(done.status, JSON.stringify(done)).toBe('accepted')
  await openCanvas(page, ALICE, workspace_id)
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-commands')
  const shared = page.locator('[data-testid="aiws-grant"][data-command="system.info"]')
  await expect(shared.locator('[data-wish-id]')).toHaveCount(2)
  await expect(shared.locator('[data-execution="service"]')).toBeVisible()
  const media = page.locator('[data-testid="aiws-grant"][data-command="task.get"]')
  await media.getByRole('checkbox').check()
  await media.locator('[data-field="task_id"]').fill('transcode-1')
  await media.locator('[data-field="children"]').fill('part-1\npart-2')
  await page.getByTestId('aiws-grants-save').click()
  await expect(media).toHaveCount(0)
  const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(saved.grants).toHaveLength(2)
  expect(saved.grants).toContainEqual(expect.objectContaining({ ...task, binding: { task_id: 'transcode-1', children: ['part-1', 'part-2'] } }))
  expect((await api.rpc(BOB, 'macro.grant', { workspace_id, revision: saved.revision, grants: [] })).error.sub_code).toBe('OWNER_ONLY')
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id })).revision).toBe(saved.revision)
  expect(agent.starts).toHaveLength(0)
})

test('a device grant requires valid structured arguments and a fresh account confirmation after edits', async ({ page, api }) => {
  const run = { id: 'external.run', version: 1, resource: 'dev', max_calls: 1 }
  const { workspace_id } = await workspace(api, `external grant ${Date.now()}`, false, run, { task: 'check' })
  await openCanvas(page, ALICE, workspace_id)
  await mainMenu(page, 'aiws-menu-workspace', 'aiws-menu-commands')
  const grant = page.locator('[data-testid="aiws-grant"][data-command="external.run"]')
  await expect(grant.locator('[data-execution="device"]')).toBeVisible()
  await grant.getByRole('checkbox').check()
  const field = (key: string) => grant.locator(`[data-field="${key}"]`)
  const argv = ['check', { param: 'task', type: 'id' }]
  const binding = {
    account: 'builder', uid: 1001, runtime_id: 'dev', profile_id: 'exec-dev', executor_id: 'dev-01',
    root: '/home/builder', cwd: 'work', program: '/opt/check', argv, env: { LANG: 'C' }, timeout_ms: 30000, max_output_bytes: 4096,
  }
  for (const [key, value] of Object.entries(binding)) {
    await field(key).fill(typeof value === 'string' ? value : JSON.stringify(value))
  }
  const confirm = grant.getByTestId('aiws-confirm-device')
  await confirm.check()
  await field('argv').fill('{')
  await expect(confirm).not.toBeChecked()
  expect(await field('argv').evaluate((e: HTMLTextAreaElement) => e.checkValidity())).toBe(false)
  await field('argv').fill(JSON.stringify(argv))
  await confirm.check()
  await page.getByTestId('aiws-grants-save').click()
  await expect(grant).toHaveCount(0)
  const saved = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect(saved.grants).toEqual([expect.objectContaining({ ...run, binding })])
  expect(agent.starts).toHaveLength(0)
})

test('one entry, two approved devices: the run dialog offers them by name and system, the run stays on the one chosen, its details show the command as it was executed', async ({ page, api }) => {
  const on = (resource: string) => ({ id: 'external.run', version: 1, resource, max_calls: 1 })
  const extra = { runtime: { type: 'resource', command: 'external.run', title: 'Runtime' } }
  const { workspace_id } = await workspace(api, `two devices ${Date.now()}`, true, on('linux'), {}, extra)
  const ws = await api.rpc(ALICE, 'ws.get_info', { workspace_id }) as { workspace_id: string; epoch: string }
  const wish = await api.read(ALICE, workspace_id, 'w')
  const program = await programFor(api, workspace_id, true, [on('linux'), on('windows')], {}, extra)
  const changed = await api.commit(ALICE, { workspace_id, epoch: ws.epoch }, [{ op: 'entity.set_keys', entity_id: 'w', keys: [{ key: 'program', value: program, expect: { rev: wish.content.key_revs.program } }] }])
  expect(changed.status, JSON.stringify(changed)).toBe('accepted')
  const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const binding = (os: string, name: string) => ({
    account: 'builder', runtime_id: os, profile_id: `exec-${os}`, executor_id: `${os}-01`, os, name, root: os === 'windows' ? 'C:/work' : '/home/builder', cwd: '.', program: '/opt/check',
    argv: ['run', { param: 'task', type: 'id' }, '--from=https://user:pw@example.test/x'], env: {}, timeout_ms: 30000, max_output_bytes: 4096,
  })
  const grants = [{ ...on('linux'), binding: binding('linux', '开发机') }, { ...on('windows'), binding: binding('windows', '测试机') }].map((g) => ({ ...g, agent: settings.agents[0].agent_id, schedule: false }))
  const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: settings.revision })
  expect(saved.ok, JSON.stringify(saved)).toBe(true)
  const published = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: 'w', open: true, subjects: ['bob'] })
  expect(published.release?.state, JSON.stringify(published)).toBe('open')
  agent.fixture = { id: 'external.run', resource: 'windows', args: { task: 't1' }, denied: { id: 'external.run', resource: 'linux', args: { task: 't1' } }, result: {
    state: 'exited', exit_code: 0, signal: null, stdout: 'done', stderr: '', stdout_truncated: false, stderr_truncated: false, truncated: false, duration_ms: 12,
  } }
  await openCanvas(page, ALICE, workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).locator('[data-param="todo"]').getByRole('combobox').selectOption('t1')
  const runtime = dialog(page).locator('[data-param="runtime"]').getByRole('combobox')
  await expect(runtime.locator('option')).toHaveText(['请选择……', '开发机 · Linux', '测试机 · Windows'])
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await runtime.selectOption('windows')
  // before it starts: the approved command of the device chosen, with what is filled in named
  const commands = dialog(page).getByTestId('aiws-device-commands').locator('li')
  await expect(commands).toHaveCount(1)
  await expect(commands).toHaveAttribute('data-resource', 'windows')
  await expect(commands.getByTestId('aiws-device-command-template')).toContainText('/opt/check run <task>')
  await expect(dialog(page).getByTestId('aiws-device-preview-note')).toBeVisible()
  await shot(page, 'two-devices')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  // the receipt: what was executed, on which device, without the credentials
  const step = progress.getByTestId('aiws-device-step')
  await expect(step).toHaveCount(1)
  await expect(step).toContainText('测试机')
  await step.locator('summary').click()
  await expect(step.getByTestId('aiws-device-step-command')).toHaveText('/opt/check run t1 --from=https://[redacted]@example.test/x')
  // a member who may run it sees that it ran, not the command or its output
  const ran = (await api.rpc(BOB, 'proc.list', { workspace_id, wish_id: 'w', limit: 5 })).runs?.[0]?.run_id as string
  const seen = ran ? await api.rpc(BOB, 'proc.get', { workspace_id, run_id: ran }) : null
  expect(seen?.steps?.[0]?.command).toBeUndefined()
  expect(seen?.steps?.[0]?.stdout).toBeUndefined()
})

test('the owner sees both process streams and their own limits after a nonzero exit', async ({ page, api }) => {
  const run = { id: 'external.run', version: 1, resource: 'project', max_calls: 1 }
  const { workspace_id } = await workspace(api, `external process ${Date.now()}`, true, run)
  const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const binding = {
    account: 'builder', uid: 1001, runtime_id: 'dev', profile_id: 'exec-dev', executor_id: 'dev-01',
    root: '/home/builder', cwd: 'work', program: '/opt/check', argv: [], env: {}, timeout_ms: 30000, max_output_bytes: 12,
  }
  const grants = [{ ...run, binding, agent: settings.agents[0].agent_id, schedule: false }]
  const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: settings.revision })
  expect(saved.ok, JSON.stringify(saved)).toBe(true)
  const published = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: 'w', open: true, subjects: ['bob'] })
  expect(published.release?.state, JSON.stringify(published)).toBe('open')
  agent.fixture = { id: run.id, args: {}, result: {
    state: 'exited', exit_code: 17, signal: null, stdout: 'ok', stderr: 'error detail',
    stdout_truncated: false, stderr_truncated: true, truncated: true, duration_ms: 424,
  } }
  await openCanvas(page, ALICE, workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  const step = progress.getByTestId('aiws-device-step')
  await expect(step).toHaveAttribute('data-state', 'done')
  await expect(step).toContainText('进程已退出')
  await expect(step).toContainText('退出码 17')
  await expect(step).toContainText('test-store')
  expect(agent.commands).toHaveLength(1)
  await expect(step).toContainText(agent.commands[0])
  await step.locator('summary').click()
  await expect(step.locator('[data-stream="stdout"]')).toHaveText('ok')
  await expect(step.locator('[data-stream="stderr"]')).toHaveText('error detail')
  await expect(step.locator('details .aiws-warning')).toHaveCount(1)
  await expect(step.locator('details div').filter({ hasText: 'stderr' })).toContainText('已截到上限')
  const member = await api.rpc(BOB, 'proc.get', { workspace_id, run_id: await progress.getAttribute('data-run-id') })
  expect(JSON.stringify(member)).not.toContain('error detail')
  expect(JSON.stringify(member)).not.toContain('test-store')
})

test('C04 one member may verify a shared project but only the delivery macro may write to it', async ({ api }) => {
  test.slow()
  const repo = 'acme/releases'
  const verify = { id: 'github.snapshot', version: 1, resource: 'project', max_calls: 1 }
  const deliver = { ...verify, id: 'github.issue' }
  const check = { repo, base: 'main' }
  const issue = { repo, title: 'Release', body: 'Verified', key: 'release-1', links: [] }
  const binding = { runtime_id: 'rt_test', profile_id: 'test', executor_id: 'executor-test', account: 'worker', isolated: false, repos: [repo] }
  const ws = await workspace(api, `permissions ${Date.now()}`, true, verify, check)
  const other = await workspace(api, `independent ${Date.now()}`, true, verify, check)
  const { workspace_id } = ws
  const { content } = await api.rpc(ALICE, 'doc.read', { workspace_id, entity_id: 'w' })
  const { prompt, executor, output_mode, output, inputs, analysis } = content.payload
  const program = await programFor(api, workspace_id, true, [deliver], issue)
  const created = await api.commit(ALICE, ws, [{ op: 'entity.create', entity_id: 'delivery', type_id: 'buckyos.wish', parent_id: 'sf-content', order_key: 'z', name: '交付', payload: { title: '交付', prompt, executor, output_mode, output, inputs, analysis, program } }])
  expect(created.status, JSON.stringify(created)).toBe('accepted')

  const approve = async (workspace_id: string, commands: typeof verify[]) => {
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    const grants = commands.map((need) => ({ ...need, binding, agent: settings.agents[0].agent_id, schedule: false }))
    const saved = await api.rpc(ALICE, 'macro.grant', { workspace_id, grants, revision: settings.revision })
    expect(saved.ok, JSON.stringify(saved)).toBe(true)
  }
  const open = async (workspace_id: string, wish_id: string, subjects: string[]) => {
    const saved = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id, open: true, subjects })
    expect(saved.release?.state, JSON.stringify(saved)).toBe('open')
  }
  await approve(workspace_id, [verify, deliver])
  await approve(other.workspace_id, [verify])
  await open(workspace_id, 'w', ['bob'])
  await open(workspace_id, 'delivery', [])
  await open(other.workspace_id, 'w', ['bob'])
  const prepare = (token: string, workspace_id: string, wish_id: string) => api.rpc(token, 'macro.prepare', { workspace_id, wish_id, params: { todo: 't1' } })
  expect((await prepare(BOB, workspace_id, 'delivery')).error.sub_code).toBe('NOT_RUNNER')
  expect(agent.starts).toHaveLength(0)

  const run = async (token: string, workspace_id: string, wish_id: string) => {
    const preview = await prepare(token, workspace_id, wish_id)
    expect(preview.ready, JSON.stringify(preview)).toBe(true)
    const write = wish_id === 'delivery'
    agent.fixture = write
      ? { id: deliver.id, args: issue, result: { number: 1, html_url: 'https://github.com/acme/releases/issues/1' } }
      : { id: verify.id, args: check, result: { sha: 'a'.repeat(40), tree: [], readme: '' }, denied: { id: deliver.id, args: issue } }
    const started = await api.rpc(token, 'proc.start', { workspace_id, program: 'wish.xllm@1', params: { wish_id, stage: 'run', execution: { mode: 'delegated', confirm_token: preview.confirm_token } }, idempotency_key: 'c04-' + wish_id })
    expect(started.run_id, JSON.stringify(started)).toBeTruthy()
    const inspect = () => api.rpc(ALICE, 'proc.get', { workspace_id, run_id: started.run_id })
    await expect.poll(async () => (await inspect()).state, { timeout: 30_000 }).toMatch(/^(succeeded|failed|interrupted)$/)
    const finished = await inspect()
    expect(finished.state, JSON.stringify(finished.error)).toBe('succeeded')
    expect(finished.steps).toEqual([expect.objectContaining({ action: write ? deliver.id : verify.id, state: 'done', target: 'project' })])
  }
  await run(BOB, workspace_id, 'w')
  expect(agent.denials).toEqual(['COMMAND_DENIED'])
  expect(agent.commands).toHaveLength(1)
  await run(ALICE, workspace_id, 'delivery')
  expect(agent.commands).toHaveLength(2)
  await approve(workspace_id, [verify])
  expect((await prepare(ALICE, workspace_id, 'delivery')).error.sub_code).toBe('GRANT_REVOKED')
  expect((await prepare(BOB, workspace_id, 'w')).ready).toBe(true)
  await approve(workspace_id, [])
  expect((await prepare(BOB, workspace_id, 'w')).error.sub_code).toBe('GRANT_REVOKED')
  expect(agent.starts).toHaveLength(2)
  expect(agent.commands).toHaveLength(2)
  await run(BOB, other.workspace_id, 'w')
  expect(agent.starts).toHaveLength(3)
  expect(agent.commands).toHaveLength(3)
  expect(agent.denials).toEqual(['COMMAND_DENIED', 'COMMAND_DENIED'])
})

test('a clone and an imported template keep requests without grants or published releases', async ({ api }) => {
  test.slow()
  const ws = await workspace(api, `command copy ${Date.now()}`)
  await publish(api, ws)
  const copy = await api.rpc(ALICE, 'ws.clone', { workspace_id: ws.workspace_id })
  expect(copy.ok, JSON.stringify(copy)).toBe(true)
  const installed = await api.rpc(ALICE, 'ext.install', {
    from: { workspace_id: ws.workspace_id, templates: [{ surfaces: ['sf'], data: ['tasks'], template: { id: 'commands', title: 'Commands' } }] },
    package: { name: `commands-${Date.now()}`, version: '1.0.0' }, mode: 'dev',
  })
  expect(installed.ok, JSON.stringify(installed)).toBe(true)
  const imported = await api.rpc(ALICE, 'ext.create_from_template', { pkg_id: installed.pkg_id, template_id: 'commands', title: `copy ${Date.now()}` })
  expect(imported.ok, JSON.stringify(imported)).toBe(true)
  for (const { workspace_id } of [copy, imported]) {
    const settings = await api.rpc(ALICE, 'macro.commands', { workspace_id })
    expect(settings.ok, JSON.stringify(settings)).toBe(true)
    expect(settings.grants).toEqual([])
    expect(settings.macros).toHaveLength(1)
    const [macro] = settings.macros
    expect(macro.draft.missing).toEqual([system])
    expect(macro.release).toBeFalsy()
    const blocked = await api.rpc(ALICE, 'macro.publish', { workspace_id, wish_id: macro.wish_id, subjects: [], open: true })
    expect(blocked.error.sub_code).toBe('COMMAND_DENIED')
  }
  expect((await api.rpc(ALICE, 'macro.commands', { workspace_id: ws.workspace_id })).grants).toHaveLength(1)
  expect(agent.starts).toEqual([])
  expect(agent.commands).toEqual([])
})

test('a member who may only read and run sees only the granted operation, confirms, and gets the result back', async ({ page, api }) => {
  const ws = await workspace(api, `device run ${Date.now()}`)
  await publish(api, ws)
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await expect(dialog(page)).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-release')).toContainText('1')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  const commands = dialog(page).getByTestId('aiws-device-commands')
  await expect(commands).toContainText('system.info v1')
  await expect(commands).toContainText('zone')
  await expect(dialog(page)).not.toContainText('executor.exec')
  agent.hold = true
  await shot(page, 'confirm')
  await dialog(page).getByTestId('aiws-device-confirm').dblclick()
  const progress = dialog(page).getByTestId('aiws-device-run')
  await expect(progress.getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await shot(page, 'running')
  agent.release()
  await expect(progress).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  await expect(progress.getByTestId('aiws-device-step')).toContainText('system.info')
  await dialog(page).getByTestId('aiws-device-run-done').click()
  expect(await stateOf(api, ws, 't1')).toBe('完成')
  expect(agent.commands).toHaveLength(1)
  expect(await runs(api, ws)).toBe(1)
  await expect(page.getByTestId('aiws-canvas-view')).toContainText('0.7.101')
  await shot(page, 'result')
})

test('a flow page button respects run permissions and waits for confirmation of a background macro', async ({ page, api }) => {
  const ws = await workspace(api, `button permissions ${Date.now()}`)
  const placed = await api.commit(ALICE, ws, [
    { op: 'entity.create', entity_id: 'flow-content', type_id: 'buckyos.container', parent_id: 'canvas-content', order_key: 't', payload: { kind: 'folder', system: 'surface_content', surface_id: 'flow', title: '操作' } },
    { op: 'entity.create', entity_id: 'flow', type_id: 'buckyos.container', parent_id: 'surfaces', order_key: 't', name: '操作', payload: { kind: 'surface', layout: { mode: 'flow' }, title: '操作', content_folder_id: 'flow-content' } },
    { op: 'entity.create', entity_id: 'run-w', type_id: 'buckyos.cell', parent_id: 'flow', order_key: 'a', payload: { view: { type: 'button' }, on: { click: { kind: 'wish', wish_id: 'w' } } } },
  ])
  expect(placed.status, JSON.stringify(placed)).toBe('accepted')
  await openWorkspacePage(page, BOB, ws.workspace_id, 'flow')
  const runMode = page.getByTestId('aiws-run-toggle')
  await runMode.click()
  await expect(runMode).toHaveAttribute('data-interactive', 'true')
  const button = page.getByTestId('aiws-macro-button')
  await expect(button).toHaveText('查看状态')
  await expect(button).toHaveAttribute('title', /没有运行这个宏的权限/)
  await expect(button).toBeDisabled()
  await publish(api, ws)
  await page.reload()
  await runMode.click()
  await expect(button).toBeEnabled()
  await button.press('Enter')
  await expect(dialog(page)).toBeVisible()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  expect(await runs(api, ws)).toBe(0)
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  expect(await runs(api, ws)).toBe(1)
  expect(agent.commands).toHaveLength(1)
})

test('an older Agent rejecting macro.start shows one upgrade hint on the results card', async ({ page, api }) => {
  const ws = await workspace(api, `older agent ${Date.now()}`)
  await publish(api, ws)
  agent.startError = 'the AI Workspace service calls sync.run and sync.get of an Agent, not macro.start'
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  const hint = '当前 Agent 版本不支持宏。请更新 Agent 运行环境后重试。'
  await expect(dialog(page).getByTestId('aiws-device-run-state')).toContainText(hint)
  await expect(dialog(page)).not.toContainText('macro.start')
  await dialog(page).getByTestId('aiws-device-run-done').click()
  await card(page).getByTestId('aiws-wish-tab-results').click()
  await expect(card(page).getByTestId('aiws-wish-record')).toContainText(hint)
  await expect(card(page).getByTestId('aiws-wish-status')).toHaveText('上次运行失败')
  await expect(card(page).getByText(hint, { exact: false })).toHaveCount(1)
  await expect(card(page)).not.toContainText('macro.start')
  await shot(page, 'older-agent')
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await expect(card(page).getByTestId('aiws-wish-status')).toContainText(hint)
  expect(agent.commands).toHaveLength(0)
})

test('unknown operations and stale grant edits never start the Agent', async ({ api }) => {
  const ws = await workspace(api, `denied grants ${Date.now()}`)
  const { workspace_id } = ws
  const data = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  const agentId = data.agents[0].agent_id
  for (const id of ['executor.exec', 'obj.call', 'aiws.macro', 'agent.runtime', 'bucket.get']) {
    expect(data.catalog).not.toContainEqual(expect.objectContaining({ id }))
    const rejected = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [{ ...system, id, binding: {}, agent: agentId, schedule: false }] })
    expect(rejected.ok, JSON.stringify(rejected)).toBe(false)
    expect(rejected.error.code).toBeTruthy()
  }
  await publish(api, ws)
  const stale = await api.rpc(ALICE, 'macro.grant', { workspace_id, revision: data.revision, grants: [] })
  expect(stale.error.sub_code).toBe('GRANTS_CHANGED')
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toEqual([])
  expect(agent.commands).toEqual([])
})

test('a run goes on without its window: it can be seen again and cancelled, and writes nothing then', async ({ page, api }) => {
  const ws = await workspace(api, `device cancel ${Date.now()}`)
  await publish(api, ws)
  agent.hold = true
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t2')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await page.reload()
  await openCanvas(page, BOB, ws.workspace_id)
  await expect(card(page)).toHaveAttribute('data-running', 'run', { timeout: 30_000 })
  await card(page).getByTestId('aiws-wish-tab-results').click()
  const progress = card(page).getByTestId('aiws-device-run')
  await progress.getByTestId('aiws-device-run-cancel').click()
  agent.release()
  await expect(progress).toHaveAttribute('data-state', 'cancelled', { timeout: 30_000 })
  expect(await stateOf(api, ws, 't2')).toBe('待开发')
  expect(agent.commands).toHaveLength(1)
})

test('a window that loses its connection shows the result once it is back', async ({ page, api }) => {
  const ws = await workspace(api, `device network ${Date.now()}`)
  await publish(api, ws)
  agent.hold = true
  await openCanvas(page, BOB, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-step')).toHaveAttribute('data-state', 'running')
  await page.context().setOffline(true)
  agent.release()
  await page.waitForTimeout(5000)
  await page.context().setOffline(false)
  await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  expect(agent.commands).toHaveLength(1)
})

test('revocation invalidates a pending confirmation and no operation starts', async ({ page, api }) => {
  const ws = await workspace(api, `command revocation ${Date.now()}`)
  const { workspace_id } = ws
  await publish(api, ws)
  await openCanvas(page, BOB, workspace_id)
  await card(page).getByTestId('aiws-wish-run').click()
  await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeEnabled()
  const { revision } = await api.rpc(ALICE, 'macro.commands', { workspace_id })
  expect((await api.rpc(ALICE, 'macro.grant', { workspace_id, revision, grants: [] })).ok).toBe(true)
  await dialog(page).getByTestId('aiws-device-confirm').click()
  await expect(dialog(page).getByTestId('aiws-device-error')).toBeVisible()
  await expect(dialog(page).getByTestId('aiws-device-confirm')).toBeDisabled()
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toHaveLength(0)
  expect(agent.commands).toHaveLength(0)
})

test('what the owner did not open is refused with a reason a member understands', async ({ page, api }) => {
  const ws = await workspace(api, `device closed ${Date.now()}`)
  await publish(api, ws, [])
  await openCanvas(page, BOB, ws.workspace_id)
  await expect(card(page).getByTestId('aiws-wish-run')).toBeDisabled()
  await expect(card(page).getByTestId('aiws-device-macro')).toContainText('你没有运行这个宏的权限')
  await shot(page, 'refused')
  expect(await runs(api, ws)).toBe(0)
})

test('a macro without a confirmation runs at once and can be put on a schedule, which stops with the release', async ({ page, api }) => {
  const ws = await workspace(api, `device schedule ${Date.now()}`, false)
  await publish(api, ws, [], true)
  await openCanvas(page, ALICE, ws.workspace_id)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await card(page).getByTestId('aiws-device-schedule-every').selectOption('900')
  await expect(card(page).getByTestId('aiws-device-schedule')).toHaveAttribute('data-state', 'on')
  await card(page).getByTestId('aiws-wish-run').click()
  await expect.poll(() => stateOf(api, ws, 't1'), { timeout: 30_000 }).toBe('完成')
  await expect(dialog(page)).toHaveCount(0)
  await card(page).getByTestId('aiws-wish-tab-macro').click()
  await shot(page, 'schedule')
  await card(page).getByTestId('aiws-device-stop-button').click()
  await page.getByTestId('aiws-device-stop-ok').click()
  await expect(card(page).getByTestId('aiws-device-macro')).toHaveAttribute('data-version', '')
  const got = await api.rpc(ALICE, 'macro.get', { workspace_id: ws.workspace_id, wish_id: 'w' })
  expect(got.schedule?.state ?? 'off').not.toBe('on')
})

test('on a phone the member chooses a record and confirms with a thumb', async ({ browser, api }) => {
  const ws = await workspace(api, `device phone ${Date.now()}`)
  await publish(api, ws)
  const context = await browser.newContext({ viewport: { width: 390, height: 844 }, hasTouch: true, isMobile: true, locale: 'zh-CN' })
  const page = await context.newPage()
  try {
    await openWorkspacePage(page, BOB, ws.workspace_id)
    await card(page).getByTestId('aiws-wish-run').tap()
    await dialog(page).getByTestId('aiws-device-param').getByRole('combobox').selectOption('t1')
    const confirm = dialog(page).getByTestId('aiws-device-confirm')
    await expect(confirm).toBeEnabled()
    const box = (await confirm.boundingBox())!
    expect(box.height).toBeGreaterThanOrEqual(40)
    expect(box.x + box.width).toBeLessThanOrEqual(390)
    await shot(page, 'phone')
    await confirm.tap()
    await expect(dialog(page).getByTestId('aiws-device-run')).toHaveAttribute('data-state', 'succeeded', { timeout: 30_000 })
  } finally { await context.close() }
})

test('a button reads the row picked in one table, asks for more and starts the background macro once', async ({ page, api }) => {
  const ws = await buttonPage(api, `front macro ${Date.now()}`)
  await openCanvas(page, ALICE, ws.workspace_id)
  await setCanvasMode(page, 'view')
  const button = page.getByTestId('aiws-canvas-block-btn').getByTestId('aiws-macro-button')
  await expect(button).toBeEnabled()
  await button.click()
  await expect(page.getByTestId('aiws-ui-note')).toContainText('请先选择一条任务')
  await page.keyboard.press('Escape')

  const row = (view: string, id: string) => page.getByTestId(`aiws-canvas-block-${view}`).locator(`[data-testid="aiws-row"][data-record-id="${id}"]`)
  await row('list2', 't1').getByRole('gridcell').first().click()
  await row('list', 't2').getByRole('gridcell').first().click()
  await expect(row('list', 't2')).toHaveAttribute('data-picked', 'true')
  await expect(row('list2', 't1')).toHaveAttribute('data-picked', 'true')
  await button.click()
  const form = page.locator('[data-testid="aiws-wish-dialog"][data-kind="ui-form"]')
  await expect(form.getByTestId('aiws-ui-record')).toHaveAttribute('data-record-id', 't2')
  await expect(form.getByTestId('aiws-ui-field-goal')).toContainText('发布 0.8')
  await shot(page, 'ui-form')
  await form.getByTestId('aiws-ui-cancel').click()
  await expect(form).toHaveCount(0)
  expect(await runs(api, ws)).toBe(0)
  expect(agent.starts).toHaveLength(0)

  await button.click()
  await form.getByTestId('aiws-ui-submit').click()
  await expect(form.getByTestId('aiws-ui-field-error')).toBeVisible()
  await form.getByTestId('aiws-ui-field-hint').getByRole('textbox').fill('先看日志')
  await form.getByTestId('aiws-ui-submit').click()
  await expect(dialog(page)).toContainText('注销')
  await expect(dialog(page)).toContainText('先看日志')
  await shot(page, 'ui-confirm')
  await dialog(page).getByTestId('aiws-device-confirm').dblclick()
  await expect.poll(() => stateOf(api, ws, 't2'), { timeout: 30_000 }).toBe('完成')
  expect(await stateOf(api, ws, 't1')).toBe('待开发')
  expect(await runs(api, ws)).toBe(1)
  expect(agent.starts).toHaveLength(1)
  expect(agent.commands).toHaveLength(1)
  expect(agent.params).toEqual([expect.objectContaining({ todo: 't2', hint: '先看日志' })])
  await expect(page.getByTestId('aiws-front-run')).toHaveAttribute('data-state', 'succeeded')
  await expect(page.getByTestId('aiws-front-run')).toHaveAttribute('data-run-id', agent.starts[0])
})
