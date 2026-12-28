/**
 * HomeStation（计划 §8.8，用例 cases/hs.md）。
 *
 * 双 Zone：本端是 RTP_ZONE 的 owner，对端是 RTP_PEER 的 owner；两位 owner 是好友（MSG-01.1），
 * 好友在 HomeStation 里自动互相关注。只配了一个 Zone 调试时，对端换成本 Zone 的 user1。
 * 跨 Zone 的内容靠推送和每 5 分钟一次的拉取传播，所以等对方看到的时限是 7 分钟（lib/hs.ts 的 PROPAGATION_MS）。
 */
import type { Locator, Page } from '@playwright/test'
import { type Role } from '../lib/env.ts'
import {
  PROPAGATION_MS, card, commentOn, editPost, expectNotInTimeline, followPerson, myHomepage, openFromMore,
  openOriginal, openPortal, postFeed, quote, repost, subscribeUrl, unsubscribe, waitForComment, waitInTimeline,
  withdraw, withdrawMyComment, type CommentView,
} from '../lib/hs.ts'
import { describeSide, identityOf, needCrossZone, peerSide, type Identity, type PeerSide } from '../lib/msg.ts'
import { expect, test, type Rt, type Session } from '../lib/rt.ts'

interface Pair {
  peer: PeerSide
  me: Session
  them: Session
  mine: Identity
  theirs: Identity
}

async function signInPair(rt: Rt, peerRole: Role = 'owner'): Promise<Pair> {
  const peer = peerSide(peerRole)
  const me = await rt.signIn('owner')
  const them = await rt.signIn(peer.role, { zone: peer.zone })
  const mine = await identityOf(me)
  const theirs = await identityOf(them)
  await rt.note('双方', `本端 ${describeSide(me.zone, 'owner')} ${mine.name} ${mine.did}\n对端 ${describeSide(them.zone, peer.role)} ${theirs.name} ${theirs.did}`)
  return { peer, me, them, mine, theirs }
}

/** 本端 Zone 上的第三个读者：跨 Zone 时是 user1，同 Zone 调试时是 user2。 */
async function thirdReader(rt: Rt, pair: Pair): Promise<{ session: Session; id: Identity }> {
  const session = await rt.signIn(pair.peer.crossZone ? 'user1' : 'user2')
  return { session, id: await identityOf(session) }
}

/** 读者关注作者。好友、同 Zone 的用户已经自动关注，这时什么都不做。 */
async function ensureFollowing(rt: Rt, reader: Page, author: Identity) {
  const added = await followPerson(reader, author.did)
  await rt.note('关注', added ? `新关注了 ${author.name}` : `已经在关注 ${author.name}`)
}

/** 回到读者看到这条内容的那个视图（「待读动态流」或「关注补看」），在动态流里按一下「检查新内容」。 */
async function backTo(page: Page, view: 'feed' | 'candidates') {
  if (view === 'candidates') {
    await page.getByTestId('hs-nav-candidates').click()
    return
  }
  await page.getByTestId('hs-nav-feed').click()
  await page.getByTestId('hs-refresh').click().catch(() => {})
}

/** 自己「我的主页」上的某张卡片 */
async function onMyHomepage(page: Page, text: string): Promise<Locator> {
  const home = await myHomepage(page)
  const target = card(home, text).first()
  await expect(target).toBeVisible({ timeout: 60_000 })
  return target
}

test.describe('HS', () => {
  test('HS-01.1 文字、多图、视频、长文各发一条：自己的主页和关注者那边都出现', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const images = ['S-MEDIA/image/photo.jpg', 'S-MEDIA/image/screenshot.png', 'S-MEDIA/image/picture.webp'].map(path => rt.sample(path))
    const video = rt.sample('S-MEDIA/video/clip.mp4')
    const pair = await signInPair(rt)
    await ensureFollowing(rt, pair.them.page, pair.mine)
    const posts = [
      { label: '文字', text: rt.name('HS-01.1 text') },
      { label: '多图', text: rt.name('HS-01.1 photos'), media: images },
      { label: '视频', text: rt.name('HS-01.1 video'), media: [video] },
      { label: '长文', text: rt.name('HS-01.1 长文标题'), article: { body: `${rt.name('HS-01.1 长文正文')}。第二句话，让正文不止一行。` } },
    ]
    const postedAt = new Map<string, number>()
    for (const post of posts) postedAt.set(post.text, await postFeed(pair.me.page, post))
    const home = await myHomepage(pair.me.page)
    for (const post of posts) await expect(card(home, post.text).first(), `自己的主页上有${post.label}`).toBeVisible({ timeout: 60_000 })
    await rt.shot(pair.me.page, '作者的主页', { fullPage: true })
    for (const post of posts) {
      const found = await waitInTimeline(pair.them.page, post.text)
      rt.timing(`${post.label}：发表到关注者看到`, Date.now() - postedAt.get(post.text)!, { from: pair.me.zone, to: pair.them.zone, view: found.view })
      await found.card.scrollIntoViewIfNeeded()
      await rt.shot(pair.them.page, `关注者看到${post.label}`)
    }
    rt.review('看关注者的截图：多图三张都在、视频有封面能播放、长文的标题和摘要正确')
  })

  test('HS-01.2 设了受众的 Feed 只有受众看得到', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    const other = await thirdReader(rt, pair)
    await ensureFollowing(rt, pair.them.page, pair.mine)
    await ensureFollowing(rt, other.session.page, pair.mine)
    // 公开的对照：确认两位读者都收得到这位作者的内容
    const open = rt.name('HS-01.2 public, for comparison')
    await postFeed(pair.me.page, { text: open })
    const restricted = rt.name('HS-01.2 only for chosen people')
    const postedAt = await postFeed(pair.me.page, { text: restricted, audience: { people: [{ query: pair.theirs.did, name: pair.theirs.name }] } })
    await onMyHomepage(pair.me.page, restricted)

    const seen = await waitInTimeline(pair.them.page, restricted)
    rt.timing('受众看到指定受众的 Feed', Date.now() - postedAt, { view: seen.view })
    await rt.shot(pair.them.page, '受众看到')
    await waitInTimeline(other.session.page, open)
    await expectNotInTimeline(other.session.page, restricted, 120_000)
    await rt.shot(other.session.page, `受众之外的 ${other.id.name}`)

    const visitor = await (await rt.newContext(pair.me.zone)).newPage()
    const portal = await openPortal(visitor, pair.me.origin, pair.me.account.user)
    await expect(card(portal, open).first(), '访客看得到公开的').toBeVisible({ timeout: 60_000 })
    await expect(card(portal, restricted), '访客看不到指定受众的').toHaveCount(0)
    await rt.shot(visitor, '没登录的访客')
  })

  test('HS-02.1 评论别人的 Feed：作者和其他读者看得到', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    const other = await thirdReader(rt, pair)
    await ensureFollowing(rt, pair.me.page, pair.theirs)
    await ensureFollowing(rt, other.session.page, pair.theirs)
    const post = rt.name('HS-02.1 post from the peer')
    await postFeed(pair.them.page, { text: post })
    const target = (await waitInTimeline(pair.me.page, post)).card
    const comment = rt.name('HS-02.1 コメント')
    await commentOn(pair.me.page, target, comment)
    await rt.shot(pair.me.page, '评论的人')

    const authorMs = await waitForComment(pair.them.page, () => onMyHomepage(pair.them.page, post), comment)
    rt.timing('评论：发出到作者看到', authorMs, { from: pair.me.zone, to: pair.them.zone })
    await rt.shot(pair.them.page, '作者看到评论')
    // 其他读者：先看默认的列表；不在那里，再切到「作者」那边列出的
    const readerCard = async () => (await waitInTimeline(other.session.page, post)).card
    const shownByDefault = await waitForComment(other.session.page, readerCard, comment, { timeout: 180_000 }).then(ms => ms, () => null)
    if (shownByDefault !== null) {
      rt.timing('评论：其他读者看到', shownByDefault)
    } else {
      const ms = await waitForComment(other.session.page, readerCard, comment, { view: 'author', timeout: 180_000 })
      rt.timing('评论：其他读者在作者的列表里看到', ms)
      rt.review('其他读者默认的评论列表里没有这条评论，切到作者的列表才看到：判断是否算“看得到”')
    }
    await rt.shot(other.session.page, '其他读者看到评论')
  })

  test('HS-03.1 直接转发和引用转发：出现在自己的主页上，能点回原文', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    await ensureFollowing(rt, pair.me.page, pair.theirs)
    const post = rt.name('HS-03.1 original')
    await postFeed(pair.them.page, { text: post })
    await repost(pair.me.page, (await waitInTimeline(pair.me.page, post)).card)
    const words = rt.name('HS-03.1 my words')
    await quote(pair.me.page, (await waitInTimeline(pair.me.page, post)).card, words)

    await onMyHomepage(pair.me.page, words)
    const reposted = card(await myHomepage(pair.me.page), post).filter({ hasNotText: words }).first()
    await expect(reposted, '直接转发在自己的主页上').toBeVisible({ timeout: 60_000 })
    await rt.shot(pair.me.page, '转发后的主页', { fullPage: true })

    const fromQuote = await openOriginal(pair.me.page, await onMyHomepage(pair.me.page, words))
    await expect(fromQuote, '引用转发点回原文').toContainText(post)
    await rt.shot(pair.me.page, '从引用转发点回原文')
    const again = card(await myHomepage(pair.me.page), post).filter({ hasNotText: words }).first()
    const fromRepost = await openOriginal(pair.me.page, again)
    await expect(fromRepost, '直接转发点回原文').toContainText(post)
    await rt.shot(pair.me.page, '从直接转发点回原文')
  })

  test('HS-04.1 关注一个用户、一个 RSS、一个网页，按分类分开看', async ({ rt }) => {
    test.setTimeout(3_600_000)
    // 外部的 RSS 和网页可以用环境变量换掉；默认是长期可用的公开地址
    const rss = process.env.RTP_HS_RSS_URL ?? 'https://hnrss.org/frontpage'
    const web = process.env.RTP_HS_WEB_URL ?? 'https://blog.rust-lang.org/'
    const pair = await signInPair(rt)
    await ensureFollowing(rt, pair.me.page, pair.theirs)
    for (const url of [rss, web]) await rt.note(`订阅 ${url}`, (await subscribeUrl(pair.me.page, url)) ? '新订阅' : '已经订阅过')
    await openFromMore(pair.me.page, 'hs-nav-sources')
    const rows = pair.me.page.getByTestId('hs-sources').getByTestId('hs-source-row')
    await expect.poll(() => rows.count(), { message: '来源里有关注的人、RSS 和网页' }).toBeGreaterThanOrEqual(3)
    await rt.shot(pair.me.page, '来源', { fullPage: true })

    const text = rt.name('HS-04.1 text')
    const picture = rt.name('HS-04.1 photo')
    await postFeed(pair.them.page, { text })
    await postFeed(pair.them.page, { text: picture, media: [rt.sample('S-MEDIA/image/photo.jpg')] })
    await waitInTimeline(pair.me.page, text)
    await waitInTimeline(pair.me.page, picture)

    const page = pair.me.page
    await page.getByTestId('hs-nav-feed').click()
    await page.getByTestId('hs-filter-following').click()
    await expect(card(page, text).first(), '「已关注」里有关注的人发的').toBeVisible({ timeout: 60_000 })
    await rt.shot(page, '已关注')
    await page.getByTestId('hs-filter-images').click()
    await expect(card(page, picture).first(), '「图片」里有带图的').toBeVisible({ timeout: 60_000 })
    await expect(card(page, text), '「图片」里没有纯文字的').toHaveCount(0)
    await rt.shot(page, '图片')
    await page.getByTestId('hs-filter-news').click()
    await expect(card(page, text), '「资讯」里没有关注的人发的').toHaveCount(0)
    // 订阅的内容先进「关注补看」（界面提示 “New items go to your candidates first”），再进「资讯」
    const deadline = Date.now() + 600_000
    let where = ''
    while (!where && Date.now() < deadline) {
      await page.getByTestId('hs-nav-feed').click()
      await page.getByTestId('hs-filter-news').click()
      await page.getByTestId('hs-refresh').click().catch(() => {})
      if (await page.getByTestId('hs-card').count()) { where = '资讯'; break }
      await page.getByTestId('hs-nav-candidates').click()
      if (await page.getByTestId('hs-candidates').getByTestId('hs-card').filter({ hasNotText: rt.tag }).count()) { where = '关注补看'; break }
      await page.waitForTimeout(30_000)
    }
    await rt.shot(page, `订阅的内容（${where || '没有'}）`)
    if (!where) rt.review(`订阅的 ${rss} 和 ${web} 10 分钟内没有内容出现：先确认外部网站可用，再判断`)
    // 按话题看：话题一行里有话题时点第一个
    await page.getByTestId('hs-nav-feed').click()
    await page.getByTestId('hs-filter-all').click()
    const topic = page.getByTestId('hs-topic-row').locator('[data-testid^="hs-topic-"]').first()
    if (await topic.count()) {
      await topic.click()
      await rt.shot(page, '按话题看')
      rt.review('看“按话题看”的截图：只显示这个话题的内容')
    } else {
      await rt.note('话题', '动态流里还没有统计出话题')
    }
  })

  test('HS-04.3 取消关注后不再有新内容', async ({ rt }) => {
    test.setTimeout(3_600_000)
    // 用对端 Zone 的 user2：和本端 owner 不是好友，取消关注才真正生效（好友会一直被关注）
    const peer = peerSide('user2')
    needCrossZone(rt, peer, '取消关注要一个不是好友的人：同 Zone 的用户天然是好友，')
    const me = await rt.signIn('owner')
    const author = await rt.signIn(peer.role, { zone: peer.zone })
    const authorId = await identityOf(author)
    await followPerson(me.page, authorId.did)
    const first = rt.name('HS-04.3 while following')
    await postFeed(author.page, { text: first })
    await waitInTimeline(me.page, first)
    await unsubscribe(me.page, authorId.name)
    await rt.shot(me.page, '取消关注后的来源')
    const second = rt.name('HS-04.3 after unfollowing')
    await postFeed(author.page, { text: second })
    await onMyHomepage(author.page, second)
    await expectNotInTimeline(me.page, second, PROPAGATION_MS)
    await rt.shot(me.page, '取消关注后')
  })

  test('HS-05.1 编辑已发出的 Feed：读者那边显示已更新，看到新内容', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    await ensureFollowing(rt, pair.them.page, pair.mine)
    const before = rt.name('HS-05.1 original')
    const after = rt.name('HS-05.1 edited')
    await postFeed(pair.me.page, { text: before })
    const { view } = await waitInTimeline(pair.them.page, before)
    await editPost(pair.me.page, await onMyHomepage(pair.me.page, before), after)
    const edited = Date.now()
    await onMyHomepage(pair.me.page, after)

    // 读者：卡片换成新内容，或者旧卡片上出现“已更新”，点开看到新内容
    const reader = pair.them.page
    let how = ''
    await expect(async () => {
      const latest = card(reader, after).first()
      const badge = card(reader, before).getByTestId('hs-updated-badge').first()
      await backTo(reader, view)
      if (await latest.isVisible().catch(() => false)) { how = '卡片已是新内容'; return }
      await expect(badge).toBeVisible({ timeout: 10_000 })
      how = '旧卡片上显示已更新'
    }).toPass({ timeout: PROPAGATION_MS, intervals: [15_000] })
    rt.timing('编辑：发出新版本到读者看到更新', Date.now() - edited, { how })
    await rt.shot(reader, '读者看到更新')
    const badge = card(reader, before).getByTestId('hs-updated-badge').first()
    if (await badge.isVisible().catch(() => false)) {
      await badge.click()
      await expect(reader.getByTestId('hs-detail'), '点开看到新内容').toContainText(after, { timeout: 60_000 })
      await rt.shot(reader, '读者点开的新版本')
    }
  })

  test('HS-05.2 撤回已发出的 Feed：作者主页没有了，读者显示已撤回', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    await ensureFollowing(rt, pair.them.page, pair.mine)
    const post = rt.name('HS-05.2 to be withdrawn')
    await postFeed(pair.me.page, { text: post })
    const { card: seen, view } = await waitInTimeline(pair.them.page, post)
    const objId = await seen.getAttribute('data-objid')
    const comment = rt.name('HS-05.2 comment from a reader')
    await commentOn(pair.them.page, seen, comment)
    await repost(pair.them.page, (await waitInTimeline(pair.them.page, post)).card)

    await withdraw(pair.me.page, await onMyHomepage(pair.me.page, post))
    const withdrawn = Date.now()
    await expect(card(await myHomepage(pair.me.page), post), '作者的主页上没有了').toHaveCount(0, { timeout: 60_000 })
    const visitor = await (await rt.newContext(pair.me.zone)).newPage()
    await expect(card(await openPortal(visitor, pair.me.origin, pair.me.account.user), post), '公开主页上也没有了').toHaveCount(0)

    const reader = pair.them.page
    const gone = reader.locator(`[data-testid="hs-card"][data-objid="${objId}"]`)
    await expect(async () => {
      await backTo(reader, view)
      await expect(gone.first()).toHaveAttribute('data-state', 'withdrawn', { timeout: 10_000 })
    }).toPass({ timeout: PROPAGATION_MS, intervals: [15_000] })
    rt.timing('撤回：到读者显示已撤回', Date.now() - withdrawn)
    await expect(card(reader, post), '读者看不到原内容').toHaveCount(0)
    await rt.shot(reader, '读者看到已撤回')
    await myHomepage(reader)
    await rt.shot(reader, '读者主页上的转发', { fullPage: true })
    await openFromMore(reader, 'hs-nav-published')
    await reader.getByTestId('hs-published-kind-comments').click()
    await rt.shot(reader, '读者的评论')
    rt.review('看“读者主页上的转发”和“读者的评论”：转发里的原文是否显示为已撤回、评论怎么显示，与 design/homestation/HomeStation 协议与实现.md §5.11 一致')
  })

  test('HS-06.1 评论的人删除自己的评论，各端都不再显示', async ({ rt }) => {
    test.setTimeout(3_600_000)
    const pair = await signInPair(rt)
    const other = await thirdReader(rt, pair)
    await ensureFollowing(rt, pair.them.page, pair.mine)
    await ensureFollowing(rt, other.session.page, pair.mine)
    const post = rt.name('HS-06.1 post')
    await postFeed(pair.me.page, { text: post })
    const comment = rt.name('HS-06.1 comment to delete')
    await commentOn(pair.them.page, (await waitInTimeline(pair.them.page, post)).card, comment)

    const author = () => onMyHomepage(pair.me.page, post)
    const reader = async () => (await waitInTimeline(other.session.page, post)).card
    await waitForComment(pair.me.page, author, comment)
    const problems: string[] = []
    // 其他读者：默认的列表里没有，就看「作者」那边列出的（与 HS-02.1 相同）
    let readerView: CommentView | undefined
    let readerSaw = await waitForComment(other.session.page, reader, comment, { timeout: 180_000 }).then(() => true, () => false)
    if (!readerSaw) {
      readerView = 'author'
      readerSaw = await waitForComment(other.session.page, reader, comment, { view: readerView, timeout: 180_000 }).then(() => true, () => false)
      if (!readerSaw) problems.push('删除前其他读者没看到这条评论')
    }

    await withdrawMyComment(pair.them.page, comment)
    const deleted = Date.now()
    const ms = await waitForComment(pair.me.page, author, comment, { present: false })
    rt.timing('删除评论：到作者那边不再显示', ms)
    await rt.shot(pair.me.page, '作者那边')
    if (readerSaw) await waitForComment(other.session.page, reader, comment, { present: false, view: readerView }).catch((error: Error) => problems.push(`其他读者那边还在：${error.message}`))
    await rt.shot(other.session.page, '其他读者那边')
    await waitForComment(pair.them.page, async () => (await waitInTimeline(pair.them.page, post)).card, comment, { present: false, timeout: 60_000 })
    rt.timing('删除评论：到各端都不再显示', Date.now() - deleted)
    expect(problems, '各端都不再显示').toEqual([])
  })
})
