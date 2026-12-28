/**
 * MessageHub（计划 §8.3，用例 cases/msg.md）。
 *
 * 双 Zone 的用例：本端是 RTP_ZONE 的 owner，对端是 RTP_PEER 的 owner（lib/msg.ts 的 peerSide）。
 * 只配了一个 Zone 调试时，对端换成本 Zone 的 user1；只有跨 Zone 才有结论的检查记 NOT_RUN。
 * 跨 Zone 的单聊、群聊以两位 owner 已是好友为前提（MSG-01.1 先做）。
 */
import { basename } from 'node:path'
import { devices, type BrowserContextOptions, type Locator, type Page } from '@playwright/test'
import { accountOf, type Role } from '../lib/env.ts'
import { expect, sha256File, test, type Rt, type Session } from '../lib/rt.ts'
import {
  acceptFriendRequest, attachFiles, attachFolder, closeJoinDialog, composer, createGroup, createInviteLink, describeSide,
  diskUsedGb, downloadAttachment, downloadFromFolder, editGroupInfo, expectImageShown, forwardTo,
  friendRow, groupDidOf, identityOf, isFriend, joinGroup, memberRow, mention, messageTexts, messageWith, needCrossZone,
  openChat, openFolderAttachment, openGroupChat, openGroupPanel, openMessageHub, openMyNetwork, openRequest, peerSide,
  previewGroup, replyTo, sendAndSee, sendFriendRequest, sendMessage, shownImageSha256, waitForMessage, waitSent,
  watchContentRequests, acceptGroupInvitation, type Identity, type PeerSide,
} from '../lib/msg.ts'

/* ── 公用的准备 ─────────────────────────────────────────────── */

interface Pair {
  peer: PeerSide
  me: Session
  them: Session
  mine: Identity
  theirs: Identity
}

/** 本端 owner 和对端各登录一个浏览器上下文，读出双方的 DID。 */
async function signInPair(rt: Rt, peerRole: Role = 'owner'): Promise<Pair> {
  const peer = peerSide(peerRole)
  const me = await rt.signIn('owner')
  const them = await rt.signIn(peer.role, { zone: peer.zone })
  const mine = await identityOf(me)
  const theirs = await identityOf(them)
  await rt.note('双方', `本端 ${describeSide(me.zone, 'owner')} ${mine.name} ${mine.did}\n对端 ${describeSide(them.zone, peer.role)} ${theirs.name} ${theirs.did}`)
  return { peer, me, them, mine, theirs }
}

/** 跨 Zone 时两人必须已是好友（MSG-01.1）；同 Zone 的用户天然是好友。 */
async function needFriends(rt: Rt, pair: Pair) {
  if (pair.peer.crossZone && !(await isFriend(pair.me.page, pair.theirs.did))) {
    rt.notRun(`${pair.mine.name} 和 ${pair.theirs.name}（${pair.theirs.did}）还不是好友：先执行 MSG-01.1`)
  }
}

interface GroupSetup extends Pair {
  /** 本端 Zone 上的第三个成员（跨 Zone 时是 user1，同 Zone 调试时是 user2） */
  third: Session
  thirdId: Identity
  name: string
}

/**
 * 本端 owner 建群，拉进本 Zone 的另一个用户和对端（跨 Zone 时是另一个 Zone 的好友）。
 * 对端在另一个 Zone 时要在「请求」里接受群邀请；三个人都停在群的会话里。
 */
async function groupWithPeer(rt: Rt, title: string): Promise<GroupSetup> {
  const pair = await signInPair(rt)
  await needFriends(rt, pair)
  const thirdRole: Role = pair.peer.crossZone ? 'user1' : 'user2'
  const third = await rt.signIn(thirdRole)
  const thirdId = await identityOf(third)
  const name = rt.name(title)
  await createGroup(pair.me.page, name, [{ query: thirdId.did, name: thirdId.name }, { query: pair.theirs.did, name: pair.theirs.name }])
  if (pair.peer.crossZone) await acceptGroupInvitation(pair.them.page, name)
  await openGroupChat(pair.them.page, name)
  await openGroupChat(third.page, name)
  await rt.note('群', `${name}：${pair.mine.name}（群主，${pair.me.zone}）、${thirdId.name}（${pair.me.zone}）、${pair.theirs.name}（${pair.them.zone}）`)
  return { ...pair, third, thirdId, name }
}

/** 另一种形态的设备：桌面项目上换成手机，手机项目上换成桌面。 */
function otherDevice(rt: Rt, browserName: string): BrowserContextOptions {
  const pick = (name: string) => {
    const { defaultBrowserType: _ignored, ...rest } = devices[name]
    return rest
  }
  if (rt.isPhone) return pick(browserName === 'webkit' ? 'Desktop Safari' : 'Desktop Chrome')
  if (browserName === 'chromium') return pick('Pixel 7')
  if (browserName === 'webkit') return pick('iPhone 15')
  // Firefox 不支持 isMobile：只换成手机大小的窗口
  return { viewport: { width: 412, height: 839 }, hasTouch: false }
}

/** 预览里点「更多」→「下载原件」，取回原件。预览不提供下载时返回 null。 */
async function downloadViaViewer(page: Page, open: Locator, saveTo: string): Promise<string | null> {
  await open.click()
  const viewer = page.getByTestId('messagehub-media-viewer')
  await expect(viewer).toBeVisible({ timeout: 60_000 })
  try {
    const more = viewer.getByTestId('content-preview-more')
    if (!(await more.isVisible().catch(() => false))) return null
    await more.click()
    const item = page.getByRole('menuitem', { name: 'Download original' })
    if (!(await item.count())) return null
    const download = page.waitForEvent('download', { timeout: 600_000 })
    await item.click()
    await (await download).saveAs(saveTo)
    return saveTo
  } finally {
    await page.keyboard.press('Escape')
    await expect(viewer).toHaveCount(0)
  }
}

/**
 * 接收方核对一个附件：等它就绪（出错就失败），取回内容和样本比 sha256。
 * 文件、视频、不能直接显示的图片用「下载」；随消息显示的图片读它显示的原图，读不到就用预览里的「下载原件」。
 */
async function checkReceived(rt: Rt, page: Page, message: Locator, file: string) {
  const name = basename(file)
  const ready = message.getByTestId('attachment-ready')
  const failed = message.getByTestId('attachment-error')
  await expect(ready.or(failed).first()).toBeVisible({ timeout: 900_000 })
  if (await failed.count()) throw new Error(`${name} 打不开：${(await failed.first().innerText()).trim()}（${await failed.first().getAttribute('data-failure')}）`)
  const want = await sha256File(file)
  const saveTo = rt.info.outputPath(`received-${name}`)
  let got: string | null = null
  const download = message.getByRole('button', { name: `Download ${name}`, exact: true })
  if (await download.count()) {
    got = await sha256File(await downloadAttachment(page, message, name, saveTo))
  } else {
    const image = message.getByRole('img', { name, exact: true }).first()
    await expectImageShown(image)
    got = await shownImageSha256(image)
    if (!got) {
      const path = await downloadViaViewer(page, image, saveTo)
      got = path ? await sha256File(path) : null
    }
  }
  if (got === null) {
    rt.review(`${name}：没能取回原件比对内容，看截图判断显示是否正常`)
    return
  }
  expect(got, `${name} 收到的内容与原件一致`).toBe(want)
}

/** 一组文件逐个发给对方（每个一条消息），对方逐个核对。 */
async function sendFilesAndCheck(rt: Rt, pair: Pair, files: string[], label: string) {
  await openChat(pair.me.page, pair.theirs.did)
  await openChat(pair.them.page, pair.mine.did)
  for (const file of files) {
    const text = rt.name(`${label} ${basename(file)}`)
    const out = await sendAndSee(pair.me.page, pair.them.page, text, [file])
    rt.timing(`${basename(file)}：发出到对方看到消息`, out.ms, { from: pair.me.zone, to: pair.them.zone })
    const started = Date.now()
    await checkReceived(rt, pair.them.page, out.received, file)
    rt.timing(`${basename(file)}：对方取到内容`, Date.now() - started, { from: pair.me.zone, to: pair.them.zone })
  }
  await rt.shot(pair.them.page, `${label}：对端会话`)
}

/** 展开群详情里的应用面板（已经展开时不动） */
async function expandPanels(panels: Locator) {
  const toggle = panels.getByTestId('group-panels-toggle')
  await expect(toggle).toBeVisible({ timeout: 60_000 })
  if ((await toggle.getAttribute('aria-expanded')) !== 'true') await toggle.click()
}

/* ── 单聊 ─────────────────────────────────────────────────────── */

test.describe('MSG 单聊', () => {
  test('MSG-01.1 跨 Zone 加好友：发出请求，对方接受，双方能聊天', async ({ rt }) => {
    const pair = await signInPair(rt)
    needCrossZone(rt, pair.peer, '跨 Zone 加好友')
    const { me, them, mine, theirs } = pair
    // 对方的「请求」里显示的是发送方的用户名，不一定是它自己设的显示名；用这次唯一的附言认请求
    const note = rt.name('MSG-01.1')
    const outcome = await sendFriendRequest(me.page, theirs.did, note, () => rt.shot(me.page, '加好友的结果'))
    await rt.note('加好友的结果', outcome)
    if (outcome === 'already') {
      rt.review(`${mine.name} 和 ${theirs.name} 在执行前已是好友，请求和接受没有重新走一遍；首次执行的证据在上一次的记录里`)
    } else {
      expect(['request_pending', 'request_queued', 'friends'], '请求发出去了').toContain(outcome)
      if (outcome !== 'friends') {
        const started = Date.now()
        await acceptFriendRequest(them.page, note, 300_000)
        rt.timing('好友请求：发出到对方接受', Date.now() - started)
      }
    }
    await expect.poll(() => isFriend(me.page, theirs.did), { timeout: 120_000, message: '本端看到双方是好友' }).toBe(true)
    await expect.poll(() => isFriend(them.page, mine.did), { timeout: 120_000, message: '对端看到双方是好友' }).toBe(true)
    await openChat(me.page, theirs.did)
    await openChat(them.page, mine.did)
    const hello = rt.name('MSG-01.1 Hello')
    const there = await sendAndSee(me.page, them.page, hello)
    rt.timing('好友之间第一条消息', there.ms)
    const back = await sendAndSee(them.page, me.page, rt.name('MSG-01.1 Reply'))
    rt.timing('好友之间的回复', back.ms)
    await rt.shot(me.page, '本端会话')
    await rt.shot(them.page, '对端会话')
  })

  test('MSG-01.2 同一个 Zone 的用户直接在联系人里', async ({ rt }) => {
    const me = await rt.signIn('owner')
    const other = await rt.signIn('user1')
    const theirs = await identityOf(other)
    const row = await friendRow(me.page, theirs.name)
    await expect(row.first(), `「好友」里有 ${theirs.name}`).toBeVisible({ timeout: 60_000 })
    await rt.shot(me.page, '好友列表')
    expect(await isFriend(me.page, theirs.did), '加好友对话框里显示已是好友').toBe(true)
    await openChat(me.page, theirs.did)
    await openChat(other.page, (await identityOf(me)).did)
    const out = await sendAndSee(me.page, other.page, rt.name('MSG-01.2 same Zone'))
    rt.timing('同 Zone 用户之间的消息', out.ms)
  })

  test('MSG-01.3 对方联系不上时说明原因', async ({ rt }) => {
    // 一个解析不到的 DID，等于对方的 Zone 不存在或连不上
    const did = 'did:web:rtp-unreachable.invalid'
    const me = await rt.signIn('owner')
    const root = await openMyNetwork(me.page)
    await root.getByTestId('my-network-add-friend').click()
    const dialog = me.page.getByRole('dialog', { name: 'Add Friend / Contact' })
    await dialog.getByLabel('Find people').fill(did)
    const row = dialog.getByTestId('find-people-result').first()
    const lookupError = dialog.getByTestId('find-people-lookup-error').or(dialog.getByTestId('find-people-error')).first()
    await expect(row.or(lookupError).first()).toBeVisible({ timeout: 120_000 })
    let reason: Locator = lookupError
    if (await row.count()) {
      await row.getByRole('button', { name: 'View', exact: true }).click()
      reason = dialog.getByTestId('add-friend-unreachable')
      await expect(reason).toBeVisible({ timeout: 120_000 })
      await expect(dialog.getByTestId('add-friend-send'), '联系不上时不让发请求').toHaveCount(0)
    }
    const text = (await reason.innerText()).trim()
    expect(text.length, '界面给出了说明').toBeGreaterThan(0)
    await rt.note('联系不上时的说明', text)
    await rt.shot(me.page, '联系不上')
    rt.review('看说明文字：用户能否明白是对方联系不上，以及该怎么办')
  })

  test('MSG-02.1 对方在线时几秒内收到', async ({ rt }) => {
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    await openChat(pair.me.page, pair.theirs.did)
    await openChat(pair.them.page, pair.mine.did)
    const tag = rt.name('MSG-02.1')
    const sent: string[] = []
    for (let i = 1; i <= 3; i++) {
      for (const [from, to, label] of [[pair.me.page, pair.them.page, '本端到对端'], [pair.them.page, pair.me.page, '对端到本端']] as const) {
        const text = `${tag} #${sent.length + 1} ${label}`
        const out = await sendAndSee(from, to, text)
        rt.timing(`文本消息 ${label}`, out.ms, { from: from === pair.me.page ? pair.me.zone : pair.them.zone })
        expect(out.ms, `${text} 10 秒内到达`).toBeLessThanOrEqual(10_000)
        sent.push(text)
      }
    }
    const order = (texts: string[]) => texts.filter(text => text.startsWith(tag))
    expect(order(await messageTexts(pair.me.page)), '本端看到的顺序').toEqual(sent)
    expect(order(await messageTexts(pair.them.page)), '对端看到的顺序').toEqual(sent)
    await rt.shot(pair.me.page, '本端会话')
    await rt.shot(pair.them.page, '对端会话')
  })

  test('MSG-02.2 对方不在线，上线后收到', async ({ rt }) => {
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    // 对端退出：关掉它的浏览器上下文，等于用户不在线
    await pair.them.context.close()
    await openChat(pair.me.page, pair.theirs.did)
    const texts = [rt.name('MSG-02.2 first while offline'), rt.name('MSG-02.2 离线时的第二条')]
    for (const text of texts) {
      const out = await sendMessage(pair.me.page, text)
      await rt.note('发出时的状态', `${text}：${await out.message.getByTestId('delivery-status').first().getAttribute('data-status')}`)
    }
    await rt.shot(pair.me.page, '对方不在线时发出')
    const back = await rt.signIn(pair.peer.role, { zone: pair.peer.zone })
    const started = Date.now()
    await openMessageHub(back.page)
    await rt.shot(back.page, '对方上线后的会话列表')
    await openChat(back.page, pair.mine.did)
    for (const text of texts) await waitForMessage(back.page, text)
    rt.timing('对方上线到看到离线期间的消息', Date.now() - started)
    const order = (await messageTexts(back.page)).filter(text => texts.includes(text))
    expect(order, '离线期间的消息按发出的顺序').toEqual(texts)
    await rt.shot(back.page, '对方上线后看到')
  })

  test('MSG-02.4 手机和电脑上看到的会话一致', async ({ rt, browserName }) => {
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    const second = await rt.signIn('owner', { context: otherDevice(rt, browserName) })
    await openChat(pair.me.page, pair.theirs.did)
    await openChat(second.page, pair.theirs.did)
    await openChat(pair.them.page, pair.mine.did)
    const tag = rt.name('MSG-02.4')
    const texts = [`${tag} #1 对方发来`, `${tag} #2 从第二台设备回`, `${tag} #3 从第一台设备再发`]
    await sendMessage(pair.them.page, texts[0])
    await waitForMessage(pair.me.page, texts[0])
    await waitForMessage(second.page, texts[0])
    await sendMessage(second.page, texts[1])
    await waitForMessage(pair.me.page, texts[1])
    await waitForMessage(pair.them.page, texts[1])
    await sendMessage(pair.me.page, texts[2])
    await waitForMessage(second.page, texts[2])
    await waitForMessage(pair.them.page, texts[2])
    const seen = async (page: Page) => (await messageTexts(page)).filter(text => text.startsWith(tag))
    expect(await seen(pair.me.page), '第一台设备').toEqual(texts)
    expect(await seen(second.page), '第二台设备').toEqual(texts)
    await rt.shot(pair.me.page, `第一台设备（${rt.device}）`)
    await rt.shot(second.page, '第二台设备')
  })

  test('MSG-03.1 图片、视频和音频文件：对方收到，内容与原件一致', async ({ rt }) => {
    test.setTimeout(3_600_000)
    if (rt.isPhone) rt.notApplicable('这个用例在桌面浏览器上执行（手机上没有「下载」，取不回原件比对）')
    const files = [
      'S-MEDIA/image/photo.jpg', 'S-MEDIA/image/screenshot.png', 'S-MEDIA/image/animated.gif', 'S-MEDIA/image/picture.webp',
      'S-MEDIA/image/iphone-hdr.heic', 'S-MEDIA/video/clip.mp4', 'S-MEDIA/video/iphone-hevc.mov', 'S-MEDIA/audio/song.mp3',
    ].map(path => rt.sample(path))
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    await sendFilesAndCheck(rt, pair, files, 'MSG-03.1')
    rt.review('看对端截图：图片方向、颜色正常，HEIC 和 MOV 有缩略图')
  })

  test('MSG-03.2 S-DOC 里的文档和压缩包：对方收到，能预览，内容与原件一致', async ({ rt }) => {
    test.setTimeout(3_600_000)
    if (rt.isPhone) rt.notApplicable('这个用例在桌面浏览器上执行（手机上没有「下载」，取不回原件比对）')
    const files = [
      'S-DOC/pdf/text.pdf', 'S-DOC/office/report-en.docx', 'S-DOC/office/sales.xlsx', 'S-DOC/office/slides-en.pptx',
      'S-DOC/archive/中文文件名.zip', 'S-DOC/archive/日本語ファイル名.zip', 'S-DOC/archive/bundle.7z', 'S-DOC/archive/bundle.tar.gz',
    ].map(path => rt.sample(path))
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    await sendFilesAndCheck(rt, pair, files, 'MSG-03.2')
    // 预览：点开 PDF 和 Word，各截一张图
    for (const file of [files[0], files[1]]) {
      const name = basename(file)
      const message = messageWith(pair.them.page, rt.name(`MSG-03.2 ${name}`)).last()
      await message.getByTitle(`Open ${name}`, { exact: true }).first().click()
      const viewer = pair.them.page.getByTestId('messagehub-media-viewer')
      await expect(viewer).toBeVisible({ timeout: 60_000 })
      await pair.them.page.waitForTimeout(5_000)
      await rt.shot(pair.them.page, `预览 ${name}`)
      await expect(viewer.getByTestId('content-preview-error'), `${name} 能预览`).toHaveCount(0)
      await pair.them.page.keyboard.press('Escape')
    }
    rt.review('看预览截图：PDF、Word 的文字与原件一致')
  })

  test('MSG-03.4 大文件：双方有进度，对方点开才下载，内容与原件一致', async ({ rt }) => {
    rt.covers('MSG-04')
    test.setTimeout(4 * 3_600_000)
    if (rt.isPhone) rt.notApplicable('这个用例在桌面浏览器上执行（手机上没有「下载」）')
    const file = rt.sample('S-BIG/big-2g.bin')
    const name = basename(file)
    const pair = await signInPair(rt)
    await needFriends(rt, pair)
    await openChat(pair.me.page, pair.theirs.did)
    await openChat(pair.them.page, pair.mine.did)
    const requests = watchContentRequests(pair.them.page)
    const text = rt.name('MSG-03.4 big file')

    await attachFiles(pair.me.page, [file])
    await composer(pair.me.page).locator('textarea').fill(text)
    const started = Date.now()
    await composer(pair.me.page).getByRole('button', { name: 'Send', exact: true }).click()
    const mine = messageWith(pair.me.page, text).last()
    const progress = mine.getByTestId('upload-progress')
    await expect(progress, '发送方看到上传进度').toBeVisible({ timeout: 120_000 })
    const percents = new Set<string>()
    while (await progress.count()) {
      const percent = await progress.getAttribute('data-percent').catch(() => null)
      if (percent) percents.add(percent)
      if (percents.size === 2) await rt.shot(pair.me.page, '发送方的上传进度')
      await pair.me.page.waitForTimeout(3_000)
    }
    await rt.note('发送方看到的进度（%）', [...percents].join(', '))
    expect(percents.size, '发送方看到进度在变化').toBeGreaterThanOrEqual(2)
    await waitSent(mine, 600_000)
    rt.timing('大文件：上传并发出', Date.now() - started, { bytes: 2 * 1024 ** 3 })

    const received = (await waitForMessage(pair.them.page, text, 600_000)).message
    const card = received.getByTestId('attachment-file')
    await expect(card, '对方先看到文件卡片').toBeVisible({ timeout: 300_000 })
    await expect(card).toContainText(name)
    await expect(card, '卡片上有大小').toContainText(/\d[\d.,]*\s*(GB|MB)/)
    await pair.them.page.waitForTimeout(15_000)
    expect(requests.count(), '没点开之前浏览器没有取文件内容').toBe(0)
    await rt.shot(pair.them.page, '对方收到、还没点开')

    const fetched = Date.now()
    const download = pair.them.page.waitForEvent('download', { timeout: 4 * 3_600_000 })
    await received.getByRole('button', { name: `Download ${name}`, exact: true }).click()
    await pair.them.page.waitForTimeout(10_000)
    await rt.shot(pair.them.page, '对方下载中')
    rt.review('看“对方下载中”的截图：接收方有没有进度（当前实现只有转圈，没有百分比，见 cases/msg.md MSG-03.4）')
    const saved = rt.info.outputPath(`received-${name}`)
    await (await download).saveAs(saved)
    rt.timing('大文件：对方点下载到存到本机', Date.now() - fetched, { bytes: 2 * 1024 ** 3 })
    expect(await sha256File(saved), '收到的内容与原件一致').toBe(await sha256File(file))
  })

  test('MSG-04.1 图片随消息显示，视频和文件点开才下载', async ({ rt }) => {
    test.setTimeout(1_800_000)
    const image = rt.sample('S-MEDIA/image/photo.jpg')
    const video = rt.sample('S-MEDIA/video/clip.mp4')
    const document = rt.sample('S-DOC/pdf/text.pdf')
    const pair = await signInPair(rt)
    needCrossZone(rt, pair.peer, '自动下载的规则针对另一个 Zone 发来的附件，')
    await needFriends(rt, pair)
    await openChat(pair.me.page, pair.theirs.did)
    await openChat(pair.them.page, pair.mine.did)
    const requests = watchContentRequests(pair.them.page)

    const withImage = await sendAndSee(pair.me.page, pair.them.page, rt.name('MSG-04.1 photo'), [image])
    await expectImageShown(withImage.received.getByRole('img', { name: basename(image), exact: true }))
    expect(requests.count(), '图片不用点就取回了内容').toBeGreaterThan(0)

    const before = requests.count()
    const withVideo = await sendAndSee(pair.me.page, pair.them.page, rt.name('MSG-04.1 video'), [video])
    const withFile = await sendAndSee(pair.me.page, pair.them.page, rt.name('MSG-04.1 file'), [document])
    const tile = withVideo.received.getByTestId('attachment-video')
    const card = withFile.received.getByTestId('attachment-file')
    await expect(tile).toBeVisible({ timeout: 120_000 })
    await expect(card).toBeVisible({ timeout: 120_000 })
    await expect(withVideo.received, '视频显示名称').toContainText(basename(video))
    await expect(card, '文件显示名称和大小').toContainText(basename(document))
    await expect(card).toContainText(/\d[\d.,]*\s*(B|KB|MB|GB)/)
    await pair.them.page.waitForTimeout(15_000)
    expect(requests.count() - before, '视频和文件没点开前没有取内容').toBe(0)
    await rt.shot(pair.them.page, '收到图片、视频、文件，还没点开')

    await card.getByTitle(`Open ${basename(document)}`, { exact: true }).first().click()
    await expect.poll(() => requests.count() - before, { timeout: 120_000, message: '点开文件后才取内容' }).toBeGreaterThan(0)
    await rt.shot(pair.them.page, '点开文件')
    await pair.them.page.keyboard.press('Escape')
  })

  test('MSG-04.3 没接受的陌生人发来的附件不自动下载', async ({ rt }) => {
    // 对端 Zone 的 user2 和本端 owner 不是好友，也没有接受过他
    const peer = peerSide('user2')
    needCrossZone(rt, peer, '陌生人只能来自另一个 Zone（同 Zone 的用户天然是好友），')
    const me = await rt.signIn('owner')
    const stranger = await rt.signIn(peer.role, { zone: peer.zone })
    const mine = await identityOf(me)
    const theirs = await identityOf(stranger)
    if (await isFriend(me.page, theirs.did)) rt.notRun(`${theirs.name} 已经是 ${mine.name} 的好友，换一个没有关系的账号`)
    const requests = watchContentRequests(me.page)
    await openChat(stranger.page, mine.did)
    const text = rt.name('MSG-04.3 photo from a stranger')
    await sendMessage(stranger.page, text, [rt.sample('S-MEDIA/image/photo.jpg')])
    await openRequest(me.page, theirs.name)
    const received = (await waitForMessage(me.page, text, 300_000)).message
    await expect(received.getByTestId('request-chip'), '消息标为请求').toBeVisible()
    await expect(received.getByTestId('attachment-awaiting'), '附件等接受后才看').toBeVisible({ timeout: 120_000 })
    await expect(received.getByRole('img', { name: 'photo.jpg', exact: true }).and(received.locator('img'))).toHaveCount(0)
    await me.page.waitForTimeout(10_000)
    expect(requests.count(), '没有取附件的内容').toBe(0)
    await rt.shot(me.page, '陌生人的附件')
    // 不接受：保持两人是陌生人，下次还能用
  })
})

/* ── 群聊 ─────────────────────────────────────────────────────── */

test.describe('MSG 群聊', () => {
  test('MSG-10.1 创建群，邀请同一个 Zone 的好友', async ({ rt }) => {
    const owner = await rt.signIn('owner')
    const one = await rt.signIn('user1')
    const two = await rt.signIn('user2')
    const ownerId = await identityOf(owner)
    const oneId = await identityOf(one)
    const twoId = await identityOf(two)
    const name = rt.name('MSG-10.1 group')
    await createGroup(owner.page, name, [{ query: oneId.did, name: oneId.name }, { query: twoId.did, name: twoId.name }])
    const panel = await openGroupPanel(owner.page, name)
    await expect(memberRow(panel, ownerId.name), '创建的人是群主').toHaveAttribute('data-role', 'owner')
    await expect(memberRow(panel, oneId.name)).toHaveCount(1)
    await expect(memberRow(panel, twoId.name)).toHaveCount(1)
    await rt.shot(owner.page, '群成员')
    await owner.page.keyboard.press('Escape')
    const text = rt.name('MSG-10.1 first message from the owner')
    await sendMessage(owner.page, text)
    for (const member of [one, two]) {
      await openGroupChat(member.page, name)
      await waitForMessage(member.page, text)
      await rt.shot(member.page, `${member.role} 在群里`)
    }
  })

  test('MSG-11.1 按 DID 和邀请链接找到另一个 Zone 上的群，看到介绍和加入方式', async ({ rt }) => {
    const pair = await signInPair(rt)
    needCrossZone(rt, pair.peer, '找另一个 Zone 上的群')
    const name = rt.name('MSG-11.1 週末ハイキング')
    const description = rt.name('MSG-11.1 週末に近くの山を歩くグループです')
    const member = await rt.signIn('user1')
    const memberId = await identityOf(member)
    await createGroup(pair.me.page, name, [{ query: memberId.did, name: memberId.name }])
    await editGroupInfo(pair.me.page, name, { description })
    const link = await createInviteLink(pair.me.page, name)
    const did = groupDidOf(link)
    await rt.note('群', `${name}\nDID ${did}\n链接 ${link}`)

    const byDid = await previewGroup(pair.them.page, did)
    expect(byDid.error, '按 DID 找得到').toBeUndefined()
    expect(byDid.preview).toContain(name)
    expect(byDid.preview, '看得到介绍').toContain(description)
    expect(byDid.preview, '看得到加入方式').toContain('Invite only')
    expect(byDid.preview).toContain('Hosted by another Zone')
    const byLink = await previewGroup(pair.them.page, link)
    expect(byLink.error, '按链接找得到').toBeUndefined()
    expect(byLink.preview).toContain(name)
    expect(byLink.preview, '链接带着邀请').toContain('Invite link')
    await rt.note('按 DID 看到的预览', byDid.preview)
    await rt.note('按链接看到的预览', byLink.preview)
  })

  test('MSG-12.1 仅邀请的群：按 DID 进不去，用邀请链接进群，看得到允许的历史消息', async ({ rt }) => {
    const owner = await rt.signIn('owner')
    const member = await rt.signIn('user1')
    const joiner = await rt.signIn('user2')
    const memberId = await identityOf(member)
    const name = rt.name('MSG-12.1 group')
    await createGroup(owner.page, name, [{ query: memberId.did, name: memberId.name }])
    await editGroupInfo(owner.page, name, { historyBeforeJoin: 5 })
    await owner.page.keyboard.press('Escape')
    const tag = rt.name('MSG-12.1')
    const history = Array.from({ length: 8 }, (_, i) => `${tag} 入群前 #${i + 1}`)
    for (const text of history) await sendMessage(owner.page, text)
    const link = await createInviteLink(owner.page, name)

    const denied = await joinGroup(joiner.page, groupDidOf(link))
    await rt.shot(joiner.page, '按 DID 申请仅邀请的群')
    await closeJoinDialog(joiner.page)
    expect(denied.outcome, '仅邀请的群按 DID 进不去').toBeUndefined()
    expect(denied.error).toContain('only accepts invited members')

    const joined = await joinGroup(joiner.page, link)
    expect(joined.outcome, '用邀请链接直接进群').toBe('active')
    await openGroupChat(joiner.page, name)
    await waitForMessage(joiner.page, history[7])
    const seen = (await messageTexts(joiner.page)).filter(text => text.startsWith(tag))
    expect(seen, '看到群设置允许的最近 5 条').toEqual(history.slice(3))
    await rt.shot(joiner.page, '新成员看到的历史')
    const after = rt.name('MSG-12.1 after joining')
    await sendMessage(joiner.page, after)
    await waitForMessage(owner.page, after)
  })

  test('MSG-13.1 用邀请链接加入另一个 Zone 上的群，看得到允许的历史消息', async ({ rt }) => {
    const pair = await signInPair(rt)
    needCrossZone(rt, pair.peer, '加入另一个 Zone 上的群')
    const member = await rt.signIn('user1')
    const memberId = await identityOf(member)
    const name = rt.name('MSG-13.1 group')
    await createGroup(pair.me.page, name, [{ query: memberId.did, name: memberId.name }])
    await editGroupInfo(pair.me.page, name, { historyBeforeJoin: 3 })
    await pair.me.page.keyboard.press('Escape')
    const tag = rt.name('MSG-13.1')
    const history = Array.from({ length: 5 }, (_, i) => `${tag} 入群前 #${i + 1}`)
    for (const text of history) await sendMessage(pair.me.page, text)
    const link = await createInviteLink(pair.me.page, name)

    const denied = await joinGroup(pair.them.page, groupDidOf(link))
    await closeJoinDialog(pair.them.page)
    expect(denied.outcome, '仅邀请的群按 DID 进不去').toBeUndefined()

    const started = Date.now()
    const joined = await joinGroup(pair.them.page, link)
    expect(['active', 'pending_admin_approval']).toContain(joined.outcome)
    await openGroupChat(pair.them.page, name, 120_000)
    await waitForMessage(pair.them.page, history[4], 120_000)
    const ms = Date.now() - started
    rt.timing('跨 Zone 用链接加群：点加入到看到群消息', ms)
    expect(ms, '一分钟内进群').toBeLessThanOrEqual(60_000)
    const seen = (await messageTexts(pair.them.page)).filter(text => text.startsWith(tag))
    expect(seen, '看到群设置允许的最近 3 条').toEqual(history.slice(2))
    const panel = await openGroupPanel(pair.me.page, name)
    await expect(memberRow(panel, pair.theirs.name), '群主看到新成员').toHaveCount(1, { timeout: 60_000 })
    await rt.shot(pair.them.page, '另一个 Zone 的新成员')
  })

  test('MSG-13.2 群主邀请另一个 Zone 的好友，对方接受后一分钟内进群', async ({ rt }) => {
    const pair = await signInPair(rt)
    needCrossZone(rt, pair.peer, '邀请另一个 Zone 的好友')
    await needFriends(rt, pair)
    const name = rt.name('MSG-13.2 group')
    await createGroup(pair.me.page, name, [{ query: pair.theirs.did, name: pair.theirs.name }])
    const text = rt.name('MSG-13.2 message after the invite')
    await sendMessage(pair.me.page, text)
    await acceptGroupInvitation(pair.them.page, name, 300_000)
    const accepted = Date.now()
    await openGroupChat(pair.them.page, name, 120_000)
    await waitForMessage(pair.them.page, text, 120_000)
    const ms = Date.now() - accepted
    rt.timing('跨 Zone 接受群邀请到看到群消息', ms)
    expect(ms, '接受后一分钟内进群').toBeLessThanOrEqual(60_000)
    const reply = rt.name('MSG-13.2 新成员发言')
    await sendMessage(pair.them.page, reply)
    await waitForMessage(pair.me.page, reply)
    await rt.shot(pair.them.page, '接受邀请后')
  })

  test('MSG-14.1 群里的 @ 和回复，所有成员收到，顺序一致', async ({ rt }) => {
    const g = await groupWithPeer(rt, 'MSG-14.1 群')
    const tag = rt.name('MSG-14.1')
    const first = `${tag} #1 群主`
    await sendMessage(g.me.page, first)
    await waitForMessage(g.them.page, first)
    await waitForMessage(g.third.page, first)

    // 对端 @ 群主
    const input = composer(g.them.page).locator('textarea')
    await mention(g.them.page, g.mine.name)
    const second = `${tag} #2 对端`
    await input.pressSequentially(second)
    await composer(g.them.page).getByRole('button', { name: 'Send', exact: true }).click()
    const mentioned = (await waitForMessage(g.me.page, second)).message
    await expect(mentioned, '@ 出现在消息里').toContainText(`@${g.mine.name}`)
    await expect(mentioned.getByTestId('mention-badge'), '被 @ 的人看到“提到了你”').toBeVisible()

    // 第三个成员回复第一条
    const third = `${tag} #3 回复`
    await replyTo(g.third.page, (await waitForMessage(g.third.page, first)).message, third)
    for (const page of [g.me.page, g.them.page]) {
      const reply = (await waitForMessage(page, third)).message
      await expect(reply.getByTestId('reply-quote'), '回复带着原消息').toContainText(first)
    }
    const fourth = `${tag} #4 群主`
    await sendMessage(g.me.page, fourth)
    for (const page of [g.them.page, g.third.page]) await waitForMessage(page, fourth)

    const order = async (page: Page) => {
      const seen: string[] = []
      for (const text of await messageTexts(page)) {
        const hit = /#(\d)/.exec(text)
        if (text.includes(tag) && hit && !seen.includes(hit[1])) seen.push(hit[1])
      }
      return seen
    }
    const mineOrder = await order(g.me.page)
    await rt.note('三端的顺序', `本端 ${mineOrder}\n对端 ${await order(g.them.page)}\n第三人 ${await order(g.third.page)}`)
    expect(mineOrder).toEqual(['1', '2', '3', '4'])
    expect(await order(g.them.page), '对端的顺序与群主一致').toEqual(mineOrder)
    expect(await order(g.third.page), '第三人的顺序与群主一致').toEqual(mineOrder)
    for (const [page, label] of [[g.me.page, '群主'], [g.them.page, '对端'], [g.third.page, '第三人']] as const) await rt.shot(page, label)
  })

  test('MSG-15.1 群里发附件，所有成员打得开；发送的人退出后仍然打得开', async ({ rt }) => {
    test.setTimeout(1_800_000)
    if (rt.isPhone) rt.notApplicable('这个用例在桌面浏览器上执行（手机上没有「下载」）')
    const image = rt.sample('S-MEDIA/image/photo.jpg')
    const pdf = rt.sample('S-DOC/pdf/text.pdf')
    const g = await groupWithPeer(rt, 'MSG-15.1 群')

    // 对端（另一个 Zone 的成员）发，发完退出
    const fromPeer = rt.name('MSG-15.1 attachment from the peer')
    await sendMessage(g.them.page, fromPeer, [image, pdf])
    await g.them.context.close()
    for (const [page, label] of [[g.me.page, '群主'], [g.third.page, '第三人']] as const) {
      const message = (await waitForMessage(page, fromPeer, 300_000)).message
      for (const file of [image, pdf]) await checkReceived(rt, page, message, file)
      await rt.shot(page, `${label}打开对端发的附件`)
    }

    // 群主发，对端重新登录后打开
    const fromOwner = rt.name('MSG-15.1 attachment from the group owner')
    await sendMessage(g.me.page, fromOwner, [pdf])
    const back = await rt.signIn(g.peer.role, { zone: g.peer.zone })
    await openGroupChat(back.page, g.name)
    const message = (await waitForMessage(back.page, fromOwner, 300_000)).message
    await checkReceived(rt, back.page, message, pdf)
    await rt.shot(back.page, '对端打开群主发的附件')
  })

  test('MSG-16.1 群里发文件夹，各个 Zone 的成员都能浏览和下载', async ({ rt }) => {
    test.setTimeout(1_800_000)
    if (rt.isPhone) rt.notApplicable('这个用例在桌面浏览器上执行（手机上没有「下载」）')
    const folder = rt.sample('S-DOC/folder')
    const top = rt.sample('S-DOC/folder/readme.txt')
    const nested = rt.sample('S-DOC/folder/sub/notes.txt')
    const g = await groupWithPeer(rt, 'MSG-16.1 群')
    const text = rt.name('MSG-16.1 folder')
    await attachFolder(g.me.page, folder)
    await sendMessage(g.me.page, text, [], { timeout: 900_000 })
    const failures: string[] = []
    for (const [page, label] of [[g.third.page, '同 Zone 的成员'], [g.them.page, '另一个 Zone 的成员']] as const) {
      const message = (await waitForMessage(page, text, 300_000)).message
      try {
        const preview = await openFolderAttachment(page, message, basename(folder))
        await expect(preview.getByText('readme.txt', { exact: true })).toBeVisible()
        await expect(preview.getByText('sub', { exact: true })).toBeVisible()
        const a = await downloadFromFolder(page, preview, 'readme.txt', rt.info.outputPath(`${label}-readme.txt`))
        expect(await sha256File(a), `${label}：readme.txt 与原件一致`).toBe(await sha256File(top))
        const b = await downloadFromFolder(page, preview, 'notes.txt', rt.info.outputPath(`${label}-notes.txt`), 'sub')
        expect(await sha256File(b), `${label}：sub/notes.txt 与原件一致`).toBe(await sha256File(nested))
        await rt.shot(page, `${label}浏览文件夹`)
        await page.keyboard.press('Escape')
      } catch (error) {
        await rt.shot(page, `${label}打不开文件夹`)
        failures.push(`${label}：${error instanceof Error ? error.message : String(error)}`)
      }
    }
    expect(failures, '所有成员都能浏览文件夹、下载其中的文件').toEqual([])
  })

  test('MSG-17.1 在 Zone 内转发带大附件的消息：立刻完成，已用空间不按附件大小增长', async ({ rt }) => {
    test.setTimeout(3 * 3_600_000)
    const file = rt.sample('S-BIG/big-2g.bin')
    const owner = await rt.signIn('owner')
    const one = await rt.signIn('user1')
    const two = await rt.signIn('user2')
    const oneId = await identityOf(one)
    const twoId = await identityOf(two)
    await openChat(owner.page, oneId.did)
    const text = rt.name('MSG-17.1 big attachment')
    const sent = await sendMessage(owner.page, text, [file], { timeout: 3 * 3_600_000 })
    await owner.page.waitForTimeout(30_000)
    const before = await diskUsedGb(owner.page)
    const ms = await forwardTo(owner.page, sent.message, twoId.name)
    rt.timing('转发 2 GB 附件的消息', ms)
    expect(ms, '转发立刻完成').toBeLessThanOrEqual(10_000)
    await openChat(two.page, (await identityOf(owner)).did)
    const forwarded = (await waitForMessage(two.page, text, 120_000)).message
    await expect(forwarded.getByTestId('attachment-file')).toBeVisible({ timeout: 120_000 })
    await openChat(owner.page, twoId.did)
    await expect(messageWith(owner.page, text).last().getByTestId('upload-progress'), '转发没有重新上传').toHaveCount(0)
    await owner.page.waitForTimeout(60_000)
    const after = await diskUsedGb(owner.page)
    await rt.note('Zone 的已用空间（GB）', `转发前 ${before}\n转发后 ${after}`)
    expect(after - before, '已用空间没有按附件的大小（2 GB）增长').toBeLessThan(1)
    await rt.shot(two.page, '收到转发的大附件')
  })

  test('MSG-20.1 按 systest 的客服群模板建群：公告、会话、规则、应用面板', async ({ rt }) => {
    const owner = await rt.signIn('owner')
    const member = accountOf('user1')
    const outsider = await rt.signIn('user2')
    const memberSession = await rt.signIn('user1')
    const zoneHost = new URL(owner.origin).host
    const appOrigin = `https://buckyos-systest.${zoneHost}`
    const name = rt.name('MSG-20.1 support group')

    // 应用自己的页面：等于从桌面打开「系统测试」应用
    const app = await owner.context.newPage()
    await app.goto(`${appOrigin}/`)
    const login = app.locator('#btn-login')
    await expect(login).toBeEnabled({ timeout: 60_000 })
    if (!(await app.locator('#auth-status').innerText()).includes(owner.account.user)) {
      await login.click()
      const username = app.getByLabel('Username')
      if (await username.waitFor({ state: 'visible', timeout: 15_000 }).then(() => true, () => false)) {
        await username.fill(owner.account.user)
        await app.getByLabel('Password').fill(owner.account.password)
        await app.getByRole('button', { name: 'Sign In', exact: true }).click()
      }
    }
    await expect(app.locator('#auth-status')).toContainText(owner.account.user, { timeout: 60_000 })
    const form = app.locator('[data-group="support_group"]')
    await form.locator('#sg-name').fill(name)
    await form.locator('#sg-member-a').fill(member.user)
    await form.locator('#sg-member-b').fill('')
    await form.getByTestId('support-create').click()
    const didRow = form.getByTestId('support-group-did')
    await expect(didRow).toBeVisible({ timeout: 60_000 })
    const groupDid = (await didRow.locator('code').first().innerText()).trim()
    await rt.note('客服群', `${name}\n${groupDid}`)
    await rt.shot(app, '应用页面建群')
    await app.close()

    // 群详情：应用设好的公告和应用面板
    await openGroupChat(owner.page, name)
    const panel = await openGroupPanel(owner.page, name)
    const extensions = panel.getByTestId('group-extensions')
    await expect(extensions.getByTestId('display-announcement'), '应用设好的公告').toContainText(name)
    const panels = extensions.getByTestId('group-panels')
    await expandPanels(panels)
    await expect(panels.getByTestId('group-panel-frame'), '群详情里有应用面板').toHaveAttribute('data-state', 'ready', { timeout: 60_000 })
    await rt.shot(owner.page, '应用面板')
    await owner.page.keyboard.press('Escape')
    // 应用建的会话
    await owner.page.getByRole('button', { name: 'Sessions', exact: true }).click()
    await expect(owner.page.getByTestId('session-row').filter({ hasText: 'Support ticket' }), '应用建好的会话').toBeVisible({ timeout: 60_000 })
    await rt.shot(owner.page, '群的会话')
    await owner.page.keyboard.press('Escape')

    // 规则：名单上的成员在群里；不在名单上的人进不来
    await openGroupChat(memberSession.page, name)
    const denied = await joinGroup(outsider.page, groupDid)
    await rt.shot(outsider.page, '不在名单上的人申请')
    await closeJoinDialog(outsider.page)
    expect(denied.outcome, '不在名单上的人进不来').toBeUndefined()

    // 面板出故障：应用的地址连不上，面板显示不可用，群里照常聊天
    await owner.page.route(`${appOrigin}/**`, route => route.abort('connectionrefused'))
    await owner.page.reload()
    await expect(owner.page.getByRole('button', { name: 'BuckyOS' }).first()).toBeVisible({ timeout: 60_000 })
    await openGroupChat(owner.page, name)
    const broken = await openGroupPanel(owner.page, name)
    await expandPanels(broken.getByTestId('group-panels'))
    await expect(broken.getByTestId('group-panel-unavailable').or(broken.locator('[data-testid="group-panel-frame"][data-state="error"]')).first(), '面板显示不可用').toBeVisible({ timeout: 90_000 })
    await rt.shot(owner.page, '面板出故障')
    await owner.page.keyboard.press('Escape')
    const text = rt.name('MSG-20.1 chat still works with the panel broken')
    await sendMessage(owner.page, text)
    await waitForMessage(memberSession.page, text)
    const reply = rt.name('MSG-20.1 member reply')
    await sendMessage(memberSession.page, reply)
    await waitForMessage(owner.page, reply)
    await owner.page.unroute(`${appOrigin}/**`)
  })
})
