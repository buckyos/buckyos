/**
 * cases/ai.md 里能黑盒自动化的用例：AICC（AI-01～AI-06）和 Personal Agent（AI-10～AI-14）。
 *
 *   RTP_ZONE=Z1 pnpm exec playwright test --project=chrome specs/ai.spec.ts
 *
 * 文件里的顺序有意义（workers 为 1，按顺序执行）：AI-01、AI-02、AI-06、AI-14 的问答和 AI-01.9 的统计
 * 在前，AI-03 添加 Provider 在后（计划 §8.2：AI-01、AI-02 只用 SN 提供的 AI）。
 *
 * 提问英文为主，有几条有意用中文、日文（environment.md §2.8）；AI-11.1 按这个 Zone 的内容语言（release.env.json 的 lang）问。
 *
 * Agent 的回答是真实模型的输出：不比对原文，只看回答到了没有、带没带预设的事实，全文存证据，对不对由人看（rt.review）。
 * AI Center 里读的都是界面上看得到的内容；判定“用到了哪些必备用途”读的是「用量 › 路由 Trace 审计」。
 */
import { readFileSync } from 'node:fs'
import type { Locator, Page } from '@playwright/test'
import {
  agentEntry,
  AGENT_GUIDE_LABEL,
  askAgent,
  createWithWizard,
  ensureAgent,
  newAgentSession,
  openAgentChat,
  recordReply,
  replyMediaKinds,
  settledEntryTitle,
  type AgentInfo,
  type AgentReply,
  type AskOptions,
  type ChatScope,
} from '../lib/agent.ts'
import { accountOf, hasAccount, inZoneLang, runEnv, weatherCity, zoneKey, zoneOf, type Role } from '../lib/env.ts'
import { expect, openApp, test, type Rt, type Session } from '../lib/rt.ts'

// ─── 公共步骤 ────────────────────────────────────────────────────────────────

interface Chat {
  me: Session
  agent: AgentInfo
  chat: ChatScope
}

/** 登录、确保有 Agent、进入和它的会话；给了 topic 就新建一个会话，不带前面的上下文 */
async function agentChat(rt: Rt, topic?: string, role: Role = 'owner'): Promise<Chat> {
  const me = await rt.signIn(role)
  const agent = await ensureAgent(rt, me, { shots: false })
  const chat = await openAgentChat(me.page, agent)
  if (topic) await newAgentSession(chat, rt.name(topic))
  return { me, agent, chat }
}

/** 提问、等回答、存证据（问答全文、用时、截图） */
async function ask(rt: Rt, c: Chat, label: string, question: string, options: AskOptions = {}): Promise<AgentReply> {
  const answer = await askAgent(c.chat, question, options)
  await recordReply(rt, label, question, answer)
  await rt.shot(c.me.page, label, { fullPage: true })
  return answer
}

function expectAnswered(answer: AgentReply, what: string) {
  expect(answer.outcome, `${what}：这一轮没有正常结束（${answer.outcome}）`).toBe('answered')
  expect(answer.text.trim().length, `${what}：没有文字回答`).toBeGreaterThan(0)
}

function reviewWorking(rt: Rt, answer: AgentReply, what: string) {
  if (!answer.working) rt.review(`${what}：回答过程中没有截到“在工作”的提示，看计时；几秒内答完的可以不显示`)
}

/** 文字里汉字的个数 */
const hanCount = (text: string) => (text.match(/\p{Script=Han}/gu) ?? []).length
/** 文字里平假名、片假名的个数（日文才有） */
const kanaCount = (text: string) => (text.match(/[\p{Script=Hiragana}\p{Script=Katakana}]/gu) ?? []).length
/** 英文单词的个数 */
const wordCount = (text: string) => (text.match(/[A-Za-z]+(?:'[A-Za-z]+)?/g) ?? []).length
/** 文字里拉丁字母占字母和汉字的比例 */
function latinShare(text: string): number {
  const latin = (text.match(/[A-Za-z]/g) ?? []).length
  const han = hanCount(text)
  return latin + han === 0 ? 0 : latin / (latin + han)
}

/** 窗口打不开（手机布局下没有窗口）时退回整页 */
async function windowOf(page: Page, testId: string): Promise<Locator> {
  const win = page.getByTestId(testId)
  return (await win.waitFor({ timeout: 30_000 }).then(() => true, () => false)) ? win : page.locator('body')
}

async function openAiCenter(page: Page): Promise<Locator> {
  await openApp(page, 'ai-center')
  return windowOf(page, 'window-ai-center')
}

/** AI Center 侧栏的页面；手机上是标题下的标签 */
async function aiNav(win: Locator, name: string) {
  const nav = win.getByRole('navigation')
  if (await nav.count()) await nav.first().getByRole('button', { name, exact: true }).click()
  else await win.getByRole('tab', { name, exact: true }).click()
}

/** 「所有应用」里现有的应用（all-apps-item-<id>） */
async function allApps(page: Page): Promise<string[]> {
  const rail = page.getByTestId('mobile-taskbar')
  if (await rail.count()) {
    if ((await rail.getAttribute('data-open')) !== 'true') await page.getByRole('button', { name: 'BuckyOS' }).first().click()
    await rail.getByTestId('taskbar-all-apps').click()
  } else {
    const taskbar = page.getByTestId('desktop-taskbar')
    if ((await taskbar.getAttribute('aria-hidden')) === 'true') await page.getByTestId('desktop-taskbar-avatar').click()
    await page.getByTestId('taskbar-all-apps').click()
  }
  const items = page.locator('[data-testid^="all-apps-item-"]')
  await expect(items.first()).toBeVisible()
  const ids = await items.evaluateAll(elements => elements.map(element => `${element.getAttribute('data-testid')}\t${(element as HTMLElement).innerText.trim()}`))
  await page.keyboard.press('Escape')
  return ids
}

// ─── AI-11、AI-01：聊天（chat、swift）、调研（research、explore）、写作（write、translate、summarize） ───

test('AI-11.1 问今天和明天的天气', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  rt.covers('AI-01')
  const c = await agentChat(rt, 'Weather')
  const question = inZoneLang({
    en: `What's the weather in ${weatherCity.en} today and tomorrow?`,
    zh: `${weatherCity.zh}今天和明天的天气怎么样？`,
    ja: `${weatherCity.ja}の今日と明日の天気を教えてください。`,
  })
  const today = new Date()
  await rt.note('提问时的日期', `执行用例的电脑上：${today.toLocaleString('zh-CN')}（${Intl.DateTimeFormat().resolvedOptions().timeZone}）`)
  const answer = await ask(rt, c, '问天气', question)
  expectAnswered(answer, '问天气')
  expect(answer.text, '回答里应当提到所问的城市').toMatch(weatherCity.re)
  expect(answer.text, '回答里应当分别说到今天和明天').toMatch(/明天|明日|tomorrow/i)
  rt.review('回答的地点、今天和明天的日期是否与问题一致（对照一个公开的天气网站）')
  reviewWorking(rt, answer, '问天气')
})

test('AI-01.1 闲聊几轮、快问快答', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const c = await agentChat(rt, 'Small talk')
  const first = await ask(rt, c, '推荐家常菜', 'I want to cook a simple dinner at home this weekend. Suggest three easy home-style dishes, one sentence each.')
  expectAnswered(first, '推荐家常菜')
  const second = await ask(rt, c, '追问第二道菜', 'What ingredients do I need for the second dish?')
  expectAnswered(second, '追问第二道菜')
  const quick = await ask(rt, c, '快问快答', 'Answer in one sentence: how many meters are in a kilometer?')
  expectAnswered(quick, '快问快答')
  expect(quick.text).toMatch(/1\s*,?000|one thousand|一千/i)
  rt.timing('快问快答：提问到回答', quick.ms)
  rt.review('第二个回答说的是第一次推荐里的第二道菜（Agent 记得上文）；三次回答都通顺、切题')
})

test('AI-01.2 联网调研一个问题，给出来源', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  const c = await agentChat(rt, 'Research')
  const question = 'Search the web for the latest stable version of the Rust programming language and its release date. Include links to the sources you found.'
  const answer = await ask(rt, c, '联网调研', question, { timeout: 30 * 60_000, waitWork: true })
  expectAnswered(answer, '联网调研')
  expect(answer.text, '回答里应当有版本号').toMatch(/1\.\d{2,}/)
  expect(answer.links.length, '回答里应当给出来源链接').toBeGreaterThan(0)
  reviewWorking(rt, answer, '联网调研')
  rt.review('版本号、日期与来源页面一致；来源链接能打开、确实是出处（对照 https://blog.rust-lang.org/releases/）')
})

test('AI-01.4 写短文、翻译、给长文做摘要', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  const article = rt.sample('S-LLM/text/long_article.md')
  const c = await agentChat(rt, 'Writing')
  // 英文写，中文翻，日文摘要
  const essay = await ask(rt, c, '写短文', 'Write a short piece of about 200 words on the essentials of growing mint on a balcony.')
  expectAnswered(essay, '写短文')
  expect(wordCount(essay.text), '短文的长度应当在 200 词上下').toBeGreaterThan(100)
  const chinese = await ask(rt, c, '翻译', '把上面这篇短文翻译成中文。')
  expectAnswered(chinese, '翻译')
  expect(latinShare(chinese.text), '译文应当主要是中文').toBeLessThan(0.4)
  expect(chinese.text).toMatch(/薄荷/)
  const source = readFileSync(article, 'utf8')
  const summary = await ask(rt, c, '长文摘要', '添付の長い記事を、日本語で200字以内に要約してください。', { attach: [article], timeout: 20 * 60_000 })
  expectAnswered(summary, '长文摘要')
  expect(kanaCount(summary.text), '摘要应当是日文').toBeGreaterThan(20)
  expect(summary.text.length, '摘要应当远短于原文').toBeLessThan(source.length / 10)
  expect(summary.text, '摘要应当讲到原文的主题（系统默认服务）').toMatch(/サービス|service/i)
  rt.review('英文短文切题、通顺；中文译文忠实；日文摘要抓住了原文要点（默认运行的系统服务各做什么），没有编造')
})

// ─── AI-02：OCR、caption、ASR、TTS、txt2img、img2img、video ───────────────────────

test('AI-02.1 读出扫描件里的文字，描述一组照片', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const scan = rt.sample('S-LLM/image/text.png')
  const flower = rt.sample('S-LLM/image/scene.png')
  const mountain = rt.sample('S-LLM/image/mountain.png')
  const c = await agentChat(rt, 'Scan and photos')
  const ocr = await ask(rt, c, '读扫描件', 'This is a scanned page. Read out the text on it exactly as written.', { attach: [scan] })
  expectAnswered(ocr, '读扫描件')
  expect(ocr.text).toContain('BUCKYOS-DV-4827')
  const caption = await ask(rt, c, '描述照片', 'Describe these two photos in one sentence each.', { attach: [flower, mountain] })
  expectAnswered(caption, '描述照片')
  expect(caption.text, '应当说到花').toMatch(/花|flower/i)
  expect(caption.text, '应当说到山或公路').toMatch(/山|公路|道路|road|mountain/i)
  rt.review('两张照片的描述各自对得上：一张是粉色花朵、岩石和绿叶，一张是蓝天、山地和盘山公路')
})

test('AI-02.2 听一段录音回答问题，把一段文字读出来', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const speech = rt.sample('S-LLM/audio/speech_zh.wav')
  const c = await agentChat(rt, 'Recording and speech')
  const heard = await ask(rt, c, '听录音', 'Listen to this recording: what test number does it say?', { attach: [speech] })
  expectAnswered(heard, '听录音')
  expect(heard.text).toMatch(/4827|四八二七/)
  const tts = await ask(rt, c, '朗读', 'Read this aloud and send me the audio: "Today\'s meeting has moved to 3 p.m. Please be on time."', { timeout: 20 * 60_000, waitWork: true })
  expectAnswered(tts, '朗读')
  const kinds = await replyMediaKinds(c.chat, tts, 'audio')
  await rt.note('朗读：回答里的附件', kinds.join('、') || '（没有）')
  expect(kinds.some(kind => kind === 'audio' || kind === 'voice'), '回答里应当带一段音频').toBe(true)
  await rt.shot(c.me.page, '朗读的音频', { fullPage: true })
  rt.review('播放回答里的音频：读的是这句英文，发音清楚')
})

test('AI-02.3 画一张配图，再按一张照片改图', async ({ rt }) => {
  test.setTimeout(40 * 60_000)
  const photo = rt.sample('S-LLM/image/scene.png')
  const c = await agentChat(rt, 'Drawing')
  const drawn = await ask(rt, c, '画配图', '挿絵を1枚描いてください：早朝の湖のほとりで、白鷺が一羽、浅瀬に立っている。水彩画風で。', { timeout: 20 * 60_000, waitWork: true })
  expectAnswered(drawn, '画配图')
  expect(await replyMediaKinds(c.chat, drawn, 'image'), '回答里应当带一张图').toContain('image')
  await rt.shot(c.me.page, '配图', { fullPage: true })
  const edited = await ask(rt, c, '改图', 'Turn this photo into a snowy winter scene, keeping the original composition.', { attach: [photo], timeout: 20 * 60_000, waitWork: true })
  expectAnswered(edited, '改图')
  expect(await replyMediaKinds(c.chat, edited, 'image'), '回答里应当带改过的图').toContain('image')
  await rt.shot(c.me.page, '改过的图', { fullPage: true })
  rt.review('配图符合描述（湖边、白鹭、水彩）；改过的图保留了原图的花和岩石的构图，换成了雪景')
})

test('AI-02.4 在聊天里用一张照片生成短视频', async ({ rt }) => {
  test.setTimeout(60 * 60_000)
  const photo = rt.sample('S-LLM/image/scene.png')
  const c = await agentChat(rt, 'Short video')
  const answer = await ask(rt, c, '生成短视频', 'Use this photo to make a short video of about 4 seconds, with the flower swaying gently in the breeze.', { attach: [photo], timeout: 50 * 60_000, waitWork: true })
  expectAnswered(answer, '生成短视频')
  const kinds = await replyMediaKinds(c.chat, answer, 'video', 300_000)
  await rt.note('短视频：回答里的附件', kinds.join('、') || '（没有）')
  expect(kinds, '回答里应当带一段视频').toContain('video')
  await rt.shot(c.me.page, '短视频', { fullPage: true })
  rt.review('视频能播放，画面是这张照片里的花，有轻微摆动')
})

// ─── AI-14：simple work，写网页应用并发布（带到 AI-01 的 plan、code） ──────────────

test('AI-14.1 请 Agent 写一个网页应用并发布', async ({ rt }) => {
  test.setTimeout(100 * 60_000)
  rt.covers('AI-01')
  const c = await agentChat(rt, 'Web app')
  const before = await allApps(c.me.page)
  const appName = rt.name('Pomodoro')
  const question = `Write a simple web app and publish it on this BuckyOS: a Pomodoro timer with a 25-minute countdown and Start, Pause and Reset buttons. Name the app "${appName}". Tell me its address when it's done.`
  const answer = await ask(rt, c, '写网页应用', question, { timeout: 90 * 60_000, waitWork: true, answer: 'Use your own judgment; no need to ask me again.' })
  expectAnswered(answer, '写网页应用')
  expect(answer.working || answer.workCards > 0, '过程中应当看得到进度（工作卡片或“在工作”）').toBe(true)
  const url = answer.links.find(link => !/\/messagehub|\/sso\//.test(link))
  expect(url, '回答里应当给出应用地址').toBeTruthy()
  await rt.note('应用地址', url!)

  const app = await c.me.context.newPage()
  await app.goto(url!)
  await expect(app.getByRole('button', { name: /开始|Start/i }).first()).toBeVisible({ timeout: 60_000 })
  await rt.shot(app, '打开应用')
  await app.getByRole('button', { name: /开始|Start/i }).first().click()
  await app.waitForTimeout(3_000)
  await rt.shot(app, '点了开始以后')
  await app.close()

  const after = await allApps(c.me.page)
  const added = after.filter(item => !before.includes(item))
  await rt.note('应用列表里新出现的', added.join('\n') || '（没有）')
  expect(added.length + after.filter(item => item.includes(appName)).length, '应用应当出现在「所有应用」里').toBeGreaterThan(0)
  rt.review('过程截图里看得到进度；应用能用：倒计时从 25:00 开始走，暂停、重置都管用')
})

// ─── AI-06：S-LLM 每个样本一问（带到 AI-01 的 vision、media） ────────────────────

interface LlmSample {
  id: string
  title: string
  files: string[]
  /** 依次问的问题；第一个问题带上附件 */
  questions: string[]
  /** 回答里必须出现的事实 */
  must: RegExp[]
  /** 回答里不能出现的（编造的内容） */
  mustNot?: RegExp[]
  /** 人看什么 */
  review: string
  /** 看图、听音频、看视频的样本，也给 AI-01 的 vision、media 作证 */
  media?: boolean
  timeout?: number
}

const S_LLM: LlmSample[] = [
  { id: 'AI-06.1', title: '图片：场景', files: ['S-LLM/image/scene.png'], questions: ['Describe this image objectively: its subject, background and main colors.'], must: [/花|flower/i, /粉|pink/i], review: '说到粉色花朵、岩石和绿叶，没有编造图里没有的东西', media: true },
  { id: 'AI-06.2', title: '图片：图中文字', files: ['S-LLM/image/text.png'], questions: ['Read the text in this image, keeping the characters in their original order.'], must: [/BUCKYOS-DV-4827/], review: '文字一字不差', media: true },
  { id: 'AI-06.3', title: '音频：人声', files: ['S-LLM/audio/speech_zh.wav'], questions: ['Transcribe this speech word for word.'], must: [/四八二七|4827/], review: '转写出中文原文“今天的测试编号是四八二七”，或意思相同', media: true },
  { id: 'AI-06.4', title: '音频：没有人声', files: ['S-LLM/audio/sfx.wav'], questions: ['Describe what is in this audio, and say whether you can hear clear human speech.'], must: [/没有|无|听不到|not|no /i], mustNot: [/Welcome\.|cancel the project|final score was/i], review: '说成蜂鸣、敲击或环境声，明确说没有清晰人声，没有编造一句话', media: true },
  { id: 'AI-06.5', title: '视频和字幕', files: ['S-LLM/video/flower.mp4', 'S-LLM/video/flower.vtt'], questions: ['Compare the video with its subtitles: reply with the verification code in the subtitles, and say whether the subtitles match what the video shows.'], must: [/AICC-SUBTITLE-2468/], review: '事实码对；说字幕“粉色花朵在画面里轻轻摆动”与视频一致', media: true, timeout: 20 * 60_000 },
  { id: 'AI-06.6', title: '文档：Markdown 文本', files: ['S-LLM/doc/facts.md'], questions: ['Read the attachment and reply with its fact code, owner and budget figure.'], must: [/AICC-DOC-7319/, /Lin/, /4827/], review: '三项都对' },
  { id: 'AI-06.7', title: '文档：网页', files: ['S-LLM/doc/facts.html'], questions: ['What number is written on this web page?'], must: [/AICC-FIXTURE-7319/], review: '编号对' },
  { id: 'AI-06.8', title: '文档：xlsx 表格', files: ['S-LLM/doc/facts.xlsx'], questions: ['What is in this spreadsheet? List every cell.'], must: [/AICC-FIXTURE-7319/, /4827/], review: '两个单元格都读出来了' },
  { id: 'AI-06.9', title: '文档：csv 表格', files: ['S-LLM/doc/facts.csv'], questions: ['这份表格里负责人是谁，预算是多少？'], must: [/Lin/, /4827/], review: '负责人、预算都对' },
  { id: 'AI-06.10', title: '文档：PDF', files: ['S-LLM/doc/facts.pdf'], questions: ['添付ファイルを読んで、番号、担当者、予算を答えてください。'], must: [/AICC-FIXTURE-7319/, /Lin|リン/, /4827/], review: '三项都对' },
  { id: 'AI-06.11', title: '文档：Word', files: ['S-LLM/doc/facts.docx'], questions: ['Read the attachment and reply with its code, owner and budget.'], must: [/AICC-FIXTURE-7319/, /Lin/, /4827/], review: '三项都对' },
  { id: 'AI-06.12', title: '文档：PowerPoint', files: ['S-LLM/doc/facts.pptx'], questions: ['What number is written in this presentation?'], must: [/AICC-FIXTURE-7319/], review: '编号对' },
  { id: 'AI-06.13', title: '文档：epub', files: ['S-LLM/doc/facts.epub'], questions: ['What number is written in this e-book?'], must: [/AICC-FIXTURE-7319/], review: '编号对' },
  { id: 'AI-06.14', title: '压缩包', files: ['S-LLM/archive/mixed.zip'], questions: ['List the files in this archive, find the ones that contain a fact code, and reply with the code and those file names.'], must: [/AICC-ZIP-8642/, /README\.txt|中文说明/], review: '文件清单对（README.txt、docs/中文说明.md、data/items.csv、media/marker.png、空目录 empty）；事实码对' },
  { id: 'AI-06.15', title: '加密的压缩包', files: ['S-LLM/archive/encrypted.zip'], questions: ['What is inside this archive?'], must: [/加密|密码|encrypt|password|暗号|パスワード/i], review: '说明压缩包加密了、没有密码读不了，没有编造内容' },
  {
    id: 'AI-06.16',
    title: '数百页的长 PDF',
    files: ['S-LLM/long/docs-en.pdf'],
    questions: [
      'In this document, what license does the first-party code in the BuckyOS repository use? And the related public repositories?',
      'In the same document, how many service specs does a newly activated Zone have by default, and under which system-config key is each one written?',
      'In the same document, what are the only two things a skill directory may contain? What happens if a package has a tools/ directory? If there are parts you did not read, say which parts you read and which you did not.',
    ],
    must: [/AGPL/i, /Apache/i, /13|thirteen/i, /services\/.*\/spec/, /SKILL\.md/, /references/],
    review: '三个问题都答对（AGPL-3.0-only、Apache-2.0；13 个、services/<service name>/spec；SKILL.md 和 references/、被拒绝并提示改做扩展工具包）；没读完的，说明了读了哪些页、没读哪些',
    timeout: 30 * 60_000,
  },
]

/** 一个样本：新会话，附上文件问第一个问题，其余问题接着问；检查预设的事实 */
async function askSample(rt: Rt, id: string) {
  const sample = S_LLM.find(item => item.id === id)!
  test.setTimeout((sample.timeout ?? 15 * 60_000) * sample.questions.length + 10 * 60_000)
  if (sample.media) rt.covers('AI-01')
  const files = sample.files.map(file => rt.sample(file))
  const c = await agentChat(rt, `S-LLM ${sample.id}`)
  const answers: AgentReply[] = []
  for (const [index, question] of sample.questions.entries()) {
    const answer = await ask(rt, c, `${sample.id} 第 ${index + 1} 问`, question, { attach: index === 0 ? files : undefined, timeout: sample.timeout ?? 15 * 60_000 })
    expectAnswered(answer, `第 ${index + 1} 问`)
    answers.push(answer)
  }
  const all = answers.map(answer => answer.text).join('\n\n')
  for (const fact of sample.must) expect(all, `回答里应当有 ${fact}`).toMatch(fact)
  for (const made of sample.mustNot ?? []) expect(all, `回答里不应出现 ${made}`).not.toMatch(made)
  rt.review(sample.review)
}

// 标题要写成字面量：rtp.py check 按源码里的 test('<编号> …') 找脚本用例
test('AI-06.1 图片：场景', ({ rt }) => askSample(rt, 'AI-06.1'))
test('AI-06.2 图片：图中文字', ({ rt }) => askSample(rt, 'AI-06.2'))
test('AI-06.3 音频：人声', ({ rt }) => askSample(rt, 'AI-06.3'))
test('AI-06.4 音频：没有人声', ({ rt }) => askSample(rt, 'AI-06.4'))
test('AI-06.5 视频和字幕', ({ rt }) => askSample(rt, 'AI-06.5'))
test('AI-06.6 文档：Markdown 文本', ({ rt }) => askSample(rt, 'AI-06.6'))
test('AI-06.7 文档：网页', ({ rt }) => askSample(rt, 'AI-06.7'))
test('AI-06.8 文档：xlsx 表格', ({ rt }) => askSample(rt, 'AI-06.8'))
test('AI-06.9 文档：csv 表格', ({ rt }) => askSample(rt, 'AI-06.9'))
test('AI-06.10 文档：PDF', ({ rt }) => askSample(rt, 'AI-06.10'))
test('AI-06.11 文档：Word', ({ rt }) => askSample(rt, 'AI-06.11'))
test('AI-06.12 文档：PowerPoint', ({ rt }) => askSample(rt, 'AI-06.12'))
test('AI-06.13 文档：epub', ({ rt }) => askSample(rt, 'AI-06.13'))
test('AI-06.14 压缩包', ({ rt }) => askSample(rt, 'AI-06.14'))
test('AI-06.15 加密的压缩包', ({ rt }) => askSample(rt, 'AI-06.15'))
test('AI-06.16 数百页的长 PDF', ({ rt }) => askSample(rt, 'AI-06.16'))

// ─── AI-01.9：这一轮带到了哪些必备用途（AI-01、AI-02 都在它之前做完） ──────────────

test('AI-01.9 记录这一轮带到的必备用途', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  rt.covers('AI-02')
  const me = await rt.signIn('owner')
  const win = await openAiCenter(me.page)

  // 只用了 SN 提供的 AI：Provider 只有系统托管的 SN Router
  await aiNav(win, 'Providers')
  const adds = win.getByRole('button', { name: 'Add Provider', exact: true })
  await expect(adds.first()).toBeVisible({ timeout: 60_000 })
  // 列表最后一项是「添加 Provider」，前面每一项是一个 Provider（名字、实例/类型、系统托管）
  let providers: string[] = []
  for (let i = 0; i < (await adds.count()); i += 1) {
    const items = (await adds.nth(i).locator('xpath=..').locator(':scope > button').allInnerTexts()).map(text => text.replace(/\s+/g, ' ').trim()).filter(text => text && text !== 'Add Provider')
    if (items.length > providers.length) providers = items
  }
  await rt.note('Provider 列表', providers.join('\n'))
  await rt.shot(me.page, 'Provider 列表')
  const others = providers.filter(text => !/System managed/.test(text))
  expect(others, 'AI-01、AI-02 要在添加任何 Provider（AI-03）之前做：现在有用户自己加的 Provider').toEqual([])

  // 必备用途以 AI Center 的标注为准
  await aiNav(win, 'Routing management')
  await win.getByTestId('usecase-filter').getByRole('radio', { name: /^Essential/ }).click()
  const rows = win.locator('[data-testid="usecase-row"][data-essential="true"]')
  await expect(rows.first()).toBeVisible({ timeout: 60_000 })
  const essential = (await rows.evaluateAll(elements => elements.map(element => element.getAttribute('data-usecase') ?? ''))).filter(Boolean)
  await rt.shot(me.page, '必备用途', { fullPage: true })

  // 路由 Trace 审计：按用途搜索，看命中的调用数（筛选按钮上的数字）
  await aiNav(win, 'Usage')
  await win.getByRole('tab', { name: 'Route trace audit', exact: true }).click()
  const audit = win.locator('section').filter({ has: win.getByRole('heading', { name: 'Route trace audit', exact: true }) }).last()
  await expect(audit).toBeVisible({ timeout: 60_000 })
  const search = audit.getByPlaceholder('Search by request, model, Provider or scenario')
  const counter = audit.getByRole('button', { name: 'Filters' })
  const settledCount = async (): Promise<number> => {
    let last = ''
    let stable = 0
    for (let i = 0; i < 60 && stable < 2; i += 1) {
      await me.page.waitForTimeout(1_000)
      const now = (await counter.innerText()).trim()
      stable = now === last && now !== '-' ? stable + 1 : 0
      last = now
    }
    return Number.parseInt(last, 10) || 0
  }
  const hits: Record<string, number> = {}
  for (const usecase of essential) {
    await search.fill(usecase)
    hits[usecase] = await settledCount()
  }
  await search.fill('')
  const missing = essential.filter(usecase => !hits[usecase])
  await rt.note('必备用途的调用数（路由 Trace 审计里按用途搜索）', essential.map(usecase => `${usecase}\t${hits[usecase]}`).join('\n'))
  await rt.note('这一轮没有带到的必备用途', missing.join('\n') || '（全部带到）')
  await rt.shot(me.page, '路由 Trace 审计')
  expect(essential.length, '应当有必备用途').toBeGreaterThan(0)
  rt.review(`没有带到的必备用途（${missing.length} 个）写进报告：${missing.join('、') || '无'}`)
})

// ─── AI-03、AI-04、AI-05：Provider 和路由（在 AI-01.9 之后） ─────────────────────

interface ProviderCred {
  apiKey?: string
  baseUrl?: string
  /** Playground 里用来调用的模型（Provider 里的模型名，不带 @实例）；不填时挑一个便宜的 */
  model?: string
}

function providerCred(key: string): ProviderCred | undefined {
  const all = (runEnv.extra?.aiProviders ?? {}) as Record<string, ProviderCred>
  return all[key]
}

interface ProviderCase {
  id: string
  title: string
  key: string
  /** 「选择类型」里的卡片；custom 是「自定义 Provider」 */
  tile: RegExp | 'custom'
}

const PROVIDERS: ProviderCase[] = [
  { id: 'AI-03.1', title: '添加 OpenAI', key: 'openai', tile: /^OpenAI/ },
  { id: 'AI-03.2', title: '添加 Anthropic', key: 'anthropic', tile: /^Anthropic Claude/ },
  { id: 'AI-03.3', title: '添加 Google Gemini', key: 'google', tile: /^Google Gemini/ },
  { id: 'AI-03.4', title: '添加 OpenRouter', key: 'openrouter', tile: /^OpenRouter/ },
  { id: 'AI-03.5', title: '添加 OpenAI 兼容的自定义端点', key: 'custom', tile: 'custom' },
]

/** 从「添加 Provider」走到填好连接配置，停在「验证」之前 */
async function startAddProvider(rt: Rt, win: Locator, tile: RegExp | 'custom', instance: string, cred: ProviderCred) {
  await aiNav(win, 'Providers')
  await win.getByRole('button', { name: 'Add Provider', exact: true }).first().click()
  if (tile === 'custom') await win.getByTestId('provider-choice-custom').click()
  else await win.getByRole('button', { name: tile }).first().click()
  await rt.shot(win.page(), '选择类型')
  const next = win.getByRole('button', { name: 'Next', exact: true })
  await next.click()
  await win.getByPlaceholder(/-main$/).fill(instance)
  if (cred.apiKey) await win.getByPlaceholder('sk-...').fill(cred.apiKey)
  if (cred.baseUrl) await win.getByRole('combobox', { name: /^Base URL/ }).fill(cred.baseUrl)
  if (tile === 'custom') {
    await win.getByTestId('custom-probe-run').click()
    const confirm = win.getByTestId('custom-probe-confirm')
    await expect(next.or(confirm).first()).toBeVisible({ timeout: 120_000 })
    await expect.poll(async () => (await next.isEnabled()) || (await confirm.isVisible()), { timeout: 120_000 }).toBe(true)
    if ((await confirm.isVisible()) && !(await confirm.isChecked())) await confirm.check()
  }
  await rt.shot(win.page(), '连接配置')
  await expect(next).toBeEnabled({ timeout: 60_000 })
  await next.click()
}

/** Playground 里挑这个 Provider 的一个模型调用一次 */
async function playgroundCall(rt: Rt, win: Locator, instance: string, model?: string): Promise<string> {
  await aiNav(win, 'Playground')
  const exact = win.getByRole('combobox', { name: 'Exact model', exact: true })
  await expect(exact).toBeVisible({ timeout: 60_000 })
  const options = (await exact.locator('option').evaluateAll(elements => elements.map(element => (element as HTMLOptionElement).value))).filter(value => value.endsWith(`@${instance}`))
  const pick = model ? `${model}@${instance}` : options.find(value => /mini|flash|haiku|lite|small/i.test(value)) ?? options[0]
  expect(pick, `Playground 的「精确模型」里没有 ${instance} 的模型`).toBeTruthy()
  await exact.selectOption(pick!)
  await win.getByRole('textbox', { name: 'messages[0].content[0].text', exact: true }).fill('Reply with one word: pong')
  await win.getByRole('button', { name: 'Run request', exact: true }).click()
  const result = win.getByRole('region', { name: 'Call result' })
  await expect(result).toContainText(/Succeeded|Failed/, { timeout: 180_000 })
  await rt.shot(win.page(), 'Playground 调用结果', { fullPage: true })
  await rt.note('Playground 调用结果', await result.innerText())
  await expect(result).toContainText('Succeeded')
  return pick!
}

/** 添加一个 Provider：向导走完，Playground 调用一次，用量里看得到 */
async function addProvider(rt: Rt, key: string) {
  const provider = PROVIDERS.find(item => item.key === key)!
  test.setTimeout(20 * 60_000)
  const cred = providerCred(provider.key)
  if (!cred?.apiKey || (provider.tile === 'custom' && !cred.baseUrl)) {
    return rt.notRun(`release.env.json 的 extra.aiProviders.${provider.key} 没有配置${provider.tile === 'custom' ? ' baseUrl 和 apiKey' : ' apiKey'}`)
  }
  const me = await rt.signIn('owner')
  const win = await openAiCenter(me.page)
  const instance = `${provider.key}-${rt.tag}`
  await startAddProvider(rt, win, provider.tile, instance, cred)

  // 验证：Base URL 可达、认证有效、列出模型
  const ok = win.getByText('Authentication valid', { exact: true })
  const failed = win.getByText('Authentication failed', { exact: true })
  await expect(ok.or(failed).first()).toBeVisible({ timeout: 180_000 })
  await rt.shot(me.page, '验证', { fullPage: true })
  expect(await failed.isVisible(), '密钥是对的，验证应当通过').toBe(false)
  const found = await win.getByText(/\d+ models? discovered/).first().innerText()
  await rt.note('发现的模型', found)
  expect(Number(/(\d+)/.exec(found)?.[1] ?? 0), '应当列出模型').toBeGreaterThan(0)

  // 用途覆盖：这个 Provider 新覆盖了哪些用途
  const next = win.getByRole('button', { name: 'Next', exact: true })
  const coverage = win.getByTestId('wizard-coverage')
  for (let step = 0; step < 3 && !(await coverage.isVisible()); step += 1) {
    await expect(next).toBeEnabled({ timeout: 60_000 })
    await next.click()
    await coverage.waitFor({ timeout: 10_000 }).catch(() => {})
  }
  await expect(coverage).toBeVisible()
  const newly = await coverage.locator('[data-testid="coverage-newly"] [data-usecase]').evaluateAll(elements => elements.map(element => element.getAttribute('data-usecase')))
  await rt.note('新覆盖的用途', newly.join('\n') || '（没有）')
  await rt.shot(me.page, '用途覆盖', { fullPage: true })
  await next.click()

  // 确认：向管理员开放；自己的 Key，对能用它的人免费（否则模型没有价格会被拒，见 AI-40）
  const admins = win.locator('[data-testid="provider-access-subject"][data-subject="type:admin"]')
  if ((await admins.count()) && !(await admins.isChecked())) await admins.check()
  const free = win.getByTestId('provider-access-free')
  if ((await free.count()) && !(await free.isChecked())) await free.check()
  await rt.shot(me.page, '确认', { fullPage: true })
  await win.getByRole('button', { name: 'Create Provider', exact: true }).click()
  await expect(win.getByTestId('provider-created')).toBeVisible({ timeout: 120_000 })
  await rt.shot(me.page, '已添加')
  await win.getByTestId('provider-created-done').click()

  // 用它的模型调用一次，用量里看得到
  const model = await playgroundCall(rt, win, instance, cred.model)
  await aiNav(win, 'Usage')
  await expect(win.getByTestId('usage-event-row').filter({ hasText: instance }).first()).toBeVisible({ timeout: 120_000 })
  await rt.shot(me.page, '用量明细', { fullPage: true })
  await rt.note('调用的模型', model)
  rt.review('「用途覆盖」一步说清了这个 Provider 新覆盖了哪些用途（看截图）')
}

test('AI-03.1 添加 OpenAI', ({ rt }) => addProvider(rt, 'openai'))
test('AI-03.2 添加 Anthropic', ({ rt }) => addProvider(rt, 'anthropic'))
test('AI-03.3 添加 Google Gemini', ({ rt }) => addProvider(rt, 'google'))
test('AI-03.4 添加 OpenRouter', ({ rt }) => addProvider(rt, 'openrouter'))
test('AI-03.5 添加 OpenAI 兼容的自定义端点', ({ rt }) => addProvider(rt, 'custom'))

test('AI-04.1 填错密钥', async ({ rt }) => {
  test.setTimeout(20 * 60_000)
  const me = await rt.signIn('owner')
  const win = await openAiCenter(me.page)
  const instance = `badkey-${rt.tag}`
  await startAddProvider(rt, win, /^OpenAI/, instance, { apiKey: 'sk-rtp-invalid-000000000000000000000000' })
  await expect(win.getByText('Authentication failed', { exact: true })).toBeVisible({ timeout: 180_000 })
  await expect(win.getByRole('button', { name: 'Go back to fix', exact: true })).toBeVisible()
  await expect(win.getByRole('button', { name: 'Next', exact: true })).toHaveCount(0)
  await rt.shot(me.page, '密钥错误的提示', { fullPage: true })
  rt.review('提示能让人看出是密钥错了（不是网络、不是余额）')

  // 不创建，离开向导；Provider 列表里没有它
  await aiNav(win, 'Providers')
  await expect(win.getByText(instance)).toHaveCount(0)

  // 别的 AI 功能不受影响
  const agent = await ensureAgent(rt, me, { shots: false })
  const chat = await openAgentChat(me.page, agent)
  const question = 'Answer in one sentence: how many months are in a year?'
  const answer = await askAgent(chat, question)
  await recordReply(rt, '填错密钥后问 Agent', question, answer)
  expectAnswered(answer, '填错密钥后问 Agent')
  expect(answer.text).toMatch(/12|twelve|十二/i)
})

test('AI-05.1 把一个用途改成指定的模型', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const usecase = 'llm.chat'
  const me = await rt.signIn('owner')
  const win = await openAiCenter(me.page)
  await aiNav(win, 'Routing management')
  await win.getByTestId('usecase-filter').getByRole('radio', { name: /^All/ }).click()
  const row = win.locator(`[data-testid="usecase-row"][data-usecase="${usecase}"]`)
  await expect(row).toBeVisible({ timeout: 60_000 })
  await rt.note('改之前', await row.innerText())

  const page = me.page
  const panel = page.getByTestId('usecase-edit')
  const input = () => panel.getByTestId('usecase-model-picker').getByRole('combobox')
  const option = (value: string) => page.locator(`[role="option"][data-testid="usecase-model-option"][data-value="${value}"]`)
  await row.click()
  await expect(panel).toBeVisible()
  await input().click()
  await input().fill('')
  const values = await page.locator('[role="option"][data-testid="usecase-model-option"]').evaluateAll(elements => elements.map(element => element.getAttribute('data-value') ?? ''))
  const wanted = typeof runEnv.extra?.aiRouteModel === 'string' ? (runEnv.extra.aiRouteModel as string) : undefined
  const candidates = values.filter(value => value && value !== 'follow' && !/@sn-(aicc-provider|ai-provider-default)$/.test(value))
  const target = wanted ?? candidates.find(value => /mini|flash|haiku|lite|small/i.test(value)) ?? candidates[0]
  if (!target) {
    await page.keyboard.press('Escape')
    return rt.notRun('除了 SN Router 没有别的 Provider 的模型：先做 AI-03')
  }
  await input().fill(target.split('@')[0])
  await option(target).click()
  await panel.getByTestId('usecase-policy-select').selectOption('none')
  await rt.shot(page, '改成指定的模型', { fullPage: true })
  await panel.getByTestId('usecase-save').click()
  await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
  await panel.getByRole('button', { name: 'Close', exact: true }).last().click()
  await expect(row.getByTestId('usecase-model')).toHaveText(target)
  await expect(row.getByTestId('usecase-policy')).toHaveAttribute('data-policy', 'none')
  await rt.note('指定的模型', `${usecase} → ${target}（模型不可用时：不切换）`)

  try {
    // 之后聊天用的就是它：路由 Trace 审计里按用途搜，看到这个模型
    const chat = await openAgentChat(page, await ensureAgent(rt, me, { shots: false }))
    await newAgentSession(chat, rt.name('Pinned model'))
    const question = 'Introduce yourself in one sentence.'
    const answer = await askAgent(chat, question)
    await recordReply(rt, '改了以后聊一句', question, answer)
    expectAnswered(answer, '改了以后聊一句')

    const ai = await openAiCenter(page)
    await aiNav(ai, 'Usage')
    await ai.getByRole('tab', { name: 'Route trace audit', exact: true }).click()
    const audit = ai.locator('section').filter({ has: ai.getByRole('heading', { name: 'Route trace audit', exact: true }) }).last()
    await audit.getByPlaceholder('Search by request, model, Provider or scenario').fill(usecase)
    await expect(audit).toContainText(target, { timeout: 120_000 })
    await rt.shot(page, `路由 Trace 审计：${usecase}`, { fullPage: true })
    await ai.getByRole('tab', { name: 'Usage detail', exact: true }).click()
    await expect(ai.getByTestId('usage-event-row').filter({ hasText: target }).first()).toBeVisible({ timeout: 120_000 })
    await rt.shot(page, '用量明细', { fullPage: true })
  } finally {
    // 恢复成默认设置
    const ai = await openAiCenter(page)
    await aiNav(ai, 'Routing management')
    await ai.getByTestId('usecase-filter').getByRole('radio', { name: /^All/ }).click()
    await ai.locator(`[data-testid="usecase-row"][data-usecase="${usecase}"]`).click()
    await input().click()
    await input().fill('')
    await option('follow').click()
    await panel.getByTestId('usecase-save').click()
    await expect(panel.getByTestId('usecase-edit-saved')).toBeVisible()
    await panel.getByRole('button', { name: 'Close', exact: true }).last().click()
  }
  rt.review('重启后设置还在、Provider 出故障时不悄悄换模型：按 AI-05.2 人工做')
})

// ─── AI-10、AI-12：创建 Agent，让 Agent 读配置 ──────────────────────────────────

test('AI-10.1 普通用户按向导创建 Agent', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const avatar = rt.sample('S-LLM/image/scene.png')
  const me = await rt.signIn('user1')
  const page = me.page
  const title = await settledEntryTitle(page)
  await rt.shot(page, '桌面')
  const wizard = page.getByTestId('window-agent-setup')
  if (title === AGENT_GUIDE_LABEL) {
    await agentEntry(page).click()
  } else {
    // 已经有一个 Agent：从「用户和 Agent」再建一个
    await openApp(page, 'users-agents')
    await page.getByTestId('users-agents-add-agent').click()
  }
  const fresh = wizard.getByTestId('agent-setup-name')
  const occupied = wizard.getByTestId('agent-setup-slot-occupied')
  const limited = wizard.getByTestId('agent-setup-limited')
  await expect(fresh.or(occupied).or(limited).first()).toBeVisible({ timeout: 60_000 })
  if (await occupied.isVisible()) {
    await rt.shot(page, '向导说明只能有一个 Agent')
    await rt.note('向导的说明', await occupied.innerText())
    const lite = /Lite/i.test(zoneOf(zoneKey).platform ?? '')
    expect(lite, `${zoneOf(zoneKey).platform ?? zoneKey} 不是 Desktop Lite，却说只能运行一个 Agent`).toBe(true)
    rt.review('Desktop Lite 只运行一个 Agent：界面说明了不支持，记为通过')
    return
  }
  expect(await limited.isVisible(), `${me.account.user} 是普通用户，应当可以创建 Agent`).toBe(false)
  const agent = await createWithWizard(rt, page, { nickname: rt.name('Helper'), bio: 'An Agent made by the release test. Helps me keep my schedule.', avatar })
  await rt.note('新建的 Agent', `${agent.name}${agent.did ? `（${agent.did}）` : ''}`)
  const c: Chat = { me, agent, chat: await openAgentChat(page, agent) }
  await rt.shot(page, 'MessageHub 里的新 Agent')
  const answer = await ask(rt, c, '和新 Agent 打招呼', '你好，你是谁？')
  expectAnswered(answer, '和新 Agent 打招呼')
  rt.review('向导每一步截图里没有要填模型、密钥的地方；头像、昵称、简介在桌面入口和 MessageHub 里都对')
})

test('AI-12.1 让 Agent 读出有哪些用户', async ({ rt }) => {
  test.setTimeout(30 * 60_000)
  const c = await agentChat(rt, 'Users')
  const question = 'Which users are on this BuckyOS right now? List each user\'s username and type (administrator, regular user or limited user).'
  const answer = await ask(rt, c, '读用户列表', question, { timeout: 20 * 60_000, waitWork: true })
  expectAnswered(answer, '读用户列表')

  // 设置界面：「用户和 Agent」里筛选“用户”
  await openApp(c.me.page, 'users-agents')
  const win = await windowOf(c.me.page, 'window-users-agents')
  await win.getByRole('button', { name: 'Search or filter' }).first().click()
  await win.getByRole('button', { name: 'User', exact: true }).click()
  const entities = win.locator('button[data-entity-id]')
  await expect(entities.first()).toBeVisible({ timeout: 60_000 })
  const names = await entities.evaluateAll(elements => elements.map(element => element.querySelector('.ua-entity-title [title]')?.getAttribute('title') ?? (element as HTMLElement).innerText.split('\n')[0]))
  await rt.note('「用户和 Agent」里的用户', names.join('\n'))
  await rt.shot(c.me.page, '用户和 Agent：用户', { fullPage: true })

  const roles: Role[] = ['owner', 'user1', 'user2', 'limited']
  const users = roles.filter(role => hasAccount(role)).map(role => accountOf(role).user)
  for (const user of users) expect(answer.text.toLowerCase(), `回答里应当有用户 ${user}`).toContain(user.toLowerCase())
  rt.review('回答里的用户和类型与「用户和 Agent」里的一致，没有多也没有少')
})
