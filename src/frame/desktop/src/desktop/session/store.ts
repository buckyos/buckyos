import { getRuntimeEnvironment } from 'buckyos'
import { useSyncExternalStore } from 'react'
import { debugRuntimeContainerKey } from '../../models/layout'
import { DeviceTypeStore, deviceTypes, type DeviceSignals, type DeviceType } from './deviceType.ts'
import { sessionModels, type SessionStateKey, type SessionValues } from './model.ts'
import { desktopSessionIo } from './io.ts'
import {
  SessionSync,
  hasUnsent,
  sameScope,
  type SessionScope,
  type SessionSyncIo,
  type SessionSyncOptions,
  type SessionSyncStatus,
} from './sync.ts'

function runtimeContainer(): DeviceSignals['container'] {
  const debug = window.localStorage.getItem(debugRuntimeContainerKey)
  return debug === 'desktop-app' || debug === 'mobile-app' || debug === 'browser' ? debug : getRuntimeEnvironment().container
}

export const deviceTypeStore = new DeviceTypeStore(runtimeContainer)

export interface DesktopSessionSnapshot {
  scope: SessionScope | null
  status: SessionSyncStatus
}

const IDLE: SessionSyncStatus = { state: 'synced', pending: [], conflicts: [], held: null, stored: true }

export class DesktopSessionStore {
  private engine: SessionSync | null = null
  private account: { zone: string; user: string } | null = null
  private options: SessionSyncOptions = {}
  private snapshot: DesktopSessionSnapshot = { scope: null, status: IDLE }
  private readonly listeners = new Set<() => void>()
  private readonly changeListeners = new Set<(key: SessionStateKey | null) => void>()
  private stopStatus: (() => void) | null = null
  private watchingType = false

  private readonly types: DeviceTypeStore
  private readonly io: SessionSyncIo

  constructor(types: DeviceTypeStore, io: SessionSyncIo = desktopSessionIo) {
    this.types = types
    this.io = io
  }

  setAccount(account: { zone: string; user: string } | null, options: SessionSyncOptions = {}) {
    this.account = account
    this.options = options
    if (!this.watchingType) {
      this.watchingType = true
      this.types.subscribe(() => this.open())
    }
    this.open()
  }

  private open() {
    const scope = this.account ? { ...this.account, type: this.types.getSnapshot().type } : null
    if (sameScope(scope, this.engine?.scope ?? null)) return
    const previous = this.engine
    this.stopStatus?.()
    this.stopStatus = null
    this.engine = null
    if (previous) {
      const sameAccount = previous.scope.zone === scope?.zone && previous.scope.user === scope?.user
      void (sameAccount ? previous.flush().catch(() => {}) : Promise.resolve()).finally(() => previous.stop())
    }
    if (scope) {
      const engine = new SessionSync(scope, this.io, (key) => {
        if (this.engine === engine) this.changeListeners.forEach((listener) => listener(key))
      }, this.options)
      this.engine = engine
      this.stopStatus = engine.subscribe(() => this.publish())
      void engine.refresh(true)
      this.settleOthers(scope)
    }
    this.publish()
    if (previous || scope) this.changeListeners.forEach((listener) => listener(null))
  }

  private settleOthers(scope: SessionScope) {
    for (const type of deviceTypes) {
      const other = { ...scope, type }
      if (type === scope.type || !hasUnsent(other)) continue
      const engine = new SessionSync(other, this.io, () => {})
      void engine.refresh(true).finally(() => engine.stop())
    }
  }

  private publish() {
    this.snapshot = { scope: this.engine?.scope ?? null, status: this.engine?.getStatus() ?? IDLE }
    this.listeners.forEach((listener) => listener())
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getSnapshot = (): DesktopSessionSnapshot => this.snapshot

  onChange(listener: (key: SessionStateKey | null) => void): () => void {
    this.changeListeners.add(listener)
    return () => this.changeListeners.delete(listener)
  }

  get type(): DeviceType {
    return this.types.getSnapshot().type
  }

  get scope(): SessionScope | null {
    return this.engine?.scope ?? null
  }

  value<K extends SessionStateKey>(key: K): SessionValues[K] {
    return this.engine?.value(key) ?? sessionModels[key].empty
  }

  remote<K extends SessionStateKey>(key: K): SessionValues[K] | null {
    return this.engine?.remote(key) ?? null
  }

  known(key: SessionStateKey): boolean {
    return this.engine?.known(key) ?? false
  }

  change<K extends SessionStateKey>(key: K, value: SessionValues[K]) {
    this.engine?.change(key, value)
  }

  resolve(key: SessionStateKey, keep: 'remote' | 'local') {
    this.engine?.resolve(key, keep)
  }

  refresh(force = false): Promise<void> {
    return this.engine?.refresh(force) ?? Promise.resolve()
  }

  flush(): Promise<void> {
    return this.engine?.flush() ?? Promise.resolve()
  }
}

export const desktopSession = new DesktopSessionStore(deviceTypeStore)

export function useDesktopSession(): DesktopSessionSnapshot {
  return useSyncExternalStore(desktopSession.subscribe, desktopSession.getSnapshot)
}
