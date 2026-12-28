import { ChevronUp, Paperclip } from 'lucide-react'
import { useCallback, useId, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { ResolvedMedia } from '../datamodel/types'
import { AttachmentFolder, ObjectAttachment } from './ObjectAttachment'

const TILE_WIDTH = 80
const COVER_WIDTH = 64
const GAP = 8

const filename = (part: ResolvedMedia) => part.alt || part.file?.name || part.object

export function AttachmentGallery({ items }: { items: ResolvedMedia[] }) {
  const { t } = useI18n()
  const gridId = useId()
  const [columns, setColumns] = useState(1)
  const [expanded, setExpanded] = useState(false)
  const [openFolder, setOpenFolder] = useState<number | null>(null)

  const measureGrid = useCallback((grid: HTMLUListElement | null) => {
    if (!grid) return
    const measure = (width: number) => {
      const minimum = width >= 2 * COVER_WIDTH + GAP ? 2 : 1
      setColumns(Math.max(minimum, Math.floor((width + GAP) / (TILE_WIDTH + GAP))))
    }
    measure(grid.getBoundingClientRect().width)
    const observer = new ResizeObserver(([entry]) => measure(entry.contentRect.width))
    observer.observe(grid)
    return () => observer.disconnect()
  }, [])

  if (!items.length) return null
  const overflow = items.length > columns
  const collapsedCount = overflow ? columns - 1 : items.length
  const visibleCount = expanded ? items.length : collapsedCount
  const current = openFolder !== null && openFolder < visibleCount ? items[openFolder] : undefined
  const label = items.length === 1 ? t('homestation.attachment.countOne', '1 attachment') : t('homestation.attachment.count', '{{n}} attachments', { n: items.length })
  const toggleLabel = expanded ? t('homestation.attachment.collapse', 'Show fewer attachments') : t('homestation.attachment.more', 'Show {{n}} more attachments', { n: items.length - collapsedCount })

  return (
    <section className="mt-3 min-w-0" data-testid="hs-attachment-gallery">
      <div className="mb-1.5 flex items-center gap-1.5 text-[12px] leading-[18px]" style={{ color: 'var(--cp-muted)' }}>
        <Paperclip size={13} aria-hidden="true" />{label}
      </div>
      <ul id={gridId} ref={measureGrid} aria-label={label} data-testid="hs-attachment-grid" className="grid items-start"
        style={{ gridTemplateColumns: `repeat(${Math.min(columns, items.length)}, minmax(0, ${TILE_WIDTH}px))`, gap: GAP }}>
        {items.slice(0, visibleCount).map((part, index) => (
          <li key={`${index}-${part.object}`} className="min-w-0">
            <ObjectAttachment objId={part.object} name={filename(part)} file={part.file}
              expanded={openFolder === index} onToggleFolder={() => setOpenFolder(openFolder === index ? null : index)} />
          </li>
        ))}
        {overflow && (
          <li key="disclosure" className={expanded ? 'col-span-full' : 'flex justify-center'}>
            <button type="button" aria-expanded={expanded} aria-controls={gridId} aria-label={toggleLabel} title={toggleLabel}
              data-testid={expanded ? 'hs-attachment-collapse' : 'hs-attachment-more'}
              className={expanded
                ? 'hs-link inline-flex min-h-8 items-center gap-1 text-[13px]'
                : 'flex aspect-square w-16 max-w-full items-center justify-center rounded-xl bg-[var(--hs-chip-bg)] text-[17px] font-medium tabular-nums text-[var(--hs-text-2)] hover:bg-[var(--hs-press-bg)]'}
              onClick={event => {
                setExpanded(!expanded)
                if (expanded && openFolder !== null && openFolder >= collapsedCount) setOpenFolder(null)
                if (!expanded && event.detail === 0) {
                  const grid = event.currentTarget.closest('ul')
                  requestAnimationFrame(() => grid?.children[collapsedCount]?.querySelector('button')?.focus())
                }
              }}>
              {expanded ? <><ChevronUp size={14} aria-hidden="true" />{toggleLabel}</> : `+${items.length - collapsedCount}`}
            </button>
          </li>
        )}
      </ul>
      {current && <AttachmentFolder key={`${openFolder}-${current.object}`} objId={current.object} name={filename(current)} />}
    </section>
  )
}
