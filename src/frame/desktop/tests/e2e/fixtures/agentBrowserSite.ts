import { readFileSync } from 'node:fs'
import { expect, type Page, type TestInfo } from '@playwright/test'
import { openFromAllApps } from './desktop'

/**
 * The owner's reading in the Agent browser on the mock runtime, for the specs: the shared samples of
 * test/opendan/fixtures/site/ put into the mock Spider library before the App opens
 * (`window.__agentBrowserMockSeed`), with garden Apps and HomeStation's own sources; the
 * Agent's side played by writing the library (`window.__agentBrowserMock.site`), and `askAgent` replaced by a
 * recorder to see what the Agent is asked.
 */

export const AGENT = 'codeassistant'
export const AGENT_DID = 'did:buckyos:agent:codeassistant'
/** A Goal of the mock Agent (components/conversation/mock/goals.ts), standing for the sources' maintenance Goal. */
export const GOAL = 'goal-weekly-report'
export const YAHOO = 'news-yahoo-co-jp'
export const HN = 'news-ycombinator-com'
export const NIKKEI = 'www-nikkei-com'
export const SPIDER_KEY = '_data/spider.json'
/** The mock's signed-in user, whose garden Apps are `<app_id>@<user>`. */
export const USER = 'alice'

const FIXTURES = new URL('../../../../../../test/opendan/fixtures/site/', import.meta.url)
export const sample = (name: string) => JSON.parse(readFileSync(new URL(`${name}.json`, FIXTURES), 'utf8')) as Record<string, unknown>
/** `recommended.json` as Desktop builds it in (K15). */
export const recommended = () => JSON.parse(readFileSync(new URL('../../../../../tools/buckyos-agent/site-sources/recommended.json', import.meta.url), 'utf8')) as {
  topics: Array<{ id: string; title: Record<string, string> }>
  sources: Array<{ id: string; title: string; topics: string[] }>
}
/** A recommended source's title, and the title of its first topic in `lang`. */
export function preset(id: string, lang = 'en'): { title: string; topic: string } {
  const list = recommended()
  const source = list.sources.find((item) => item.id === id)!
  return { title: source.title, topic: list.topics.find((topic) => topic.id === source.topics[0])?.title[lang] ?? '' }
}

export interface Source { id: string; title: string; home_url: string; match: Array<{ host: string }>; state: string; note: string | null; needs?: string; [field: string]: unknown }
export interface Upgrade { id: string; state: string; decided_at?: number; [field: string]: unknown }
export interface Grant { title: string; sources: string[]; login: boolean; granted_at: number; granted_by: string }
export interface SpiderJson { schema: string; sources: Source[]; upgrades: Upgrade[]; reading?: { enabled: boolean }; maintainer: { agent: string; goal_id: string } | null; gardens: Record<string, Grant>; [field: string]: unknown }
export interface Garden { app_id: string; name?: string; categories?: string[]; title: string; version?: string; audience?: string; users?: number }
export interface Seed { spider?: Record<string, string>; readOnly?: string[]; hints?: Record<string, string>; gardens?: Garden[]; homestation?: Array<Record<string, unknown>>; threads?: Thread[]; notifies?: Notify[]; signIns?: Record<string, SignIn[]> }
interface Ask { text: string }
interface MockControl {
  rpc: Array<{ method: string; params: Record<string, unknown> }>
  log: Array<{ message: { type: string; url?: string } }>
  extensions: { askAgent?: (request: Ask) => Promise<void> }
  site: { read(key: string): string | null; put(key: string, text: string | null): void; keys(prefix?: string): string[]; setGardens(list: Garden[]): void; opened(): string[] }
  manage: { failJob(jobId: string, kind: string, summary: string): void; job(goalId: string, jobId: string): { enabled: boolean } | null; visits(agentId: string): { enabled: boolean; visits: unknown[] } }
  tasks: { add(agentId: string, title: string): string; succeed(agentId: string, sid?: string, result?: unknown): void; fail(agentId: string, sid?: string): void; block(agentId: string, line: string, sid?: string, result?: unknown): void; ask(agentId: string, waiting?: boolean, sid?: string): void; list(agentId: string): Array<{ sid: string; state: string; paused: string | null }> }
  home: { signIn(agentId: string, host: string, via?: 'form' | 'handover'): void; report(agentId: string, host: string, signedIn: boolean, account?: string): unknown; signIns(agentId: string): Array<{ host: string; state: string; account: string | null }>; setStorage(agentId: string, sizes: { profile: number; downloads: number }): void; setTokens(agentId: string, used: { today: number; week: number }): void; notify(item: Notify): Promise<void> }
}
export type MockWindow = { __agentBrowserMock: MockControl; __agentBrowserMockSeed?: Seed; __asked?: Ask[] }
export interface Notify { id: string; title: string; message?: string; link: string; minutesAgo?: number; status?: 'open' | 'read' }
export interface SignIn { host: string; state: 'pending' | 'signed_in' | 'signed_out'; account?: string; minutesAgo?: number; via?: string; url?: string }
export interface Thread { id: string; name: string; follow?: Record<string, unknown> | null; [field: string]: unknown }

/** The shared samples as the library holds them, maintained by the mock Agent with one of its Goals, no garden granted; `change` adjusts `spider.json`. */
export function spiderObjects(change: (spider: SpiderJson) => void = () => undefined): Record<string, string> {
  const spider = sample('spider') as SpiderJson
  spider.maintainer = { agent: AGENT_DID, goal_id: GOAL }
  spider.gardens = {}
  for (const upgrade of spider.upgrades) upgrade.goal_id = GOAL
  change(spider)
  return {
    [SPIDER_KEY]: JSON.stringify(spider),
    [`_data/feed/${YAHOO}.json`]: JSON.stringify(sample('feed')),
    '_data/reading.json': JSON.stringify(sample('reading')),
  }
}

/** A grant of `spider.json` as the owner (or a Work) wrote it. */
export const grant = (title: string, sources: string[], login = false): Grant => ({ title, sources, login, granted_at: 1764000000000, granted_by: 'did:bns:alice' })
export const gardenId = (appId: string) => `${appId}@${USER}`

export const seed = (page: Page, value: Seed) => page.addInitScript((given) => { (window as unknown as MockWindow).__agentBrowserMockSeed = given }, value)
export const rpc = (page: Page, method: string) =>
  page.evaluate((m) => (window as unknown as MockWindow).__agentBrowserMock.rpc.filter((call) => call.method === m).map((call) => call.params), method)
export const asks = (page: Page) => page.evaluate(() => ((window as unknown as MockWindow).__asked ?? []).map((ask) => ask.text))
export const stored = (page: Page, key: string) => page.evaluate((k) => (window as unknown as MockWindow).__agentBrowserMock.site.read(k), key)
export const put = (page: Page, key: string, value: unknown) =>
  page.evaluate(([k, text]) => (window as unknown as MockWindow).__agentBrowserMock.site.put(k, text), [key, value === null ? null : JSON.stringify(value)] as const)
export const spiderNow = async (page: Page) => JSON.parse((await stored(page, SPIDER_KEY)) ?? 'null') as SpiderJson
/** What the App opened: `garden:<id>`, `settings:<id>`, `homestation`. */
export const opened = (page: Page) => page.evaluate(() => (window as unknown as MockWindow).__agentBrowserMock.site.opened())
export const setGardens = (page: Page, list: Garden[]) => page.evaluate((given) => (window as unknown as MockWindow).__agentBrowserMock.site.setGardens(given), list)
export const home = (page: Page) => page.getByTestId('ab-home')
export const moment = (page: Page, ms: number) => page.evaluate((at) => new Intl.DateTimeFormat('en', { dateStyle: 'medium', timeStyle: 'short' }).format(new Date(at)), ms)
export const sourceRow = (page: Page, source: string) => page.locator(`[data-testid="ab-source"][data-source="${source}"]`)

/** A picture of the screen once what just came up has stopped moving. */
export async function shot(page: Page, testInfo: TestInfo, name: string) {
  await page.waitForTimeout(350)
  await page.screenshot({ path: testInfo.outputPath(`${name}.png`) })
}

/** What the App asks the Agent is recorded instead of sent (or cannot be sent at all). */
export async function recordAsks(page: Page, available = true) {
  await page.evaluate((on) => {
    const host = window as unknown as MockWindow
    host.__asked ??= []
    if (on) host.__agentBrowserMock.extensions.askAgent = async (request) => { host.__asked!.push({ text: request.text }) }
    else delete host.__agentBrowserMock.extensions.askAgent
  }, available)
}

/** The blocks of home in the order they show (top to bottom, then left to right). */
export const blockOrder = (page: Page) => page.locator('.ab-block').evaluateAll((blocks) => blocks
  .map((block) => ({ name: block.getAttribute('data-block'), box: block.getBoundingClientRect() }))
  .sort((a, b) => a.box.left - b.box.left || a.box.top - b.box.top)
  .map((block) => block.name))

/** The App on the mock Agent's browser on a phone, as it opens: at home. `link`: opened by a Desktop link; `again`: the Agent is remembered from before. */
export async function openApp(page: Page, link = '', again = false) {
  await page.goto(`/?scenario=normal${link}`)
  await expect(page.getByTestId('mobile-taskbar')).toBeAttached()
  if (!link) {
    await openFromAllApps(page, 'agent-browser')
    if (!again) await page.getByTestId(`ab-agent-${AGENT}`).tap()
  }
  const app = page.getByTestId('agent-browser')
  await expect(app).toHaveAttribute('data-agent', AGENT)
  if (await app.getAttribute('data-view') === 'home') await expect(home(page)).not.toHaveAttribute('data-status', 'loading')
  await recordAsks(page)
}

export const addressInput = (page: Page) => page.getByTestId('mobile-header-address').locator('input')
/** Home, from the tabs the title pulls down (on a phone there is no home button). */
export async function goHome(page: Page) {
  await page.getByTestId('mobile-header-title-button').tap()
  await page.getByTestId('ab-tab-home-open').tap()
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'home')
}

export async function openMenu(page: Page) {
  await page.getByTestId('mobile-header-more').tap()
  const menu = page.getByRole('menu', { name: 'App menu' })
  await expect(menu).toBeVisible()
  return menu
}

export async function chooseMenu(page: Page, name: string) {
  const menu = await openMenu(page)
  await menu.getByRole('menuitem', { name, exact: true }).tap()
  await expect(menu).toHaveCount(0)
}

/** The original page of an address, entered in the bar of whichever mode is on. */
export async function browse(page: Page, address: string) {
  const input = addressInput(page)
  await input.tap()
  await input.fill(address)
  await input.press('Enter')
  await expect(page.getByTestId('agent-browser')).toHaveAttribute('data-view', 'page')
  await expect(page.getByTestId('ab-screen-canvas')).toHaveAttribute('data-seq', /\d+/)
  await expect(input).toHaveValue(address.replace(/^https:\/\//, '').replace(/\/$/, ''))
}

export const noHorizontalScroll = async (page: Page) => expect(await page.evaluate(() => document.documentElement.scrollWidth)).toBeLessThanOrEqual(390)
