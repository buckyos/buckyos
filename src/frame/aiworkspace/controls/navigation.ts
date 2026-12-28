export type TravelMode = 'driving' | 'walking' | 'bicycling' | 'transit'
/** Where the link opens: a phone's browser or maps app, else a computer's browser. */
export type NavPlatform = 'mobile' | 'desktop'

export interface NavStop { lat?: number | null; lon?: number | null; address?: string | null; title?: string | null }

/** One link of a route: from a stop (`origin`; absent: where the device is) through `waypoints` to `destination`. */
export interface NavLegStops { origin?: NavStop; waypoints: NavStop[]; destination: NavStop }

export interface NavigationProvider {
  id: string
  title: string
  /** Intermediate stops one link may carry where it opens. */
  maxWaypoints(platform: NavPlatform): number
  /** The longest link it takes (characters). */
  maxUrlLength: number
  url(leg: NavLegStops, opts: { mode?: TravelMode }): string
}

/** How a stop is named in a link: its coordinates (what the map shows), else its address, else its name. */
export function stopText(stop: NavStop): string {
  if (typeof stop.lat === 'number' && typeof stop.lon === 'number') return `${+stop.lat.toFixed(6)},${+stop.lon.toFixed(6)}`
  return (stop.address ?? '').trim() || (stop.title ?? '').trim()
}

/** Google Maps URLs, the directions action (https://developers.google.com/maps/documentation/urls/get-started):
 * `origin` omitted starts where the device is; waypoints are separated by `|`; "up to three waypoints supported on
 * mobile browsers, and a maximum of nine waypoints supported otherwise"; "URLs have a 2,048 character limit". */
export const GOOGLE_MAPS: NavigationProvider = {
  id: 'google',
  title: 'Google Maps',
  maxWaypoints: (platform) => (platform === 'mobile' ? 3 : 9),
  maxUrlLength: 2048,
  url(leg, opts) {
    const q = new URLSearchParams({ api: '1' })
    if (leg.origin) q.set('origin', stopText(leg.origin))
    q.set('destination', stopText(leg.destination))
    if (leg.waypoints.length) q.set('waypoints', leg.waypoints.map(stopText).join('|'))
    if (opts.mode) q.set('travelmode', opts.mode)
    return `https://www.google.com/maps/dir/?${q.toString()}`
  },
}

export const NAVIGATION_PROVIDERS: Record<string, NavigationProvider> = { google: GOOGLE_MAPS }
export const DEFAULT_NAVIGATION = 'google'

export const navigationProvider = (id?: string | null) => NAVIGATION_PROVIDERS[id ?? ''] ?? NAVIGATION_PROVIDERS[DEFAULT_NAVIGATION]

/** A link of a route and the stops it covers: `from` the stop it starts at (null: where the device is), `to` the last
 * (indices into the stops). */
export interface NavLeg { url: string; from: number | null; to: number }

/** Links that go through `stops` in order. A route longer than one link carries (its waypoints, its length) is cut into
 * consecutive links, each starting where the previous ended. The first starts where the device is (`fromHere`, the
 * default) or at the first stop. Stops without a name, an address or coordinates are left out. */
export function navigationLegs(stops: readonly NavStop[], opts: { platform: NavPlatform; provider?: string | null; mode?: TravelMode; fromHere?: boolean }): NavLeg[] {
  const provider = navigationProvider(opts.provider)
  const usable = stops.map((s, i) => ({ s, i })).filter((x) => stopText(x.s) !== '')
  if (usable.length === 0) return []
  const per = Math.max(1, provider.maxWaypoints(opts.platform))
  const legs: NavLeg[] = []
  let at = opts.fromHere === false && usable.length > 1 ? 0 : -1
  while (at < usable.length - 1) {
    const origin = at >= 0 ? usable[at] : null
    const link = (n: number) => {
      const end = Math.min(usable.length - 1, at + n + 1)
      const url = provider.url({ ...(origin ? { origin: origin.s } : {}), waypoints: usable.slice(at + 1, end).map((x) => x.s), destination: usable[end].s }, { mode: opts.mode })
      return { url, end }
    }
    let n = per
    let next = link(n)
    while (n > 0 && next.url.length > provider.maxUrlLength) next = link(--n)
    legs.push({ url: next.url, from: origin ? origin.i : null, to: usable[next.end].i })
    at = next.end
  }
  return legs
}

/** "Navigate here": from where the device is to one place. */
export function navigateHere(stop: NavStop, opts: { provider?: string | null; mode?: TravelMode } = {}): string | null {
  return stopText(stop) ? navigationProvider(opts.provider).url({ waypoints: [], destination: stop }, { mode: opts.mode }) : null
}

