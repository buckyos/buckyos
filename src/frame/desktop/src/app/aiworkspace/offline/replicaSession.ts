/* ReplicaWorkspaceSession: the WorkspaceSession of the window that holds the offline replica (design §6).
 *
 *   reads    working view of the Replica Worker (confirmed layer + pending submissions replayed)
 *   writes   `submit_local` → pending row committed in the replica database → "已保存到本设备" → send loop
 *
 * The network stays in the page (the zone transport and its session token live here); the Worker
 * owns the engine and the database. This differs from the drawing in design §6.1, which puts the
 * transport into the Worker; the atomicity rules are unaffected because every state change still
 * goes through one Worker transaction.
 *
 * Reconnect order (design §6.4), every time the backend becomes reachable:
 *   1. re-authenticate (the transport does it per request)
 *   2. `ws.get_info`: epoch unchanged, access still there
 *   3. `doc.get_changes` catch-up → `apply_remote` (rebase; own submissions are recognised by key)
 *   4. submissions left `sending` / `unknown` → `doc.get_submission`: accepted → catch up again,
 *      not_found → back to `queued`, to be resent unchanged
 *   5. send loop: one `queued` submission at a time; an accepted one is removed only when the change
 *      stream brings it back; `conflict` / `rejected` stay as "需要处理" and the loop continues.
 * The history before the replica's base may be gone (`BASE_TOO_OLD`, away for longer than it is kept): the confirmed layer
 * is downloaded again, and what this device has not sent is replayed on it like at any catch-up.
 * `EPOCH_MISMATCH` / lost access stop everything; nothing is discarded. */

import { ServiceFailure, type AiwsClient } from '../api/client'
import { OnlineWorkspaceSession, SESSION_STOP_CODES, SESSION_STOP_TEXT, refusedVersion, rereadEvent, versionMismatch } from '../api/session'
import type { CommitOptions, ImportedAsset, OfflineControls, ReadOk, SessionMode, SessionStatus, SubmissionEvent, UploadControl, WorkspaceSession } from '../api/session'
import { TransportError } from '../api/transport'
import { aiwsT, localizedLabels } from '../i18n'
import {
  PROTOCOL_VERSION,
  type CollabState, type CommitEvent, type CommitOutcome, type CommitRequest, type CommitResult, type EntityEnvelope, type Json, type LockInfo,
  type DelegatedMacroMethod, type Operation, type PrepareResult, type QueryPage, type QueryParams, type RunView, type Selector, type SqlParams, type Touched, type WorkspaceInfo,
  type AnnotationContent, type ListAnnotationsParams, type ShowLockInfo, type ExtMigration, type ExtPackResult, type TemplateSpec,
} from '../api/types'
import { StorageFailure, describeStorageFailure, type ReplicaClient } from './client'
import { forgetPrepared, noteTitle, type OpenedReplica, type ReplicaLock } from './holder'
import { ASSET_SIZE_CAP, type LocalExport, type LocalRefused, type LocalSaved, type PendingRow, type PendingState, type ReplicaOp } from './protocol'

const STOP_TEXT: Readonly<Record<string, string>> = localizedLabels({
  EPOCH_MISMATCH: 'aiworkspace.core.replica.stop.epochMismatch',
  PERMISSION_DENIED: 'aiworkspace.core.replica.stop.permissionDenied',
  NOT_FOUND: 'aiworkspace.core.replica.stop.notFound',
  REPLICA_BROKEN: 'aiworkspace.core.replica.stop.replicaBroken',
  VERSION_MISMATCH: 'aiworkspace.core.replica.stop.versionMismatch',
})

function wait(ms: number, signal: AbortSignal): Promise<void> {
  return new Promise((resolve) => {
    const timer = window.setTimeout(done, ms)
    function done() {
      window.clearTimeout(timer)
      signal.removeEventListener('abort', done)
      resolve()
    }
    signal.addEventListener('abort', done)
  })
}

/** What a local submission changes in tables and rich text, coarse but never too little: views re-read what is named here. */
function localContent(request: CommitRequest): Touched[] {
  const out: Touched[] = []
  for (const op of request.operations) {
    const name = op.op
    if (name.startsWith('table.')) {
      const source = typeof op.source_id === 'string' ? op.source_id : ''
      const values = Array.isArray(op.values) ? op.values as { record_id?: unknown; field_id?: unknown }[] : null
      if ((name === 'table.set_values' || name === 'table.unset_values') && values && values.every((item) => typeof item.record_id === 'string' && typeof item.field_id === 'string')) {
        for (const item of values) out.push({ entity_id: source, selector: { kind: 'table_cell', record_id: item.record_id as string, field_id: item.field_id as string }, change: 'value', rev: 0 })
      } else {
        out.push({ entity_id: source, change: 'schema', rev: 0 })
      }
    } else if (name.startsWith('richtext.')) {
      out.push({ entity_id: typeof op.entity_id === 'string' ? op.entity_id : '', change: 'text', rev: 0 })
    }
  }
  return out
}

/** What it changes in the structure, where only the request is at hand (when it is saved, the engine says it exactly). */
function localStructure(request: CommitRequest): Touched[] {
  const out: Touched[] = []
  for (const op of request.operations) {
    const name = op.op
    const entityId = typeof op.entity_id === 'string' ? op.entity_id : ''
    if (!name.startsWith('table.') && !name.startsWith('richtext.')) {
      const change = name === 'entity.create' ? 'created' : name === 'entity.delete' ? 'deleted' : name === 'entity.restore' ? 'restored'
        : name === 'tree.move' ? 'moved' : name === 'tree.place' ? 'placed' : name === 'entity.rename' || name === 'entity.set_write_policy' ? 'renamed' : 'view'
      out.push({ entity_id: entityId, change, rev: 0 })
      const subtree = (op.subtree as { delete?: unknown } | undefined)?.delete
      if (Array.isArray(subtree)) for (const child of subtree) if (typeof child === 'string') out.push({ entity_id: child, change, rev: 0 })
    }
  }
  return out
}

function localTouched(request: CommitRequest): Touched[] {
  return [...localContent(request), ...localStructure(request)]
}

/** The same entities as the working view sees a submission taken back out: a creation is gone, a deletion is back. */
function reverted(touched: Touched[]): Touched[] {
  return touched.map((item) => item.change === 'created' ? { ...item, change: 'deleted' } : item.change === 'deleted' ? { ...item, change: 'restored' } : item)
}

export class ReplicaWorkspaceSession implements WorkspaceSession {
  onlineSession() { return this.isLive() ? this.direct : null }
  /** Offline there is no service clock to ask: the device's own is all there is. */
  async serverTime() { return null }
  async assetStreamUrl() { return null }
  /** Renditions come from the Zone: only while it is reachable (offline the originals in the replica stand in). */
  async grantPreview(objectIds: string[]) { return this.isLive() ? this.direct.grantPreview(objectIds) : [] }
  readonly workspaceId: string
  readonly sessionId: string
  readonly offline: OfflineControls
  private readonly client: AiwsClient
  private readonly replica: ReplicaClient
  private readonly lock: ReplicaLock
  private readonly direct: OnlineWorkspaceSession
  private readonly sessionMode: SessionMode
  private readonly epoch: string
  private readonly replicaPrincipal: string
  private wsInfo: WorkspaceInfo
  private confirmedSeq: number
  private rows: PendingRow[]
  private currentStatus: SessionStatus = { kind: 'connecting' }
  private showLockInfo: ShowLockInfo | null = null
  private storageIssue: string | null = null
  private keyCounter = 0
  private closed = false
  private disposed = false
  private released: Promise<void> = Promise.resolve()
  private lockHolders = new Map<string, LockInfo>()
  private wakeAbort = new AbortController()
  private waitAbort: AbortController | null = null
  /** The service has recorded this window's open (`ws.get_info { record_open }`, K6). */
  private openRecorded = false
  private serial: Promise<unknown> = Promise.resolve()
  private readonly statusListeners = new Set<() => void>()
  private readonly changeListeners = new Set<(event: CommitEvent) => void>()
  private readonly submissionListeners = new Set<(event: SubmissionEvent) => void>()
  private readonly aclListeners = new Set<() => void>()
  private readonly seqWaiters: { seq: number; resolve: () => void }[] = []
  private readonly onOnline = () => this.wake()
  private readonly offDeath: () => void

  constructor(client: AiwsClient, opened: OpenedReplica) {
    this.client = client
    this.replica = opened.replica
    this.lock = opened.lock
    this.workspaceId = opened.meta.workspace_id
    this.epoch = opened.meta.epoch
    this.replicaPrincipal = opened.meta.principal
    this.wsInfo = { ...opened.meta.info, epoch: opened.meta.epoch, head_seq: opened.meta.confirmed_seq }
    this.confirmedSeq = opened.meta.confirmed_seq
    this.rows = opened.pending
    this.sessionMode = { kind: 'replica', preparedAt: opened.meta.prepared_at, persisted: opened.persisted }
    this.direct = OnlineWorkspaceSession.hosted(client, this.wsInfo, {
      poke: () => this.wake(),
      whenApplied: (seq) => this.whenApplied(seq),
      onStop: (code) => this.stop(code),
    })
    this.sessionId = this.direct.sessionId
    this.offDeath = this.replica.onDeath(() => this.noteStorage(new StorageFailure('worker', this.replica.dead ?? aiwsT('aiworkspace.core.worker.exited'))))
    this.offline = {
      pending: () => this.rows,
      subscribeSubmissions: (listener) => {
        this.submissionListeners.add(listener)
        return () => { this.submissionListeners.delete(listener) }
      },
      storageProblem: () => this.storageIssue,
      discardPending: (key, options) => this.discardPending(key, options?.force === true),
      requeuePending: (key) => this.requeuePending(key),
      exportLocal: () => this.exportLocal(),
      saveDraft: async (draft) => { await this.replica.call('saveDraft', draft) },
      destroy: () => this.destroy(),
      test: client.transport.mode === 'dev-override' ? {
        failTransactions: async (kind, count) => { await this.replica.call('testFailTransactions', kind, count) },
        stall: async (op, ms) => { await this.replica.call('testStall', op as ReplicaOp, ms) },
        killWorker: () => this.replica.testKillWorker(),
      } : null,
    }
    window.addEventListener('online', this.onOnline)
    void this.syncLoop()
  }

  get principal(): string | null { return this.client.transport.principalHint ?? this.replicaPrincipal }
  private get ws() { return { workspace_id: this.workspaceId } }

  mode() { return this.sessionMode }
  info() { return this.wsInfo }
  status() { return this.currentStatus }
  showLock() { return this.showLockInfo }

  noteShowLock(lock: ShowLockInfo | null) {
    if ((lock?.show_id ?? null) === (this.showLockInfo?.show_id ?? null)) return
    this.showLockInfo = lock
    this.statusListeners.forEach((listener) => listener())
    // the show ended: what waited for it goes out now
    if (!lock) this.wake()
  }

  subscribeStatus(listener: () => void) {
    this.statusListeners.add(listener)
    return () => { this.statusListeners.delete(listener) }
  }

  subscribeChanges(listener: (event: CommitEvent) => void) {
    this.changeListeners.add(listener)
    return () => { this.changeListeners.delete(listener) }
  }

  /** The permissions moved (权限需求 R4): the long poll wakes on `acl_rev`, the reconnect reads the caller's Workspace
   * capabilities again; `info()` has them when the listeners are told. */
  subscribeAcl(listener: () => void) {
    this.aclListeners.add(listener)
    return () => { this.aclListeners.delete(listener) }
  }

  whenApplied(seq: number): Promise<void> {
    if (this.confirmedSeq >= seq || this.currentStatus.kind === 'stopped' || this.closed) return Promise.resolve()
    this.wake()
    return new Promise((resolve) => { this.seqWaiters.push({ seq, resolve }) })
  }

  private isStopped() { return this.currentStatus.kind === 'stopped' }
  private isLive() { return this.currentStatus.kind === 'live' }

  private setStatus(status: SessionStatus) {
    const previous = this.currentStatus
    if (previous.kind === 'stopped') return
    const same = previous.kind === status.kind && (status.kind !== 'offline' || (previous.kind === 'offline' && previous.detail === status.detail && previous.zoneUnreachable === status.zoneUnreachable))
    this.currentStatus = status
    if (!same) this.statusListeners.forEach((listener) => listener())
  }

  private stop(code: string) {
    if (this.isStopped()) return
    if (code === 'EPOCH_MISMATCH') {
      // the intents stay, shown as conflicts to resend onto the new history (D07)
      void this.replica.call('epochMismatch', STOP_TEXT[code] ?? code).catch(() => undefined)
    }
    this.setStatus({ kind: 'stopped', code, detail: STOP_TEXT[code] ?? SESSION_STOP_TEXT[code] ?? code })
    this.waitAbort?.abort()
    this.wakeAbort.abort()
    this.seqWaiters.splice(0).forEach((waiter) => waiter.resolve())
  }

  private noteStorage(failure: StorageFailure) {
    const text = describeStorageFailure(failure)
    if (this.storageIssue === text) return
    this.storageIssue = text
    this.statusListeners.forEach((listener) => listener())
  }

  private clearStorageIssue() {
    if (this.storageIssue === null || this.replica.dead !== null) return
    this.storageIssue = null
    this.statusListeners.forEach((listener) => listener())
  }

  /** Worker calls that change state run one after another, each seeing the pending list the previous one left. */
  private exclusive<T>(work: () => Promise<T>): Promise<T> {
    const run = this.serial.then(work, work)
    this.serial = run.catch(() => undefined)
    return run
  }

  private emitChange(event: CommitEvent) {
    for (const listener of [...this.changeListeners]) {
      try { listener(event) } catch (error) { console.error('[aiworkspace] change listener failed', error) }
    }
  }

  private emitSubmission(event: SubmissionEvent) {
    for (const listener of [...this.submissionListeners]) {
      try { listener(event) } catch (error) { console.error('[aiworkspace] submission listener failed', error) }
    }
  }

  /** Take over the Worker's pending list; tell the UI what changed and which parts of the working view moved. */
  private adopt(next: PendingRow[], settled: readonly string[] = [], events: readonly CommitEvent[] = [], saved: LocalSaved | null = null) {
    const before = new Map(this.rows.map((row) => [row.idempotency_key, row]))
    const after = new Map(next.map((row) => [row.idempotency_key, row]))
    this.rows = next
    const moved: Touched[] = []
    for (const row of next) {
      const old = before.get(row.idempotency_key)
      if (row.idempotency_key === saved?.idempotency_key) moved.push(...localContent(row.request), ...saved.touched)
      else if (!old || old.applied !== row.applied) moved.push(...(old?.applied ? reverted(localTouched(row.request)) : localTouched(row.request)))
      // others' changes went before it: the versions it gave are other ones now, and an edit that builds on it names them
      else if (row.applied && old.provisional_seq !== row.provisional_seq) moved.push(...localStructure(row.request).filter((item) => item.change !== 'deleted').map((item) => ({ ...item, change: 'renumbered' })))
      if (!old || old.state !== row.state) this.emitSubmission({ key: row.idempotency_key, state: row.state, result: row.result, meta: row.meta, request: row.request })
    }
    for (const old of before.values()) {
      if (after.has(old.idempotency_key)) continue
      if (settled.includes(old.idempotency_key)) {
        const event = events.find((item) => item.idempotency_key === old.idempotency_key)
        this.emitSubmission({ key: old.idempotency_key, state: 'accepted', result: null, meta: old.meta, request: old.request, commit_id: event?.commit_id, seq: event?.seq })
      } else {
        if (old.applied) moved.push(...reverted(localTouched(old.request)))
        this.emitSubmission({ key: old.idempotency_key, state: 'discarded', result: null, meta: old.meta, request: old.request })
      }
    }
    if (moved.length > 0) this.emitChange({ seq: this.confirmedSeq, local: true, touched: moved, ...(saved ? { ops: saved.ops } : {}) })
  }

  // ---- sync loop (design §6.4)

  private wake() {
    this.wakeAbort.abort()
    this.waitAbort?.abort()
  }

  private async syncLoop() {
    let backoff = 500
    while (!this.closed && !this.isStopped()) {
      this.wakeAbort = new AbortController()
      try {
        await this.reconnect()
        if (this.closed || this.isStopped()) break
        this.setStatus({ kind: 'live' })
        backoff = 500
        if (this.wakeAbort.signal.aborted) continue
        // wait for a remote change or for local work, whichever comes first (a transport that cannot abort
        // its request simply has the abandoned long poll run out in the background)
        const poll = new AbortController()
        this.waitAbort = poll
        const remote = this.client.waitChanges(this.ws, this.epoch, this.confirmedSeq, 25000, poll.signal, this.wsInfo.acl_rev)
        const wakeSignal = this.wakeAbort.signal
        const local = new Promise<null>((resolve) => { wakeSignal.addEventListener('abort', () => resolve(null), { once: true }) })
        const woke = await Promise.race([remote, local])
        if (woke === null) { poll.abort(); void remote.catch(() => undefined); continue }
        if (!woke.ok) this.streamError(woke.error.code, woke.error.detail)
        else this.noteShowLock(woke.show_lock ?? null)
      } catch (error) {
        if (this.closed || this.isStopped()) break
        if (error instanceof StorageFailure) {
          // the replica cannot be written: nothing may be sent or confirmed until it can
          this.noteStorage(error)
          if (this.replica.dead !== null) break
          await wait(Math.max(backoff, 3000), this.wakeAbort.signal)
          backoff = Math.min(backoff * 2, 60_000)
          continue
        }
        if (!(error instanceof TransportError)) {
          console.error('[aiworkspace] replica sync failed', error)
          this.stop('REPLICA_BROKEN')
          break
        }
        this.setStatus({ kind: 'offline', detail: error.message, zoneUnreachable: error.kind === 'network' })
        // local edits do not hurry the next attempt; the browser's `online` event does
        await wait(backoff, this.wakeAbort.signal)
        backoff = Math.min(backoff * 2, 8000)
      } finally {
        this.waitAbort = null
      }
    }
  }

  private streamError(code: string, detail?: string) {
    if (SESSION_STOP_CODES.has(code) || code === 'PERMISSION_DENIED' || code === 'NOT_FOUND') { this.stop(code); return }
    throw new TransportError('protocol', `${code}${detail ? `: ${detail}` : ''}`)
  }

  private async reconnect() {
    // 2. still allowed, same history? (the first answer also records that this window opened it, UI 框架 PRD K6)
    const info = await this.client.wsGetInfo(this.ws, { recordOpen: !this.openRecorded })
    if (!info.ok) { this.streamError(info.error.code, info.error.detail); return }
    this.openRecorded = true
    if (versionMismatch(info)) { this.stop('VERSION_MISMATCH'); return }
    if (info.epoch !== this.epoch) { this.stop('EPOCH_MISMATCH'); return }
    const shown = info.title !== this.wsInfo.title || info.capabilities.join() !== this.wsInfo.capabilities.join()
    const aclMoved = (info.acl_rev ?? 0) !== (this.wsInfo.acl_rev ?? 0)
    if (shown || aclMoved) {
      this.wsInfo = { ...info, head_seq: this.confirmedSeq }
      noteTitle(this.workspaceId, info.title)
      await this.replica.call('updateInfo', this.wsInfo)
      if (shown) this.emitChange({ seq: this.confirmedSeq, local: true, touched: [{ entity_id: 'root', change: 'renamed', rev: 0 }] })
      if (aclMoved) {
        for (const listener of [...this.aclListeners]) {
          try { listener() } catch (error) { console.error('[aiworkspace] permission listener failed', error) }
        }
      }
    }
    // 3. catch up and rebase
    await this.catchUp()
    if (this.isStopped()) return
    // 4. submissions whose fate is unknown (response lost, or the tab was closed while sending)
    const undecided = (item: PendingRow) => item.state === 'unknown' || item.state === 'sending'
    for (const key of this.rows.filter(undecided).map((item) => item.idempotency_key)) {
      const row = this.rows.find((item) => item.idempotency_key === key)
      if (!row || !undecided(row)) continue // settled by a catch-up in the meantime
      const submission = await this.client.getSubmission(this.ws, this.epoch, row.idempotency_key)
      if (!submission.ok) { this.streamError(submission.error.code, submission.error.detail); return }
      if (submission.status === 'accepted') await this.catchUp() // accepted after our catch-up: the stream settles it by key
      else await this.mark(row.idempotency_key, 'queued', null)
      if (this.isStopped()) return
    }
    // 5. send, one at a time
    while (!this.closed && !this.isStopped()) {
      let request: CommitRequest | null
      try {
        request = await this.replica.call('nextToSend')
      } catch (error) {
        // the next one builds on a submission that is not settled yet: try again after the next change
        if (error instanceof ServiceFailure && error.code === 'DEPENDENCY_UNAVAILABLE') break
        throw error
      }
      if (!request) break
      const key = request.idempotency_key
      await this.mark(key, 'sending', null)
      let result: CommitResult
      try {
        result = await this.client.commit(request)
      } catch (error) {
        if (error instanceof TransportError) await this.mark(key, 'unknown', null)
        throw error
      }
      if (result.status === 'rejected' && result.code === 'SHOW_LOCKED') {
        // presented right now (第三期规划 §8.1): retryable, the submission waits in the queue until the show ends
        await this.mark(key, 'queued', null)
        this.noteShowLock((result.errors?.[0]?.data as ShowLockInfo | undefined) ?? null)
        break
      } else if (result.status === 'accepted') {
        // not removed here: the change stream brings it back by key — the only path that advances the confirmed layer
        await this.catchUp()
      } else if (SESSION_STOP_CODES.has(result.code) || refusedVersion(result.code, typeof result.detail === 'string' ? result.detail : undefined)) {
        await this.mark(key, 'queued', null) // not judged: it was written against a history (or a protocol) that is gone
        this.stop(refusedVersion(result.code, typeof result.detail === 'string' ? result.detail : undefined) ? 'VERSION_MISMATCH' : result.code)
      } else {
        await this.mark(key, result.status, result as unknown as Json)
      }
    }
  }

  private mark(key: string, state: PendingState, result: Json | null): Promise<void> {
    return this.exclusive(async () => {
      this.adopt(await this.replica.call('mark', key, state, result))
      this.clearStorageIssue()
    })
  }

  private async catchUp() {
    for (;;) {
      if (this.closed || this.isStopped()) return
      const page = await this.client.getChanges(this.ws, this.epoch, this.confirmedSeq, 200, { notify_private: this.wsInfo.order_version === 1 })
      if (!page.ok && page.error.code === 'BASE_TOO_OLD') { await this.renew(); continue }
      if (!page.ok) { this.streamError(page.error.code, page.error.detail); return }
      if (page.changes.length > 0) {
        await this.exclusive(async () => {
          let applied: { confirmed_seq: number; settled: string[]; pending: PendingRow[] }
          try {
            applied = await this.replica.call('applyRemote', page.changes)
          } catch (error) {
            if (error instanceof ServiceFailure) {
              // a newer service's commits do not replay on this page's older kernel: that asks for a reload, not a new replica
              const info = await this.client.wsGetInfo(this.ws).catch(() => null)
              this.stop(info?.ok && versionMismatch(info) ? 'VERSION_MISMATCH' : 'REPLICA_BROKEN')
              return
            }
            throw error
          }
          this.clearStorageIssue()
          const from = this.confirmedSeq
          this.confirmedSeq = applied.confirmed_seq
          this.wsInfo = { ...this.wsInfo, head_seq: Math.max(this.wsInfo.head_seq, applied.confirmed_seq) }
          for (const event of page.changes) if (event.seq > from) this.emitChange(event)
          this.adopt(applied.pending, applied.settled, page.changes)
        })
      }
      for (let i = this.seqWaiters.length - 1; i >= 0; i--) {
        if (this.seqWaiters[i].seq <= this.confirmedSeq) this.seqWaiters.splice(i, 1)[0].resolve()
      }
      if (!page.more) return
    }
  }

  private async renew() {
    const boot = await this.client.replicaBootstrap(this.ws)
    if (!boot.ok) { this.streamError(boot.error.code, boot.error.detail); return }
    if (boot.epoch !== this.epoch) { this.stop('EPOCH_MISMATCH'); return }
    const bytes = await (await this.client.transport.fetchDownload(boot.download)).arrayBuffer()
    // accepted before the download was made: it holds them, the change stream will not bring them back
    const settled: { key: string; seq: number; commit_id?: string }[] = []
    for (const row of this.rows.filter((item) => item.state !== 'conflict' && item.state !== 'rejected')) {
      const submission = await this.client.getSubmission(this.ws, this.epoch, row.idempotency_key)
      if (!submission.ok) { this.streamError(submission.error.code, submission.error.detail); return }
      const result = submission.result
      if (submission.status === 'accepted' && result?.status === 'accepted' && result.seq <= boot.head_seq) settled.push({ key: row.idempotency_key, seq: result.seq, commit_id: result.commit_id })
    }
    await this.exclusive(async () => {
      const info = { ...this.wsInfo, head_seq: boot.head_seq }
      const renewed = await this.replica.call('renewReplica', { bytes, info, headSeq: boot.head_seq, preparedAt: boot.prepared_at, settled })
      this.clearStorageIssue()
      this.wsInfo = info
      this.confirmedSeq = boot.head_seq
      this.emitChange(rereadEvent(boot.head_seq, (await this.replica.call('outline')).entities))
      this.adopt(renewed.pending, settled.map((item) => item.key), settled.map((item) => ({ seq: item.seq, commit_id: item.commit_id, idempotency_key: item.key })))
    })
  }

  // ---- reads: the working view

  private limitCapabilities<T extends EntityEnvelope>(envelope: T): T {
    // the replica plans with full capabilities (the backend decides); show only what this caller was granted
    const granted = new Set<string>(this.wsInfo.capabilities)
    return { ...envelope, capabilities: envelope.capabilities.filter((capability) => granted.has(capability)) }
  }

  async outline() {
    // in turn with what changes the replica: every change told before this read is in it, none told after
    const { head_seq, entities } = await this.exclusive(() => this.replica.call('outline'))
    if (this.isLive() && entities.some((entity) => entity.write_policy === 'lock_required')) {
      // lock holders are deployment state, not part of the replica: ask while the backend is there
      try { this.lockHolders = new Map((await this.direct.lockList()).map((lock) => [lock.entity_id, lock])) } catch { /* shown without holders */ }
    } else if (!this.isLive()) {
      this.lockHolders = new Map()
    }
    return { head_seq, entities: entities.map((entity) => {
      const holder = this.lockHolders.get(entity.entity_id)
      return this.limitCapabilities({ ...entity, lock_holder: holder ? { principal: holder.principal, session_id: holder.session_id, acquired_at: holder.acquired_at, expires_at: holder.expires_at, lock_id: holder.lock_id } : null })
    }) }
  }

  private shape<C>(read: EntityEnvelope & { content: unknown; head_seq: number }): ReadOk<C> {
    const result = this.limitCapabilities(read)
    if (result.type_id === 'buckyos.asset-ref' && result.content && typeof result.content === 'object') {
      // availability is a fact of the backend's object store; offline the bytes come from the asset area or not at all
      result.content = { availability: 'available', ...(result.content as Record<string, unknown>) }
    }
    return result as ReadOk<C>
  }

  async read<C>(entityId: string, selector?: Selector) {
    return this.shape<C>(await this.replica.call('read', entityId, selector ?? null))
  }

  async readMany(targets: { entity_id: string; selector?: Selector }[]) {
    return (await this.replica.call('readMany', targets)).map((entry) => ('error' in entry ? entry : this.shape<unknown>(entry)))
  }

  async listAnnotations(params: ListAnnotationsParams) {
    return (await this.replica.call('listAnnotations', params)).map((entry) => this.shape<AnnotationContent>(entry))
  }

  async query(params: QueryParams): Promise<QueryPage> {
    try {
      return await this.replica.call('query', params)
    } catch (error) {
      if (!(error instanceof ServiceFailure) || error.code !== 'DEPENDENCY_UNAVAILABLE') throw error
      // a URL query table: its rows exist only at the source, the replica has none of them
      if (this.isLive()) return this.direct.query(params)
      throw new ServiceFailure({ code: 'DEPENDENCY_UNAVAILABLE', detail: aiwsT('aiworkspace.core.replica.urlQueryOffline') })
    }
  }

  freshness(entityIds: string[]) {
    if (entityIds.length === 0) return Promise.resolve([])
    return this.replica.call('freshness', entityIds)
  }
  /** Decided by the service: what this reader may not see is not in the replica either, and is not said to exist. */
  mediaMoments(entityId: string) { return this.direct.mediaMoments(entityId) }
  relations(entityId: string) { return this.replica.call('relations', entityId) }
  /** SQL runs on the replica's own SQLite (Table 内核与扩展 TODO P0.5): it reads what this tab shows, this device's
   * unsaved changes included, online or not. */
  sql(params: SqlParams) {
    return this.replica.call('sql', { tz: Intl.DateTimeFormat().resolvedOptions().timeZone, ...params })
  }

  async listVersions(entityId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.versions'))
    return this.direct.listVersions(entityId)
  }
  async restoreVersionPlan(entityId: string, contentRev: number) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.restoreVersion'))
    return this.direct.restoreVersionPlan(entityId, contentRev)
  }
  async getUserState() {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.readUserState'))
    return this.direct.getUserState()
  }
  async setUserState(entries: Record<string, Json | null>) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.writeUserState'))
    return this.direct.setUserState(entries)
  }
  async listSubjects() {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.subjects'))
    return this.direct.listSubjects()
  }
  async publish(entityId: string, name?: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.onlineSetting'))
    return this.direct.publish(entityId, name)
  }
  async unpublish(entityId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.onlineSetting'))
    return this.direct.unpublish(entityId)
  }
  async listPublications() {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.onlineSetting'))
    return this.direct.listPublications()
  }
  async listReferrers(entityId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.onlineSetting'))
    return this.direct.listReferrers(entityId)
  }
  // extension controls need the service (builds read objects at the NDM gateway; the library is the service's)
  async extBuild(params: Record<string, Json>) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extBuild(params)
  }
  async extExport(entityIds: string[], purpose: 'package' | 'pull' = 'package') {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extExport(entityIds, purpose)
  }
  async extImport(items: { pkg_id: string; ident: string }[]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extImport(items)
  }
  async extInstallFrom(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extInstallFrom(entityIds, pkg, templates)
  }
  async extUpgrade(items: { def_entity_id: string; pkg_id?: string }[], opts: { migration?: Record<string, ExtMigration>; force?: boolean; dry_run?: boolean }) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extUpgrade(items, opts)
  }
  async extLibraryBundle(pkgId: string, idents?: string[]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extLibraryBundle(pkgId, idents)
  }
  async extExportTemplate(spec: TemplateSpec) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extExportTemplate(spec)
  }
  async extListLibrary() {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extListLibrary()
  }
  async extPack(entityIds: string[], pkg: { name: string; version: string; title?: string }, templates?: TemplateSpec[]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extPack(entityIds, pkg, templates)
  }
  async downloadPack(pack: ExtPackResult) { return this.direct.downloadPack(pack) }
  async extUninstall(pkgId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extUninstall(pkgId)
  }
  async extTemplateTheme(params: Parameters<WorkspaceSession['extTemplateTheme']>[0]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extTemplateTheme(params)
  }
  async extAddFromTemplate(params: { pkg_id: string; template_id: string; parent_id: string; title?: string; params?: Record<string, Json> }) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.ext.offline'))
    return this.direct.extAddFromTemplate(params)
  }

  async getCollabState(entityId: string): Promise<CollabState> {
    const state = await this.replica.call('collab', entityId)
    return {
      entity_id: entityId, lineage_id: state.lineage_id, engine: 'loro', engine_version: '', encoding: 'snapshot', snapshot: state.snapshot,
      seq: this.confirmedSeq, content_rev: 0, pending_updates: state.pending_updates,
    }
  }

  // ---- writes

  private nextKey() {
    this.keyCounter += 1
    return `${this.sessionId}/r${this.keyCounter}`
  }

  private offlineFailure(what: string): ServiceFailure {
    const status = this.currentStatus
    const why = aiwsT(status.kind === 'stopped' ? 'aiworkspace.core.replica.why.stopped' : status.kind === 'offline' && status.zoneUnreachable ? 'aiworkspace.core.replica.why.zoneUnreachable' : 'aiworkspace.core.replica.why.unreachable')
    return new ServiceFailure({ code: 'BACKEND_UNREACHABLE', detail: aiwsT('aiworkspace.core.replica.offlineFailure', { what, why }) })
  }

  async commit(operations: Operation[], options?: CommitOptions): Promise<CommitOutcome> {
    const key = options?.idempotencyKey ?? this.nextKey()
    const status = this.currentStatus
    if (status.kind === 'stopped') {
      return { status: 'rejected', code: status.code, retryable: false, detail: status.detail, errors: [{ code: status.code, detail: status.detail }], idempotency_key: key }
    }
    const request: CommitRequest = {
      protocol_version: PROTOCOL_VERSION,
      workspace_id: this.workspaceId,
      epoch: this.epoch,
      idempotency_key: key,
      session_id: this.sessionId,
      origin: options?.origin ?? 'human',
      ...(options?.undoGroup ? { undo_group: options.undoGroup } : {}),
      ...(options?.message ? { message: options.message } : {}),
      ...(options?.preconditions && options.preconditions.length > 0 ? { preconditions: options.preconditions } : {}),
      operations,
    }
    const outcome = await this.exclusive(async (): Promise<CommitOutcome | 'direct'> => {
      let local: LocalSaved | LocalRefused
      try {
        local = await this.replica.call('submit', request, options?.meta ?? (options?.label ? { label: options.label } : null))
      } catch (error) {
        if (!(error instanceof StorageFailure)) throw error
        this.noteStorage(error)
        return { status: 'storage_failed', idempotency_key: key, detail: describeStorageFailure(error) }
      }
      if (local.status === 'saved_locally') {
        // only now — the Worker answered after its transaction committed — is the edit saved on this device
        const saved = local as LocalSaved
        this.clearStorageIssue()
        this.adopt(saved.pending, [], [], saved)
        if (this.isLive() || this.currentStatus.kind === 'connecting') this.wake()
        return { status: 'saved_locally', idempotency_key: key, provisional_seq: saved.provisional_seq }
      }
      const refused = local as LocalRefused
      if (refused.code === 'LOCK_REQUIRED') {
        // design §2.11: a `lock_required` object is not edited through the replica. Online, the commit goes
        // straight to the backend (which checks this session's lock); unreachable, the object is read-only.
        if (this.isLive()) return 'direct'
        const detail = aiwsT('aiworkspace.core.replica.lockedReadOnly')
        return { status: 'rejected', code: 'LOCK_REQUIRED', retryable: true, detail, errors: [{ code: 'LOCK_REQUIRED', detail }], idempotency_key: key }
      }
      return { ...(refused as unknown as CommitResult), idempotency_key: key }
    })
    return outcome === 'direct' ? this.direct.commit(operations, options) : outcome
  }

  retryUnknown(idempotencyKey: string) { return this.direct.retryUnknown(idempotencyKey) }

  async prepare(operations: Operation[]): Promise<PrepareResult> {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.prepare'))
    return this.direct.prepare(operations)
  }

  undoCommit(commitId: string, options?: { mode?: 'all_or_nothing' | 'partial'; planDigest?: string }) {
    return this.direct.undoCommit(commitId, options)
  }

  private discardPending(key: string, force: boolean): Promise<{ operations: Operation[]; preconditions?: unknown[] } | null> {
    return this.exclusive(async () => {
      const result = await this.replica.call('discard', key, !force)
      this.clearStorageIssue()
      this.adopt(result.pending)
      const request = result.removed?.request
      return request ? { operations: request.operations, ...(request.preconditions?.length ? { preconditions: request.preconditions } : {}) } : null
    })
  }

  private async requeuePending(key: string) {
    await this.mark(key, 'queued', null)
    this.wake()
  }

  private exportLocal(): Promise<LocalExport> {
    return this.replica.call('exportLocal')
  }

  private async destroy() {
    this.closed = true
    this.wake()
    await this.replica.call('destroy')
    forgetPrepared(this.workspaceId)
  }

  // ---- needs the backend: say so when it is not there

  async lockAcquire(entityId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.lockAcquire'))
    return this.direct.lockAcquire(entityId)
  }
  lockRenew(lockIds: string[]) { return this.direct.lockRenew(lockIds) }
  lockRelease(lockIds: string[]) { return this.direct.lockRelease(lockIds) }
  lockBreak(entityId: string) { return this.direct.lockBreak(entityId) }
  /** Nobody is known to hold anything while the service cannot be asked. */
  async lockList() { return this.isLive() ? this.direct.lockList() : [] }

  /** A staged asset becomes known to the replica as it is to the service: the local plan of the Commit that names it
   * (a directory member, an asset reference) checks it as the service will. */
  private async noteAsset(asset: { object_id: string; media_type: string; size: number }) {
    await this.replica.call('noteAsset', { object_id: asset.object_id, media_type: asset.media_type, size: asset.size })
  }

  async uploadAsset(file: Blob, fileName?: string, control?: UploadControl) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.upload'))
    const asset = await this.direct.uploadAsset(file, fileName, control)
    await this.noteAsset(asset)
    return asset
  }

  async uploadIntoDirectory(entityId: string, name: string, file: File, control?: UploadControl) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.upload'))
    const done = await this.direct.uploadIntoDirectory(entityId, name, file, control)
    return done
  }
  /** Stills from the Zone: only while it is reachable (offline the originals in the replica stand in). */
  async serviceStill(target: { objectId: string } | { path: string }, edge: number) { return this.isLive() ? this.direct.serviceStill(target, edge) : null }
  outsider() { return this.direct.outsider() }
  async fetchMountedFile(path: string): Promise<Blob> {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.assetNotCached'))
    return this.direct.fetchMountedFile(path)
  }

  contentServer() { return this.direct.contentServer() }

  async uploadTransient(file: Blob, fileName: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.upload'))
    return this.direct.uploadTransient(file, fileName)
  }

  async importAssets(files: File[], folder: boolean, signal?: AbortSignal) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.upload'))
    const items = await this.direct.importAssets(files, folder, signal)
    const note = async (item: ImportedAsset): Promise<void> => {
      if (item.kind === 'file') await this.noteAsset(item)
      else for (const child of item.children) await note(child)
    }
    for (const item of items) await note(item)
    return items
  }

  call<T>(method: string, params: Record<string, unknown>): Promise<T> {
    return this.direct.call<T>(method, params)
  }

  async fetchAsset(objectId: string): Promise<Blob> {
    const cached = this.replica.dead === null ? await this.replica.call('getAsset', objectId).catch(() => null) : null
    if (cached) return new Blob([cached])
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.assetNotCached'))
    const blob = await this.direct.fetchAsset(objectId)
    if (blob.size <= ASSET_SIZE_CAP) void blob.arrayBuffer().then((bytes) => this.replica.call('putAsset', objectId, bytes)).catch(() => undefined)
    return blob
  }

  async procStart(program: string, params: Record<string, Json>): Promise<RunView> {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.procStart'))
    return this.direct.procStart(program, params)
  }
  async procGet(runId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.readRun'))
    return this.direct.procGet(runId)
  }
  async procCancel(runId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.cancelRun'))
    return this.direct.procCancel(runId)
  }

  // wish runs happen on the service: offline nothing is started, read or rolled back (许愿格 §14.2)
  async wishStart(program: 'wish.xllm@1', params: Record<string, Json>, idempotencyKey?: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    // the service must see what this device saved first: a run never works from an older wish
    if (this.offline.pending().some((row) => row.state === 'queued' || row.state === 'sending' || row.state === 'unknown')) throw new ServiceFailure({ code: 'PENDING_LOCAL_EDITS', retryable: true, detail: aiwsT('aiworkspace.core.replica.pendingLocalEdits') })
    return this.direct.wishStart(program, params, idempotencyKey)
  }
  async wishConfirmed(confirmToken: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.readRun'))
    return this.direct.wishConfirmed(confirmToken)
  }
  async wishGet(runId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.readRun'))
    return this.direct.wishGet(runId)
  }
  async delegatedMacro<M extends DelegatedMacroMethod>(method: M, params: Record<string, Json>) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    if (method === 'macro.prepare' && this.offline.pending().some((row) => row.state === 'queued' || row.state === 'sending' || row.state === 'unknown')) throw new ServiceFailure({ code: 'PENDING_LOCAL_EDITS', retryable: true, detail: aiwsT('aiworkspace.core.replica.pendingLocalEdits') })
    return this.direct.delegatedMacro(method, params)
  }
  async procRollback(runId: string, confirm?: boolean) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.wishcard.offline.rollback'))
    return this.direct.procRollback(runId, confirm)
  }
  async wishList(wishId: string, limit?: number) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.listRuns'))
    return this.direct.wishList(wishId, limit)
  }
  // the executor protocol of a local run (T3-4): the browser speaks to the service for the run it executes
  async submissionStatus(epoch: string, idempotencyKey: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.readRun'))
    return this.direct.submissionStatus(epoch, idempotencyKey)
  }
  async procClaim(runId: string, claimToken: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procClaim(runId, claimToken)
  }
  async procHeartbeat(runId: string, attempt: number, progress?: Json) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procHeartbeat(runId, attempt, progress)
  }
  async procReport(runId: string, attempt: number, body: Record<string, Json>) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procReport(runId, attempt, body)
  }
  async procTool(runId: string, attempt: number, name: string, args: Json) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procTool(runId, attempt, name, args)
  }
  async procProgram(runId: string, attempt: number, body: { source: string; results: Json | null; log: string; files: Json }) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procProgram(runId, attempt, body)
  }
  async procFiles(runId: string, attempt: number) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    return this.direct.procFiles(runId, attempt)
  }
  async importObject(objId: string, aspect?: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.core.replica.offline.wishStart'))
    const asset = await this.direct.importObject(objId, aspect)
    await this.noteAsset(asset)
    if (asset.original) await this.noteAsset(asset.original)
    return asset
  }
  // presence and the work log (UI 框架 PRD K2, K3): the service's, never queued
  async presenceHeartbeat(surfaceId: string | null, name?: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.activity.offline.presence'))
    return this.direct.presenceHeartbeat(surfaceId, name)
  }
  async presenceLeave() {
    if (!this.isLive()) return
    return this.direct.presenceLeave()
  }
  async presenceList() {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.activity.offline.presence'))
    return this.direct.presenceList()
  }
  async mapLocations(entityId: string) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.activity.offline.presence'))
    return this.direct.mapLocations(entityId)
  }
  async setMapLocation(...args: Parameters<WorkspaceSession['setMapLocation']>) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.activity.offline.presence'))
    return this.direct.setMapLocation(...args)
  }
  async workLog(params?: Parameters<WorkspaceSession['workLog']>[0]) {
    if (!this.isLive()) throw this.offlineFailure(aiwsT('aiworkspace.activity.offline.workLog'))
    return this.direct.workLog(params)
  }

  revoke() { this.stop('PERMISSION_DENIED') }

  close() {
    if (this.disposed) return
    this.disposed = true
    this.closed = true
    window.removeEventListener('online', this.onOnline)
    this.offDeath()
    this.wake()
    this.statusListeners.clear()
    this.changeListeners.clear()
    this.submissionListeners.clear()
    this.aclListeners.clear()
    this.seqWaiters.splice(0).forEach((waiter) => waiter.resolve())
    // the lock is released only after the database is closed: the next holder must find the files free
    this.released = this.serial.then(() => this.replica.close()).catch(() => undefined).then(() => this.lock.release())
  }

  whenClosed() { return this.released }
}
