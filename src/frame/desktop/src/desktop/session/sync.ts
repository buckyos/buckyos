import { DesktopStateConflict, type DesktopStateRead } from '@buckyos/desktop-shared/controlPanel/desktopState'
import { sameValue } from '@buckyos/desktop-shared/appearance/model'
import type { DeviceType } from './deviceType.ts'
import {
  SESSION_VALUE_LIMIT,
  mergeState,
  sessionModels,
  sessionStateKeys,
  valueBytes,
  type SessionStateKey,
  type SessionValues,
  type StateModel,
} from './model.ts'

const PUSH_DELAY_MS = 600
const REFRESH_INTERVAL_MS = 10_000
const RETRY_DELAYS_MS = [2_000, 5_000, 15_000, 30_000, 60_000]
const WRITE_ATTEMPTS = 4

export interface SessionScope {
  zone: string
  user: string
  type: DeviceType
}

export interface SessionSyncIo {
  read(scope: SessionScope, key: SessionStateKey): Promise<DesktopStateRead<unknown>>
  write(scope: SessionScope, key: SessionStateKey, value: unknown, revision: string): Promise<DesktopStateRead<unknown>>
}

export const sameScope = (a: SessionScope | null, b: SessionScope | null) =>
  a?.zone === b?.zone && a?.user === b?.user && a?.type === b?.type

export function sessionRecordKey(scope: SessionScope, key: SessionStateKey) {
  return `buckyos.desktop.session.v1.${encodeURIComponent(scope.zone)}.${encodeURIComponent(scope.user)}.${scope.type}.${key}`
}

export interface StoredState {
  exists: boolean
  value: unknown
  revision: string
}

export type HeldReason = 'server' | 'format' | 'size'

export interface StateRecord {
  confirmed?: StoredState
  pending?: unknown
  seq?: number
  conflict?: StoredState
  held?: HeldReason
  seeded?: 'local' | 'remote' | 'none'
  seed?: unknown
}

export interface Reconciled<T> {
  record: StateRecord
  push?: T
}

export function reconcile<T extends { v: number }>(
  model: StateModel<T>,
  record: StateRecord,
  remote: StoredState,
  seed?: () => T | undefined,
): Reconciled<T> | null {
  const remoteValue = remote.exists ? model.read(remote.value) : model.empty
  if (!remoteValue) return null
  const base = record.confirmed
  const next: StateRecord = { ...record, confirmed: remote }
  delete next.held
  delete next.conflict
  const pending = record.pending === undefined ? null : model.read(record.pending)
  if (!pending) {
    delete next.pending
    if (seed && next.seeded === undefined) {
      const seeded = remote.exists ? undefined : seed()
      next.seeded = remote.exists ? 'remote' : seeded ? 'local' : 'none'
      if (seeded) return { record: { ...next, pending: seeded, seed: seeded }, push: seeded }
    }
    return { record: next }
  }
  const seedLost = record.seed !== undefined && remote.exists && sameValue(record.pending, record.seed)
  if ((base?.exists && !remote.exists) || seedLost) {
    delete next.pending
    delete next.seed
    if (seedLost) next.seeded = 'remote'
    return { record: next }
  }
  if (base && base.revision === remote.revision) return { record: next, push: pending }
  const baseValue = (base?.exists ? model.read(base.value) : null) ?? model.empty
  const merged = mergeState(model, baseValue, pending, remoteValue)
  if (merged.conflicts.length) return { record: { ...record, conflict: remote } }
  delete next.seed
  if (sameValue(merged.value, remoteValue)) {
    delete next.pending
    return { record: next }
  }
  return { record: { ...next, pending: merged.value }, push: merged.value }
}

export function settle<T extends { v: number }>(model: StateModel<T>, record: StateRecord, keep: 'remote' | 'local'): StateRecord {
  const remote = record.conflict
  const pending = record.pending === undefined ? null : model.read(record.pending)
  if (!remote) return record
  const next: StateRecord = { ...record, confirmed: remote }
  delete next.conflict
  delete next.seed
  const remoteValue = (remote.exists ? model.read(remote.value) : null) ?? model.empty
  const baseValue = (record.confirmed?.exists ? model.read(record.confirmed.value) : null) ?? model.empty
  const merged = pending ? mergeState(model, baseValue, pending, remoteValue) : null
  const value = merged ? (keep === 'local' ? merged.mine : merged.value) : remoteValue
  if (sameValue(value, remoteValue)) delete next.pending
  else next.pending = value
  return next
}

export type SessionSyncState = 'synced' | 'local' | 'conflict'

export interface SessionSyncStatus {
  state: SessionSyncState
  pending: SessionStateKey[]
  conflicts: SessionStateKey[]
  held: HeldReason | null
  stored: boolean
}

const SYNCED: SessionSyncStatus = { state: 'synced', pending: [], conflicts: [], held: null, stored: true }

export interface SessionSyncOptions {
  seed?: { [K in SessionStateKey]?: (scope: SessionScope) => SessionValues[K] | undefined }
}

export class SessionSync {
  readonly scope: SessionScope
  private readonly io: SessionSyncIo
  private readonly show: (key: SessionStateKey) => void
  private readonly seed: SessionSyncOptions['seed']
  private readonly memory = new Map<SessionStateKey, StateRecord>()
  private readonly parsed = new Map<SessionStateKey, { raw: string | null; record: StateRecord }>()
  private readonly listeners = new Set<() => void>()
  private status: SessionSyncStatus = SYNCED
  private stored = true
  private stopped = false
  private pushTimer: ReturnType<typeof setTimeout> | null = null
  private retryTimer: ReturnType<typeof setTimeout> | null = null
  private failures = 0
  private work: Promise<void> = Promise.resolve()
  private refreshing: Promise<void> | null = null
  private lastRefresh = 0
  private readonly onStorage = (event: StorageEvent) => {
    const key = sessionStateKeys.find((candidate) => event.key === sessionRecordKey(this.scope, candidate))
    if (this.stopped || (!key && event.key !== null)) return
    for (const changed of key ? [key] : sessionStateKeys) {
      this.memory.delete(changed)
      this.show(changed)
    }
    this.publish()
    if (this.status.pending.length) this.schedulePush()
  }

  constructor(scope: SessionScope, io: SessionSyncIo, show: (key: SessionStateKey) => void, options: SessionSyncOptions = {}) {
    this.scope = scope
    this.io = io
    this.show = show
    this.seed = options.seed
    if (typeof window.addEventListener === 'function') window.addEventListener('storage', this.onStorage)
    this.status = this.computeStatus()
  }

  private load(key: SessionStateKey): StateRecord {
    const kept = this.memory.get(key)
    if (kept) return kept
    let raw: string | null = null
    try {
      raw = window.localStorage.getItem(sessionRecordKey(this.scope, key))
    } catch {
      raw = null
    }
    const parsed = this.parsed.get(key)
    if (parsed && parsed.raw === raw) return parsed.record
    let record: StateRecord = {}
    try {
      const stored = JSON.parse(raw ?? 'null') as StateRecord | null
      if (stored && typeof stored === 'object') record = stored
    } catch {
      record = {}
    }
    this.parsed.set(key, { raw, record })
    return record
  }

  private save(key: SessionStateKey, record: StateRecord) {
    try {
      window.localStorage.setItem(sessionRecordKey(this.scope, key), JSON.stringify(record))
      this.memory.delete(key)
      this.stored = true
    } catch {
      this.memory.set(key, record)
      this.stored = false
    }
  }

  private computeStatus(): SessionSyncStatus {
    const pending: SessionStateKey[] = []
    const conflicts: SessionStateKey[] = []
    let held: HeldReason | null = null
    for (const key of sessionStateKeys) {
      const record = this.load(key)
      if (record.conflict) conflicts.push(key)
      if (record.pending === undefined) continue
      pending.push(key)
      held ??= record.held ?? null
    }
    return {
      state: conflicts.length ? 'conflict' : pending.length ? 'local' : 'synced',
      pending,
      conflicts,
      held,
      stored: this.stored,
    }
  }

  private publish() {
    const next = this.computeStatus()
    if (sameValue(next, this.status)) return
    this.status = next
    if (!this.stopped) this.listeners.forEach((listener) => listener())
  }

  subscribe = (listener: () => void): (() => void) => {
    this.listeners.add(listener)
    return () => this.listeners.delete(listener)
  }

  getStatus = (): SessionSyncStatus => this.status

  value<K extends SessionStateKey>(key: K): SessionValues[K] {
    const model = sessionModels[key]
    const record = this.load(key)
    const pending = record.pending === undefined ? null : model.read(record.pending)
    if (pending) return pending
    return (record.confirmed?.exists ? model.read(record.confirmed.value) : null) ?? model.empty
  }

  known(key: SessionStateKey): boolean {
    const record = this.load(key)
    return record.confirmed !== undefined || record.pending !== undefined
  }

  remote<K extends SessionStateKey>(key: K): SessionValues[K] | null {
    const stored = this.load(key).conflict
    if (!stored) return null
    return (stored.exists ? sessionModels[key].read(stored.value) : null) ?? sessionModels[key].empty
  }

  change<K extends SessionStateKey>(key: K, value: SessionValues[K]) {
    if (this.stopped || sameValue(value, this.value(key))) return
    const record = this.load(key)
    const confirmed = (record.confirmed?.exists ? sessionModels[key].read(record.confirmed.value) : null) ?? sessionModels[key].empty
    const next: StateRecord = { ...record, seq: (record.seq ?? 0) + 1 }
    delete next.seed
    if (!record.conflict && record.confirmed && sameValue(value, confirmed)) delete next.pending
    else next.pending = value
    this.save(key, next)
    this.publish()
    this.schedulePush()
  }

  resolve(key: SessionStateKey, keep: 'remote' | 'local') {
    const record = this.load(key)
    if (!record.conflict) return
    this.save(key, settle(sessionModels[key] as unknown as StateModel<{ v: number }>, record, keep))
    this.show(key)
    this.publish()
    void this.flush()
  }

  refresh(force = false): Promise<void> {
    if (this.stopped) return Promise.resolve()
    if (this.refreshing) return this.refreshing
    if (!force && (this.retryTimer !== null || (!this.status.pending.length && Date.now() - this.lastRefresh < REFRESH_INTERVAL_MS))) return Promise.resolve()
    this.refreshing = this.run(sessionStateKeys).finally(() => {
      this.refreshing = null
    })
    return this.refreshing
  }

  flush(): Promise<void> {
    if (this.pushTimer !== null) clearTimeout(this.pushTimer)
    this.pushTimer = null
    const keys = this.status.pending.filter((key) => !this.status.conflicts.includes(key))
    return keys.length ? this.run(keys) : Promise.resolve()
  }

  stop() {
    this.stopped = true
    if (this.pushTimer !== null) clearTimeout(this.pushTimer)
    if (this.retryTimer !== null) clearTimeout(this.retryTimer)
    this.pushTimer = null
    this.retryTimer = null
    if (typeof window.removeEventListener === 'function') window.removeEventListener('storage', this.onStorage)
  }

  private schedulePush() {
    if (this.pushTimer !== null) clearTimeout(this.pushTimer)
    this.pushTimer = setTimeout(() => {
      this.pushTimer = null
      void this.flush()
    }, PUSH_DELAY_MS)
  }

  private run(keys: readonly SessionStateKey[]): Promise<void> {
    const next = this.work.then(async () => {
      let failed = false
      for (const key of keys) {
        try {
          await this.sync(key)
        } catch {
          failed = true
        }
      }
      this.lastRefresh = Date.now()
      this.publish()
      if (this.retryTimer !== null) clearTimeout(this.retryTimer)
      this.retryTimer = null
      if (!failed) {
        this.failures = 0
        return
      }
      if (this.stopped) return
      const delay = RETRY_DELAYS_MS[Math.min(this.failures++, RETRY_DELAYS_MS.length - 1)]
      this.retryTimer = setTimeout(() => {
        this.retryTimer = null
        void this.refresh(true)
      }, delay)
    })
    this.work = next
    return next
  }

  private hold(key: SessionStateKey, reason: HeldReason) {
    const record = this.load(key)
    if (record.held !== reason) this.save(key, { ...record, held: reason })
  }

  private async sync<K extends SessionStateKey>(key: K) {
    const model = sessionModels[key] as unknown as StateModel<SessionValues[K]>
    let known: DesktopStateRead<unknown> | null = null
    for (let attempt = 0; attempt < WRITE_ATTEMPTS; attempt++) {
      const read = known ?? (await this.io.read(this.scope, key))
      known = null
      if (read.revision === undefined) return this.hold(key, 'server')
      const remote: StoredState = { exists: read.exists, value: read.value, revision: read.revision }
      const before = this.value(key)
      const seed = this.seed?.[key] as ((scope: SessionScope) => SessionValues[K] | undefined) | undefined
      const plan = reconcile(model, this.load(key), remote, seed && (() => seed(this.scope)))
      if (!plan) return this.hold(key, 'format')
      this.save(key, plan.record)
      if (!this.stopped && !sameValue(before, this.value(key))) this.show(key)
      if (plan.push === undefined) return
      if (valueBytes(plan.push) > SESSION_VALUE_LIMIT) return this.hold(key, 'size')
      try {
        const written = await this.io.write(this.scope, key, plan.push, remote.revision)
        const record = this.load(key)
        const confirmed: StoredState = { exists: true, value: written.value ?? plan.push, revision: written.revision ?? remote.revision }
        const next: StateRecord = { ...record, confirmed }
        if (sameValue(record.pending, plan.push)) {
          delete next.pending
          delete next.seed
        }
        this.save(key, next)
        if (next.pending === undefined || written.revision === undefined) return
        known = { exists: true, value: confirmed.value, revision: confirmed.revision }
      } catch (error) {
        if (!(error instanceof DesktopStateConflict)) throw error
        known = error.latest as DesktopStateRead<unknown>
      }
    }
    throw new Error(`desktop session ${this.scope.type}/${key} keeps changing`)
  }
}

export function hasUnsent(scope: SessionScope): boolean {
  return sessionStateKeys.some((key) => {
    try {
      const record = JSON.parse(window.localStorage.getItem(sessionRecordKey(scope, key)) ?? 'null') as StateRecord | null
      return record?.pending !== undefined && !record.conflict
    } catch {
      return false
    }
  })
}
