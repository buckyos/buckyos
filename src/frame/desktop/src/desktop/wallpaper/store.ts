/* ── The desktop picture of the signed-in account ──
 *
 * The account holds the wallpaper (`appearance.wallpaper` of the desktop state, see AccountAppearanceSync); the
 * picture itself is in the account's wallpapers bucket, uploaded here. This store is what the page shows: it starts
 * from the copy cached in localStorage, so the desktop paints at once, and takes the account's value when it arrives.
 * Another tab of this browser follows through the `storage` event.
 *
 * What is drawn (Preview 用途档 TODO 第二期) is the Preview Pipeline's still for this screen where the picture is
 * scaled to the screen (`fill`, `fit`, `stretch`): the ladder step of the screen's size, at most 2048, never the
 * original of up to 4096 px and 8 MiB. `center` and `tile` draw the picture pixel for pixel and `panorama` spans
 * pages, so they draw the original — but a GIF everywhere its still at its own size. The still's address carries
 * a read token; the last one is kept in localStorage for a while, so the desktop still paints at once.
 */

import { useSyncExternalStore } from 'react'
import { fetchWallpaperWithToken, uploadWallpaper, wallpaperRendition, wallpaperUrl, wallpaperUrlNow } from '../../api/desktop_state'
import { thumbnailEdge } from '../../components/preview/mediaTypes'
import type { DesktopWallpaper } from '../../models/ui'
import { prepareWallpaperImage } from './image'
import {
  normalizeAccountWallpaper,
  normalizePreferences,
  toDesktopWallpaper,
  type AccountWallpaper,
  type WallpaperPreferences,
} from './model'

const CACHE_KEY = 'buckyos.desktop.wallpaper.v2'
const RENDITION_KEY = 'buckyos.desktop.wallpaper.rendition.v1'
/** A still's address is good for at least 3 h after nfs-server handed it out: kept for less. */
const RENDITION_KEPT_MS = 2 * 3_600_000
/** A server picture that fails to load, even with the token in a header, is tried again (say, offline). */
const RETRY_DELAYS_MS = [2_000, 8_000, 30_000]

/** Where pictures go and how they are drawn (the account's bucket; a stand-in in tests). */
export interface WallpaperIo {
  upload(blob: Blob): Promise<string>
  /** The picture's URL when known without a round trip. */
  urlNow(ref: string): string | null
  url(ref: string): Promise<string | null>
  /** The picture fetched with the session token, as a `blob:` URL; null when that fails too. */
  fetchWithToken(ref: string): Promise<string | null>
  /** The still of the picture for a box of CSS px on this screen; null where the original stands in. */
  rendition?(ref: string, box: StillBox): Promise<string | null>
}

export const bucketWallpaperIo: WallpaperIo = {
  upload: uploadWallpaper,
  urlNow: wallpaperUrlNow,
  url: wallpaperUrl,
  fetchWithToken: fetchWallpaperWithToken,
  rendition: wallpaperRendition,
}

export interface StillBox { width: number; height: number }

function screenBox(): StillBox {
  const screen = typeof window.screen === 'object' ? window.screen : null
  return {
    width: Math.max(screen?.width ?? 0, window.innerWidth || 0),
    height: Math.max(screen?.height ?? 0, window.innerHeight || 0),
  }
}

/**
 * The box (CSS px) the picture is drawn in on a screen of `screen`, or null where the original is drawn: `center` and
 * `tile` show it pixel for pixel, `panorama` across pages — except a GIF, which is drawn as its still at its own size
 * (an animated wallpaper decodes every frame for as long as the desktop is open).
 */
export function stillBoxOf(account: AccountWallpaper, screen: StillBox, dpr = window.devicePixelRatio || 1): StillBox | null {
  const { image } = account
  if (!image) return null
  if (account.fit === 'fill' || account.fit === 'fit' || account.fit === 'stretch') {
    return screen.width > 0 && screen.height > 0 ? screen : null
  }
  const gif = /\.gif$/i.test(image.ref) || /\.gif$/i.test(image.name)
  return gif ? { width: Math.ceil(image.width / dpr), height: Math.ceil(image.height / dpr) } : null
}

/** The ladder step a box takes on this screen ('' for none): what a still is asked and kept for. */
function boxKey(box: StillBox | null): string {
  return box ? String(thumbnailEdge({ ...box, dpr: window.devicePixelRatio || 1 })) : ''
}

interface KeptStill { ref: string; box: string; url: string; at: number }

/** What to draw: a URL, the still it is (if one), the box it was chosen for. */
interface Choice { url: string | null; still: { url: string; box: string } | null; box: string }

function readKeptStill(ref: string, box: string): string | null {
  try {
    const kept = JSON.parse(window.localStorage.getItem(RENDITION_KEY) ?? 'null') as KeptStill | null
    return kept && kept.ref === ref && kept.box === box && Date.now() - kept.at < RENDITION_KEPT_MS ? kept.url : null
  } catch {
    return null
  }
}

function keepStill(kept: KeptStill | null) {
  try {
    if (kept) window.localStorage.setItem(RENDITION_KEY, JSON.stringify(kept))
    else window.localStorage.removeItem(RENDITION_KEY)
  } catch {
    // Not kept: the next start asks the Pipeline again.
  }
}

export interface WallpaperSnapshot {
  /** The account's wallpaper (as last known here). */
  account: AccountWallpaper
  /** Where the picture is drawn from; null when there is none or while it is looked up. */
  url: string | null
  /** What the desktop draws; null keeps the built-in background. */
  wallpaper: DesktopWallpaper | null
}

function readCache(): AccountWallpaper {
  try {
    return normalizeAccountWallpaper(JSON.parse(window.localStorage.getItem(CACHE_KEY) ?? 'null'))
  } catch {
    return normalizeAccountWallpaper(null)
  }
}

function writeCache(account: AccountWallpaper) {
  try {
    window.localStorage.setItem(CACHE_KEY, JSON.stringify(account))
  } catch {
    // Not cached (private window); the account still has it.
  }
}

function derive(account: AccountWallpaper, url: string | null): DesktopWallpaper | null {
  const { image } = account
  return toDesktopWallpaper(image && url ? { url, width: image.width, height: image.height, name: image.name } : null, account)
}

export class WallpaperStore {
  private snapshot: WallpaperSnapshot
  private listeners = new Set<() => void>()
  private started = false
  /** Bumped by every picture change, so a slower earlier lookup or upload never lands after it. */
  private imageSeq = 0
  /** `blob:` URLs this store made from a token fetch; revoked once the picture moves on. */
  private readonly ownBlobUrls = new Set<string>()
  /** The still now drawn, and the box it was asked for (a resize or another fit may need another). */
  private still: { url: string; box: string } | null = null
  /** Stills of this picture that failed to load: one more is asked for, then the original is drawn. */
  private stillFailures = 0
  /** The box the drawn URL was chosen for (`boxKey`; '' for the original): another fit or screen may want another. */
  private askedBox: string | null = null

  private readonly io: WallpaperIo

  constructor(io: WallpaperIo = bucketWallpaperIo) {
    this.io = io
    const account = readCache()
    const url = this.urlNow(account)
    this.snapshot = { account, url, wallpaper: derive(account, url) }
  }

  /** The box the picture wants a still for here; null: the original is drawn (or there is no Pipeline to ask). */
  private stillBox(account: AccountWallpaper): StillBox | null {
    return this.io.rendition ? stillBoxOf(account, screenBox()) : null
  }

  /** What can be drawn without a round trip: the still kept from the last time, or the original's bucket URL. */
  private urlNow(account: AccountWallpaper): string | null {
    this.still = null
    this.askedBox = null
    if (!account.image) return null
    const box = this.stillBox(account)
    if (!box) {
      const url = this.io.urlNow(account.image.ref)
      if (url) this.askedBox = ''
      return url
    }
    const kept = readKeptStill(account.image.ref, boxKey(box))
    if (kept) {
      this.still = { url: kept, box: boxKey(box) }
      this.askedBox = boxKey(box)
    }
    return kept
  }

  /** The still for this screen, else the original; `take` it once it is still wanted. */
  private async pictureUrl(account: AccountWallpaper): Promise<Choice> {
    const image = account.image
    if (!image) return { url: null, still: null, box: '' }
    const box = this.stillBox(account)
    const still = box && this.io.rendition ? await this.io.rendition(image.ref, box).catch(() => null) : null
    if (still && box) {
      keepStill({ ref: image.ref, box: boxKey(box), url: still, at: Date.now() })
      return { url: still, still: { url: still, box: boxKey(box) }, box: boxKey(box) }
    }
    return { url: await this.io.url(image.ref).catch(() => null), still: null, box: boxKey(box) }
  }

  private take(choice: Choice): string | null {
    this.still = choice.still
    this.askedBox = choice.box
    return choice.url
  }

  subscribe = (listener: () => void): (() => void) => {
    this.start()
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): WallpaperSnapshot => this.snapshot

  private start() {
    if (this.started) return
    this.started = true
    window.addEventListener('storage', (event) => {
      if (event.key === CACHE_KEY || event.key === null) this.show(readCache(), false)
    })
    // a rotated phone, a window moved to another screen: another step may be wanted
    let resized: ReturnType<typeof setTimeout> | null = null
    window.addEventListener('resize', () => {
      if (resized) clearTimeout(resized)
      resized = setTimeout(() => {
        resized = null
        this.followBox(this.snapshot.account)
      }, 400)
    })
    if (this.snapshot.account.image && !this.snapshot.url) void this.lookUp(this.snapshot.account)
    else if (this.snapshot.url) this.watchLoad(this.snapshot.url)
  }

  private patch(account: AccountWallpaper, url: string | null) {
    const previousUrl = this.snapshot.url
    const wallpaperChanged =
      url !== previousUrl || JSON.stringify(account) !== JSON.stringify(this.snapshot.account)
    if (!wallpaperChanged) return
    this.setUrl(account, url)
    if (url && url !== previousUrl && this.started) this.watchLoad(url)
  }

  private setUrl(account: AccountWallpaper, url: string | null) {
    const previousUrl = this.snapshot.url
    this.snapshot = { account, url, wallpaper: derive(account, url) }
    this.listeners.forEach((listener) => listener())
    if (previousUrl && previousUrl !== url && this.ownBlobUrls.delete(previousUrl)) URL.revokeObjectURL(previousUrl)
  }

  /**
   * CSS gives no load error, so a probe watches a server picture. A refused plain load (no usable session
   * cookie) is fetched again with the token in a header; if that fails too it is retried later.
   */
  private watchLoad(url: string, attempt = 0) {
    const ref = this.snapshot.account.image?.ref
    if (url.startsWith('blob:') || typeof Image === 'undefined' || !ref) return
    const current = () => this.snapshot.url === url && this.snapshot.account.image?.ref === ref
    const probe = new Image()
    if (this.still?.url === url) {
      // a still whose token is gone (kept from an earlier start): asked once more, then the original
      probe.onload = () => { this.stillFailures = 0 }
      probe.onerror = () => {
        if (!current()) return
        keepStill(null)
        const account = this.snapshot.account
        const next: Promise<Choice> = this.stillFailures++ === 0
          ? this.pictureUrl(account)
          : this.io.url(ref).then((original) => ({ url: original, still: null, box: this.askedBox ?? '' }))
        void next.catch(() => null).then((choice) => { if (choice && current()) this.patch(account, this.take(choice)) })
      }
      probe.src = url
      return
    }
    probe.onerror = () => {
      void this.io.fetchWithToken(ref).then((blobUrl) => {
        if (!current()) {
          if (blobUrl) URL.revokeObjectURL(blobUrl)
          return
        }
        if (blobUrl) {
          this.ownBlobUrls.add(blobUrl)
          this.setUrl(this.snapshot.account, blobUrl)
          return
        }
        if (attempt >= RETRY_DELAYS_MS.length) return
        setTimeout(() => {
          if (!current()) return
          const retry = `${url.split('?')[0]}?attempt=${attempt + 1}`
          this.setUrl(this.snapshot.account, retry)
          this.watchLoad(retry, attempt + 1)
        }, RETRY_DELAYS_MS[attempt])
      })
    }
    probe.src = url
  }

  private async lookUp(account: AccountWallpaper) {
    const seq = ++this.imageSeq
    const choice = account.image ? await this.pictureUrl(account).catch(() => null) : null
    if (seq === this.imageSeq) this.patch(this.snapshot.account, choice ? this.take(choice) : null)
  }

  /** Shows `account`; a new picture is looked up. `cache: false` when it came from the cache itself. */
  private show(account: AccountWallpaper, cache = true) {
    const sameImage = account.image?.ref === this.snapshot.account.image?.ref
    if (sameImage) {
      this.patch(account, this.snapshot.url)
      this.followBox(account)
    } else {
      this.imageSeq++
      this.stillFailures = 0
      const url = this.urlNow(account)
      this.patch(account, url)
      if (account.image && !url) void this.lookUp(account)
    }
    if (cache) writeCache(account)
  }

  /** The account's value, from the sync. */
  applyAccount(raw: unknown) {
    this.show(normalizeAccountWallpaper(raw))
  }

  /**
   * Uploads the picture to the account's wallpapers bucket and shows it. Throws `WallpaperImageError` when the
   * file is not a usable picture, `DesktopApiError` when the upload fails; the current wallpaper stays then.
   */
  async setImage(file: File): Promise<void> {
    const seq = ++this.imageSeq
    const prepared = await prepareWallpaperImage(file)
    const ref = await this.io.upload(prepared.blob)
    const image = { ref, width: prepared.width, height: prepared.height, name: prepared.name }
    const choice = await this.pictureUrl({ ...this.snapshot.account, image })
    if (seq !== this.imageSeq) return
    // A new picture starts centred; the fit is the user's choice and stays.
    const account: AccountWallpaper = { ...this.snapshot.account, focusX: 50, focusY: 50, image }
    this.stillFailures = 0
    this.patch(account, this.take(choice))
    this.followBox(account)
    writeCache(account)
  }

  /** Back to the built-in background; the preferences stay for the next picture. */
  clearImage() {
    this.imageSeq++
    this.show({ ...this.snapshot.account, image: null })
  }

  /** `persist: false` previews a change (a drag in progress) without caching it. */
  setPreferences(patch: Partial<WallpaperPreferences>, { persist = true }: { persist?: boolean } = {}) {
    const account = { ...this.snapshot.account, ...normalizePreferences({ ...this.snapshot.account, ...patch }) }
    this.patch(account, this.snapshot.url)
    this.followBox(account)
    if (persist) writeCache(account)
  }

  /** Another fit may want another still, or the original (`center`, `tile`, `panorama`) instead of one. */
  private followBox(account: AccountWallpaper) {
    if (account.image && this.askedBox !== null && this.askedBox !== boxKey(this.stillBox(account))) void this.lookUp(account)
  }
}

/** Shared by the Settings app, the desktop shell and the account sync. */
export const wallpaperStore = new WallpaperStore()

export function useWallpaperSnapshot(): WallpaperSnapshot {
  return useSyncExternalStore(wallpaperStore.subscribe, wallpaperStore.getSnapshot)
}

/** Whether a picture is set; re-renders only when that flips, not on every step of a preview drag. */
export function useHasWallpaperPicture(): boolean {
  return useSyncExternalStore(wallpaperStore.subscribe, () => wallpaperStore.getSnapshot().wallpaper !== null)
}
