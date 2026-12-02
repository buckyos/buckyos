/* What the owner's reading is made of besides the browser, as the App reads it: the Spider library in HomeStation's
 * bucket `user/homestation/<user>/spider` (Spider–garden split TODO §3.12 K1), the garden Apps the owner installed
 * (K12, `apps.list`, by the `garden` category) and who can use each (App availability), the sources HomeStation fetches by itself (`sources.list`
 * of the owner's HomeStation, §3.10) and the recommended sources (K15). On a Zone these are the services themselves;
 * in the mock runtime, mock/spider.ts. Everything above this file is the same code in both. */

import { bucket, buckyos } from 'buckyos'
import { fetchCurrentAccount } from '../../../api/account'
import { fetchAppAvailability, fetchAppList, type AppSummary } from '../../../api/app_mgr'
import { desktopUIStore } from '../../../models/DesktopUIDataModel'
import { currentZoneHost } from '../../../presentation/zone'
import { isMockRuntime } from '../../../runtime'
import { pickLocalized, type LocalizedText } from '../../../shared/presentation/model'
import { backendAppText } from '../../backend-apps'
import { homeStationTransport } from '../../homestation/api/transport'
import { openAppRequest } from '../../openApp'
import { availabilityEntries, availabilityPreset, type AvailabilityPreset } from '../../app-service/availability'
import type { Library } from '../reflow/library'
import { parseRecommended, type Recommended } from './recommended'

export const SPIDER_APP = 'homestation'
export const SPIDER_BUCKET = 'spider'

/** A garden App the owner installed: its AppDoc `categories` declare `garden` (doc/pikg/types.md). */
export interface GardenApp {
  /** Its AppInstanceId (`<app_id>@<user>`): the key of its grant in `spider.json`. */
  id: string
  /** Its AppId, as `garden-news.alice.bns.did`. */
  appId: string
  /** Its AppDoc `name`, `garden-<name>` when made from the template (K12): what a garden asked for is matched by. */
  name: string
  title: LocalizedText
  iconUrl: string | null
  /** Where it is served, when the App has a web host. */
  url: string | null
  version: string
}

/** What a garden is called: its App's title, else the title of its grant, else its App id. */
export const gardenName = (garden: GardenApp, locale: string, grantTitle = ''): string => pickLocalized(garden.title, locale) || grantTitle || garden.appId

/** Who can use a garden besides the owner: the preset of its App availability, and how many it lets in. */
export interface GardenAudience {
  preset: AvailabilityPreset
  entries: number
}

/** A source HomeStation fetches by itself (a row of its `sources.list`): shown, not changed, here. */
export interface HomeStationSource {
  id: string
  name: string
  kind: 'rss' | 'website'
  url: string | null
  paused: boolean
  lastSuccessAt: number | null
  lastError: { at: number; reason: string } | null
}

export interface ReadingServices {
  /** The Spider library. */
  library(): Promise<Library>
  /** The garden Apps the owner installed. */
  gardens(): Promise<GardenApp[]>
  audience(garden: GardenApp): Promise<GardenAudience>
  /** HomeStation's own website and RSS sources; empty when the owner's HomeStation has none. */
  homeStationSources(): Promise<HomeStationSource[]>
  recommended(): Promise<Recommended>
  /** Opens the garden App. */
  openGarden(garden: GardenApp): void
  /** The garden's App settings, where who can use it is changed. */
  openGardenSettings(garden: GardenApp): void
  /** HomeStation, where its own sources are managed. */
  openHomeStation(): void
}

/** The name a new garden gets from the template: `garden-<name>`, `<name>` of `[a-z0-9-]`, 1–32 characters (K12). */
export const GARDEN_APP = /^garden-[a-z0-9-]{1,32}$/

/** The category a garden App declares in its AppDoc, after `web` (doc/pikg/types.md). */
export const GARDEN_CATEGORY = 'garden'

/** Whether an App is a garden: by what its AppDoc declares, not by its name. */
export const isGardenApp = (app: { categories?: readonly string[] | null }): boolean => (app.categories ?? []).includes(GARDEN_CATEGORY)

/** The AppDoc name of an App, else the first label of its AppId (`garden-news` of `garden-news.alice.bns.did`). */
export const appName = (app: { app_id: string; name?: string | null }): string => app.name?.trim() || app.app_id.split('.')[0]

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}

const moment = (value: unknown): number | null => (typeof value === 'number' && Number.isFinite(value) && value > 0 ? value : null)

/** The website and RSS rows of HomeStation's `sources.list` (people and the rest are not fetched by its spider). */
export function parseHomeStationSources(value: unknown): HomeStationSource[] {
  const rows = isRecord(value) && Array.isArray(value.sources) ? value.sources : []
  return rows.filter(isRecord).flatMap((row): HomeStationSource[] => {
    if ((row.kind !== 'rss' && row.kind !== 'website') || typeof row.id !== 'string') return []
    const error = isRecord(row.lastError) && typeof row.lastError.reason === 'string' ? { at: moment(row.lastError.at) ?? 0, reason: row.lastError.reason } : null
    return [{
      id: row.id,
      name: typeof row.name === 'string' && row.name ? row.name : row.id,
      kind: row.kind,
      url: typeof row.url === 'string' && row.url ? row.url : null,
      paused: row.paused === true,
      lastSuccessAt: moment(row.lastSuccessAt),
      lastError: error,
    }]
  })
}

function gardenOf(app: AppSummary, userId: string, zoneHost: string): GardenApp | null {
  if (app.owner_user_id !== userId || !isGardenApp(app)) return null
  const host = app.web_hosts.map((item) => item.trim()).find(Boolean)
  return {
    id: app.app_instance_id,
    appId: app.app_id,
    name: appName(app),
    title: backendAppText(app, false).title ?? app.app_id,
    iconUrl: app.app_icon_url,
    url: host ? `https://${host.endsWith(zoneHost) ? host : `${host}.${zoneHost}`}/` : null,
    version: app.version,
  }
}

/** The recommended sources, built in with the App (K15). */
export async function loadRecommended(): Promise<Recommended> {
  return parseRecommended((await import('../../../../../../tools/buckyos-agent/site-sources/recommended.json')).default)
}

async function userId(): Promise<string> {
  const account = await fetchCurrentAccount()
  if (!account) throw Error('not signed in')
  return account.user_id
}

const zoneServices: ReadingServices = {
  async library() {
    const user = await userId()
    return { store: buckyos.getBucketClient(), bucketId: bucket.userBucketId(SPIDER_APP, user, SPIDER_BUCKET), userId: user }
  },
  async gardens() {
    const [user, { data, error }] = await Promise.all([userId(), fetchAppList()])
    if (!data) throw error ?? Error('apps.list failed')
    const zoneHost = currentZoneHost()
    return data.apps.flatMap((app) => gardenOf(app, user, zoneHost) ?? [])
  },
  async audience(garden) {
    const { data, error } = await fetchAppAvailability(garden.id)
    if (!data) throw error ?? Error('apps.availability.get failed')
    return { preset: availabilityPreset(data), entries: availabilityEntries(data).length }
  },
  async homeStationSources() {
    const transport = homeStationTransport()
    return transport ? parseHomeStationSources(await transport.call('sources.list')) : []
  },
  recommended: loadRecommended,
  openGarden(garden) {
    const reply = openAppRequest({ app: garden.id })
    if (!reply.ok && garden.url) window.open(garden.url, '_blank', 'noopener')
  },
  openGardenSettings(garden) {
    desktopUIStore.openAppWindow('app-service', { launch: { requestId: crypto.randomUUID(), payload: { page: 'detail', serviceId: garden.id } } })
  },
  openHomeStation() {
    desktopUIStore.openAppWindow('homestation')
  },
}

let services: Promise<ReadingServices> | null = null

export function getReadingServices(): Promise<ReadingServices> {
  services ??= isMockRuntime() ? import('../mock/spider').then((module) => module.mockReadingServices) : Promise.resolve(zoneServices)
  return services
}
