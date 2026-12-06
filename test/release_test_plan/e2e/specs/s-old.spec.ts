/**
 * S-OLD 数据集的核对和补写（cases/ins.md）。
 *
 * - INS-10.9、INS-11.9、INS-22.9：覆盖安装或迁移以后，照 runs/<run>/s-old.json 里这台机器的那一份清单，
 *   逐类核对数据还在、能用。用哪个编号由那一份的 item 决定。
 *   清单里没有这台机器（RTP_ZONE）的那一份时不生成测试，平时对 Z1～Z5 跑全部用例不会多出 NOT_RUN；
 *   带 RTP_SOLD=verify 时改为生成一个 NOT_RUN 的测试，写明缺什么。
 * - INS-22.2：迁移前在来源 Zone 上补写一批数据，追加进清单。只在 RTP_SOLD=seed 时生成。
 *
 *   RTP_ZONE=U1 RTP_SOLD=verify pnpm exec playwright test --project=chrome specs/s-old.spec.ts
 *   RTP_ZONE=L1 RTP_SOLD=seed pnpm exec playwright test --project=chrome specs/s-old.spec.ts
 *
 * 全部通过界面操作和核对：Files 下载后比对 sha256，会话里找文字、附件，分享链接和公开主页用没登录的浏览器打开。
 * 一类没通过不中断，接着核对下一类；最后把逐类结果附在证据里，有没通过的就判失败。
 */
import { randomBytes } from 'node:crypto'
import { rmSync, writeFileSync, mkdirSync } from 'node:fs'
import { dirname } from 'node:path'
import { askAgent, ensureAgent, openAgentChat } from '../lib/agent.ts'
import { hasAccount, inZoneLang, zone, zoneKey, type Role } from '../lib/env.ts'
import { card, myHomepage, postFeed } from '../lib/hs.ts'
import {
  SOLD_CATEGORIES, appIdByName, closeSearch, downloadFile, emptySet, expectedVersion, fileCell, findMessage, loadSold, openConversation,
  openFolder, readVersion, soldFile, versionProblem, versionText,
  type SoldCategory, type SoldConversation, type SoldItem, type SoldManifest, type SoldSet,
} from '../lib/ins.ts'
import { appRoot, expectImageShown, history, memberRow, openGroupPanel } from '../lib/msg.ts'
import { expect, openApp, sha256File, test, type Rt, type Session } from '../lib/rt.ts'
import { addText, createFirstCanvas, createWorkspace, fitAll, openWorkspace } from '../lib/ws.ts'

const mode = process.env.RTP_SOLD ?? ''

let manifest: SoldManifest | null = null
let loadError: Error | null = null
try {
  manifest = loadSold()
} catch (error) {
  loadError = error as Error
  // 平时跑全部用例时只提示，不生成测试：清单坏了不该让每个 Zone 都多一条失败
  if (!mode) console.warn(`[s-old] ${loadError.message}`)
}
const set = manifest?.sets[zoneKey]

if (set && mode !== 'seed') {
  if (set.item === 'INS-10') test('INS-10.9 S-OLD 数据逐类核对', async ({ rt }) => verify(rt, set))
  else if (set.item === 'INS-11') test('INS-11.9 S-OLD 数据逐类核对', async ({ rt }) => verify(rt, set))
  else test('INS-22.9 迁移后 S-OLD 数据逐类核对', async ({ rt }) => verify(rt, set))
} else if (mode === 'verify') {
  test('INS-10.9 S-OLD 数据逐类核对', async ({ rt }) => {
    if (loadError) throw loadError
    rt.notRun(manifest ? `${soldFile} 里没有 ${zoneKey} 这一份（照 cases/ins.md 的 S-OLD 数据集准备）` : `没有 ${soldFile}（照 cases/ins.md 的 S-OLD 数据集准备）`)
  })
}

if (mode === 'seed') {
  test('INS-22.2 迁移前在来源 Zone 上补写一批数据', async ({ rt }) => {
    if (loadError) throw loadError
    await seed(rt)
  })
}

/* ── 核对 ─────────────────────────────────────────────────────── */

interface Line {
  category: string
  item: string
  ok: boolean
  detail?: string
}

const KIND_LABEL = { admin: 'Admin', user: 'User', limited: 'Limited' } as const

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}

function firstLine(error: unknown): string {
  const text = error instanceof Error ? error.message : String(error)
  return text.split('\n').map(line => line.trim()).filter(Boolean).slice(0, 2).join(' ').slice(0, 300)
}

async function verify(rt: Rt, set: SoldSet) {
  test.setTimeout(120 * 60_000)
  await rt.note('S-OLD 这一份', JSON.stringify({ key: zoneKey, item: set.item, from: set.from, platform: set.platform, env: set.env, seededAt: set.seededAt, seededBy: set.seededBy, missing: set.missing ?? {} }, null, 2))
  const lines: Line[] = []
  const step = async (category: string, item: string, body: () => Promise<void>) => {
    try {
      await test.step(`${category}：${item}`, body)
      lines.push({ category, item, ok: true })
    } catch (error) {
      lines.push({ category, item, ok: false, detail: firstLine(error) })
    }
  }

  // 登录本身就是第一项：升级、迁移以后用原来的账号和密码登录
  const sessions = new Map<Role, Session>()
  const as = async (role: Role = 'owner'): Promise<Session> => {
    const known = sessions.get(role)
    if (known) return known
    if (!hasAccount(role)) throw new Error(`release.env.json 里 ${zoneKey} 没有 ${role} 账号`)
    const started = Date.now()
    const session = await rt.signIn(role)
    rt.timing(`${role} 登录`, Date.now() - started)
    sessions.set(role, session)
    return session
  }
  const owner = await as('owner')
  await rt.shot(owner.page, '登录后的桌面')

  await step('version', '设置里显示新版本号', async () => {
    const shown = await readVersion(owner.page)
    await rt.shot(owner.page, '设置里的版本号')
    await rt.note('设置里显示的版本', versionText(shown))
    if (`${shown.version}+${shown.build}`.startsWith(set.from)) throw new Error(`还是准备数据时的版本 ${set.from}`)
    const expected = expectedVersion()
    if (!expected) {
      rt.review(`没有被测版本号（freeze.json 的 version 或 RTP_VERSION）：人看截图，核对显示的 ${versionText(shown)} 是被测版本`)
      return
    }
    const problem = versionProblem(shown, expected)
    if (problem) throw new Error(problem)
  })

  const checks: Record<SoldCategory, () => Promise<void>> = {
    files: () => checkFiles(rt, set, as, step),
    chats: () => checkConversations(rt, 'chats', set.chats, as, step),
    groups: () => checkConversations(rt, 'groups', set.groups, as, step),
    agents: () => checkConversations(rt, 'agents', set.agents, as, step),
    workspaces: () => checkWorkspaces(rt, set, as, step),
    apps: () => checkApps(rt, set, owner, step),
    users: () => checkUsers(rt, set, owner, step),
    userGroups: () => checkUserGroups(rt, set, owner, step),
    ai: () => checkAi(rt, set, owner, step),
    links: () => checkLinks(rt, set, step),
    posts: () => checkPosts(rt, set, as, step),
  }
  const skipped: string[] = []
  for (const category of SOLD_CATEGORIES) {
    const reason = set.missing?.[category]
    if (reason) {
      skipped.push(`${category}：${reason}`)
      lines.push({ category, item: '（跳过）', ok: true, detail: `清单写明没有这一类：${reason}` })
      continue
    }
    const empty = category === 'ai' ? set.ai.providers.length + set.ai.routes.length === 0 : set[category].length === 0
    if (empty) {
      lines.push({ category, item: '（空）', ok: false, detail: '清单里这一类是空的，也没在 missing 里写原因' })
      continue
    }
    await checks[category]()
  }
  if (skipped.length) rt.review(`清单里跳过的类别，看原因是否成立：${skipped.join('；')}`)

  const table = ['| 类别 | 项 | 结果 | 说明 |', '| --- | --- | --- | --- |', ...lines.map(l => `| ${l.category} | ${l.item} | ${l.ok ? '通过' : '没通过'} | ${(l.detail ?? '').replace(/\|/g, '/')} |`)].join('\n')
  await rt.note('逐类核对结果', table)
  console.log(table)
  const failed = lines.filter(l => !l.ok).map(l => `${l.category}：${l.item}：${l.detail ?? ''}`)
  expect(failed, '有没通过的项，见“逐类核对结果”').toEqual([])
}

type Step = (category: string, item: string, body: () => Promise<void>) => Promise<void>
type As = (role?: Role) => Promise<Session>

/** 每个文件：在 Files 里打开它所在的文件夹，右键下载，比对 sha256。下载的副本比对完就删，不进证据。 */
async function checkFiles(rt: Rt, set: SoldSet, as: As, step: Step) {
  for (const [i, file] of set.files.entries()) {
    const role = file.user ?? 'owner'
    await step('files', `${role}:/${[...file.folder, file.name].join('/')}`, async () => {
      const me = await as(role)
      const win = await openFolder(me.page, me.account.user, file.folder)
      const saved = rt.info.outputPath('downloads', `${i}-${file.name}`)
      mkdirSync(dirname(saved), { recursive: true })
      const started = Date.now()
      const sha = await downloadFile(me.page, win, file.name, saved)
      rt.timing(`下载 ${file.name}`, Date.now() - started, { bytes: file.bytes })
      rmSync(saved, { force: true })
      expect(sha, `${file.name} 下载下来的内容和准备时不一样`).toBe(file.sha256)
    })
  }
  const me = await as('owner')
  await rt.shot(me.page, 'Files')
}

/** 会话：打开它，逐条找到文字；附件看得到，文件附件下载比对；群再看成员。 */
async function checkConversations(rt: Rt, category: 'chats' | 'groups' | 'agents', list: SoldConversation[], as: As, step: Step) {
  for (const [i, c] of list.entries()) {
    await step(category, c.name, async () => {
      const me = await as(c.user)
      const page = me.page
      if (category === 'agents') await openAgentChat(page, c.name)
      else await openConversation(page, c.name, c.did)
      for (const text of c.texts) {
        await findMessage(page, text)
        await closeSearch(page)
      }
      for (const a of c.attachments ?? []) {
        const scope = history(page)
        const target = a.image
          ? scope.getByRole('img', { name: a.name, exact: true }).first()
          : scope.getByRole('button', { name: `Download ${a.name}`, exact: true }).first()
        if (!(await target.waitFor({ timeout: 10_000 }).then(() => true, () => false))) await findMessage(page, a.near ?? a.name)
        if (a.image) await expectImageShown(target)
        else await expect(target, `看不到附件 ${a.name}`).toBeVisible({ timeout: 60_000 })
        if (a.sha256 && !a.image) {
          const saved = rt.info.outputPath('downloads', `${category}-${i}-${a.name}`)
          mkdirSync(dirname(saved), { recursive: true })
          const download = page.waitForEvent('download', { timeout: 600_000 })
          await target.click()
          await (await download).saveAs(saved)
          const sha = await sha256File(saved)
          rmSync(saved, { force: true })
          expect(sha, `附件 ${a.name} 下载下来的内容和准备时不一样`).toBe(a.sha256)
        }
        await closeSearch(page)
      }
      if (c.members?.length) {
        const panel = await openGroupPanel(page, c.name)
        for (const member of c.members) await expect(memberRow(panel, member).first(), `群成员里没有 ${member}`).toBeVisible({ timeout: 60_000 })
        await page.keyboard.press('Escape')
      }
      await rt.shot(page, `${category}-${c.name}`)
    })
  }
}

/** 工作区：从列表打开，「适应全部」，画布上的文字都在。 */
async function checkWorkspaces(rt: Rt, set: SoldSet, as: As, step: Step) {
  for (const w of set.workspaces) {
    await step('workspaces', w.name, async () => {
      const me = await as(w.user)
      await openWorkspace(me.page, w.name)
      // 流式页没有缩放菜单
      await fitAll(me.page).catch(() => {})
      const ws = me.page.getByTestId('aiws-workspace')
      for (const text of w.texts) await expect(ws.getByText(text).first(), `工作区里没有“${text}”`).toBeVisible({ timeout: 60_000 })
      await rt.shot(me.page, `工作区-${w.name}`)
    })
  }
}

/**
 * 应用：在「所有应用」里还在（清单没写 ID 时按名字找到它的 ID）；「应用服务」里有它的卡片，状态和准备时一样；
 * 运行着的点开能打开。迁移时列在 notRunnable 里的只看它还在（数据保留），不要求运行。
 * 写了 ID 的不再看「所有应用」：停止的应用可能不在那里。
 */
async function checkApps(rt: Rt, set: SoldSet, owner: Session, step: Step) {
  const page = owner.page
  const notRunnable = new Set(set.notRunnable ?? [])
  for (const app of set.apps) {
    await step('apps', app.id ? `${app.name}（${app.id}）` : app.name, async () => {
      const id = app.id ?? (await appIdByName(page, app.name))
      await page.keyboard.press('Escape')
      if (!id) throw new Error(`「所有应用」里没有 ${app.name}`)
      await openApp(page, 'app-service')
      const root = await appRoot(page, 'app-service')
      const cardOf = root.getByTestId(`app-service-card-${id}`)
      await expect(cardOf, `「应用服务」里没有 ${app.name}`).toBeVisible({ timeout: 60_000 })
      if (notRunnable.has(id) || notRunnable.has(app.name)) {
        await rt.note(`${app.name} 的状态`, await cardOf.innerText())
        return
      }
      if (app.state) await expect(cardOf).toContainText(app.state === 'running' ? 'Running normally' : 'Not started', { timeout: 120_000 })
      if (app.state === 'running') {
        const before = page.context().pages().length
        await openApp(page, id)
        await expect.poll(async () => (await page.getByTestId(`window-${id}`).isVisible().catch(() => false)) || page.context().pages().length > before, {
          message: `点 ${app.name} 没有打开窗口`, timeout: 60_000,
        }).toBe(true)
        const opened = page.context().pages().slice(before)
        for (const extra of opened) {
          await extra.waitForLoadState().catch(() => {})
          await rt.shot(extra, `应用-${app.name}`)
          await extra.close()
        }
        if (!opened.length) await rt.shot(page, `应用-${app.name}`)
      }
    })
  }
}

/** 用户：「用户与 Agent」里按名字搜到，详情里的用户类型和准备时一样。 */
async function checkUsers(rt: Rt, set: SoldSet, owner: Session, step: Step) {
  const page = owner.page
  for (const user of set.users) {
    await step('users', user.name, async () => {
      if (!(await page.getByTestId('window-users-agents').count())) await openApp(page, 'users-agents')
      const root = await appRoot(page, 'users-agents')
      const search = root.getByPlaceholder('Search name, DID, role, tag, status...')
      if (!(await search.isVisible().catch(() => false))) await root.getByLabel('Search or filter').click()
      await search.fill(user.name)
      const entry = root.getByRole('button').filter({ has: page.getByText(user.name, { exact: true }) }).first()
      await expect(entry, `「用户与 Agent」里搜不到 ${user.name}`).toBeVisible({ timeout: 60_000 })
      if (user.kind) {
        await entry.click()
        const main = root.getByRole('main').last()
        await expect(main.getByRole('heading', { name: user.name, exact: true })).toBeVisible({ timeout: 30_000 })
        await expect(main.getByText(KIND_LABEL[user.kind], { exact: true }).first(), `${user.name} 不是 ${KIND_LABEL[user.kind]}`).toBeVisible()
      }
    })
  }
  await rt.shot(page, '用户')
}

/** 用户组：「系统用户组」里有它，成员都在。 */
async function checkUserGroups(rt: Rt, set: SoldSet, owner: Session, step: Step) {
  const page = owner.page
  for (const group of set.userGroups) {
    await step('userGroups', group.name, async () => {
      if (!(await page.getByTestId('window-users-agents').count())) await openApp(page, 'users-agents')
      const root = await appRoot(page, 'users-agents')
      await root.getByTestId('users-agents-user-groups').click()
      const groups = root.getByTestId('user-groups-page')
      await expect(groups).toBeVisible({ timeout: 60_000 })
      const row = groups.getByTestId('user-group').filter({ hasText: group.name }).first()
      await expect(row, `没有用户组 ${group.name}`).toBeVisible({ timeout: 60_000 })
      for (const member of group.members) await expect(row.getByText(member, { exact: true }).first(), `${group.name} 里没有 ${member}`).toBeVisible()
    })
  }
  await rt.shot(page, '用户组')
}

/** AI：「提供商」里有加过的 Provider；「路由管理」里改过的用途还指向那个模型。 */
async function checkAi(rt: Rt, set: SoldSet, owner: Session, step: Step) {
  const page = owner.page
  const root = async () => {
    if (!(await page.getByTestId('window-ai-center').count())) await openApp(page, 'ai-center')
    return appRoot(page, 'ai-center')
  }
  for (const provider of set.ai.providers) {
    await step('ai', `Provider ${provider}`, async () => {
      const r = await root()
      await r.getByRole('button', { name: 'Providers', exact: true }).first().click()
      await expect(r.getByRole('button', { name: new RegExp(`^${escapeRegExp(provider)}`) }).first(), `「提供商」里没有 ${provider}`).toBeVisible({ timeout: 60_000 })
    })
  }
  if (set.ai.providers.length) await rt.shot(page, 'AI 提供商')
  for (const route of set.ai.routes) {
    await step('ai', `路由 ${route.usecase} → ${route.model}`, async () => {
      const r = await root()
      await r.getByRole('button', { name: 'Routing management', exact: true }).first().click()
      const cards = r.getByTestId('routing-mode').getByRole('radio', { name: 'Usecase cards' })
      if ((await cards.getAttribute('aria-checked').catch(() => 'true')) !== 'true') await cards.click()
      await r.getByTestId('usecase-view-select').selectOption(route.profile ?? 'zone')
      await r.getByTestId('usecase-filter').getByRole('radio', { name: /^All/ }).click()
      const row = r.locator(`[data-testid="usecase-row"][data-usecase="${route.usecase}"]`)
      await expect(row, `「路由管理」里没有用途 ${route.usecase}`).toBeVisible({ timeout: 60_000 })
      await expect(row.getByTestId('usecase-model')).toContainText(route.model)
    })
  }
  if (set.ai.routes.length) await rt.shot(page, 'AI 路由')
}

/** 发出去的地址：没登录的浏览器打开，看到该有的文字；有密码的先输密码；能下载的比对内容。 */
async function checkLinks(rt: Rt, set: SoldSet, step: Step) {
  const context = await rt.newContext()
  const visitor = await context.newPage()
  for (const [i, link] of set.links.entries()) {
    await step('links', `${link.kind} ${link.url}`, async () => {
      await visitor.goto(link.url)
      if (link.password) {
        await visitor.getByPlaceholder('Password').fill(link.password)
        await visitor.getByRole('button', { name: 'Open' }).click()
      }
      await expect(visitor.getByText(link.text).first(), `打开后看不到“${link.text}”`).toBeVisible({ timeout: 60_000 })
      await rt.shot(visitor, `链接-${link.kind}-${i}`)
      if (link.sha256) {
        const button = visitor.getByRole('link', { name: 'Download' }).first()
        if (!(await button.isVisible().catch(() => false))) {
          await rt.note(`链接 ${i} 没有下载`, `${link.url} 页面上没有「Download」，只核对了文字`)
          return
        }
        const saved = rt.info.outputPath('downloads', `link-${i}`)
        mkdirSync(dirname(saved), { recursive: true })
        const download = visitor.waitForEvent('download', { timeout: 600_000 })
        await button.click()
        await (await download).saveAs(saved)
        const sha = await sha256File(saved)
        rmSync(saved, { force: true })
        expect(sha, `${link.url} 下载下来的内容和准备时不一样`).toBe(link.sha256)
      }
    })
  }
}

/** HomeStation：发帖的人在「我的主页」上还看得到这条。 */
async function checkPosts(rt: Rt, set: SoldSet, as: As, step: Step) {
  for (const post of set.posts) {
    await step('posts', post.text.slice(0, 40), async () => {
      const me = await as(post.user)
      const list = await myHomepage(me.page)
      await expect(card(list, post.text).first(), `「我的主页」上没有这条`).toBeVisible({ timeout: 60_000 })
      await rt.shot(me.page, 'HomeStation 我的主页')
    })
  }
}

/* ── 补写（INS-22.2） ─────────────────────────────────────────── */

/**
 * 在来源 Zone 上补写一批新数据，追加到清单里这台机器的那一份：一个文件和它的分享链接、一个工作区、
 * 一条公开的 HomeStation 动态、问 Agent 一句话。清单里还没有这一份时新建（演练用），
 * 脚本不写的类别记进 missing。每写完一类就保存一次清单。
 */
async function seed(rt: Rt) {
  test.setTimeout(60 * 60_000)
  const me = await rt.signIn('owner')
  const page = me.page
  const doc: SoldManifest = manifest ?? { schema: 'rtp-s-old/1', sets: {} }
  let target = doc.sets[zoneKey]
  if (!target) {
    const shown = await readVersion(page)
    const item = (process.env.RTP_SOLD_ITEM as SoldItem | undefined) || 'INS-22'
    target = emptySet(item, `${shown.version}+${shown.build}`, zone.platform ?? '', item === 'INS-22' ? '迁移目标机' : zoneKey, 'INS-22.2 脚本')
    const manual = '脚本不写这一类，按 cases/ins.md 的 S-OLD 数据集人工准备'
    target.missing = { chats: manual, groups: manual, apps: manual, users: manual, userGroups: manual, ai: manual }
    doc.sets[zoneKey] = target
  } else {
    target.seededBy = `${target.seededBy}；INS-22.2 脚本 ${new Date().toISOString()}`
  }
  const set = target
  const save = () => {
    mkdirSync(dirname(soldFile), { recursive: true })
    writeFileSync(soldFile, JSON.stringify(doc, null, 2) + '\n')
  }
  const added: string[] = []
  const mark = rt.name('sold')

  // 文件：home 下新建文件夹，上传一个文本文件
  const fileName = `${mark}.txt`
  const firstLine = `S-OLD ${mark}`
  const content = `${firstLine}\n${inZoneLang({ en: 'Written just before the migration.', zh: '迁移前刚写入的文件。', ja: '移行の直前に書いたファイルです。' })}\n${randomBytes(16).toString('hex')}\n`
  const local = rt.info.outputPath(fileName)
  mkdirSync(dirname(local), { recursive: true })
  writeFileSync(local, content)
  const sha256 = await sha256File(local)
  let win = await openFolder(page, me.account.user, [])
  await win.getByRole('button', { name: 'New', exact: true }).click()
  await page.getByRole('menuitem', { name: 'New folder', exact: true }).click()
  const prompt = page.getByTestId('name-prompt-dialog')
  await prompt.getByRole('textbox').fill(mark)
  await prompt.getByRole('button', { name: 'Create' }).click()
  await expect(fileCell(win, mark)).toBeVisible({ timeout: 60_000 })
  win = await openFolder(page, me.account.user, [mark])
  const chooser = page.waitForEvent('filechooser')
  await win.getByTestId('files-toolbar').getByRole('button', { name: 'Upload', exact: true }).click()
  await page.getByRole('menuitem', { name: 'Upload files', exact: true }).click()
  await (await chooser).setFiles(local)
  await expect(fileCell(win, fileName)).toBeVisible({ timeout: 120_000 })
  set.files.push({ folder: [mark], name: fileName, bytes: Buffer.byteLength(content), sha256 })
  added.push(`文件 /home/${me.account.user}/${mark}/${fileName}`)
  save()

  // 分享链接：右键「Share…」，用默认设置建链接
  await fileCell(win, fileName).click({ button: 'right' })
  await page.getByRole('menuitem', { name: 'Share…', exact: true }).click()
  const share = page.getByTestId('share-dialog')
  await expect(share.getByTestId('share-dialog-link-form')).toBeVisible({ timeout: 30_000 })
  await share.getByTestId('share-dialog-create').click()
  await expect(share.getByTestId('share-dialog-created')).toBeVisible({ timeout: 60_000 })
  const url = await share.getByTestId('share-dialog-copy-url').inputValue()
  await rt.shot(page, '分享链接')
  await share.getByTestId('share-dialog-done').click()
  set.links.push({ kind: 'share', url, text: firstLine, sha256 })
  added.push(`分享链接 ${url}`)
  save()

  // 工作区：新建，自由画布上写两行
  const wsName = `S-OLD ${inZoneLang({ en: 'workspace', zh: '工作区', ja: 'ワークスペース' })} ${mark}`
  const lines = inZoneLang({
    en: `Written before the migration ${mark}\nBoth lines should still be here after the migration`,
    zh: `迁移前写的 ${mark}\n迁移以后这两行都应当还在`,
    ja: `移行前に書いた ${mark}\n移行のあとも2行とも残っているはず`,
  }).split('\n')
  await createWorkspace(page, wsName)
  await createFirstCanvas(page, 'free')
  await addText(page, lines)
  await rt.shot(page, '工作区')
  set.workspaces.push({ name: wsName, texts: lines })
  added.push(`工作区 ${wsName}`)
  save()

  // HomeStation：一条公开动态；没登录的人在公开主页上能看到
  const postText = `S-OLD ${inZoneLang({ en: 'post before the migration', zh: '迁移前的动态', ja: '移行前の投稿' })} ${mark}`
  await postFeed(page, { text: postText })
  await rt.shot(page, 'HomeStation 动态')
  set.posts.push({ text: postText })
  set.links.push({ kind: 'homestation', url: `${me.origin}/homestation/${encodeURIComponent(me.account.user)}`, text: postText })
  added.push(`HomeStation 动态 ${postText}`)
  save()

  // Agent：问一句话，等它回答完
  const agent = await ensureAgent(rt, me, { shots: false })
  const chat = await openAgentChat(page, agent)
  const question = inZoneLang({
    en: `Remember this passphrase: ${mark}. Just reply "Got it".`,
    zh: `请记住这个口令：${mark}。只回答“记住了”。`,
    ja: `この合言葉を覚えてください：${mark}。「覚えました」とだけ答えてください。`,
  })
  const reply = await askAgent(chat, question, { timeout: 10 * 60_000 })
  await rt.note('Agent 的回答', reply.text)
  await rt.shot(page, 'Agent 会话')
  const existing = set.agents.find(a => a.name === agent.name && !a.user)
  if (existing) existing.texts.push(question)
  else set.agents.push({ name: agent.name, texts: [question] })
  added.push(`Agent ${agent.name} 的会话：${question}`)
  save()

  await rt.note('追加进清单', `${soldFile} 的 ${zoneKey}：\n${added.join('\n')}`)
  rmSync(local, { force: true })
}
