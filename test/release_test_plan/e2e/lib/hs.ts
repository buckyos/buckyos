/**
 * HomeStation 的用户动作，给 HS 用例和用户旅程（J-18、J-19）共用。
 *
 * 全部通过界面操作，桌面布局（左侧导航栏）。选择器跟随 src/frame/desktop/tests/e2e/pages/homestation*.spec.ts
 * 和真实 Zone 上的 tests/dv/homestation.spec.ts；界面语言 en-US。
 *
 * 跨 Zone 的传播有两条路：发表时推送到对方的收件箱（立刻，失败重试），对方每 5 分钟拉一次关注的人
 * （src/frame/homestation/src/lib.rs）。所以等对方看到的默认时限是 7 分钟，期间按「检查新内容」。
 */
import { expect, type Locator, type Page } from '@playwright/test'
import { openApp } from './rt.ts'
import type { Member } from './msg.ts'

/** 对方 Zone 上看到新内容的默认时限：推送失败时靠 5 分钟一次的拉取兜底 */
export const PROPAGATION_MS = 420_000

/** 从桌面的“所有应用”打开 HomeStation。 */
export async function openHomeStation(page: Page): Promise<Locator> {
  const root = page.getByTestId('homestation')
  if (!(await root.isVisible().catch(() => false))) await openApp(page, 'homestation')
  await expect(root).toBeVisible({ timeout: 60_000 })
  await agreeTerms(page)
  return root
}

/** 第一次发表、评论、转发前要同意发布协议：点「同意并继续」。没有弹出就什么都不做。 */
export async function agreeTerms(page: Page) {
  const gate = page.getByTestId('hs-terms-gate')
  if (!(await gate.isVisible().catch(() => false))) return false
  await gate.getByTestId('hs-terms-agree').click()
  await expect(gate).toHaveCount(0, { timeout: 30_000 })
  return true
}

/**
 * 点了发表、评论、转发之后：如果弹出发布协议就点「同意并继续」（同意后动作会自己继续），
 * 然后等成功的提示。
 */
export async function expectDone(page: Page, toast: RegExp | string, timeout = 120_000) {
  const done = page.getByTestId('hs-toast').filter({ hasText: toast })
  const gate = page.getByTestId('hs-terms-gate')
  await expect(done.or(gate).first()).toBeVisible({ timeout })
  if (await gate.isVisible().catch(() => false)) {
    await gate.getByTestId('hs-terms-agree').click()
    await expect(done).toBeVisible({ timeout })
  }
}

/** 左侧栏「更多」菜单里的入口：hs-nav-published（我的发表）、hs-nav-sources（来源）…… */
export async function openFromMore(page: Page, testId: string) {
  await page.getByTestId('hs-nav-more').click()
  await page.getByTestId(testId).click()
}

/** 某段文字所在的卡片 */
export function card(scope: Page | Locator, text: string): Locator {
  return scope.getByTestId('hs-card').filter({ hasText: text })
}

export interface PostSpec {
  /** 动态的正文；长文时是标题 */
  text: string
  /** 本机图片、视频文件，经「添加图片或视频」选进来 */
  media?: string[]
  /** 写成长文：正文和摘要 */
  article?: { body: string; summary?: string }
  /** 受众，默认公开；people 是「指定 DID」 */
  audience?: 'public' | 'followers' | 'friends' | { people: Member[] }
}

/** 点「发布」，写内容、选受众，点「发表」，等到“已发表”的提示。返回点「发表」的时刻。 */
export async function postFeed(page: Page, spec: PostSpec): Promise<number> {
  await openHomeStation(page)
  await page.getByTestId('hs-publish-open').click()
  const form = page.getByTestId('hs-publish-form')
  await expect(form).toBeVisible({ timeout: 30_000 })
  if (spec.article) {
    await form.getByTestId('hs-publish-mode-article').click()
    await form.getByTestId('hs-article-title').fill(spec.text)
    const editor = form.getByTestId('hs-article-editor')
    await editor.click()
    await page.keyboard.type(spec.article.body)
    if (spec.article.summary) await form.getByTestId('hs-article-summary').fill(spec.article.summary)
  } else {
    await form.getByTestId('hs-publish-text').fill(spec.text)
  }
  if (spec.media?.length) {
    const chooser = page.waitForEvent('filechooser')
    await form.getByRole('button', { name: 'Add photos or video', exact: true }).click()
    await (await chooser).setFiles(spec.media)
    const rows = form.getByTestId('hs-publish-attachment')
    await expect(rows).toHaveCount(spec.media.length, { timeout: 60_000 })
    for (const row of await rows.all()) await expect(row).toHaveAttribute('data-status', 'uploaded', { timeout: 900_000 })
  }
  await chooseAudience(page, form, spec.audience ?? 'public')
  const submittedAt = Date.now()
  await form.getByTestId('hs-publish-submit').click()
  await expectDone(page, 'Published to your feed')
  return submittedAt
}

async function chooseAudience(page: Page, form: Locator, audience: NonNullable<PostSpec['audience']>) {
  const fieldset = form.getByTestId('hs-publish-audience')
  const label = typeof audience === 'string' ? { public: 'Public', followers: 'Followers', friends: 'Friends' }[audience] : 'Specific DIDs'
  await fieldset.getByRole('radio', { name: label }).click()
  if (typeof audience === 'string') return
  await fieldset.getByTestId('hs-publish-audience-choose').click()
  const dialog = page.getByRole('dialog', { name: 'Who can see it' })
  const picker = dialog.getByTestId('people-picker')
  for (const person of audience.people) {
    await picker.getByRole('searchbox', { name: 'Search people' }).fill(person.query)
    await picker.getByRole('button', { name: person.name, exact: true }).first().click({ timeout: 60_000 })
  }
  await dialog.getByRole('button', { name: 'Use these people', exact: true }).click()
  await expect(dialog).toHaveCount(0)
  for (const person of audience.people) await expect(fieldset.getByTestId('hs-publish-audience-people')).toContainText(person.name)
}

/** 「我的主页」上的卡片列表 */
export async function myHomepage(page: Page): Promise<Locator> {
  await openHomeStation(page)
  await page.getByTestId('hs-nav-profile').click()
  const list = page.getByTestId('hs-profile-list')
  await expect(list).toBeVisible({ timeout: 30_000 })
  return list
}

/**
 * 在「待读动态流」和「关注补看」里找一条内容，找不到就按「检查新内容」再找，直到时限。
 * 返回找到它的卡片和它在哪个视图里。
 */
export async function waitInTimeline(page: Page, text: string, timeout = PROPAGATION_MS): Promise<{ card: Locator; view: 'feed' | 'candidates' }> {
  await openHomeStation(page)
  const deadline = Date.now() + timeout
  for (;;) {
    await page.getByTestId('hs-nav-feed').click()
    const refresh = page.getByTestId('hs-refresh')
    if (await refresh.isVisible().catch(() => false)) await refresh.click()
    const inFeed = card(page, text).first()
    if (await inFeed.waitFor({ state: 'visible', timeout: 8_000 }).then(() => true, () => false)) return { card: inFeed, view: 'feed' }
    await page.getByTestId('hs-nav-candidates').click()
    const inCandidates = card(page.getByTestId('hs-candidates'), text).first()
    if (await inCandidates.waitFor({ state: 'visible', timeout: 8_000 }).then(() => true, () => false)) return { card: inCandidates, view: 'candidates' }
    if (Date.now() > deadline) throw new Error(`${Math.round(timeout / 1000)} 秒内没有在「待读动态流」或「关注补看」里看到：${text}`)
    await page.waitForTimeout(15_000)
  }
}

/** 一条内容在这个读者的两个视图里都不出现（受众之外、已撤回）。看 `waitMs` 那么久。 */
export async function expectNotInTimeline(page: Page, text: string, waitMs = 30_000) {
  await openHomeStation(page)
  const deadline = Date.now() + waitMs
  do {
    await page.getByTestId('hs-nav-feed').click()
    const refresh = page.getByTestId('hs-refresh')
    if (await refresh.isVisible().catch(() => false)) await refresh.click()
    await expect(card(page, text)).toHaveCount(0)
    await page.getByTestId('hs-nav-candidates').click()
    await expect(card(page.getByTestId('hs-candidates'), text)).toHaveCount(0)
    await page.waitForTimeout(5_000)
  } while (Date.now() < deadline)
}

/** 「来源」→「关注」：输入对方的 DID，点「关注」。已经关注过时什么都不做，返回 false。 */
export async function followPerson(page: Page, did: string): Promise<boolean> {
  await openHomeStation(page)
  await openFromMore(page, 'hs-nav-sources')
  const sources = page.getByTestId('hs-sources')
  await expect(sources).toBeVisible()
  await sources.getByTestId('hs-source-mode-follow').click()
  const finder = sources.getByTestId('hs-follow-people')
  await finder.getByLabel('Find people').fill(did)
  const row = finder.getByTestId('find-people-result').first()
  const notFound = finder.getByTestId('find-people-lookup-error')
  await expect(row.or(notFound).first()).toBeVisible({ timeout: 60_000 })
  if (!(await row.count())) throw new Error(`「来源」里找不到 ${did}：${(await notFound.innerText()).trim()}`)
  const follow = row.getByRole('button', { name: 'Follow', exact: true })
  if (!(await follow.count())) return false
  await follow.click()
  await expectDone(page, 'Following')
  return true
}

/** 「来源」→「粘贴链接」：输入网站或 RSS 的地址，「查找」，「订阅」。已经订阅过时返回 false。 */
export async function subscribeUrl(page: Page, url: string): Promise<boolean> {
  await openHomeStation(page)
  await openFromMore(page, 'hs-nav-sources')
  const sources = page.getByTestId('hs-sources')
  await sources.getByTestId('hs-source-mode-url').click()
  await sources.getByTestId('hs-source-input').fill(url)
  await sources.getByTestId('hs-source-resolve').click()
  const resolution = sources.getByTestId('hs-resolution')
  await expect(resolution).toBeVisible({ timeout: 120_000 })
  const button = resolution.getByTestId('hs-resolution-follow').first()
  if (await button.isDisabled()) return false
  await button.click()
  await expectDone(page, 'Subscribed')
  return true
}

/** 「来源」里的一行（人、网站或订阅源），按显示的文字找 */
export async function sourceRow(page: Page, text: string): Promise<Locator> {
  await openHomeStation(page)
  await openFromMore(page, 'hs-nav-sources')
  return page.getByTestId('hs-sources').getByTestId('hs-source-row').filter({ hasText: text })
}

/** 「来源」里某一行的「取消订阅」 */
export async function unsubscribe(page: Page, text: string) {
  const row = await sourceRow(page, text)
  await row.first().getByTestId('hs-source-unsubscribe').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Unsubscribed' })).toBeVisible({ timeout: 60_000 })
}

/** 在卡片上点「评论」，写一条评论，点「评论」发表。停在详情页。 */
export async function commentOn(page: Page, target: Locator, text: string) {
  await target.getByTestId('hs-comment').click()
  const detail = page.getByTestId('hs-detail')
  await expect(detail).toBeVisible({ timeout: 30_000 })
  const form = detail.getByTestId('hs-comment-form')
  await form.getByRole('textbox').fill(text)
  await form.getByTestId('hs-comment-submit').click()
  await expectDone(page, 'Comment published')
}

/** 评论区的两种列表：「本地」是自己这边汇总到的，「作者」是作者那边列出的。 */
export type CommentView = 'local' | 'author'

/** 打开一条内容的详情页（点卡片上的「评论」进入），返回评论区里的评论行。`view` 给出时先切到那个列表。 */
export async function commentsOf(page: Page, target: Locator, view?: CommentView): Promise<Locator> {
  await target.getByTestId('hs-comment').click()
  const detail = page.getByTestId('hs-detail')
  await expect(detail).toBeVisible({ timeout: 30_000 })
  const section = detail.getByTestId('hs-comments')
  await expect(section).toBeVisible()
  const tab = section.getByTestId('hs-comment-type-text')
  if (await tab.count()) await tab.click()
  const switcher = view ? section.getByTestId(`hs-comment-view-${view}`) : null
  if (switcher && (await switcher.count())) await switcher.click()
  return section.getByTestId('hs-comment-row')
}

/** 卡片上的「转发」→「转发」→ 确认。 */
export async function repost(page: Page, target: Locator) {
  await target.getByTestId('hs-repost').click()
  await page.getByTestId('hs-repost-menu').getByRole('menuitem', { name: /^Repost/ }).click()
  await page.getByTestId('hs-repost-confirm').click()
  await expectDone(page, 'Reposted')
}

/** 卡片上的「转发」→「引用转发」，写上自己的话，「发表引用转发」。 */
export async function quote(page: Page, target: Locator, text: string) {
  await target.getByTestId('hs-repost').click()
  await page.getByTestId('hs-repost-menu').getByRole('menuitem', { name: /^Quote/ }).click()
  await page.getByTestId('hs-quote-text').fill(text)
  await page.getByTestId('hs-quote-submit').click()
  await expectDone(page, 'Quote published')
}

/** 卡片的「更多操作」→「编辑（发表新版本）」，换掉正文，「发表新版本」。 */
export async function editPost(page: Page, target: Locator, text: string) {
  await target.getByTestId('hs-card-more').click()
  await page.getByTestId('hs-card-menu').getByRole('menuitem', { name: /^Edit/ }).click()
  const form = page.getByTestId('hs-publish-form')
  await expect(form).toBeVisible({ timeout: 30_000 })
  await form.getByTestId('hs-publish-text').fill(text)
  await form.getByTestId('hs-publish-submit').click()
  await expectDone(page, 'New version published')
}

/** 卡片的「更多操作」→「撤回」→ 确认「撤回」。 */
export async function withdraw(page: Page, target: Locator) {
  await target.getByTestId('hs-card-more').click()
  await page.getByTestId('hs-card-menu').getByRole('menuitem', { name: /^Withdraw/ }).click()
  await page.getByTestId('hs-withdraw-confirm').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Withdrawn' })).toBeVisible({ timeout: 60_000 })
}

/** 「我的发表」→「评论」里撤回自己的一条评论。 */
export async function withdrawMyComment(page: Page, text: string) {
  await openHomeStation(page)
  await openFromMore(page, 'hs-nav-published')
  const published = page.getByTestId('hs-published')
  await published.getByTestId('hs-published-kind-comments').click()
  const row = published.getByTestId('hs-card').filter({ hasText: text }).first()
  await expect(row).toBeVisible({ timeout: 60_000 })
  // 「我的发表」的每一行是一张卡片，卡片底部带「撤回」
  await row.getByTestId('hs-published-withdraw').click()
  await page.getByTestId('hs-withdraw-confirm').click()
  await expect(page.getByTestId('hs-toast').filter({ hasText: 'Withdrawn' })).toBeVisible({ timeout: 60_000 })
}

/**
 * 作者的公开主页（`/homestation/<用户名>`）：不登录的访客、其它 Zone 的人看到的那一页。
 * `user` 是作者在他的 Zone 里的用户名。返回卡片列表。
 */
export async function openPortal(page: Page, origin: string, user: string): Promise<Locator> {
  await page.goto(`${origin}/homestation/${encodeURIComponent(user)}`)
  const list = page.getByTestId('hs-profile-list')
  await expect(list).toBeVisible({ timeout: 60_000 })
  return list
}

/**
 * 反复打开一条内容的详情页，直到评论区里出现（`present` 为 false 时是消失）这段文字。
 * `open` 每次重新找到那张卡片（例如在「我的主页」或动态流里）。
 */
export async function waitForComment(page: Page, open: () => Promise<Locator>, text: string, options: { present?: boolean; timeout?: number; view?: CommentView } = {}): Promise<number> {
  const { present = true, timeout = PROPAGATION_MS, view } = options
  const started = Date.now()
  for (;;) {
    const rows = await commentsOf(page, await open(), view)
    const hit = rows.filter({ hasText: text })
    const shown = await hit.first().waitFor({ state: 'visible', timeout: 5_000 }).then(() => true, () => false)
    if (shown === present) return Date.now() - started
    if (Date.now() - started > timeout) throw new Error(`${Math.round(timeout / 1000)} 秒内评论${present ? '没有出现' : '没有消失'}：${text}`)
    await page.waitForTimeout(15_000)
  }
}

/** 从转发、引用转发的卡片点回原文：点卡片里嵌着的原文；没有嵌的，用「更多操作」→「查看原文」。停在原文的详情页。 */
export async function openOriginal(page: Page, target: Locator): Promise<Locator> {
  const embed = target.getByTestId('hs-embed').first()
  if (await embed.count()) await embed.click()
  else {
    await target.getByTestId('hs-card-more').click()
    await page.getByTestId('hs-card-menu').getByRole('menuitem', { name: 'View original' }).click()
  }
  const detail = page.getByTestId('hs-detail')
  await expect(detail).toBeVisible({ timeout: 60_000 })
  return detail
}
