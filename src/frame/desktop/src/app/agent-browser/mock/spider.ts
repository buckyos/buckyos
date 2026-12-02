/* The reading services in the mock runtime (site/services.ts): the Spider library kept in this page (read and written
 * by the same code as on a Zone), and the garden Apps and HomeStation's own sources of the seed (mock/site.ts); the
 * recommended sources are the built-in ones. What the App opens (a garden, its settings, HomeStation) is recorded
 * instead, for the specs. */

import { fetchCurrentAccount } from '../../../api/account'
import type { Library } from '../reflow/library'
import { appName, isGardenApp, loadRecommended, parseHomeStationSources, type GardenApp, type ReadingServices } from '../site/services'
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
/** What the App opened, in order: `garden:<id>`, `settings:<id>`, `homestation`. */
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
  opened: () => [...opened],
}
