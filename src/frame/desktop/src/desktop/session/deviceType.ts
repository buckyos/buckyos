import { useSyncExternalStore } from 'react'

export type DeviceType = 'phone' | 'pad' | 'pc'
export type DeviceTypeChoice = DeviceType | 'auto'
export type DeviceTypeSource = 'manual' | 'host' | 'auto'

export const deviceTypes: readonly DeviceType[] = ['phone', 'pad', 'pc']
export const DEVICE_TYPE_CHOICE_KEY = 'buckyos.desktop.device-type.v1'
const PHONE_SHORT_SIDE = 600

export interface DeviceSignals {
  container: 'browser' | 'desktop-app' | 'mobile-app'
  userAgent: string
  touchPoints: number
  mouse: boolean
  shortSide: number
}

export interface DeviceTypeResult {
  type: DeviceType
  source: DeviceTypeSource
}

export function inferDeviceType(signals: DeviceSignals): DeviceTypeResult {
  const { container, userAgent, touchPoints, mouse, shortSide } = signals
  if (container === 'desktop-app') return { type: 'pc', source: 'host' }
  const bySize: DeviceType = shortSide > 0 && shortSide < PHONE_SHORT_SIDE ? 'phone' : 'pad'
  const auto = (type: DeviceType): DeviceTypeResult => ({ type, source: 'auto' })
  if (container === 'mobile-app') return auto(bySize)
  if (/\bTesla\b|QtCarBrowser/i.test(userAgent)) return auto('pad')
  if (/iPhone|iPod/.test(userAgent)) return auto('phone')
  if (/iPad/.test(userAgent) || (/Macintosh/.test(userAgent) && touchPoints > 1)) return auto('pad')
  if (/Android/.test(userAgent)) return auto(shortSide > 0 ? bySize : /Mobile/.test(userAgent) ? 'phone' : 'pad')
  return auto(touchPoints > 0 && !mouse ? bySize : 'pc')
}

export function resolveDeviceType(choice: DeviceTypeChoice, signals: DeviceSignals): DeviceTypeResult {
  return choice === 'auto' ? inferDeviceType(signals) : { type: choice, source: 'manual' }
}

export function readDeviceSignals(container: DeviceSignals['container']): DeviceSignals {
  const screen = typeof window.screen === 'object' ? window.screen : null
  const matches = (query: string) => typeof window.matchMedia === 'function' && window.matchMedia(query).matches
  return {
    container,
    userAgent: navigator.userAgent ?? '',
    touchPoints: navigator.maxTouchPoints ?? 0,
    mouse: matches('(pointer: fine)') && matches('(hover: hover)'),
    shortSide: Math.min(screen?.width ?? 0, screen?.height ?? 0),
  }
}

function readChoice(): DeviceTypeChoice {
  try {
    const stored = window.localStorage.getItem(DEVICE_TYPE_CHOICE_KEY)
    return deviceTypes.includes(stored as DeviceType) ? (stored as DeviceType) : 'auto'
  } catch {
    return 'auto'
  }
}

export interface DeviceTypeSnapshot extends DeviceTypeResult {
  choice: DeviceTypeChoice
  remembered: boolean
}

export class DeviceTypeStore {
  private signals: DeviceSignals | null = null
  private snapshot: DeviceTypeSnapshot | null = null
  private listeners = new Set<() => void>()
  private watching = false

  private readonly container: () => DeviceSignals['container']

  constructor(container: () => DeviceSignals['container']) {
    this.container = container
  }

  private show(choice: DeviceTypeChoice, remembered = true) {
    this.signals ??= readDeviceSignals(this.container())
    const next = { ...resolveDeviceType(choice, this.signals), choice, remembered }
    const previous = this.snapshot
    this.snapshot = next
    if (previous && (previous.type !== next.type || previous.choice !== next.choice || previous.remembered !== next.remembered)) {
      this.listeners.forEach((listener) => listener())
    }
  }

  getSnapshot = (): DeviceTypeSnapshot => {
    if (!this.snapshot) this.show(readChoice())
    return this.snapshot!
  }

  subscribe = (listener: () => void): (() => void) => {
    if (!this.watching) {
      this.watching = true
      window.addEventListener('storage', (event) => {
        if (event.key === DEVICE_TYPE_CHOICE_KEY || event.key === null) this.show(readChoice())
      })
    }
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  choose(choice: DeviceTypeChoice) {
    let remembered = true
    try {
      if (choice === 'auto') window.localStorage.removeItem(DEVICE_TYPE_CHOICE_KEY)
      else window.localStorage.setItem(DEVICE_TYPE_CHOICE_KEY, choice)
    } catch {
      remembered = false
    }
    this.show(choice, remembered)
  }
}

export function useDeviceType(store: DeviceTypeStore): DeviceTypeSnapshot {
  return useSyncExternalStore(store.subscribe, store.getSnapshot)
}
