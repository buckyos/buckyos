import clsx from 'clsx'
import { Star } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { RATING_MAX, retryOwnRating, setOwnRating, useOwnRating } from './data/ratings'
import type { Rating } from './data/ratings'
import type { FileEntry } from './types'

const STARS = Array.from({ length: RATING_MAX }, (_, index) => (index + 1) as Rating)

/**
 * The caller's own rating in Details: a 0 button and five stars, and Clear to
 * go back to not rated. Not shown where ratings are not available.
 */
export function FileRatingControl({ entry, className }: { entry: FileEntry; className?: string }) {
  const { t } = useI18n()
  const rating = useOwnRating(entry, { fresh: true })
  const [failed, setFailed] = useState(false)
  if (rating.state === 'unavailable') return null
  const label = t('filebrowser.rating.label', 'Your rating')
  if (rating.state === 'error') {
    return (
      <div className={clsx('flex items-center gap-2 text-[12px] leading-[18px]', className)} data-testid="file-rating">
        <span className="text-[color:var(--files-warning-ink)]">{t('filebrowser.rating.loadFailed', 'Could not load your rating')}</span>
        <button type="button" className="text-[color:var(--files-link)] hover:underline" onClick={() => retryOwnRating(entry)}>{t('common.retry', 'Retry')}</button>
      </div>
    )
  }
  const value = rating.state === 'ready' ? rating.value : null
  const loading = rating.state === 'loading'
  const choose = (next: Rating | null) => {
    setFailed(false)
    void setOwnRating(entry, next).catch(() => setFailed(true))
  }
  const option = (count: number) => t('filebrowser.rating.option', '{{count}} of 5', { count })
  return (
    <div className={className} data-testid="file-rating">
      <div role="group" aria-label={label} aria-busy={loading || undefined} className="flex flex-wrap items-center gap-x-1 gap-y-1">
        <button
          type="button"
          disabled={loading}
          aria-label={option(0)}
          title={option(0)}
          aria-pressed={value === 0}
          onClick={() => choose(0)}
          className={clsx(
            'flex h-9 min-w-9 items-center justify-center rounded-full px-2 text-[13px] font-medium tabular-nums disabled:opacity-40',
            value === 0
              ? 'bg-[color:var(--files-primary)] text-[color:var(--files-on-primary)]'
              : 'text-[color:var(--cp-muted)] hover:bg-[color:var(--files-pressed)]',
          )}
        >
          0
        </button>
        {STARS.map((count) => {
          const lit = value !== null && value >= count
          return (
            <button
              key={count}
              type="button"
              disabled={loading}
              aria-label={option(count)}
              title={option(count)}
              aria-pressed={value === count}
              onClick={() => choose(count)}
              className="flex h-9 w-9 items-center justify-center rounded-full hover:bg-[color:var(--files-pressed)] disabled:opacity-40"
            >
              <Star
                size={18}
                strokeWidth={1.75}
                className={lit ? 'fill-[color:var(--files-rating)] text-[color:var(--files-rating)]' : 'text-[color:var(--cp-muted)]'}
              />
            </button>
          )
        })}
        {value === null ? (
          <span className="ml-1 text-[13px] text-[color:var(--cp-muted)]">{loading ? '' : t('filebrowser.rating.notRated', 'Not rated')}</span>
        ) : (
          <button type="button" className="ml-1 min-h-9 px-1 text-[13px] text-[color:var(--files-link)] hover:underline" onClick={() => choose(null)}>
            {t('filebrowser.rating.clear', 'Clear')}
          </button>
        )}
      </div>
      {failed ? (
        <p role="alert" className="mt-1 px-1 text-[12px] leading-[18px] text-[color:var(--files-warning-ink)]">
          {t('filebrowser.rating.saveFailed', 'Could not save your rating. Try again.')}
        </p>
      ) : null}
    </div>
  )
}

/** A small mark of the caller's own rating of a photo in lists and grids; nothing when not rated. */
export function FileRatingBadge({ entry, className }: { entry: FileEntry; className?: string }) {
  const { t } = useI18n()
  const rating = useOwnRating(entry.kind === 'image' ? entry : null)
  if (rating.state !== 'ready' || rating.value === null) return null
  const label = t('filebrowser.rating.badge', 'Your rating: {{count}} of 5', { count: rating.value })
  return (
    <span
      data-testid="file-rating-badge"
      title={label}
      aria-label={label}
      className={clsx('inline-flex shrink-0 items-center gap-0.5 text-[12px] tabular-nums text-[color:var(--cp-muted)]', className)}
    >
      <Star size={11} strokeWidth={1.75} aria-hidden className="fill-[color:var(--files-rating)] text-[color:var(--files-rating)]" />
      {rating.value}
    </span>
  )
}
