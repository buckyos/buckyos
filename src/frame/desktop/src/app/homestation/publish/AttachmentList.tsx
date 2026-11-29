/* The attachments of a post being written (P6): drag the handle to reorder (a mouse at once, a finger after a long
 * press), Alt+↑/↓ on the handle with the keyboard. */

import clsx from 'clsx'
import { CircleAlert, FileText, Folder, GripVertical, Loader2, Mic, RotateCw, Video, X } from 'lucide-react'
import { useEffect, useRef, useState, type PointerEvent as ReactPointerEvent } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { AttachmentInput } from '../datamodel/inputs'
import { MediaThumb } from '../MediaThumb'
import type { Attachments } from './useAttachments'

const LONG_PRESS_MS = 400
const SLOP_PX = 8

interface Drag { id: string; pointerId: number; startY: number; y: number; armed: boolean; timer: number }

function KindIcon({ kind }: { kind: AttachmentInput['kind'] }) {
  if (kind === 'video') return <Video size={16} />
  if (kind === 'audio') return <Mic size={16} />
  if (kind === 'dir') return <Folder size={16} />
  return <FileText size={16} />
}

export function AttachmentList({ items, attachments, idPrefix }: { items: AttachmentInput[]; attachments: Attachments; idPrefix: string }) {
  const { t } = useI18n()
  const list = useRef<HTMLUListElement>(null)
  const drag = useRef<Drag | null>(null)
  const [dragging, setDragging] = useState<{ id: string; offset: number } | null>(null)

  // A finger that held still long enough drags instead of scrolling the page.
  useEffect(() => {
    const block = (event: TouchEvent) => {
      if (drag.current?.armed) event.preventDefault()
    }
    document.addEventListener('touchmove', block, { passive: false })
    return () => document.removeEventListener('touchmove', block)
  }, [])

  const targetIndex = (y: number): number => {
    const rows = [...(list.current?.querySelectorAll<HTMLElement>('[data-attachment-row]') ?? [])]
    const index = rows.findIndex(row => {
      const box = row.getBoundingClientRect()
      return y < box.top + box.height / 2
    })
    return index < 0 ? rows.length - 1 : index
  }

  const arm = (state: Drag) => {
    state.armed = true
    setDragging({ id: state.id, offset: 0 })
  }

  const onPointerDown = (event: ReactPointerEvent<HTMLElement>, id: string) => {
    if (event.button !== 0 || items.length < 2) return
    const state: Drag = { id, pointerId: event.pointerId, startY: event.clientY, y: event.clientY, armed: false, timer: 0 }
    drag.current = state
    event.currentTarget.setPointerCapture(event.pointerId)
    if (event.pointerType === 'mouse') arm(state)
    else state.timer = window.setTimeout(() => arm(state), LONG_PRESS_MS)
  }

  const onPointerMove = (event: ReactPointerEvent<HTMLElement>) => {
    const state = drag.current
    if (!state || state.pointerId !== event.pointerId) return
    state.y = event.clientY
    if (!state.armed) {
      if (Math.abs(event.clientY - state.startY) > SLOP_PX) {
        window.clearTimeout(state.timer)
        drag.current = null
      }
      return
    }
    event.preventDefault()
    setDragging({ id: state.id, offset: event.clientY - state.startY })
  }

  const finish = (event: ReactPointerEvent<HTMLElement>, cancelled = false) => {
    const state = drag.current
    if (!state || state.pointerId !== event.pointerId) return
    window.clearTimeout(state.timer)
    drag.current = null
    setDragging(null)
    if (!state.armed || cancelled) return
    const from = items.findIndex(item => item.id === state.id)
    attachments.move(from, targetIndex(state.y))
  }

  return (
    <ul ref={list} className="hs-compose-attachments mt-3 space-y-2" data-testid={`${idPrefix}-attachments`}>
      {items.map((attachment, index) => {
        const preview = attachment.kind === 'image' ? attachments.preview(attachment.id) : undefined
        const lifted = dragging?.id === attachment.id
        return (
          <li
            key={attachment.id}
            data-attachment-row
            className={clsx('hs-compose-attachment', lifted && 'is-dragging')}
            style={lifted ? { transform: `translateY(${dragging.offset}px)` } : undefined}
            data-status={attachment.status}
            data-name={attachment.name}
            data-testid={`${idPrefix}-attachment`}
          >
            {items.length > 1 ? (
              <button
                type="button"
                className="hs-compose-handle"
                aria-label={t('homestation.compose.reorder', 'Move {{name}} (Alt+↑ / Alt+↓)', { name: attachment.name })}
                title={t('homestation.compose.reorderHint', 'Drag to reorder · on a phone, hold then drag')}
                onPointerDown={event => onPointerDown(event, attachment.id)}
                onPointerMove={onPointerMove}
                onPointerUp={event => finish(event)}
                onPointerCancel={event => finish(event, true)}
                onContextMenu={event => event.preventDefault()}
                onKeyDown={event => {
                  if (!event.altKey || (event.key !== 'ArrowUp' && event.key !== 'ArrowDown')) return
                  event.preventDefault()
                  attachments.move(index, index + (event.key === 'ArrowUp' ? -1 : 1))
                }}
                data-testid="hs-attachment-handle"
              >
                <GripVertical size={16} />
              </button>
            ) : null}
            <span className="hs-compose-thumb" aria-hidden>
              {preview ? <img src={preview} alt="" /> : attachment.kind === 'image' && attachment.object ? <MediaThumb objId={attachment.object} alt="" className="h-full w-full object-cover" /> : <KindIcon kind={attachment.kind} />}
            </span>
            {attachment.status === 'uploading' ? <Loader2 size={14} className="flex-shrink-0 animate-spin" style={{ color: 'var(--cp-muted)' }} /> : attachment.status === 'failed' ? <CircleAlert size={14} className="flex-shrink-0" style={{ color: 'var(--hs-danger-ink)' }} /> : null}
            <span className="min-w-0 flex-1 truncate">
              {attachment.name}
              <span style={{ color: 'var(--cp-muted)' }}>{attachment.status === 'uploading' ? ` · ${attachment.progress ?? 0}%` : attachment.error ? ` · ${attachment.error}` : ''}</span>
            </span>
            {attachment.status === 'uploading' ? <button type="button" className="hs-link" onClick={() => attachments.cancel(attachment.id)}>{t('common.cancel', 'Cancel')}</button> : null}
            {attachment.status === 'failed' || attachment.status === 'cancelled' ? <button type="button" className="hs-link" onClick={() => attachments.retry(attachment.id)}><RotateCw size={14} />{t('common.retry', 'Retry')}</button> : null}
            <button type="button" className="hs-compose-remove" aria-label={t('homestation.publish.removeAttachment', 'Remove')} onClick={() => attachments.remove(attachment.id)} data-testid="hs-attachment-remove"><X size={14} /></button>
          </li>
        )
      })}
    </ul>
  )
}
