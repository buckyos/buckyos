/**
 * MessageHub 和“我的网络”的用户动作，给 MSG 用例、冒烟第 5 步和用户旅程共用。
 *
 * 全部通过界面操作：从桌面打开应用，在对话框里找人、发消息、加好友、建群。
 * 选择器跟随已经在真实 Zone 上验证过的 DV（src/frame/desktop/tests/dv/*.spec.ts、tests/e2e/real/*.real.spec.ts），
 * 界面语言是 en-US（rt.newContext 固定了 locale）。
 */
import { basename } from 'node:path'
import { expect, type Locator, type Page } from '@playwright/test'
import { peerKey, zoneKey, zoneOf, type Role } from './env.ts'
import { openApp, type Rt, type Session } from './rt.ts'

/* ── 双 Zone 的对端 ─────────────────────────────────────────────── */

export interface PeerSide {
  zone: string
  role: Role
  /** 对端在另一个 Zone 上。为 false 时是调试用的同 Zone 退化：对端换成本 Zone 的 user1 */
  crossZone: boolean
}

/**
 * 双 Zone 用例的另一方。正式执行时是对端 Zone（RTP_PEER）的 owner；
 * 只配了一个 Zone 调试脚本时，对端就是本 Zone，换成 user1，让两边仍然是两个人。
 */
export function peerSide(role: Role = 'owner'): PeerSide {
  if (peerKey !== zoneKey) return { zone: peerKey, role, crossZone: true }
  return { zone: zoneKey, role: role === 'owner' ? 'user1' : role === 'user1' ? 'user2' : role, crossZone: false }
}

/** 双 Zone 的用例只在对端真是另一个 Zone 时才有结论；同 Zone 调试时记为 NOT_RUN。 */
export function needCrossZone(rt: Rt, peer: PeerSide, what: string) {
  if (!peer.crossZone) rt.notRun(`${what}需要两个 Zone：环境里只有 ${zoneKey}（设 RTP_PEER 指向另一个 Zone）`)
}

export function describeSide(zone: string, role: Role) {
  return `${zone}.${role}（${zoneOf(zone).url}）`
}

/* ── 应用和身份 ─────────────────────────────────────────────────── */

/** 应用在桌面上的窗口；手机上应用占满屏幕，没有窗口，就用整个页面。 */
export async function appRoot(page: Page, appId: string): Promise<Locator> {
  const win = page.getByTestId(`window-${appId}`)
  if (await win.count()) return win
  return page.locator('body')
}

/** 从桌面的“所有应用”打开 MessageHub，等列表出来。 */
export async function openMessageHub(page: Page): Promise<Locator> {
  if (!(await page.getByTestId('window-messagehub').count())) await openApp(page, 'messagehub')
  await expect(page.getByTestId('hub-create-menu').or(page.getByTestId('mobile-header-more')).first()).toBeVisible({ timeout: 60_000 })
  return appRoot(page, 'messagehub')
}

/** 从桌面打开“我的网络”。 */
export async function openMyNetwork(page: Page): Promise<Locator> {
  if (!(await page.getByTestId('window-my-network').count())) await openApp(page, 'my-network')
  const root = await appRoot(page, 'my-network')
  await expect(root.getByTestId('my-network')).toBeVisible({ timeout: 60_000 })
  return root
}

export interface Identity {
  did: string
  name: string
}

/**
 * 登录用户自己的 DID 和显示名：用户在「用户与 Agent」的“我”页面上看到、复制给别人的那一个。
 * 在同一个浏览器上下文里另开一页读取，不影响当前页面。
 */
export async function identityOf(session: Session): Promise<Identity> {
  const page = await session.context.newPage()
  try {
    await page.goto(`${session.origin}/app/users-agents/self`)
    const copy = page.getByRole('button', { name: 'Copy DID', exact: true }).first()
    await expect(copy).toBeVisible({ timeout: 60_000 })
    const did = (await copy.locator('xpath=preceding-sibling::code[1]').innerText()).trim()
    // 名字是和 DID 同一块头部里的 h2；页面上别的 h2（侧栏的「Internal Entities」）不是
    const name = (await copy.locator('xpath=ancestor::div[.//h2][1]//h2').first().innerText()).trim()
    expect(did).toMatch(/^did:/)
    return { did, name }
  } finally {
    await page.close()
  }
}

/* ── 单聊 ─────────────────────────────────────────────────────── */

/** MessageHub 的「发起聊天」：按 DID 或名字找到对方，打开和他的会话。 */
export async function openChat(page: Page, query: string, options: { did?: string } = {}) {
  const hub = await openMessageHub(page)
  const phoneMenu = page.getByTestId('mobile-header-more')
  if (await hub.getByTestId('hub-create-menu').isVisible().catch(() => false)) {
    await hub.getByTestId('hub-create-menu').click()
    await page.getByTestId('new-chat').click()
  } else {
    await phoneMenu.click()
    await page.getByRole('menuitem', { name: 'New chat', exact: true }).click()
  }
  const dialog = page.getByRole('dialog', { name: 'New chat' })
  await dialog.getByTestId('new-chat-search').fill(query)
  const did = options.did ?? (query.startsWith('did:') ? query : undefined)
  const option = did ? dialog.locator(`[data-testid="new-chat-option"][data-entity-id="${did}"]`) : dialog.getByRole('option').first()
  await expect(option).toBeVisible({ timeout: 60_000 })
  await option.click()
  await dialog.getByTestId('new-chat-enter').click()
  await expect(dialog).toHaveCount(0)
  await expect(composer(page)).toBeVisible({ timeout: 60_000 })
}

/** 当前会话的输入区 */
export function composer(page: Page): Locator {
  return page.getByTestId('message-composer').filter({ visible: true }).first()
}

/** 当前会话的消息列表 */
export function history(page: Page): Locator {
  return page.getByTestId('conversation-history').filter({ visible: true }).first()
}

/** 会话里带某段文字的那条消息（文字、带附件、图片视频都算） */
export function messageWith(page: Page, text: string): Locator {
  return history(page).locator('[data-testid="message-bubble"], [data-testid="message-attachments"], [data-testid="message-media"]').filter({ hasText: text })
}

/** 通过系统文件选择器的「从当前设备选择文件」把本机文件加进草稿。 */
export async function attachFiles(page: Page, files: string | string[]) {
  const list = Array.isArray(files) ? files : [files]
  await composer(page).getByRole('button', { name: 'Add attachment', exact: true }).click()
  const dialog = page.getByTestId('select-dialog')
  await expect(dialog).toBeVisible()
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('select-local').click()
  await (await chooser).setFiles(list)
  await expect(dialog).toHaveCount(0)
  for (const file of list) await expect(composer(page).getByRole('button', { name: `Remove ${basename(file)}`, exact: true })).toBeVisible()
}

/** 「选择文件夹」→「从当前设备选择文件夹」，把本机的一个文件夹加进草稿。 */
export async function attachFolder(page: Page, dir: string) {
  await composer(page).getByRole('button', { name: 'Choose folder', exact: true }).click()
  const dialog = page.getByTestId('select-dialog')
  await expect(dialog).toBeVisible()
  const chooser = page.waitForEvent('filechooser')
  await dialog.getByTestId('select-local').click()
  await (await chooser).setFiles(dir)
  await expect(dialog).toHaveCount(0)
}

export interface Sent {
  /** 发出的那条消息 */
  message: Locator
  /** 点「发送」的时刻 */
  sentAt: number
}

/** 输入文字（可带本机文件），点「发送」，等到这条消息离开“发送中”。 */
export async function sendMessage(page: Page, text: string, files: string[] = [], options: { timeout?: number; wait?: boolean } = {}): Promise<Sent> {
  if (files.length) await attachFiles(page, files)
  const input = composer(page).locator('textarea')
  await input.fill(text)
  const sentAt = Date.now()
  await composer(page).getByRole('button', { name: 'Send', exact: true }).click()
  const message = messageWith(page, text).last()
  await expect(message).toBeVisible({ timeout: 60_000 })
  if (options.wait !== false) await waitSent(message, options.timeout ?? (files.length ? 600_000 : 60_000))
  return { message, sentAt }
}

/** 等一条自己发的消息上传完、不再是“发送中”。失败（“未送达”）直接报错。 */
export async function waitSent(message: Locator, timeout = 60_000) {
  await expect(message.getByTestId('upload-progress')).toHaveCount(0, { timeout })
  const status = message.getByTestId('delivery-status').first()
  await expect(status).not.toHaveAttribute('data-status', 'sending', { timeout })
  const value = await status.getAttribute('data-status')
  if (value === 'failed') throw new Error(`消息没有送达：${(await message.innerText()).slice(0, 200)}`)
  return value
}

export interface Seen {
  message: Locator
  /** 看到这条消息的时刻；和发送方的 sentAt 相减就是“发出到看到”的用时 */
  seenAt: number
}

/** 等对方的消息出现在当前会话里。 */
export async function waitForMessage(page: Page, text: string, timeout = 120_000): Promise<Seen> {
  const message = messageWith(page, text).last()
  await expect(message).toBeVisible({ timeout })
  return { message, seenAt: Date.now() }
}

/**
 * 一边发、一边等：接收方的会话先打开，发送方点「发送」，两边同时计时。
 * 返回发送方的消息、接收方看到的消息、从点「发送」到对方看到的毫秒数。
 */
export async function sendAndSee(sender: Page, receiver: Page, text: string, files: string[] = [], timeout = 120_000) {
  const seen = waitForMessage(receiver, text, timeout + (files.length ? 600_000 : 0))
  const sent = await sendMessage(sender, text, files)
  const got = await seen
  return { sent: sent.message, received: got.message, ms: got.seenAt - sent.sentAt }
}

/** 图片真的显示出来了：元素可见，并且浏览器已经解码出像素。 */
export async function expectImageShown(image: Locator, timeout = 120_000) {
  await expect(image).toBeVisible({ timeout })
  await expect.poll(() => image.evaluate(node => (node instanceof HTMLImageElement ? node.complete && node.naturalWidth : 1)), { timeout }).toBeGreaterThan(0)
}

/**
 * 会话里每条消息的正文，按显示顺序，一条消息一项；用于比较两端看到的顺序。
 * 取的是消息自己的文字，不含发送人的名字和回复里引用的原文。
 */
export async function messageTexts(page: Page, filter?: RegExp): Promise<string[]> {
  const messages = history(page).locator('[data-testid="message-bubble"], [data-testid="message-attachments"], [data-testid="message-media"]')
  const texts = await messages.evaluateAll(nodes => nodes.map(node => {
    const body = node.querySelector('.mh-markdown, [data-testid="message-attachments-text"], [data-testid="message-media-caption"], p.whitespace-pre-wrap, p.mh-big-emoji')
    return ((body as HTMLElement | null)?.innerText ?? '').trim()
  }))
  const shown = texts.filter(Boolean)
  return filter ? shown.filter(text => filter.test(text)) : shown
}

/* ── 好友（我的网络） ───────────────────────────────────────────── */

export type FriendOutcome = 'friends' | 'request_pending' | 'request_queued' | 'request_failed' | 'already'

/**
 * 「我的网络」→「加好友」：输入对方的 DID，「查看」对方的名片，点「加好友」。
 * 返回界面给出的结果；已经是好友时返回 'already'。
 */
export async function sendFriendRequest(page: Page, did: string, note = '', onOutcome?: () => Promise<unknown>): Promise<FriendOutcome> {
  const root = await openMyNetwork(page)
  await root.getByTestId('my-network-add-friend').click()
  const dialog = page.getByRole('dialog', { name: 'Add Friend / Contact' })
  try {
    await dialog.getByLabel('Find people').fill(did)
    const row = dialog.getByTestId('find-people-result').filter({ hasText: /./ }).first()
    await expect(row.or(dialog.getByTestId('find-people-lookup-error')).first()).toBeVisible({ timeout: 60_000 })
    if (!(await row.count())) throw new Error(`找不到 ${did}：${await dialog.getByTestId('find-people-lookup-error').innerText()}`)
    await row.getByRole('button', { name: 'View', exact: true }).click()
    const profile = dialog.getByTestId('add-friend-profile')
    await expect(profile).toBeVisible({ timeout: 60_000 })
    if (await profile.getByTestId('add-friend-already').count()) return 'already'
    // 上一次执行留下的请求还在等对方确认：先撤回，再按这次的附言重新发，对方按附言认这次的请求
    const cancel = profile.getByRole('button', { name: 'Cancel request', exact: true })
    if (await cancel.count()) {
      await cancel.click()
      await expect(profile.getByTestId('add-friend-send')).toBeVisible({ timeout: 60_000 })
    }
    if (note) await profile.getByRole('textbox').first().fill(note)
    await profile.getByTestId('add-friend-send').click()
    const outcome = dialog.getByTestId('add-friend-outcome')
    await expect(outcome).toBeVisible({ timeout: 60_000 })
    await onOutcome?.()
    return (await outcome.getAttribute('data-outcome')) as FriendOutcome
  } finally {
    // 关掉对话框，免得挡住后面的点击；要截结果的，用 onOutcome 在关之前截
    await dialog.getByRole('button', { name: /^(Close dialog|Cancel|Done|Close)$/ }).first().click({ timeout: 5_000 }).catch(() => {})
  }
}

/** 「我的网络」→「请求」里来自某人的好友请求；名字或附言里带 `text`。 */
export async function incomingFriendRequest(page: Page, text: string): Promise<Locator> {
  const root = await openMyNetwork(page)
  await root.getByTestId('nav-requests').click()
  return root.getByTestId('request-friend-incoming').filter({ hasText: text })
}

/** 在「请求」里接受好友请求；请求可能还在路上，期间按「刷新」重读。 */
export async function acceptFriendRequest(page: Page, text: string, timeout = 120_000) {
  const root = await openMyNetwork(page)
  await root.getByTestId('nav-requests').click()
  const request = root.getByTestId('request-friend-incoming').filter({ hasText: text })
  await expect(async () => {
    if (!(await request.count())) await root.getByRole('button', { name: 'Refresh', exact: true }).first().click()
    await expect(request.first()).toBeVisible({ timeout: 5_000 })
  }).toPass({ timeout })
  await request.first().locator('[data-action="accept"]').click()
  await expect(request).toHaveCount(0, { timeout: 60_000 })
}

/** 「我的网络」→「好友」里有没有这个人（按名字找），并且关系是好友。 */
export async function friendRow(page: Page, name: string): Promise<Locator> {
  const root = await openMyNetwork(page)
  await root.getByTestId('nav-friends').click()
  return root.getByTestId('my-network-person').filter({ has: page.getByRole('button', { name, exact: true }) })
}

/** 两人是否已经互为好友：用对方的 DID 打开「加好友」，名片上写着“已经是好友”。 */
export async function isFriend(page: Page, did: string): Promise<boolean> {
  const root = await openMyNetwork(page)
  await root.getByTestId('my-network-add-friend').click()
  const dialog = page.getByRole('dialog', { name: 'Add Friend / Contact' })
  try {
    await dialog.getByLabel('Find people').fill(did)
    const row = dialog.getByTestId('find-people-result').first()
    await expect(row.or(dialog.getByTestId('find-people-lookup-error')).first()).toBeVisible({ timeout: 60_000 })
    if (!(await row.count())) return false
    await row.getByRole('button', { name: 'View', exact: true }).click()
    const profile = dialog.getByTestId('add-friend-profile')
    await expect(profile).toBeVisible({ timeout: 60_000 })
    return (await profile.getByTestId('add-friend-already').count()) > 0
  } finally {
    await dialog.getByRole('button', { name: /^(Close dialog|Cancel)$/ }).first().click().catch(() => {})
  }
}

/* ── 群 ──────────────────────────────────────────────────────── */

export interface Member {
  /** 在成员选择器里搜索用的文字：名字或 DID */
  query: string
  /** 选择器里这一行显示的名字 */
  name: string
}

/** MessageHub「新建」→「新建群聊」：起名、选成员、「创建群聊」。建好后停在群的会话里。 */
export async function createGroup(page: Page, name: string, members: Member[]) {
  const hub = await openMessageHub(page)
  if (await hub.getByTestId('hub-create-menu').isVisible().catch(() => false)) {
    await hub.getByTestId('hub-create-menu').click()
    await page.getByTestId('new-group').click()
  } else {
    await page.getByTestId('mobile-header-more').click()
    await page.getByRole('menuitem', { name: 'New group', exact: true }).click()
  }
  const dialog = page.getByRole('dialog', { name: 'New group' })
  const picker = dialog.getByTestId('people-picker')
  for (const member of members) {
    await picker.getByRole('searchbox', { name: 'Search people' }).fill(member.query)
    await picker.getByRole('button', { name: member.name, exact: true }).first().click({ timeout: 60_000 })
  }
  await picker.getByRole('searchbox', { name: 'Search people' }).fill('')
  await expect(dialog.getByTestId('people-picker-selected').getByRole('button')).toHaveCount(members.length)
  await dialog.getByRole('textbox', { name: 'Group name' }).fill(name)
  await dialog.getByRole('button', { name: 'Create group', exact: true }).click()
  await expect(dialog).toHaveCount(0, { timeout: 60_000 })
  await expect(entityDetailsButton(page, name)).toBeVisible({ timeout: 60_000 })
}

/** 会话标题上的“实体详情: 名字”按钮 */
export function entityDetailsButton(page: Page, name: string): Locator {
  return page.getByRole('button', { name: `Entity details: ${name}`, exact: true }).last()
}

/** 打开群详情（群成员面板）。 */
export async function openGroupPanel(page: Page, name: string): Promise<Locator> {
  const panel = page.getByTestId('group-panel')
  if (!(await panel.isVisible().catch(() => false))) await entityDetailsButton(page, name).click()
  await expect(panel).toBeVisible({ timeout: 60_000 })
  return panel
}

/** 群成员列表里某个人的那一行 */
export function memberRow(panel: Locator, name: string): Locator {
  return panel.getByTestId('group-members').locator('li').filter({ hasText: name })
}

/** 群详情 →「创建邀请链接」，返回链接文字。 */
export async function createInviteLink(page: Page, name: string): Promise<string> {
  const panel = await openGroupPanel(page, name)
  await panel.getByRole('button', { name: 'Create invite link', exact: true }).click()
  const text = panel.getByTestId('group-invite-link-text')
  await expect(text).toBeVisible({ timeout: 60_000 })
  return (await text.innerText()).trim()
}

/** 群详情 →「编辑群资料」：改说明、新成员可见的入群前消息条数，「保存」。 */
export async function editGroupInfo(page: Page, name: string, change: { description?: string; historyBeforeJoin?: number }) {
  const panel = await openGroupPanel(page, name)
  await panel.getByRole('button', { name: 'Edit group info', exact: true }).click()
  const form = panel.getByTestId('group-profile-form')
  if (change.description !== undefined) await form.getByRole('textbox', { name: 'Description' }).fill(change.description)
  if (change.historyBeforeJoin !== undefined) await form.getByTestId('group-history-before-join').fill(String(change.historyBeforeJoin))
  await form.getByRole('button', { name: 'Save', exact: true }).click()
  await expect(form).toHaveCount(0, { timeout: 60_000 })
}

export interface JoinResult {
  /** 预览里看到的群资料文字 */
  preview: string
  /** 加入后的结果：active、pending_admin_approval；没能加入时为空 */
  outcome?: string
  /** 没能加入时界面上的说明 */
  error?: string
}

/** 「我的网络」→「加入群」：输入群 DID 或邀请链接，「查找」，看预览，点「加入」或「申请加入」。 */
export async function joinGroup(page: Page, input: string): Promise<JoinResult> {
  const root = await openMyNetwork(page)
  await root.getByTestId('my-network-join-group').click()
  const dialog = page.getByRole('dialog', { name: 'Join Group' })
  await dialog.getByLabel('Group DID or invite link').fill(input)
  await dialog.getByRole('button', { name: 'Find', exact: true }).click()
  const preview = dialog.getByTestId('join-group-preview')
  const notFound = dialog.getByTestId('join-group-lookup-error')
  await expect(preview.or(notFound).first()).toBeVisible({ timeout: 60_000 })
  if (await notFound.count()) return { preview: '', error: (await notFound.innerText()).trim() }
  const text = (await preview.innerText()).trim()
  if (await dialog.getByTestId('join-group-member').count()) return { preview: text, outcome: 'active' }
  await dialog.getByTestId('join-group-submit').click()
  const outcome = dialog.getByTestId('join-group-outcome')
  const error = dialog.getByTestId('join-group-error')
  await expect(outcome.or(error).first()).toBeVisible({ timeout: 120_000 })
  if (await error.count()) return { preview: text, error: (await error.innerText()).trim() }
  const result = { preview: text, outcome: (await outcome.getAttribute('data-outcome')) ?? '' }
  await dialog.getByRole('button', { name: 'Done', exact: true }).click()
  return result
}

/** 关掉「加入群」对话框（没能加入时留在那里的）。 */
export async function closeJoinDialog(page: Page) {
  const dialog = page.getByRole('dialog', { name: 'Join Group' })
  if (await dialog.count()) await dialog.getByRole('button', { name: /^(Close|Cancel)$/ }).first().click()
}

/** 「我的网络」→「加入群」：输入群 DID 或邀请链接，「查找」，只看预览，不加入。返回预览的文字或查找失败的说明。 */
export async function previewGroup(page: Page, input: string): Promise<JoinResult> {
  const root = await openMyNetwork(page)
  await root.getByTestId('my-network-join-group').click()
  const dialog = page.getByRole('dialog', { name: 'Join Group' })
  try {
    await dialog.getByLabel('Group DID or invite link').fill(input)
    await dialog.getByRole('button', { name: 'Find', exact: true }).click()
    const preview = dialog.getByTestId('join-group-preview')
    const notFound = dialog.getByTestId('join-group-lookup-error')
    await expect(preview.or(notFound).first()).toBeVisible({ timeout: 60_000 })
    if (await notFound.count()) return { preview: '', error: (await notFound.innerText()).trim() }
    return { preview: (await preview.innerText()).trim() }
  } finally {
    await closeJoinDialog(page)
  }
}

/** 群的 DID：邀请链接问号前面的部分（链接的格式是 `<群 DID>?invite=<令牌>`，用户看到的就是这一串）。 */
export function groupDidOf(inviteLink: string): string {
  return inviteLink.split('?')[0].trim()
}

/** 「我的网络」→「群」里点这个群，「在 MessageHub 中打开」，停在群的会话里。 */
export async function openGroupChat(page: Page, groupName: string, timeout = 120_000) {
  const root = await openMyNetwork(page)
  await root.getByTestId('nav-groups').click()
  const row = root.getByTestId('my-network-group').filter({ hasText: groupName }).first()
  await expect(async () => {
    if (!(await row.count())) await root.getByRole('button', { name: 'Refresh', exact: true }).first().click().catch(() => {})
    await expect(row).toBeVisible({ timeout: 5_000 })
  }).toPass({ timeout })
  await row.click()
  await root.getByTestId('group-detail').getByTestId('group-open-messagehub').click()
  await expect(entityDetailsButton(page, groupName)).toBeVisible({ timeout: 60_000 })
  await expect(composer(page)).toBeVisible({ timeout: 60_000 })
}

/** MessageHub 的「请求」筛选里，点开某个陌生人发来的会话。 */
export async function openRequest(page: Page, fromName: string, timeout = 120_000) {
  const hub = await openMessageHub(page)
  await hub.getByRole('button', { name: 'Requests', exact: true }).click()
  const row = hub.getByRole('button').filter({ hasText: fromName }).first()
  await expect(row).toBeVisible({ timeout })
  await row.click()
  await expect(page.getByTestId('request-banner')).toBeVisible({ timeout: 60_000 })
}

/** 「我的网络」→「请求」→「群邀请」里接受某个群的邀请；邀请可能还在路上，期间按「刷新」。 */
export async function acceptGroupInvitation(page: Page, groupName: string, timeout = 120_000) {
  const root = await openMyNetwork(page)
  await root.getByTestId('nav-requests').click()
  const card = root.getByTestId('request-group-invitation').filter({ hasText: groupName })
  await expect(async () => {
    if (!(await card.count())) await root.getByRole('button', { name: 'Refresh', exact: true }).first().click()
    await expect(card.first()).toBeVisible({ timeout: 5_000 })
  }).toPass({ timeout })
  await card.first().locator('[data-action="accept"]').click()
  await expect(card).toHaveCount(0, { timeout: 60_000 })
}

/** 在输入框里 @ 一个成员：输入 @ 和名字的开头，从候选里点他。 */
export async function mention(page: Page, name: string) {
  const input = composer(page).locator('textarea')
  await input.click()
  await input.press('End')
  await input.pressSequentially(`@${name.slice(0, Math.min(3, name.length))}`)
  const picker = page.getByTestId('mention-picker')
  await picker.getByRole('option', { name, exact: true }).click()
  await expect(input).toHaveValue(new RegExp(`@${escapeRegExp(name)} $`))
}

/** 回复一条消息：把鼠标移到消息上，点「回复」，输入文字发送。 */
export async function replyTo(page: Page, target: Locator, text: string): Promise<Sent> {
  await target.hover()
  await target.getByTestId('message-reply').click()
  await expect(composer(page).getByTestId('composer-relation')).toHaveAttribute('data-kind', 'reply')
  return sendMessage(page, text)
}

/**
 * 转发一条消息：把鼠标移到消息上，点「转发」，在「转发给」里点目标的名字（点了就发出）。
 * 返回从点目标到转发对话框关闭（转发完成）的毫秒数。
 */
export async function forwardTo(page: Page, target: Locator, toName: string, timeout = 120_000): Promise<number> {
  await target.hover()
  await target.getByTestId('message-forward').click()
  const dialog = page.getByTestId('forward-dialog')
  await expect(dialog).toBeVisible()
  await dialog.getByRole('searchbox').or(dialog.getByRole('textbox')).first().fill(toName)
  const started = Date.now()
  await dialog.getByTestId('forward-targets').getByRole('button', { name: toName }).first().click()
  await expect(dialog).toHaveCount(0, { timeout })
  return Date.now() - started
}

/* ── 附件 ─────────────────────────────────────────────────────── */

/** 一条消息里某个附件的外框（按文件名）；图片、视频、文件卡片都在 attachment-ready 里。 */
export function attachmentOf(message: Locator, fileName: string): Locator {
  return message.getByTestId('attachment-ready').filter({ has: message.page().locator(`[data-attachment-box="${fileName}"], [title="Open ${fileName}"]`) })
}

/** 点附件旁的「下载」，等浏览器下载完成，返回保存的路径。 */
export async function downloadAttachment(page: Page, message: Locator, fileName: string, saveTo: string, timeout = 600_000): Promise<string> {
  const download = page.waitForEvent('download', { timeout })
  await message.getByRole('button', { name: `Download ${fileName}`, exact: true }).first().click()
  const file = await download
  await file.saveAs(saveTo)
  return saveTo
}

/**
 * 记录浏览器向 Zone 要附件内容的请求（`/kapi/msg-center/objects/<id>/content`）。
 * 用来判断“点开才下载”：附件的说明（名称、大小）走另一个地址，只有取内容才会让 Zone 去对方那里拉文件
 * （src/frame/msg_center/src/remote_attachment.rs 开头的说明）。这是用户点开前后浏览器实际做了什么，只读不改。
 */
export function watchContentRequests(page: Page): { count: () => number; urls: string[] } {
  const urls: string[] = []
  page.on('request', request => {
    if (/\/kapi\/msg-center\/objects\/[^/?]+\/content/.test(request.url())) urls.push(request.url())
  })
  return { count: () => urls.length, urls }
}

/**
 * 页面上一张图片的内容的 sha256：在页面里重新读一次它的地址。
 * 另一个 Zone 发来的图片显示的是原图（Blob 地址），可以和样本比；本 Zone 的图片显示的是缩略图，比不了，返回 null。
 */
export async function shownImageSha256(image: Locator): Promise<string | null> {
  const src = await image.getAttribute('src')
  if (!src?.startsWith('blob:')) return null
  return image.evaluate(async node => {
    const bytes = await (await fetch((node as HTMLImageElement).src)).arrayBuffer()
    const digest = await crypto.subtle.digest('SHA-256', bytes)
    return Array.from(new Uint8Array(digest), byte => byte.toString(16).padStart(2, '0')).join('')
  })
}

/** 点开消息里的文件夹附件，返回文件夹浏览的面板。 */
export async function openFolderAttachment(page: Page, message: Locator, folderName: string): Promise<Locator> {
  const folder = message.getByTestId('attachment-directory')
  await expect(folder.or(message.getByTestId('attachment-error')).first()).toBeVisible({ timeout: 120_000 })
  if (!(await folder.count())) throw new Error(`文件夹打不开：${(await message.getByTestId('attachment-error').first().innerText()).trim()}`)
  await folder.getByRole('button', { name: folderName, exact: true }).click()
  const preview = page.getByTestId('attachment-folder-preview')
  await expect(preview).toBeVisible({ timeout: 60_000 })
  return preview
}

/** 在文件夹浏览里选中一个文件，点「下载」，返回保存的路径。`dir` 给出时先双击进入这个子文件夹。 */
export async function downloadFromFolder(page: Page, preview: Locator, fileName: string, saveTo: string, dir?: string): Promise<string> {
  if (dir) await preview.getByText(dir, { exact: true }).dblclick()
  await preview.getByText(fileName, { exact: true }).click()
  const download = page.waitForEvent('download', { timeout: 300_000 })
  await preview.getByRole('button', { name: `Download ${fileName}`, exact: true }).click()
  await (await download).saveAs(saveTo)
  if (dir) await preview.getByRole('button', { name: 'Back', exact: true }).click()
  return saveTo
}

/** 任务栏的「系统状态」卡片上，“存储”一行的已用空间（GB）。 */
export async function diskUsedGb(page: Page): Promise<number> {
  const taskbar = page.getByTestId('desktop-taskbar')
  if ((await taskbar.count()) && (await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
  await page.getByTestId('taskbar-status').click()
  const card = page.getByTestId('taskbar-status-card')
  await expect(card).toBeVisible()
  const row = card.getByText('Storage', { exact: true }).locator('..')
  await expect(row).toContainText('GB', { timeout: 30_000 })
  const text = await row.innerText()
  const used = /([\d,.]+)\s*\/\s*[\d,.]+\s*GB/.exec(text)
  if (!used) throw new Error(`读不出已用空间：${text}`)
  await page.keyboard.press('Escape')
  return Number(used[1].replace(/,/g, ''))
}

function escapeRegExp(text: string) {
  return text.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
}
