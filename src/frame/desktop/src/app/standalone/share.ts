/* ── Content another App shared with this page through the BuckyOS client ── */

import { ShareError, type ShareItem, type ShareRequest } from 'buckyos/content'
import { useSyncExternalStore } from 'react'
import { standaloneFrame } from './frame'

type Translate = (key: string, fallback?: string, params?: Record<string, string | number>) => string

export function useReceivedShare(): ShareRequest | null {
  return useSyncExternalStore(standaloneFrame.subscribe, standaloneFrame.getShare)
}

export const sharedItemText = (item: ShareItem): string => {
  if (item.kind === 'file') return ''
  if (item.kind === 'text') return item.text
  return [item.title && !item.text?.includes(item.title) ? item.title : '', item.text ?? '', item.url].filter(Boolean).join('\n')
}

/** Its texts and links as one text; empty for files alone. */
export const shareText = (share: ShareRequest): string => share.items.map(sharedItemText).filter(Boolean).join('\n\n')

/** One after another: each is a whole file in memory while it is read. */
export async function readShareFiles(share: ShareRequest): Promise<File[]> {
  const files: File[] = []
  for (const item of share.items) if (item.kind === 'file') files.push(await item.read())
  return files
}

/** What the share is, in one line. */
export function shareSummary(t: Translate, share: ShareRequest): string {
  const files = share.items.filter((item) => item.kind === 'file')
  if (files.length > 1) return t('share.received.files', '{{count}} files', { count: files.length })
  if (files.length === 1) return files[0].name
  const item = share.items[0]
  return item.kind === 'link' ? item.title ?? item.url : shareText(share).slice(0, 200)
}

/** Why its files could not be read; null when `error` is about something else. */
export function shareErrorText(t: Translate, error: unknown): string | null {
  if (!(error instanceof ShareError)) return null
  return error.code === 'expired'
    ? t('share.received.expired', 'This share has ended. Share it again from the other app.')
    : t('share.received.readFailed', 'The shared files could not be read. Share them again from the other app.')
}
