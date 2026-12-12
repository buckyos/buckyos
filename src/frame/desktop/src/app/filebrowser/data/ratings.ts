/**
 * The signed-in user's own rating (0–5) of a file: nfs-server `rating.get` /
 * `rating.set` on the file's content, so a photo rated in an AI workspace
 * shows the same rating here. Not rated is `null` and shows as not rated.
 *
 * Rows ask for their rating as they render; the asks are batched into one
 * `get` and kept per path, size and modification time, so a file whose
 * content changed asks again. Without a source (an older nfs-server) every
 * file is `unavailable` and Files shows no rating.
 */

import { useEffect, useSyncExternalStore } from 'react'
import type { FileEntry } from '../types'
import { archiveSplit } from './urls'

export type Rating = 0 | 1 | 2 | 3 | 4 | 5
export const RATING_MAX = 5

export interface RatingSource {
  /** The caller's own rating of each path (null: not rated); a path that cannot be rated is left out. */
  get(paths: string[]): Promise<Map<string, Rating | null>>
  /** Sets, or with null clears, the caller's own rating; resolves to what is stored now. */
  set(path: string, value: Rating | null): Promise<Rating | null>
}

export type OwnRating =
  | { state: 'loading' }
  | { state: 'unavailable' }
  | { state: 'error' }
  | { state: 'ready'; value: Rating | null }

type Known = Rating | null | 'unavailable' | 'error'

const BATCH = 100
let source: RatingSource | null = null
const known = new Map<string, Known>()
const pathOf = new Map<string, string>()
const inFlight = new Set<string>()
const queue: string[] = []
let timer: ReturnType<typeof setTimeout> | null = null
const listeners = new Set<() => void>()
/** Writes in progress per file: the last one wins on screen, a fetched value does not overwrite them. */
const writing = new Set<string>()
const latest = new Map<string, number>()
const saved = new Map<string, Known | undefined>()
const chain = new Map<string, Promise<unknown>>()
let writeSeq = 0

function notify() {
  for (const listener of listeners) listener()
}

function subscribe(listener: () => void) {
  listeners.add(listener)
  return () => {
    listeners.delete(listener)
  }
}

export function registerRatingSource(next: RatingSource): () => void {
  source = next
  known.clear()
  notify()
  return () => {
    if (source !== next) return
    source = null
    known.clear()
    notify()
  }
}

/** A file of the Zone (not a folder, not inside an archive, not on the computer). */
export function ratable(entry: FileEntry): boolean {
  return entry.kind !== 'folder' && !entry.mount && !entry.link?.broken && entry.path.startsWith('/') && !archiveSplit(entry.path)
}

function keyOf(entry: FileEntry): string {
  return `${entry.path}\n${entry.sizeBytes ?? ''}\n${entry.modifiedAt}`
}

async function flush() {
  timer = null
  const batch = queue.splice(0, BATCH)
  if (queue.length) timer = setTimeout(() => void flush(), 0)
  const from = source
  if (!from || batch.length === 0) return
  const got = await from.get(batch.map((key) => pathOf.get(key)!)).catch(() => null)
  for (const key of batch) inFlight.delete(key)
  if (from !== source) return
  for (const key of batch) {
    const path = pathOf.get(key)!
    if (writing.has(key)) continue
    if (!got) {
      if (!known.has(key)) known.set(key, 'error')
    } else known.set(key, got.has(path) ? got.get(path)! : 'unavailable')
  }
  notify()
}

function request(key: string, path: string, again = false) {
  if (!source || inFlight.has(key) || (known.has(key) && !again)) return
  inFlight.add(key)
  pathOf.set(key, path)
  queue.push(key)
  timer ??= setTimeout(() => void flush(), 30)
}

/**
 * The caller's own rating of `entry`, shared by every view of the same file.
 * Lists ask once; `fresh` (Details) asks again when shown, keeping what is
 * known on screen meanwhile, since the rating may have changed elsewhere.
 */
export function useOwnRating(entry: FileEntry | null, opts?: { fresh?: boolean }): OwnRating {
  const usable = entry && ratable(entry) ? entry : null
  const key = usable ? keyOf(usable) : null
  const path = usable?.path ?? null
  const fresh = opts?.fresh ?? false
  const value = useSyncExternalStore(subscribe, () => (key && source ? known.get(key) : 'unavailable'))
  useEffect(() => {
    if (key && path) request(key, path, fresh)
  }, [key, path, fresh])
  if (value === undefined) return { state: 'loading' }
  if (value === 'unavailable') return { state: 'unavailable' }
  if (value === 'error') return { state: 'error' }
  return { state: 'ready', value }
}

/** Asks for a rating that could not be read again. */
export function retryOwnRating(entry: FileEntry) {
  const key = keyOf(entry)
  known.delete(key)
  notify()
  request(key, entry.path)
}

/**
 * Sets (or with null clears) the caller's own rating. Every view shows it at
 * once; changes to one file go out one after another, and a failure puts back
 * what the server last said.
 */
export async function setOwnRating(entry: FileEntry, value: Rating | null): Promise<void> {
  const from = source
  if (!from) throw new Error('ratings are not available')
  const key = keyOf(entry)
  const mine = (writeSeq += 1)
  latest.set(key, mine)
  if (!writing.has(key)) saved.set(key, known.get(key))
  writing.add(key)
  pathOf.set(key, entry.path)
  known.set(key, value)
  notify()
  const run = (chain.get(key) ?? Promise.resolve()).catch(() => undefined).then(() => from.set(entry.path, value))
  chain.set(key, run)
  try {
    const stored = await run
    saved.set(key, stored)
    if (latest.get(key) === mine) known.set(key, stored)
  } catch (err) {
    if (latest.get(key) === mine) {
      const back = saved.get(key)
      if (back === undefined) known.delete(key)
      else known.set(key, back)
    }
    throw err
  } finally {
    if (latest.get(key) === mine) {
      writing.delete(key)
      chain.delete(key)
    }
    notify()
  }
}
