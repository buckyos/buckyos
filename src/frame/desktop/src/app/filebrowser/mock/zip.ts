/**
 * Mock ZIP downloads: counts the fixtures below the selection and "packs" them into an empty archive.
 *
 * - Entries whose name starts with `denied-`, and broken links, are left out and listed.
 * - `?fbZip=large` puts every selection over the limit; `?fbZip=none` is a server that packs no ZIPs.
 */

import type { FileEntry } from '../types'
import { mockDelay } from '../data/mockReader'
import { registerZipSource, type DownloadIssue, type ZipState } from '../data/downloads'
import { mockEntriesAtPath } from './data'

const mode = (() => {
  try {
    return new URLSearchParams(window.location.search).get('fbZip') ?? ''
  } catch {
    return ''
  }
})()

const EMPTY_ZIP = 'data:application/zip;base64,UEsFBgAAAAAAAAAAAAAAAAAAAAAAAA=='
const STEPS = 8
const LIMIT = mode === 'large' ? { maxItems: 1, maxBytes: 1024 } : { maxItems: 10_000, maxBytes: 2 * 1024 ** 3 }

interface Job { name: string; items: number; bytes: number; omitted: DownloadIssue[]; step: number }
const jobs = new Map<string, Job>()

function count(entry: FileEntry, path: string, job: Job) {
  if (entry.link?.broken || entry.name.startsWith('denied-')) {
    job.omitted.push({ path, reason: entry.link?.broken ? 'broken_link' : 'denied' })
    return
  }
  job.items += 1
  job.bytes += entry.sizeBytes ?? 0
  if (entry.kind === 'folder') mockEntriesAtPath(entry.path)?.forEach((child) => count(child, `${path}/${child.name}`, job))
}

export function registerMockZipSource() {
  if (mode === 'none') return
  registerZipSource({
    async start(entries, name) {
      await mockDelay(50, 120)
      const job: Job = { name: `${name}.zip`, items: 0, bytes: 0, omitted: [], step: 0 }
      entries.forEach((entry) => count(entry, entry.name, job))
      const id = crypto.randomUUID()
      jobs.set(id, job)
      return id
    },
    async state(id): Promise<ZipState> {
      const job = jobs.get(id)
      if (!job) throw new Error('No such ZIP')
      job.step += 1
      const base = { name: job.name, items: job.items, bytes: job.bytes, doneItems: 0, doneBytes: 0, omitted: [] }
      if (job.step < 2) return { ...base, phase: 'counting' }
      if (job.items > LIMIT.maxItems || job.bytes > LIMIT.maxBytes) return { ...base, phase: 'failed', tooLarge: { items: job.items, bytes: job.bytes, ...LIMIT, partial: false } }
      if (job.step < STEPS) return { ...base, phase: 'packing', doneItems: Math.floor(job.items * job.step / STEPS), doneBytes: Math.floor(job.bytes * job.step / STEPS) }
      return { ...base, phase: 'ready', doneItems: job.items, doneBytes: job.bytes, omitted: job.omitted, url: EMPTY_ZIP, expiresAt: Math.floor(Date.now() / 1000) + 3600 }
    },
    async cancel(id) { jobs.delete(id) },
  })
}
