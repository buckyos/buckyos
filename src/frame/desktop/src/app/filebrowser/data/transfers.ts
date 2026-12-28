/**
 * Upload/transfer progress model (UI_DATAMODEL.md §4.7).
 *
 * The store owns the task list and its observable lifecycle
 * (queued → hashing → probing → uploading → committing → success, plus
 * error/cancelled); a pluggable executor performs the actual work — the mock
 * executor simulates stages, the real one imports named objects and commits them to NFSP destinations.
 * Browser `File` objects are stashed out-of-band by `localId` and never enter
 * shared state.
 */

import type { FileEntry, LocationUrl } from '../types'
import type { TransferStatus, TransferTask, UiError } from './state'
import { toUiError } from './state'
import type { RenamedName, UploadCandidateInput } from './schemas'
import { uploadCandidateSchema } from './schemas'
import type { ndm } from 'buckyos'

export interface TransferControls {
  signal: AbortSignal
  /** Executors poll this between stages and abort with CancelledError. */
  isCancelled(): boolean
  setStatus(status: Exclude<TransferStatus, 'success' | 'error' | 'cancelled' | 'skipped'>): void
  setProgress(bytesSent: number): void
  reportRenamed(renamed: RenamedName[]): void
}

export interface TransferExecutor {
  release?(localId: string): void
  /** Resolves with the committed entry once the destination exposes it. */
  run(task: TransferTask, controls: TransferControls): Promise<FileEntry>
}

export class TransferCancelledError extends Error {
  constructor() {
    super('transfer cancelled')
  }
}

let executor: TransferExecutor | null = null

export function registerTransferExecutor(next: TransferExecutor): () => void {
  executor = next
  return () => {
    if (executor === next) executor = null
  }
}

// ─── Out-of-band File stash (§3: never serialized into shared state) ───

const localFiles = new Map<string, File>()
export type LocalUpload = { kind: 'file'; file: File } | { kind: 'folder'; files: File[] } | { kind: 'tree'; tree: ndm.ImportDirectoryEntry }
const localInputs = new Map<string, LocalUpload>()
const abortControllers = new Map<string, AbortController>()

export function stashLocalInput(localId: string, input: LocalUpload) {
  localInputs.set(localId, input)
}

export function takeLocalInput(localId: string): LocalUpload | undefined {
  return localInputs.get(localId) ?? (localFiles.has(localId) ? { kind: 'file', file: localFiles.get(localId)! } : undefined)
}

export function stashLocalFile(localId: string, file: File) {
  localFiles.set(localId, file)
}

export function takeLocalFile(localId: string): File | undefined {
  return localFiles.get(localId)
}

// ─── Store ───

export interface RejectedUpload {
  name: string
  /** i18n message keys from uploadCandidateSchema. */
  messageKeys: string[]
}

const tasks: TransferTask[] = []
const listeners = new Set<() => void>()
const cancelRequested = new Set<string>()
const retryHandlers = new Map<string, () => void>()
let snapshotVersion = 0
let taskCounter = 0

const RUNNING_STATUSES: ReadonlySet<TransferStatus> = new Set(['queued', 'hashing', 'probing', 'uploading', 'committing'])

export function isTransferRunning(status: TransferStatus): boolean {
  return RUNNING_STATUSES.has(status)
}

// Throughput for the status-bar readout: cumulative bytes moved, sampled on
// every progress report. Samples reset whenever the queue drains, so idle
// time never dilutes the next transfer's speed.
const SPEED_WINDOW_MS = 3000
let bytesMoved = 0
let samples: { at: number; bytes: number }[] = []

function sample() {
  const now = Date.now()
  samples.push({ at: now, bytes: bytesMoved })
  // Keep exactly one sample at or before the window start as the baseline.
  while (samples.length > 2 && samples[1].at <= now - SPEED_WINDOW_MS) samples.shift()
}

function speedAt(now: number): number | null {
  if (!samples.length) return null
  const windowStart = now - SPEED_WINDOW_MS
  let base = samples[0]
  for (const point of samples) {
    if (point.at > windowStart) break
    base = point
  }
  const elapsed = now - Math.max(base.at, windowStart)
  if (elapsed < 1000) return null
  return ((bytesMoved - base.bytes) * 1000) / elapsed
}

export interface TransferSummary {
  /** Queued or in flight. */
  active: number
  failed: number
  /** Bytes over the active tasks only. */
  bytesSent: number
  totalBytes: number
  /** Average over the last few seconds; null until there is enough to measure. */
  bytesPerSecond: number | null
}

/**
 * Limit simultaneous imports; additional tasks wait in `queued` state.
 */
const MAX_RUNNING = 3
let running = 0
const waiting: TransferTask[] = []

function startTask(task: TransferTask) {
  if (running < MAX_RUNNING) runTask(task)
  else waiting.push(task)
}

function pump() {
  while (running < MAX_RUNNING) {
    const next = waiting.shift()
    if (!next) return
    if (next.status === 'queued') runTask(next)
  }
}

function emit() {
  snapshotVersion += 1
  for (const listener of listeners) listener()
}

function taskById(id: string): TransferTask | undefined {
  return tasks.find((task) => task.id === id)
}

function runTask(task: TransferTask) {
  if (!executor) {
    task.status = 'error'
    task.error = {
      code: 'UNSUPPORTED',
      messageKey: 'filebrowser.transfer.noExecutor',
      fallback: 'Uploads are not available',
      retryable: false,
    }
    emit()
    return
  }
  cancelRequested.delete(task.id)
  const controller = new AbortController()
  abortControllers.set(task.id, controller)
  if (running === 0) {
    samples = []
    sample()
  }
  running += 1
  const settle = () => {
    abortControllers.delete(task.id)
    running -= 1
    if (running === 0) samples = []
    emit()
    pump()
  }
  const controls: TransferControls = {
    signal: controller.signal,
    isCancelled: () => cancelRequested.has(task.id),
    setStatus: (status) => {
      task.status = status
      emit()
    },
    setProgress: (bytesSent) => {
      const next = Math.min(bytesSent, task.totalBytes)
      if (next > task.bytesSent) {
        bytesMoved += next - task.bytesSent
        sample()
      }
      task.bytesSent = next
      emit()
    },
    reportRenamed: (renamed) => {
      task.renamed = renamed.length ? renamed : undefined
      emit()
    },
  }
  executor
    .run(task, controls)
    .then((entry) => {
      task.status = 'success'
      task.bytesSent = task.totalBytes
      task.committedAt = new Date().toISOString()
      task.committedEntry = entry
      task.error = null
      localFiles.delete(task.candidate.localId)
      localInputs.delete(task.candidate.localId)
      retryHandlers.delete(task.id)
      cancelRequested.delete(task.id)
      settle()
    })
    .catch((err: unknown) => {
      if (err instanceof TransferCancelledError || cancelRequested.has(task.id)) {
        task.status = 'cancelled'
        task.error = null
      } else {
        task.status = 'error'
        task.error = toUiError(err)
      }
      settle()
    })
}

export const transferStore = {
  subscribe(listener: () => void): () => void {
    listeners.add(listener)
    return () => listeners.delete(listener)
  },

  snapshot(): number {
    return snapshotVersion
  },

  tasks(): readonly TransferTask[] {
    return tasks
  },

  /** Grows with every new task — lets a hidden panel reappear for new work. */
  lastTaskSeq(): number {
    return taskCounter
  },

  summary(now = Date.now()): TransferSummary {
    let active = 0
    let failed = 0
    let bytesSent = 0
    let totalBytes = 0
    for (const task of tasks) {
      if (task.status === 'error') failed += 1
      else if (RUNNING_STATUSES.has(task.status)) {
        active += 1
        bytesSent += task.bytesSent
        totalBytes += task.totalBytes
      }
    }
    return { active, failed, bytesSent, totalBytes, bytesPerSecond: active ? speedAt(now) : null }
  },

  recordOutcome(targetUrl: LocationUrl, candidate: UploadCandidateInput, status: 'error' | 'cancelled' | 'skipped', error: UiError | null = null, retry?: () => void) {
    const task: TransferTask = { id: `transfer-${++taskCounter}`, targetUrl, candidate, status, bytesSent: 0, totalBytes: candidate.sizeBytes, error }
    tasks.push(task)
    if (retry) retryHandlers.set(task.id, retry)
    emit()
  },

  /**
   * Validate candidates and start accepted ones. Invalid candidates come back
   * with their schema message keys so the caller can surface them.
   */
  enqueue(
    targetUrl: LocationUrl,
    candidates: UploadCandidateInput[],
    onRetry?: () => void,
  ): { accepted: TransferTask[]; rejected: RejectedUpload[] } {
    const accepted: TransferTask[] = []
    const rejected: RejectedUpload[] = []
    for (const raw of candidates) {
      const parsed = uploadCandidateSchema.safeParse(raw)
      if (!parsed.success) {
        localFiles.delete(raw.localId)
        localInputs.delete(raw.localId)
        rejected.push({
          name: raw.name || raw.localId,
          messageKeys: parsed.error.issues.map((issue) => issue.message),
        })
        continue
      }
      taskCounter += 1
      const task: TransferTask = {
        id: `transfer-${taskCounter}`,
        targetUrl,
        candidate: parsed.data,
        status: 'queued',
        bytesSent: 0,
        totalBytes: parsed.data.sizeBytes,
        error: null,
      }
      tasks.push(task)
      if (onRetry) retryHandlers.set(task.id, onRetry)
      accepted.push(task)
    }
    if (accepted.length) emit()
    for (const task of accepted) startTask(task)
    return { accepted, rejected }
  },

  cancel(id: string) {
    const task = taskById(id)
    if (!task) return
    if (task.status === 'success' || task.status === 'error' || task.status === 'cancelled' || task.status === 'skipped') {
      return
    }
    const waitingIndex = waiting.indexOf(task)
    if (waitingIndex !== -1) {
      // Not started yet: settle immediately instead of waiting for a slot.
      waiting.splice(waitingIndex, 1)
      task.status = 'cancelled'
      task.error = null
      emit()
      return
    }
    // The executor notices at its next stage boundary and settles the task.
    cancelRequested.add(id)
    abortControllers.get(id)?.abort()
  },

  retry(id: string) {
    const task = taskById(id)
    if (!task || (task.status !== 'error' && task.status !== 'cancelled')) return
    const handler = retryHandlers.get(id)
    if (handler) {
      this.dismiss(id)
      handler()
      return
    }
    task.status = 'queued'
    task.bytesSent = 0
    task.error = null
    emit()
    startTask(task)
  },

  dismiss(id: string) {
    const index = tasks.findIndex((task) => task.id === id)
    if (index === -1) return
    const task = tasks[index]
    if (task.status !== 'success' && task.status !== 'error' && task.status !== 'cancelled' && task.status !== 'skipped') {
      return
    }
    localFiles.delete(task.candidate.localId)
    localInputs.delete(task.candidate.localId)
    executor?.release?.(task.candidate.localId)
    retryHandlers.delete(id)
    cancelRequested.delete(id)
    tasks.splice(index, 1)
    emit()
  },
}
