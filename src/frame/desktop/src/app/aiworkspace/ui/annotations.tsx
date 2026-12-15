/* The cards that show annotations next to the content of an editor (design §3.7). */

import { useContext, useLayoutEffect, useMemo, useRef, useState } from 'react'
import type { Placement } from '../anchors/richtext'
import { useWorkspaceUi, type AnnotationMark } from '../state/hooks'
import { useAiwsText, type AiwsUiText } from '../useAiwsText'
import { Participants } from './notes/Card'
import { authorName } from './notes/model'
import { usePeople } from './people'
import { ShellContext } from './shell/shellContext'

/** Where an editor placed it, when that is coarser or elsewhere than recorded. */
function placementHint(t: AiwsUiText['t'], mark: AnnotationMark, placement: Placement | undefined): string | null {
  if (!placement || placement.level === 'entity') return mark.payload.target.selector ? t('aiworkspace.data.anchor.positionGone') : null
  if (placement.relocated) return t('aiworkspace.data.anchor.relocated')
  if (mark.payload.range && placement.level === 'target') return t('aiworkspace.data.anchor.exactLost')
  return null
}

const markerHeight = 24
type CommentRow = { placement: Placement; notes: AnnotationMark[]; top?: number }

export function AnnotationGutter({ container, marks, placements, active, onActivate }: {
  container: HTMLElement | null
  marks: AnnotationMark[]
  placements: Placement[]
  active: string | null
  onActivate: (entityId: string | null) => void
}) {
  const { t, dateTime } = useAiwsText()
  const { showAnnotations } = useWorkspaceUi()
  const people = usePeople()
  const phone = useContext(ShellContext)?.phone
  const ref = useRef<HTMLDivElement>(null)
  const [lines, setLines] = useState<CommentRow[] | null>(phone ? [] : null)
  const compact = lines !== null
  const ordered = useMemo(() => {
    const byId = new Map(marks.map((mark) => [mark.entityId, mark]))
    return placements.flatMap((placement) => {
      const mark = byId.get(placement.id)
      return mark ? [{ placement, notes: [mark] }] : []
    })
  }, [marks, placements])

  useLayoutEffect(() => {
    const gutter = ref.current
    const body = gutter?.parentElement
    if (!gutter || !body || !container) return
    const layout = () => {
      const narrow = phone || body.clientWidth < 640
      if (narrow !== compact) { setLines(narrow ? [] : null); return }
      const base = gutter.getBoundingClientRect()
      const scale = base.width / gutter.offsetWidth || 1
      const rows: CommentRow[] = []
      let lastCenter = -Infinity
      let bottom = 0
      ordered.forEach(({ placement, notes }, index) => {
        const rects = container.querySelector(`[data-anno-${CSS.escape(placement.id)}]`)?.getClientRects()
        const first = rects?.[0]
        const anchor = compact && first && first.right > base.left && rects?.[1] ? rects[1] : first
        const y = anchor ? (anchor.top - base.top) / scale : 0
        if (compact) {
          const center = y + (anchor && placement.level === 'range' ? anchor.height / scale : markerHeight) / 2
          const previous = rows.at(-1)
          if (previous && Math.abs(center - lastCenter) < markerHeight / 2) {
            previous.notes.push(...notes)
            return
          }
          const top = Math.max(center - markerHeight / 2, bottom)
          rows.push({ placement, notes: [...notes], top })
          lastCenter = center
          bottom = top + markerHeight
        } else {
          const card = gutter.children[index] as HTMLElement
          const top = Math.max(y, bottom)
          card.style.top = `${top}px`
          bottom = top + card.offsetHeight + 6
        }
      })
      if (compact) setLines(rows)
      gutter.style.minHeight = `${bottom}px`
    }
    layout()
    // the next frame: laying out resizes what is observed
    let frame = 0
    const observer = new ResizeObserver(() => { cancelAnimationFrame(frame); frame = requestAnimationFrame(layout) })
    observer.observe(container)
    observer.observe(body)
    if (!compact) gutter.querySelectorAll('[data-anno-card]').forEach((card) => observer.observe(card))
    return () => { cancelAnimationFrame(frame); observer.disconnect() }
  }, [container, ordered, phone, compact])

  if (ordered.length === 0) return null
  return (
    <div ref={ref} className={`aiws-anno-gutter${compact ? ' is-narrow' : ''}`} data-testid="aiws-anno-gutter">
      {(lines ?? ordered).map(({ placement, notes, top }: CommentRow) => {
        const mark = notes[0]
        const hint = placementHint(t, mark, placement)
        const at = mark.envelope.created_at
        const selected = notes.some((note) => note.entityId === active)
        return (
          <button
            key={placement.id}
            type="button"
            className={`aiws-anno-card${selected ? ' is-active' : ''}`}
            style={compact ? { top, height: markerHeight } : undefined}
            data-anno-card={placement.id}
            data-level={placement.level}
            data-degraded={hint ? 'true' : undefined}
            data-testid="aiws-anno-card"
            aria-label={compact ? notes.map((n) => `${authorName(people, n)}: ${n.payload.body}`).join('\n') : undefined}
            aria-description={compact && hint ? hint : undefined}
            aria-haspopup={compact ? 'dialog' : undefined}
            onClick={() => {
              if (notes.length > 1) return showAnnotations(notes.map((note) => note.entityId))
              onActivate(!compact && selected ? null : placement.id)
              if (compact) showAnnotations(placement.id)
            }}
          >
            {compact ? <Participants notes={notes} count={notes.length > 1 ? notes.length : undefined} /> : <>
              <span className="aiws-anno-card-body"><strong>{authorName(people, mark)}</strong>{`:"${mark.payload.body}"`}</span>
              {hint && <span className="aiws-anno-card-meta" data-testid="aiws-anno-card-hint">{hint}</span>}
              {at != null && <time className="aiws-anno-card-meta">{dateTime(at)}</time>}
            </>}
          </button>
        )
      })}
    </div>
  )
}
