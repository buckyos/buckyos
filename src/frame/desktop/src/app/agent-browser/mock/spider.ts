/* The reading services in the mock runtime (site/services.ts): the Spider library kept in this page (read and written
 * by the same code as on a Zone), and the garden Apps, HomeStation's own sources and the papers of the seed
 * (mock/site.ts); the recommended sources are the built-in ones. What the App opens (a garden, its settings,
 * HomeStation, a source's feeds, a new paper, a paper's canvas) is recorded instead, for the specs. */

import { fetchCurrentAccount } from '../../../api/account'
import type { Library } from '../site/urls'
import { appName, isGardenApp, loadRecommended, parseHomeStationSources, parsePapers, type GardenApp, type ReadingServices } from '../site/services'
import { mockBucket } from './bucket'
import { mockSeed, type MockGarden } from './site'

const BUCKET = 'user/homestation/mock/spider'
const LATENCY_MS = 20

const wait = () => new Promise((resolve) => window.setTimeout(resolve, LATENCY_MS))

async function seed() {
  for (const [key, text] of Object.entries(mockSeed.spider ?? {})) spider.put(key, text)
}

let seeded: Promise<void> | null = null
const ready = () => (seeded ??= seed())

const spider = mockBucket(ready)
const library: Library = { store: spider.store, bucketId: BUCKET, userId: 'mock' }

let gardens: MockGarden[] = structuredClone(mockSeed.gardens ?? [])
let homestation: Array<Record<string, unknown>> = structuredClone(mockSeed.homestation ?? [])
let threads: Array<Record<string, unknown>> = structuredClone(mockSeed.threads ?? [])
/** What the App opened, in order: `garden:<id>`, `settings:<id>`, `homestation`, `source:<kind>:<id>`, `new_paper`, `paper:<id>`. */
const opened: string[] = []

async function user(): Promise<string> {
  return (await fetchCurrentAccount())?.user_id ?? 'mock'
}

const gardenApp = (garden: MockGarden, owner: string): GardenApp => ({
  id: `${garden.app_id}@${owner}`,
  appId: garden.app_id,
  name: appName(garden),
  title: garden.title,
  iconUrl: null,
  url: `https://${garden.app_id}.mock.buckyos.io/`,
  version: garden.version ?? '0.1.0',
})

export const mockReadingServices: ReadingServices = {
  async library() {
    await ready()
    return { ...library, userId: await user() }
  },
  async libraryBytes() {
    await ready()
    return (await spider.store.listObjects(BUCKET, {})).items.reduce((sum, item) => sum + item.size, 0)
  },
  async gardens() {
    await wait()
    const owner = await user()
    return gardens.filter(isGardenApp).map((garden) => gardenApp(garden, owner))
  },
  async audience(app) {
    await wait()
    const garden = gardens.find((item) => item.app_id === app.appId)
    return { preset: garden?.audience ?? 'owner', entries: garden?.users ?? 0 }
  },
  async homeStationSources() {
    await wait()
    return parseHomeStationSources({ sources: homestation })
  },
  async papers() {
    await wait()
    return parsePapers({ threads })
  },
  recommended: loadRecommended,
  openGarden(garden) {
    opened.push(`garden:${garden.id}`)
  },
  openGardenSettings(garden) {
    opened.push(`settings:${garden.id}`)
  },
  openHomeStation() {
    opened.push('homestation')
  },
  openSource(source) {
    opened.push(`source:${source.kind}:${source.id}`)
  },
  newPaper() {
    opened.push('new_paper')
  },
  openPaper(paper) {
    if (paper.last?.url) opened.push(`paper:${paper.id}`)
  },
}

/** The Agent's side of the library and the rest of the owner's Zone, for the specs. */
export const mockSpiderControl = {
  read: spider.read,
  /** Whoever writes the library besides the App (the Agent, a job of its Goal): `null` deletes. */
  put(key: string, text: string | null) {
    if (text === null) spider.remove(key)
    else spider.put(key, text)
  },
  keys: spider.keys,
  /** A Work installed a garden App (or the owner removed one: `null`). */
  setGardens(list: MockGarden[]) {
    gardens = structuredClone(list)
  },
  setHomeStation(rows: Array<Record<string, unknown>>) {
    homestation = structuredClone(rows)
  },
  /** The rows of HomeStation's `threads.list`, as the HomeStation Goal leaves them after an issue. */
  setThreads(rows: Array<Record<string, unknown>>) {
    threads = structuredClone(rows)
  },
  opened: () => [...opened],
}
