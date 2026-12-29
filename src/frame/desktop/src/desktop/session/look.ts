import { useSyncExternalStore } from 'react'
import { globalSettingsStore } from '../../app/settings/data/store'
import { iconSizes, sameValue, type IconSize } from '@buckyos/desktop-shared/appearance/model'
import { normalizeAccountWallpaper, type AccountWallpaper } from '@buckyos/desktop-shared/appearance/wallpaper'
import { wallpaperStore } from '../wallpaper/store'
import type { SessionAppearance } from './model.ts'
import { desktopSession } from './store.ts'

export type LookField = 'iconSize' | 'wallpaper'
export const lookFields: readonly LookField[] = ['iconSize', 'wallpaper']

export interface Look {
  iconSize: IconSize
  wallpaper: AccountWallpaper
}

export interface DeviceLookSnapshot {
  account: Look
  own: Record<LookField, boolean>
}

function shown(): Look {
  return { iconSize: globalSettingsStore.getSnapshot().desktopIconSize, wallpaper: wallpaperStore.getSnapshot().account }
}

function cacheKey(): string | null {
  const scope = desktopSession.scope
  return scope ? `buckyos.desktop.account-look.v1.${encodeURIComponent(scope.zone)}.${encodeURIComponent(scope.user)}` : null
}

class DeviceLook {
  private defaults: Look = shown()
  private key: string | null = null
  private applying = false
  private started = false
  private snapshot: DeviceLookSnapshot = { account: this.defaults, own: { iconSize: false, wallpaper: false } }
  private readonly listeners = new Set<() => void>()

  private start() {
    if (this.started) return
    this.started = true
    globalSettingsStore.subscribe(() => this.shownChanged())
    wallpaperStore.subscribe(() => this.shownChanged())
    desktopSession.onChange((key) => {
      if (key === null || key === 'appearance') this.sessionChanged()
    })
    this.loadDefaults()
    this.publish()
  }

  private loadDefaults() {
    this.key = cacheKey()
    this.defaults = shown()
    if (!this.key) return
    try {
      const stored = JSON.parse(window.localStorage.getItem(this.key) ?? 'null') as Record<string, unknown> | null
      if (!stored || typeof stored !== 'object') return
      if (iconSizes.includes(stored.iconSize as IconSize)) this.defaults = { ...this.defaults, iconSize: stored.iconSize as IconSize }
      if (stored.wallpaper && typeof stored.wallpaper === 'object') this.defaults = { ...this.defaults, wallpaper: normalizeAccountWallpaper(stored.wallpaper) }
    } catch {
      this.defaults = shown()
    }
  }

  private setDefaults(patch: Partial<Look>) {
    this.defaults = { ...this.defaults, ...patch }
    try {
      if (this.key) window.localStorage.setItem(this.key, JSON.stringify(this.defaults))
    } catch {
      this.key = cacheKey()
    }
  }

  private apply(look: Partial<Look>) {
    this.applying = true
    try {
      const now = shown()
      if (look.iconSize && look.iconSize !== now.iconSize) globalSettingsStore.setDesktopIconSize(look.iconSize)
      if (look.wallpaper && !sameValue(look.wallpaper, now.wallpaper)) wallpaperStore.applyAccount(look.wallpaper)
    } finally {
      this.applying = false
    }
  }

  private publish() {
    const session = desktopSession.value('appearance')
    const now = shown()
    const own = { iconSize: session.iconSize !== undefined, wallpaper: session.wallpaper !== undefined }
    const next: DeviceLookSnapshot = {
      account: { iconSize: own.iconSize ? this.defaults.iconSize : now.iconSize, wallpaper: own.wallpaper ? this.defaults.wallpaper : now.wallpaper },
      own,
    }
    if (sameValue(next, this.snapshot)) return
    this.snapshot = next
    this.listeners.forEach((listener) => listener())
  }

  private shownChanged() {
    if (this.applying) return
    const now = shown()
    const session = desktopSession.value('appearance')
    let next: SessionAppearance = session
    for (const field of lookFields) {
      if (session[field] === undefined) {
        if (!sameValue(this.defaults[field], now[field])) this.setDefaults({ [field]: now[field] })
      } else if (!sameValue(session[field], now[field])) {
        next = { ...next, [field]: now[field] }
      }
    }
    if (next !== session) desktopSession.change('appearance', next)
    this.publish()
  }

  private sessionChanged() {
    if (cacheKey() !== this.key) this.loadDefaults()
    const session = desktopSession.value('appearance')
    this.apply({ iconSize: session.iconSize ?? this.defaults.iconSize, wallpaper: session.wallpaper ?? this.defaults.wallpaper })
    this.publish()
  }

  subscribe = (listener: () => void): (() => void) => {
    this.start()
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): DeviceLookSnapshot => {
    this.start()
    return this.snapshot
  }

  showAccount(patch: Partial<Look>) {
    this.start()
    const usable: Partial<Look> = {}
    if (patch.iconSize) usable.iconSize = patch.iconSize
    if (patch.wallpaper) usable.wallpaper = patch.wallpaper
    this.setDefaults(usable)
    const session = desktopSession.value('appearance')
    this.apply({
      iconSize: session.iconSize === undefined ? usable.iconSize : undefined,
      wallpaper: session.wallpaper === undefined ? usable.wallpaper : undefined,
    })
    this.publish()
  }

  setOwn(field: LookField, own: boolean) {
    this.start()
    const session = desktopSession.value('appearance')
    if ((session[field] !== undefined) === own) return
    const next: SessionAppearance = { ...session }
    if (own) Object.assign(next, { [field]: shown()[field] })
    else delete next[field]
    desktopSession.change('appearance', next)
    if (!own) this.apply({ [field]: this.defaults[field] })
    this.publish()
  }
}

export const deviceLook = new DeviceLook()

export function useDeviceLook(): DeviceLookSnapshot {
  return useSyncExternalStore(deviceLook.subscribe, deviceLook.getSnapshot)
}
