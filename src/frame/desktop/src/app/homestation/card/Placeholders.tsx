import clsx from 'clsx'
import { Globe, Play } from 'lucide-react'
import type { CSSProperties } from 'react'
import { useI18n } from '../../../i18n/provider'
import { fileIcon } from '../../filebrowser/fileDisplay'
import { formatDuration } from '../datamodel/format'
import type { ResolvedMedia } from '../datamodel/types'

/*
 * Covers drawn at display time for objects that carry none (F4). They are never written into the
 * object: a cover is part of the object's ID and only the publisher can add one, with a new version.
 */

export const ON_MEDIA = 'rgba(0,0,0,0.6)'

function hostOf(url: string | undefined) {
  if (!url) return ''
  try {
    return new URL(url).hostname.replace(/^www\./, '')
  } catch {
    return url
  }
}

export function PlayMark({ size = 56 }: { size?: number }) {
  return (
    <span className="flex items-center justify-center rounded-full" style={{ width: size, height: size, background: ON_MEDIA, color: 'white' }} aria-hidden="true">
      <Play size={Math.round(size * 0.4)} fill="white" />
    </span>
  )
}

/** Link or work: the site's name and the title, as type. */
export function LinkPlaceholder({ url, title, compact = false }: { url?: string; title?: string; compact?: boolean }) {
  const host = hostOf(url)
  return (
    <span className={clsx('hs-cover-fallback is-text', compact && 'is-compact')} data-testid="hs-cover-placeholder" data-kind="link">
      <span className="hs-cover-site"><Globe size={14} aria-hidden="true" /><span className="truncate">{host}</span></span>
      {title && !compact ? <span className="hs-cover-title line-clamp-4">{title}</span> : null}
    </span>
  )
}

/** Voice note: a waveform and the length. */
export function AudioPlaceholder({ durationMs }: { durationMs?: number }) {
  return (
    <span className="hs-cover-fallback is-audio" data-testid="hs-cover-placeholder" data-kind="audio">
      <span className="flex h-10 w-full items-center justify-center gap-[3px]" aria-hidden="true">
        {Array.from({ length: 24 }, (_, index) => <span key={index} className="w-[3px] rounded-full" style={{ height: `${20 + ((index * 37) % 70)}%`, background: 'var(--hs-line-strong)' }} />)}
      </span>
      {durationMs ? <span className="text-[13px] tabular-nums" style={{ color: 'var(--cp-muted)' }}>{formatDuration(durationMs)}</span> : null}
    </span>
  )
}

/** Files or a folder: the first item's type icon, the first names and how many there are. */
export function FilesPlaceholder({ items }: { items: ResolvedMedia[] }) {
  const { t } = useI18n()
  const first = items[0]
  const nameOf = (part: ResolvedMedia) => part.alt || part.file?.name || part.object
  const kind = first?.object.startsWith('cydir:') ? 'folder' : 'other'
  return (
    <span className="hs-cover-fallback is-files" data-testid="hs-cover-placeholder" data-kind="files">
      <span style={{ color: 'var(--hs-text-2)' }}>{first ? fileIcon({ kind, name: nameOf(first), mime: first.file?.mime }, 28) : null}</span>
      <span className="flex w-full min-w-0 flex-col items-center">
        {items.slice(0, 3).map((part, index) => <span key={`${index}-${part.object}`} className="w-full truncate text-center text-[12px] leading-[18px]" style={{ color: 'var(--hs-text-2)' }}>{nameOf(part)}</span>)}
      </span>
      <span className="text-[12px] tabular-nums" style={{ color: 'var(--cp-muted)' }}>
        {items.length === 1 ? t('homestation.attachment.countOne', '1 attachment') : t('homestation.attachment.count', '{{n}} attachments', { n: items.length })}
      </span>
    </span>
  )
}

/** A long read without a cover: its title set as the cover. */
export function TitleCard({ title, className, style }: { title: string; className?: string; style?: CSSProperties }) {
  return (
    <span className={clsx('hs-cover-fallback is-title', className)} style={style} data-testid="hs-cover-placeholder" data-kind="article">
      <span className="hs-cover-title line-clamp-4">{title}</span>
    </span>
  )
}
