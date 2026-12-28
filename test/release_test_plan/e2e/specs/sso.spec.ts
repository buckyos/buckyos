/**
 * 跨 Zone 登录（cases/sso.md）。
 *
 * SSO-01：Google 登录本身要真的 Google 账号在浏览器里登录，留给人工（SSO-01.3）；脚本只查管理员的接入结果和发出的邀请。
 * SSO-02：DID 联合登录。脚本在本 Zone（RTP_ZONE）是访问的一方，对端（RTP_PEER）是分享的一方：
 *   对端的所有者建一个工作区，发一个只给本 Zone user1 的 DID 登录入口链接；user1 在新的浏览器里打开，
 *   跳回自己的 Zone 登录，确认，回到工作区；再打开对端的桌面，应当进不去。
 *   两个方向各跑一次：RTP_ZONE=Z1 RTP_PEER=Z2，RTP_ZONE=Z2 RTP_PEER=Z1。
 */
import { expect, test } from '../lib/rt.ts'
import { runEnv, zoneKey, zoneOf } from '../lib/env.ts'
import { needCrossZone, peerSide } from '../lib/msg.ts'
import { T, didOf, openSettings, openUsersAgents, reachConsent, zoneHost } from '../lib/sys.ts'
import { createWorkspace } from '../lib/ws.ts'

const google = (runEnv.extra?.google ?? {}) as { invited?: string; notInvited?: string }

test('SSO-01.1 管理员接入了 Google，登录页上有 Google 登录', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const settings = await openSettings(me.page, 'sso')
  const providers = settings.getByTestId('settings-sso-providers')
  await expect(providers).toBeVisible({ timeout: 60_000 })
  await rt.shot(me.page, '登录与分享')
  const row = providers.locator('[data-testid^="sso-provider-row-"]').filter({ hasText: /Google/ })
  if (!(await row.count())) rt.notRun('这个 Zone 还没有接入 Google：按 cases/sso.md 的 SSO-01.1 人工接入后再跑')
  const enabled = row.first().getByRole('switch').or(row.first().getByRole('checkbox')).first()
  await expect(enabled, 'Google 登录是打开的').toBeChecked()

  // 没登录的人打开 Zone：登录页上有「使用 Google 继续」
  const page = await (await rt.newContext()).newPage()
  await page.goto(`${zoneOf(zoneKey).url}/`)
  await expect(page.getByRole('button', { name: /Continue with Google|使用 Google 继续/ }), '登录页上有 Google 登录').toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '登录页')
})

test('SSO-01.2 按 Google 邮箱发出邀请，链接打开后可以用 Google 登录', async ({ rt }) => {
  const invited = google.invited
  if (!invited) return rt.notRun('release.env.json 的 extra.google.invited 没有填被邀请的 Google 邮箱')
  const me = await rt.signIn('owner')
  const root = await openUsersAgents(me.page)
  await root.getByLabel(T('Add User', '添加用户')).click()
  await root.getByRole('button', { name: T('Invite a user to this Zone', '邀请添加用户') }).click()
  const localName = `rtpg-${rt.tag}`
  await root.getByLabel(T('Local username', '本地用户名')).fill(localName)
  await root.getByLabel(T('Login credential', '登录凭据')).selectOption('google')
  await root.getByLabel(T('Google email', 'Google 邮箱')).fill(invited)
  await rt.shot(me.page, '邀请表单')
  await root.getByRole('button', { name: T('Create invitation link', '创建邀请链接') }).click()
  const linkField = root.getByLabel(T('Invitation link', '邀请链接'))
  await expect(linkField).toHaveValue(/\/users\/invite\//, { timeout: 60_000 })
  const link = await linkField.inputValue()
  await rt.note('邀请链接（SSO-01.3 用）', `${link}\n本地用户名：${localName}\nGoogle 邮箱：${invited}`)

  const page = await (await rt.newContext()).newPage()
  await page.goto(link)
  await expect(page.getByTestId('user-invite-page')).toBeVisible({ timeout: 60_000 })
  await expect(page.getByRole('button', { name: /Continue with Google|使用 Google 继续/ }), '邀请页上可以用 Google 登录').toBeVisible({ timeout: 60_000 })
  await expect(page.getByLabel(T('Password', '密码')), '邀请页上不要求设密码').toHaveCount(0)
  await rt.shot(page, '邀请页')
  rt.review('用被邀请的 Google 账号登录、得到的权限、没被邀请的账号进不来：按 SSO-01.3 人工执行，用上面的链接')
})

test('SSO-02.1 打开另一个 Zone 分享的链接，用自己 Zone 的身份登录', async ({ rt }) => {
  const peer = peerSide('owner')
  needCrossZone(rt, peer, 'DID 联合登录')
  rt.need(peer.role, peer.zone)
  rt.need('user1')

  // 访问的一方：本 Zone 的 user1，先在自己的“我”页面上拿到 DID（他会把 DID 告诉分享的人）
  const visitor = await rt.signIn('user1')
  const did = await didOf(visitor)
  await visitor.context.close()

  // 分享的一方：对端的所有者建工作区，在「分享」→「入口链接」里给这个 DID 发一个 DID 登录的链接
  const owner = await rt.signIn(peer.role, { zone: peer.zone })
  const workspaceId = await createWorkspace(owner.page, rt.name('RTP federated sign-in'))
  await owner.page.getByTestId('aiws-share').click()
  await owner.page.getByTestId('aiws-share-tab-entries').click()
  await owner.page.getByTestId('aiws-share-entry-did_login').check()
  await owner.page.getByTestId('aiws-share-audience').selectOption('directed')
  await owner.page.getByTestId('aiws-share-recipient').fill(did)
  await owner.page.getByTestId('aiws-share-entry-create').click()
  const input = owner.page.getByTestId('aiws-share-entry-link').first()
  await expect(input).toHaveValue(/\/sso\/share\//, { timeout: 60_000 })
  const link = await input.inputValue()
  await rt.shot(owner.page, '分享的一方发出的链接')
  await rt.note('入口链接', link)

  // user1 在一个新的浏览器里打开链接
  const insecure = Boolean(zoneOf(zoneKey).insecure || zoneOf(peer.zone).insecure)
  const page = await (await rt.newContext(zoneKey, { ignoreHTTPSErrors: insecure })).newPage()
  await page.goto(link)
  await expect(page.getByTestId('sso-share-page')).toContainText(did, { timeout: 60_000 })
  await rt.shot(page, '打开链接')

  // 跳到自己的 Zone 登录；第一次有确认页
  const consent = await reachConsent(page, visitor.account, zoneHost(zoneKey), { did })
  expect(new URL(page.url()).host, '确认页在自己的 Zone 上').toBe(zoneHost(zoneKey))
  await rt.shot(page, '确认页')
  await rt.note('确认页上的内容', consent.text)
  expect.soft(consent.did, '确认页写明用哪个 DID 登录').toBe(did)
  expect.soft(consent.target, '确认页写明登录到哪里').not.toBe('')
  await expect.soft(page.getByTestId('sso-federate-name'), '确认页列出对方会得到的显示名称').toBeVisible()
  await page.getByTestId('sso-federate-approve').click()

  // 回到对方的页面，接受邀请，回到原本要打开的工作区
  await page.waitForURL((url) => url.host !== zoneHost(zoneKey), { timeout: 60_000 })
  await expect(page).toHaveURL(link)
  await expect(page.getByTestId('sso-share-identity')).toHaveText(did)
  await expect(page.getByTestId('sso-did-form')).toHaveCount(0)
  await rt.shot(page, '确认受邀身份')
  await page.getByTestId('sso-share-accept').click()
  await expect(page.getByTestId('aiws-workspace')).toHaveAttribute('data-workspace-id', workspaceId, { timeout: 60_000 })
  await expect(page.getByTestId('aiws-principal')).toHaveAttribute('data-principal', did)
  await rt.shot(page, '回到工作区')
  await rt.note('回到的地址', page.url())

  // 只得到这一个应用：同一个浏览器打开对方的桌面，进不去
  await page.goto(`${zoneOf(peer.zone).url}/`)
  await expect(page.getByLabel(T('Username', '用户名')).or(page.getByTestId('login-use-did')).first(), '对方的桌面要求登录').toBeVisible({ timeout: 60_000 })
  await expect(page.getByTestId('desktop-taskbar'), '进不了对方的桌面').toHaveCount(0)
  await rt.shot(page, '对方的桌面')
  rt.review('确认页的文字说清楚了对方会得到哪些信息（DID、显示名称、头像），并说明不会共享联系人、文件等')
})

test('SSO-02.2 不是收件人的人拿到链接也进不去', async ({ rt }) => {
  const peer = peerSide('owner')
  needCrossZone(rt, peer, 'DID 联合登录')
  rt.need(peer.role, peer.zone)
  rt.need('user1')
  rt.need('user2')

  // 对端的所有者只给本 Zone 的 user1 发链接；user2 拿到同一个链接
  const recipient = await didOf(await rt.signIn('user1'))
  const owner = await rt.signIn(peer.role, { zone: peer.zone })
  await createWorkspace(owner.page, rt.name('RTP user1 only'))
  await owner.page.getByTestId('aiws-share').click()
  await owner.page.getByTestId('aiws-share-tab-entries').click()
  await owner.page.getByTestId('aiws-share-entry-did_login').check()
  await owner.page.getByTestId('aiws-share-audience').selectOption('directed')
  await owner.page.getByTestId('aiws-share-recipient').fill(recipient)
  await owner.page.getByTestId('aiws-share-entry-create').click()
  const input = owner.page.getByTestId('aiws-share-entry-link').first()
  await expect(input).toHaveValue(/\/sso\/share\//, { timeout: 60_000 })
  const link = await input.inputValue()

  const insecure = Boolean(zoneOf(zoneKey).insecure || zoneOf(peer.zone).insecure)
  const { page } = await rt.signIn('user2', { context: { ignoreHTTPSErrors: insecure } })
  await page.goto(link)
  const inputDid = page.getByTestId('sso-did-input')
  await expect(inputDid).toHaveValue(recipient)
  await expect(inputDid).toBeDisabled()
  await expect(page.getByTestId('sso-share-accept')).toHaveCount(0)
  await page.getByTestId('sso-did-submit').click()
  await page.waitForURL((url) => url.host === zoneHost(zoneKey), { timeout: 60_000 })
  await expect(page.getByTestId('sso-federate-denied')).toHaveAttribute('data-reason', 'session_ceiling_exceeded')
  await expect(page.getByTestId('sso-federate-approve')).toHaveCount(0)
  await expect(page.getByTestId('aiws-workspace'), '看不到工作区').toHaveCount(0)
  await rt.shot(page, '不是收件人打开链接')
  await rt.note('界面上的说明', (await page.locator('body').innerText()).slice(0, 500))
})
