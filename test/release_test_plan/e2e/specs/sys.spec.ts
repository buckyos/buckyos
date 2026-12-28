/**
 * 系统配置（cases/sys.md）：用户和联系人（SYS-01～SYS-10）、应用管理（SYS-20～SYS-26）。
 *
 * 黑盒：走真实登录页，在界面上操作，结果按用户看得到的判断（新用户在新的浏览器里登录、应用地址在没登录的浏览器里能不能打开）。
 * 建用户、建组、建联系人分组都用脚本自己建的，名字带 rt.tag；只删自己建的。不改所有者的密码，不删原有的用户和应用。
 *
 * 应用管理的用例用两个自发行的样本应用（samples/pikg/，打包方法见 cases/sys.md 的 SYS-25.1、SYS-26.1）：
 *   连连看（带脚本后端）：SYS-25、SYS-20、SYS-21；便签（纯前端）：SYS-26、SYS-22、SYS-23、SYS-08。
 * 各 Zone 的 pikg 要用这个 Zone 所有者的 DID 打包，放在样本目录的 S-PIKG/<Zone 代号>/ 下。
 * 也可以在 release.env.json 的 extra.sys.app 写一个已装好的网页应用的显示名，SYS-22、SYS-23、SYS-08 就用它。
 */
import { expect, openApp, test, type Rt, type Session } from '../lib/rt.ts'
import { runEnv, zoneKey, zoneOf } from '../lib/env.ts'
import { identityOf, openChat, openMyNetwork, sendFriendRequest, acceptFriendRequest, needCrossZone, peerSide } from '../lib/msg.ts'
import {
  T,
  addAvailability,
  addGroupMember,
  allAppNames,
  appAddress,
  appStatus,
  availabilityPreset,
  avatarPng,
  confirmSudo,
  createCollection,
  createUser,
  createUserGroup,
  deleteUserGroup,
  didOf,
  finishInstall,
  newPassword,
  groupCard,
  hasInstalledApp,
  nextNativeDialog,
  openAppDetail,
  openContact,
  openInstaller,
  openSelf,
  openUser,
  openUserGroups,
  openUsersAgents,
  reachConsent,
  relationAction,
  removeAvailability,
  removeGroupMember,
  removeUser,
  renameUserGroup,
  restoreUser,
  setAccountType,
  setAppRunning,
  setAvailability,
  signInWith,
  trySignIn,
  uninstallApp,
  userName,
  visit,
  visitLoggedOut,
  zoneHost,
  RUNNING,
  type AvailabilityPreset,
} from '../lib/sys.ts'
import { chooseFromDevice } from '../lib/ws.ts'

const sysExtra = (runEnv.extra?.sys ?? {}) as { app?: string; appMarker?: string }

/** 两个样本应用。showName、marker 与 samples/pikg/ 和 cases/sys.md 里写的一致。 */
const SAMPLE = {
  script: { file: `S-PIKG/${zoneKey}/rtp-lianliankan-0.1.0.pikg`, showName: 'RTP 连连看', marker: '连连看' },
  static: { file: `S-PIKG/${zoneKey}/rtp-note-0.1.0.pikg`, showName: 'RTP 便签', marker: '纯前端样本页' },
}

/** SYS-22、SYS-23、SYS-08 用的网页应用：extra.sys.app 指定的，或者便签样本 */
const target = sysExtra.app ? { showName: sysExtra.app, marker: sysExtra.appMarker } : { showName: SAMPLE.static.showName, marker: SAMPLE.static.marker }

/** 这个应用已经装好，就打开它的详情页；没装就 NOT_RUN，说明先跑哪个用例。 */
async function installedApp(rt: Rt, me: Session, app: { showName: string }, installedBy: string) {
  if (!(await hasInstalledApp(me.page, app.showName))) rt.notRun(`没有装 ${app.showName}：先跑 ${installedBy}，或在 extra.sys.app 指定一个已装的网页应用`)
  const detail = await openAppDetail(me.page, app.showName)
  return { detail, url: await appAddress(detail) }
}

/** 浏览器里的应用页：等到连连看的牌面出来（后端出的牌） */
async function openLianliankan(session: { context: Session['context'] }, url: string) {
  const page = await session.context.newPage()
  await expect(async () => {
    await page.goto(url, { waitUntil: 'domcontentloaded' })
    await expect(page.getByTestId('llk-tile')).toHaveCount(48, { timeout: 10_000 })
  }).toPass({ timeout: 300_000, intervals: [5_000, 10_000, 20_000] })
  await expect(page.getByTestId('llk-backend')).toContainText('后端正常')
  return page
}

/** 用例结束时把应用的访问范围改回原来的预设 */
async function restorePreset(me: Session, showName: string, preset: AvailabilityPreset) {
  const detail = await openAppDetail(me.page, showName)
  if ((await availabilityPreset(detail)) !== preset) await setAvailability(detail, preset)
}

/* ════════════════ 用户和联系人 ════════════════ */

test('SYS-01.1 设头像和简介，公开主页上看到的一致', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me)
  const them = await signInWith(rt, user)
  const root = await openUsersAgents(them.page)
  await openSelf(root, user.user)

  // 头像：「头像」→「选择图片」→ 从本设备选一张图 →「保存」
  await root.getByRole('button', { name: T('Avatar', '头像') }).click()
  await them.page.getByTestId('self-avatar-choose').click()
  await chooseFromDevice(them.page, avatarPng(rt))
  await them.page.getByTestId('self-avatar-save').click()
  await expect(root.getByTestId('self-profile-save-status')).toHaveText(T('Profile saved.', '资料已保存。'), { timeout: 60_000 })

  // 简介：「简介」→ 在弹出的输入框里写一句
  const bio = `RTP bio ${rt.tag}`
  const asked = nextNativeDialog(them.page, bio)
  await root.getByRole('button', { name: T('Bio', '简介') }).click()
  await asked
  await expect(root.getByTestId('self-profile-save-status')).toHaveText(T('Profile saved.', '资料已保存。'), { timeout: 60_000 })
  await expect(root.getByText(bio)).toBeVisible()
  await rt.shot(them.page, '资料页')

  // 「预览」应当打开公开主页
  const popup = them.page.context().waitForEvent('page', { timeout: 15_000 }).catch(() => null)
  await root.getByRole('button', { name: T('Preview', '预览') }).click()
  const preview = await popup
  if (preview) {
    await preview.waitForLoadState('domcontentloaded')
    await rt.shot(preview, '预览打开的页面')
    expect.soft(await preview.getByTestId('desktop-taskbar').count(), '「预览」打开的是公开主页，不是桌面').toBe(0)
  } else {
    expect.soft(preview, '「预览」打开一个新页面').not.toBeNull()
  }

  // 别人看到的公开主页：没登录的浏览器打开 HomeStation 的个人主页
  const pub = await (await rt.newContext()).newPage()
  await pub.goto(`${zoneOf(zoneKey).url}/homestation/${user.user}`)
  const profile = pub.getByTestId('hs-profile')
  await expect(profile).toBeVisible({ timeout: 60_000 })
  await rt.shot(pub, '公开主页（没登录的人）')
  await expect.soft(profile.getByRole('heading').first(), '公开主页上的名字').toContainText(user.displayName)
  await expect.soft(profile.getByText(bio), '公开主页上的简介与设置一致').toBeVisible()
  rt.review('公开主页上的头像与刚设的蓝色方块一致；社交账号的添加、公开、隐藏、删除按 SYS-01.2 人工检查')
})

test('SYS-02.1 管理员直接添加普通用户，新用户登录', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me, { type: 'user' })
  await rt.note('添加用户向导最后一步', user.review)
  await rt.shot(me.page, '管理员看到的新用户（含可用应用）')

  const them = await signInWith(rt, user)
  await rt.shot(them.page, '新用户的桌面')
  const apps = await allAppNames(them.page)
  await rt.note('新用户的所有应用', apps.join('\n'))
  if (await hasInstalledApp(me.page, target.showName)) {
    const detail = await openAppDetail(me.page, target.showName)
    if ((await availabilityPreset(detail)) === 'owner') expect.soft(apps, `只给所有者用的 ${target.showName} 不在新用户的应用里`).not.toContain(target.showName)
  }
  await openApp(them.page, 'files')
  await expect(them.page.getByTestId('window-files').or(them.page.getByTestId('mobile-app-header')).first()).toBeVisible({ timeout: 60_000 })
  await them.page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {})
  await rt.shot(them.page, '新用户的文件')
  rt.review('新用户的文件里只有他自己的内容，看不到所有者和别的用户的文件；所有应用里的应用与「用户与 Agent」上他的「可用应用」、按普通用户应有的一致')
})

test('SYS-02.2 管理员直接添加受限用户，新用户登录', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me, { type: 'limited' })
  await rt.note('添加用户向导最后一步', user.review)
  const them = await signInWith(rt, user)
  await rt.shot(them.page, '受限用户登录后看到的')
  if (await them.page.getByRole('button', { name: 'BuckyOS' }).first().isVisible()) {
    await rt.note('受限用户的所有应用', (await allAppNames(them.page)).join('\n'))
  }
  rt.review('受限用户只看得到按受限账号可以用的应用（「用户与 Agent」上的说明：受限账号自己没有应用和数据，只通过用户组、应用的访问范围得到），没有别人的文件')
})

test('SYS-03.1 用邀请链接添加一个其它 Zone 的用户，链接用过以后失效', async ({ rt }) => {
  const peer = peerSide('user1')
  needCrossZone(rt, peer, 'SYS-03 的受邀人要有另一个 Zone 的 DID，')
  rt.need(peer.role, peer.zone)
  const me = await rt.signIn('owner')
  const guest = await rt.signIn(peer.role, { zone: peer.zone })
  const did = await didOf(guest)

  // 管理员：「添加用户」→「邀请添加用户」，登录凭据选 BuckyOS DID，填对方的 DID
  const root = await openUsersAgents(me.page)
  await root.getByLabel(T('Add User', '添加用户')).click()
  await root.getByRole('button', { name: T('Invite a user to this Zone', '邀请添加用户') }).click()
  const localName = `rtpi-${rt.tag}`
  await root.getByLabel(T('Local username', '本地用户名')).fill(localName)
  await root.getByLabel(T('Login credential', '登录凭据')).selectOption('did')
  await root.getByLabel(T('Recipient DID', '收件人 DID')).fill(did)
  await root.getByRole('button', { name: T('Create invitation link', '创建邀请链接') }).click()
  const linkField = root.getByLabel(T('Invitation link', '邀请链接'))
  await expect(linkField).toHaveValue(/\/users\/invite\//, { timeout: 60_000 })
  const link = await linkField.inputValue()
  await rt.shot(me.page, '邀请链接')
  await rt.note('邀请链接', link)

  // 受邀人：在新的浏览器里打开链接，用自己 Zone 的身份确认，接受邀请
  const ctx = await rt.newContext(zoneKey, { ignoreHTTPSErrors: Boolean(zoneOf(zoneKey).insecure || zoneOf(peer.zone).insecure) })
  const page = await ctx.newPage()
  await page.goto(link)
  await expect(page.getByTestId('user-invite-page')).toBeVisible({ timeout: 60_000 })
  await reachConsent(page, guest.account, zoneHost(peer.zone), { did })
  await page.getByTestId('sso-federate-approve').click()
  await page.waitForURL((url) => url.host === zoneHost(zoneKey), { timeout: 60_000 })
  await page.getByTestId('user-invite-accept').click()
  await expect(page.getByTestId('user-invite-accepted')).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '邀请已接受')

  // 用 DID 登录这个 Zone
  await page.goto(`${zoneOf(zoneKey).url}/login`)
  await page.getByTestId('login-use-did').click()
  await reachConsent(page, guest.account, zoneHost(peer.zone), { did })
  await page.getByTestId('sso-federate-approve').click()
  await expect(page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '受邀人登录后的桌面')

  // 用过的链接：再打开，界面说已不可用
  const again = await (await rt.newContext()).newPage()
  await again.goto(link)
  await expect(again.getByTestId('user-invite-unavailable')).toBeVisible({ timeout: 60_000 })
  await rt.shot(again, '用过的链接')
  rt.review('过期失效按 SYS-03.2 隔天检查')
})

test('SYS-03.3 发链接邀请一个没有 BuckyOS 的人，他自己设密码加入，链接用过以后失效', async ({ rt }) => {
  const me = await rt.signIn('owner')

  // 管理员：「添加用户」→「邀请添加用户」，登录凭据用默认的「用户名和密码」
  const root = await openUsersAgents(me.page)
  await root.getByLabel(T('Add User', '添加用户')).click()
  await root.getByRole('button', { name: T('Invite a user to this Zone', '邀请添加用户') }).click()
  const user = userName(rt, 'rtpw')
  await root.getByLabel(T('Local username', '本地用户名')).fill(user)
  await expect(root.getByLabel(T('Login credential', '登录凭据'))).toHaveValue('password')
  await expect(root.getByLabel(T('Recipient DID', '收件人 DID'))).toHaveCount(0)
  await root.getByRole('button', { name: T('Create invitation link', '创建邀请链接') }).click()
  const linkField = root.getByLabel(T('Invitation link', '邀请链接'))
  await expect(linkField).toHaveValue(/\/users\/invite\/.+#s=/, { timeout: 60_000 })
  const link = await linkField.inputValue()
  await rt.shot(me.page, '邀请链接')

  // 受邀的人：在没登录过这个 Zone 的浏览器里打开链接，填显示名称和密码
  const page = await (await rt.newContext()).newPage()
  await page.goto(link)
  const form = page.getByTestId('user-invite-password-form')
  await expect(form).toBeVisible({ timeout: 60_000 })
  const displayName = `RTP ${user}`
  const password = newPassword(rt)
  await form.getByLabel(T('Display name (optional)', '显示名称（可选）')).fill(displayName)
  await form.getByLabel(T('Password', '密码'), { exact: true }).fill(password)
  await form.getByLabel(T('Confirm password', '确认密码')).fill(password)
  await rt.shot(page, '设显示名称和密码')
  await page.getByTestId('user-invite-password-submit').click()
  await expect(page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
  await rt.shot(page, '受邀人进入的桌面')

  // 换一台设备，用这个用户名和刚设的密码登录
  const again = await signInWith(rt, { user, password })
  await rt.shot(again.page, '用用户名和密码登录')

  // 用过的链接：再打开只指向登录，不能再设密码
  const used = await (await rt.newContext()).newPage()
  await used.goto(link)
  await expect(used.getByTestId('user-invite-accepted')).toBeVisible({ timeout: 60_000 })
  await expect(used.getByTestId('user-invite-password-form')).toHaveCount(0)
  await rt.shot(used, '用过的链接')
  rt.review(`受邀人桌面上显示的名字是「${displayName}」`)
})

test('SYS-04.1 管理员修改普通用户的密码', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me)
  const root = await openUsersAgents(me.page)
  await openUser(root, user.user, user.displayName)
  await rt.shot(me.page, '用户详情页')
  const change = root.getByRole('button', { name: /change password|reset password|set password|修改密码|重设密码|重置密码/i })
  await expect(change, '用户详情页上有修改密码的入口').toBeVisible({ timeout: 10_000 })

  // 下面按通常的做法写：对话框里填新密码，管理员密码确认。入口做好后按实际界面核对。
  const fresh = `${user.password}-n`
  await change.click()
  const dialog = me.page.getByRole('dialog').last()
  for (const input of await dialog.locator('input[type="password"]').all()) await input.fill(fresh)
  await dialog.locator('input[type="password"]').last().press('Enter')
  await confirmSudo(me.page, me.account.password).catch(() => {})
  expect((await trySignIn(rt, { user: user.user, password: fresh })).ok, '新密码能登录').toBe(true)
  const old = await trySignIn(rt, user)
  expect(old.ok, '旧密码不能登录').toBe(false)
  await rt.shot(old.page, '旧密码登录')
})

test('SYS-05.1 管理员删除用户：不能再登录，数据按说明保留', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me)

  // 删除前，用户在自己的资料里留一句简介，作为“他的数据”
  const them = await signInWith(rt, user)
  const mine = await openUsersAgents(them.page)
  await openSelf(mine, user.user)
  const bio = `RTP bio before deletion ${rt.tag}`
  const asked = nextNativeDialog(them.page, bio)
  await mine.getByRole('button', { name: T('Bio', '简介') }).click()
  await asked
  await expect(mine.getByText(bio)).toBeVisible({ timeout: 60_000 })

  const root = await openUsersAgents(me.page)
  const explanation = await removeUser(me.page, root, user, me.account.password)
  await rt.note('删除时界面的说明', explanation)
  await rt.shot(me.page, '删除以后的用户列表')

  const attempt = await trySignIn(rt, user)
  expect(attempt.ok, '删掉的用户不能再登录').toBe(false)
  await rt.note('删掉的用户登录时的提示', attempt.error)
  await rt.shot(attempt.page, '删掉的用户登录')

  // 界面说“保留原身份和数据，管理员可以恢复原账号”：照说明恢复，原来的数据还在
  expect.soft(explanation, '删除时说明了数据怎么处理').toMatch(/retain|restore|保留|恢复/i)
  await restoreUser(me.page, root, user.user, me.account.password)
  const back = await signInWith(rt, user)
  const again = await openUsersAgents(back.page)
  await openSelf(again, user.user)
  await expect(again.getByText(bio), '恢复后原来的数据还在').toBeVisible({ timeout: 60_000 })
  await rt.shot(back.page, '恢复后的资料页')
})

test('SYS-05.2 不能删除自己和 Zone 的所有者', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const root = await openUsersAgents(me.page)
  await openSelf(root, me.account.user)
  await expect(root.getByTestId('local-user-delete'), '自己的资料页上没有「移除用户」').toHaveCount(0)

  // 另建一个管理员，看他能不能删除所有者。只看界面给不给这个操作，不点确认，免得真把所有者删掉。
  const admin = await createUser(rt, me)
  await setAccountType(me.page, root, admin.user, admin.displayName, 'admin')
  try {
    const them = await signInWith(rt, admin)
    const list = await openUsersAgents(them.page)
    const ownerEntry = list.locator(`[data-entity-id="${me.account.user}"]`)
    if (await ownerEntry.count()) {
      await ownerEntry.first().click()
      await them.page.waitForLoadState('networkidle', { timeout: 15_000 }).catch(() => {})
      await rt.shot(them.page, '另一个管理员打开所有者')
      await expect.soft(list.getByTestId('local-user-delete'), '别的管理员看不到删除所有者的按钮').toHaveCount(0)
    } else {
      await rt.note('所有者', '别的管理员的列表里没有所有者这一项')
    }
    await openSelf(list, admin.user)
    await expect.soft(list.getByTestId('local-user-delete'), '管理员自己的资料页上没有「移除用户」').toHaveCount(0)
  } finally {
    // 只删脚本自己建的这个管理员
    await removeUser(me.page, await openUsersAgents(me.page), admin, me.account.password).catch(() => {})
  }
})

test('SYS-06.1 修改自己的密码', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const user = await createUser(rt, me)
  const them = await signInWith(rt, user)
  const root = await openUsersAgents(them.page)
  await openSelf(root, user.user)
  // 「安全与账号」一节：标题的外两层是整块卡片
  const security = root.getByRole('heading', { name: T('Security & Account', '安全与账号') }).locator('xpath=../..')
  await security.scrollIntoViewIfNeeded().catch(() => {})
  await security.getByRole('button', { name: T('Change', '修改') }).click()
  const dialog = them.page.getByRole('dialog').filter({ has: them.page.locator('input[type="password"]') })
  await rt.shot(them.page, '点「修改」以后')
  await expect(dialog, '点「修改」出现修改密码的对话框').toBeVisible({ timeout: 10_000 })

  // 下面按通常的做法写：当前密码、新密码、确认新密码。对话框做好后按实际界面核对。
  const fresh = `${user.password}-n`
  const inputs = await dialog.locator('input[type="password"]').all()
  await inputs[0].fill(user.password)
  for (const input of inputs.slice(1)) await input.fill(fresh)
  await inputs[inputs.length - 1].press('Enter')
  await expect(dialog).toHaveCount(0, { timeout: 60_000 })
  expect((await trySignIn(rt, { user: user.user, password: fresh })).ok, '新密码能登录').toBe(true)
  expect((await trySignIn(rt, user)).ok, '旧密码不能登录').toBe(false)
})

test('SYS-07.1 登录页的「忘记密码？」给出找回的指引', async ({ rt }) => {
  const page = await (await rt.newContext()).newPage()
  await page.goto(`${zoneOf(zoneKey).url}/`)
  await expect(page.getByLabel(T('Username', '用户名'))).toBeVisible({ timeout: 60_000 })
  const before = page.url()
  const link = page.getByTestId('login-forgot-password')
  await expect(link, '有「忘记密码？」').toHaveText(T('Forgot password?', '忘记密码？'))
  await link.click()
  const help = page.getByTestId('login-forgot-password-help')
  await expect(help, '表单下方就地展开说明').toBeVisible()
  await rt.shot(page, '点「忘记密码？」以后')
  expect(page.url(), '不跳页').toBe(before)
  await expect.soft(help.getByTestId('login-forgot-password-owner'), 'Zone 是自己的：用 BuckyOS App 重设').toContainText('BuckyOS App')
  await expect.soft(help, 'App 密码也忘了：用助记词导入').toContainText(/mnemonic|助记词/)
  await expect.soft(help.getByTestId('login-forgot-password-member'), '其他成员：找管理员').toContainText(/administrator|管理员/)
  await link.click()
  await expect(help, '再点一次收起').toHaveCount(0)
  rt.review('照指引重设密码、登录、数据都在：按 SYS-07.2 人工执行')
})

test('SYS-08.1 用户组：按组授权应用，成员变动后权限跟着变', async ({ rt }) => {
  rt.covers('SYS-23')
  const me = await rt.signIn('owner')
  const { url } = await installedApp(rt, me, target, 'SYS-26.1')
  const a = await createUser(rt, me, { base: 'rtpa' })
  const b = await createUser(rt, me, { base: 'rtpb' })
  const group = await createUserGroup(rt, me.page)
  await addGroupMember(me.page, group, a)
  await rt.shot(me.page, '用户组和成员')

  let detail = await openAppDetail(me.page, target.showName)
  const preset = await availabilityPreset(detail)
  const opens = async (user: typeof a) => (await visit((await signInWith(rt, user)).context, url, target.marker)).opened
  try {
    await setAvailability(detail, 'selected')
    await addAvailability(detail, `group:${group.id}`)
    await rt.shot(me.page, '访问范围：指定的组')
    expect.soft(await opens(a), '组里的 A 能打开').toBe(true)
    expect.soft(await opens(b), '组外的 B 打不开').toBe(false)

    // 成员变动：A 移出，B 加入。各自重新登录后看
    await removeGroupMember(me.page, group, a.displayName)
    await addGroupMember(me.page, group, b)
    expect.soft(await opens(a), '移出组后 A 打不开').toBe(false)
    expect.soft(await opens(b), '加入组后 B 能打开').toBe(true)

    // 改名不影响授权
    const renamed = await renameUserGroup(me.page, group, `${group.name} 改名`)
    await expect(groupCard(await openUserGroups(me.page), group.id)).toContainText(renamed.name)
    expect.soft(await opens(b), '组改名后 B 仍能打开').toBe(true)

    // 删除组：授权跟着没了
    await deleteUserGroup(me.page, renamed)
    expect.soft(await opens(b), '组删除后 B 打不开').toBe(false)
    detail = await openAppDetail(me.page, target.showName)
    await rt.shot(me.page, '组删除后的访问范围')
  } finally {
    await restorePreset(me, target.showName, preset).catch(() => {})
  }
  rt.review('按组授权文件夹按 SYS-08.2 人工检查')
})

test('SYS-09.1 用户组的成员里能选联系人组', async ({ rt }) => {
  rt.need('user1')
  const me = await rt.signIn('owner')
  const friend = await identityOf(await rt.signIn('user1'))
  const net = await openMyNetwork(me.page)
  const collection = `RTP contact group ${rt.tag}`
  await createCollection(net, collection, [friend.name])
  await rt.shot(me.page, '我的网络里的联系人组')

  const group = await createUserGroup(rt, me.page)
  const select = groupCard(await openUserGroups(me.page), group.id).getByLabel(T(`Add a member to ${group.name}`, `向 ${group.name} 添加成员`))
  const options = (await select.locator('option').allInnerTexts()).map((text) => text.trim())
  await rt.note('「添加成员…」里的选项', options.join('\n'))
  await select.click().catch(() => {})
  await rt.shot(me.page, '添加成员的选项')
  await me.page.keyboard.press('Escape')
  expect(options.some((text) => text.includes(collection)), '「添加成员…」里能选到联系人组').toBe(true)
  rt.review('联系人组里其它 Zone 的好友得到权限、增减成员、移出后收回：按 SYS-09.2 人工执行')
})

test('SYS-10.1 联系人：加好友、分组、解除好友、删除，MessageHub 里一致', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const a = await createUser(rt, me, { base: 'rtpa' })
  const b = await createUser(rt, me, { base: 'rtpb' })
  const sa = await signInWith(rt, a)
  const sb = await signInWith(rt, b)
  const didB = await didOf(sb)

  // 加好友：A 发请求，B 接受
  const note = `RTP ${rt.tag}`
  const outcome = await sendFriendRequest(sa.page, didB, note)
  await rt.note('加好友的结果', outcome)
  if (outcome === 'request_pending' || outcome === 'request_queued') await acceptFriendRequest(sb.page, note)

  // 分组：A 把 B 放进一个分组
  const net = await openMyNetwork(sa.page)
  const collection = `RTP グループ ${rt.tag}`
  await createCollection(net, collection, [b.displayName])
  await rt.shot(sa.page, 'A 的分组')

  // MessageHub 里能找到 B 并发起聊天
  await openChat(sa.page, didB, { did: didB })
  await rt.shot(sa.page, 'A 在 MessageHub 里和 B 的会话')

  // 导入：我的网络里应当有导入联系人的入口
  const net2 = await openMyNetwork(sa.page)
  await expect.soft(net2.getByRole('button', { name: /import|导入/i }).first(), '我的网络里有「导入」联系人的入口').toBeVisible({ timeout: 5_000 })

  // 移出分组：在分组里点开 B，「移出分组」
  await net2.getByTestId(`nav-collection-${collection}`).click()
  await net2.getByTestId('my-network-person').filter({ hasText: b.displayName }).first().getByRole('button').first().click()
  await relationAction(sa.page, net2.getByTestId('contact-detail'), 'remove_from_collection')
  await expect.soft(net2.getByTestId('my-network-person').filter({ hasText: b.displayName }), '移出后分组里没有 B').toHaveCount(0, { timeout: 30_000 })

  // 解除好友、删除联系人
  let detail = await openContact(net2, b.displayName)
  await relationAction(sa.page, detail, 'unfriend')
  await rt.shot(sa.page, '解除好友以后')
  detail = await openContact(net2, b.displayName).catch(() => detail)
  await relationAction(sa.page, detail, 'remove_contact').catch(async (error) => rt.note('删除联系人', String(error)))
  await rt.shot(sa.page, '删除联系人以后')

  // B 那边：A 不再是好友
  const netB = await openMyNetwork(sb.page)
  await netB.getByTestId('nav-friends').click()
  await expect.soft(netB.getByTestId('my-network-person').filter({ hasText: a.displayName }), 'B 的好友里不再有 A').toHaveCount(0, { timeout: 60_000 })
  await rt.shot(sb.page, 'B 的好友')
  rt.review('MessageHub 的联系人、会话列表和发起聊天里，对 B 的显示与我的网络一致（解除好友、删除后不再当作好友）')
})

/* ════════════════ 应用管理 ════════════════ */

test('SYS-26.1 安装自发行的纯前端 pikg', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const file = rt.sample(SAMPLE.static.file)
  const already = await hasInstalledApp(me.page, SAMPLE.static.showName)
  const trust = await openInstaller(me.page, file)
  await rt.shot(me.page, '安装前的说明')
  await rt.note('安装前的说明', JSON.stringify(trust, null, 2))
  expect.soft(trust.source, '看得到包从哪来').not.toBe('')
  expect.soft(trust.signer, '看得到谁签的').not.toBe('')
  expect.soft(trust.risk, '看得到风险等级').not.toBe('')
  expect.soft(trust.permissions, '看得到要哪些权限').not.toBe('')
  if (already) {
    await rt.note('安装', `${SAMPLE.static.showName} 已经装过：只检查安装前的说明和地址`)
    await me.page.keyboard.press('Escape')
  } else {
    await finishInstall(me.page, me.account.password)
    await rt.shot(me.page, '安装完成')
    await me.page.keyboard.press('Escape')
  }
  const detail = await openAppDetail(me.page, SAMPLE.static.showName)
  const url = await appAddress(detail)
  await rt.note('应用地址', url)
  const page = await me.context.newPage()
  await expect(async () => {
    await page.goto(url, { waitUntil: 'domcontentloaded' })
    await expect(page.getByTestId('note-marker')).toBeVisible({ timeout: 10_000 })
  }).toPass({ timeout: 300_000, intervals: [5_000, 10_000, 20_000] })
  await page.getByTestId('note-text').fill(`RTP ${rt.tag}`)
  await expect(page.getByTestId('note-state')).toContainText(/已保存/)
  await page.reload()
  await expect(page.getByTestId('note-text'), '页面能用：写下的内容刷新后还在').toHaveValue(`RTP ${rt.tag}`)
  await rt.shot(page, '纯前端应用')
  rt.review('安装说明里的来源、签名人、风险等级、权限与这个包相符（见 cases/sys.md SYS-26.1 的检查）')
})

test('SYS-25.1 安装自发行的连连看（带脚本后端）', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const file = rt.sample(SAMPLE.script.file)
  const already = await hasInstalledApp(me.page, SAMPLE.script.showName)
  const trust = await openInstaller(me.page, file)
  await rt.shot(me.page, '安装前的说明')
  await rt.note('安装前的说明', JSON.stringify(trust, null, 2))
  expect.soft(trust.source, '看得到包从哪来').not.toBe('')
  expect.soft(trust.signer, '看得到谁签的').not.toBe('')
  expect.soft(trust.risk, '看得到风险等级').not.toBe('')
  expect.soft(trust.permissions, '看得到要哪些权限').toMatch(/notification|通知/i)
  if (already) {
    await rt.note('安装', `${SAMPLE.script.showName} 已经装过：只检查安装前的说明和功能`)
    await me.page.keyboard.press('Escape')
  } else {
    await finishInstall(me.page, me.account.password)
    await rt.shot(me.page, '安装完成')
    await me.page.keyboard.press('Escape')
  }
  const detail = await openAppDetail(me.page, SAMPLE.script.showName)
  const url = await appAddress(detail)
  await rt.note('应用地址', url)

  // 前端：牌面出来；后端：牌是后端出的，名字存在后端，刷新后还在
  const page = await openLianliankan(me, url)
  const name = `RTP ${rt.tag}`
  await page.getByTestId('llk-name-input').fill(name)
  await page.getByTestId('llk-name-save').click()
  await expect(page.getByTestId('llk-player')).toHaveText(name)
  await page.reload()
  await expect(page.getByTestId('llk-player'), '后端记住了名字').toHaveText(name, { timeout: 60_000 })
  await rt.shot(page, '连连看')
  rt.review('安装说明里的来源、签名人、风险等级、权限与这个包相符；玩一局，通关后成绩出现在“最好成绩”里')
})

test('SYS-20.1 停止应用：谁都打不开，数据保留；重新启动后恢复', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const { detail, url } = await installedApp(rt, me, SAMPLE.script, 'SYS-25.1')
  const page = await openLianliankan(me, url)
  const name = `RTP before stopping ${rt.tag}`
  await page.getByTestId('llk-name-input').fill(name)
  await page.getByTestId('llk-name-save').click()
  await expect(page.getByTestId('llk-player')).toHaveText(name)
  await page.close()

  try {
    await setAppRunning(detail, false)
    await rt.shot(me.page, '停止以后的详情页')
    const owner = await visit(me.context, url, SAMPLE.script.marker)
    expect(owner.opened, '停止后所有者自己也打不开').toBe(false)
    await rt.note('停止后打开地址', JSON.stringify({ status: owner.status, url: owner.finalUrl, text: owner.text.slice(0, 300) }))
    const guest = await visitLoggedOut(rt, url, SAMPLE.script.marker)
    expect(guest.opened, '停止后没登录的人也打不开').toBe(false)
  } finally {
    const again = await openAppDetail(me.page, SAMPLE.script.showName)
    if (!RUNNING.test(await appStatus(again))) await setAppRunning(again, true)
  }
  const back = await openLianliankan(me, url)
  await expect(back.getByTestId('llk-player'), '重新启动后数据还在').toHaveText(name, { timeout: 60_000 })
  await rt.shot(back, '重新启动后')
  rt.review('停止后重启电脑仍是停止：按 SYS-20.2 人工执行')
})

test('SYS-21.1 删除应用并保留数据，重装后数据还在', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const file = rt.sample(SAMPLE.script.file)
  const { url } = await installedApp(rt, me, SAMPLE.script, 'SYS-25.1')
  const page = await openLianliankan(me, url)
  const name = `RTP before deletion ${rt.tag}`
  await page.getByTestId('llk-name-input').fill(name)
  await page.getByTestId('llk-name-save').click()
  await expect(page.getByTestId('llk-player')).toHaveText(name)
  await page.close()

  await uninstallApp(me.page, SAMPLE.script.showName, true, me.account.password)
  await rt.shot(me.page, '卸载（保留数据）以后')
  const gone = await visit(me.context, url, SAMPLE.script.marker)
  expect(gone.opened, '删除后地址打不开').toBe(false)
  await rt.note('删除后打开地址', JSON.stringify({ status: gone.status, url: gone.finalUrl, text: gone.text.slice(0, 300) }))

  await openInstaller(me.page, file)
  await finishInstall(me.page, me.account.password)
  await me.page.keyboard.press('Escape')
  const back = await openLianliankan(me, url)
  await expect(back.getByTestId('llk-player'), '保留数据重装后，原来的数据还在').toHaveText(name, { timeout: 60_000 })
  await rt.shot(back, '重装后')
})

test('SYS-21.2 删除应用并删除数据，重装后是空的', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const file = rt.sample(SAMPLE.script.file)
  const { url } = await installedApp(rt, me, SAMPLE.script, 'SYS-25.1')
  const page = await openLianliankan(me, url)
  await page.getByTestId('llk-name-input').fill(`RTP before data deletion ${rt.tag}`)
  await page.getByTestId('llk-name-save').click()
  await page.close()

  await uninstallApp(me.page, SAMPLE.script.showName, false, me.account.password)
  expect((await visit(me.context, url, SAMPLE.script.marker)).opened, '删除后地址打不开').toBe(false)
  await openInstaller(me.page, file)
  await finishInstall(me.page, me.account.password)
  await me.page.keyboard.press('Escape')
  const back = await openLianliankan(me, url)
  await expect(back.getByTestId('llk-player'), '删除数据后重装，原来的名字没有了').toHaveText(/未设置/, { timeout: 60_000 })
  await rt.shot(back, '删除数据重装后')
})

test('SYS-22.1 设为公开：没登录的人能打开，改回去以后不能', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const { detail, url } = await installedApp(rt, me, target, 'SYS-26.1')
  const preset = await availabilityPreset(detail)
  try {
    if (preset !== 'owner') await setAvailability(detail, 'owner')
    const before = await visitLoggedOut(rt, url, target.marker)
    expect.soft(before.opened, '没公开时没登录的人打不开').toBe(false)

    await setAvailability(detail, 'public')
    await rt.shot(me.page, '访问范围：所有人含访客')
    const open = await visitLoggedOut(rt, url, target.marker)
    expect(open.opened, '公开后没登录的人能打开').toBe(true)

    await setAvailability(detail, 'owner')
    const closed = await visitLoggedOut(rt, url, target.marker)
    expect(closed.opened, '改回「只有我」后没登录的人打不开').toBe(false)
    await rt.note('改回以后没登录的人看到的', `${closed.finalUrl}\n${closed.text.slice(0, 300)}`)
  } finally {
    await restorePreset(me, target.showName, preset).catch(() => {})
  }
})

test('SYS-23.1 指定可见的用户：只有他看得到、打得开', async ({ rt }) => {
  const me = await rt.signIn('owner')
  const { detail, url } = await installedApp(rt, me, target, 'SYS-26.1')
  const a = await createUser(rt, me, { base: 'rtpa' })
  const b = await createUser(rt, me, { base: 'rtpb' })
  const preset = await availabilityPreset(detail)
  try {
    const d = await openAppDetail(me.page, target.showName)
    await setAvailability(d, 'selected')
    await addAvailability(d, `user:${a.user}`)
    await rt.shot(me.page, '访问范围：指定 A')

    const sa = await signInWith(rt, a)
    const appsA = await allAppNames(sa.page)
    expect.soft(appsA, 'A 的所有应用里有它').toContain(target.showName)
    expect.soft((await visit(sa.context, url, target.marker)).opened, 'A 打得开').toBe(true)

    const sb = await signInWith(rt, b)
    const appsB = await allAppNames(sb.page)
    expect.soft(appsB, 'B 的所有应用里没有它').not.toContain(target.showName)
    expect.soft((await visit(sb.context, url, target.marker)).opened, 'B 打不开').toBe(false)
    await rt.shot(sb.page, 'B 的桌面')

    await removeAvailability(await openAppDetail(me.page, target.showName), a.user)
    expect.soft((await visit((await signInWith(rt, a)).context, url, target.marker)).opened, '移出后 A 打不开').toBe(false)
  } finally {
    await restorePreset(me, target.showName, preset).catch(() => {})
  }
})
