/* The prompter's panel (演示 UI 改版 E6, G4): the step on stage with its private notes large, what comes next, the
 * controls of the stage and the list of steps. The local show's prompter and a public class's are two controllers with
 * one face; each says what its stage is and does what it is asked through its own commands. */

import { useEffect, useState, type ReactNode } from 'react'
import { AArrowDown, AArrowUp, ChevronLeft, ChevronRight, ListOrdered, RotateCcw, Square } from 'lucide-react'
import { useAiwsText } from '../useAiwsText'
import { stageKey } from './keys'
import { useFontSize, useReadingPlace } from './shell'

const FONT_KEY = 'aiworkspace.prompter-font'

export type PrompterAction = 'next' | 'prev' | 'first' | 'last' | 'black' | 'back'

export interface PrompterView {
  /** The step on stage, or null while there is none. */
  stepId: string | null
  title: string
  index: number
  count: number
  clock: string
  /** The notes; undefined while they load. */
  notes: string | null | undefined
  /** "Next: …", or that this is the last step. */
  next: string
  black: boolean
  free: boolean
  /** Commands go nowhere now (not started, ended, the link no longer valid). */
  idle: boolean
  /** What the panel must say first: the room's state, a command that failed, a lost connection. */
  notices: string[]
  steps: { id: string; title: string }[]
  /** Above the title: the class's name, the connection. */
  head?: ReactNode
}

export function PrompterPanel({ view, onAction, onGoto }: { view: PrompterView; onAction: (action: PrompterAction) => void; onGoto: (stepId: string) => void }) {
  const { t } = useAiwsText()
  const { font, smaller, larger } = useFontSize(FONT_KEY, 24, 14, 64)
  const [list, setList] = useState(false)
  const { ref: placeRef, onScroll } = useReadingPlace(view.stepId ?? undefined)
  const first = view.index <= 0
  const last = view.index >= view.count - 1
  useEffect(() => {
    const onKey = (event: KeyboardEvent) => {
      const key = stageKey(event)
      if (!key || view.idle) return
      if (key === 'escape') { if (list) setList(false); else if (view.free) onAction('back'); return }
      if ((key === 'next' || key === 'last') && last) return
      if ((key === 'prev' || key === 'first') && first) return
      event.preventDefault()
      onAction(key)
    }
    window.addEventListener('keydown', onKey)
    return () => window.removeEventListener('keydown', onKey)
  }, [view.idle, view.free, list, first, last, onAction])
  return (
    <div className="aiws-prompter-panel">
      {view.head}
      <div className="aiws-prompter-head">
        <span className="aiws-prompter-title" dir="auto" data-testid="aiws-prompter-title">{view.title}</span>
        <span className="aiws-prompter-count" data-testid="aiws-prompter-count">{view.count && view.index >= 0 ? `${view.index + 1} / ${view.count}` : ''}</span>
        <span className="aiws-prompter-clock" data-testid="aiws-prompter-clock">{view.clock}</span>
      </div>
      {view.notices.map((n, i) => <div key={i} className="aiws-warning" role="status">{n}</div>)}
      {view.black && <div className="aiws-prompter-black-note" role="status">{t('aiworkspace.presentation.prompter.black')}</div>}
      {view.free && <div className="aiws-warning" role="status">{t('aiworkspace.presentation.prompter.free')}</div>}
      <div ref={placeRef} onScroll={onScroll} className="aiws-prompter-notes" data-testid="aiws-prompter-notes" tabIndex={0} role="region" aria-label={t('aiworkspace.presentation.prompter.notes')} style={{ fontSize: font }}>
        {view.notes === undefined ? <span className="aiws-muted">{t('aiworkspace.presentation.prompter.loading')}</span> : view.notes || <span className="aiws-muted">{t('aiworkspace.presentation.show.noNotes')}</span>}
      </div>
      <div className={`aiws-prompter-next${last && view.count ? ' is-last' : ''}`} data-testid="aiws-prompter-next">{view.next}</div>
      <div className="aiws-prompter-controls">
        <button type="button" data-testid="aiws-prompter-prev" disabled={view.idle || first} onClick={() => onAction('prev')}><ChevronLeft size={20} aria-hidden="true" className="aiws-live-flip" />{t('aiworkspace.presentation.show.prev')}</button>
        <button type="button" className="is-primary" data-testid="aiws-prompter-next-button" disabled={view.idle || last} onClick={() => onAction('next')}>{t('aiworkspace.presentation.show.next')}<ChevronRight size={20} aria-hidden="true" className="aiws-live-flip" /></button>
      </div>
      <div className="aiws-prompter-row">
        <button type="button" data-testid="aiws-prompter-black" aria-pressed={view.black} disabled={view.idle} onClick={() => onAction('black')}><Square size={16} aria-hidden="true" fill={view.black ? 'currentColor' : 'none'} />{view.black ? t('aiworkspace.presentation.prompter.unblack') : t('aiworkspace.presentation.show.black')}</button>
        <button type="button" data-testid="aiws-prompter-back" disabled={view.idle || !view.free} onClick={() => onAction('back')}><RotateCcw size={16} aria-hidden="true" />{t('aiworkspace.presentation.show.backToStep')}</button>
        <button type="button" data-testid="aiws-prompter-list" aria-pressed={list} aria-expanded={list} disabled={view.steps.length === 0} onClick={() => setList(!list)}><ListOrdered size={16} aria-hidden="true" />{t('aiworkspace.presentation.prompter.list')}</button>
        <span className="aiws-grow" />
        <button type="button" className="aiws-prompter-font" aria-label={t('aiworkspace.presentation.prompter.smaller')} title={t('aiworkspace.presentation.prompter.smaller')} data-testid="aiws-prompter-smaller" disabled={font <= 14} onClick={smaller}><AArrowDown size={18} aria-hidden="true" /></button>
        <button type="button" className="aiws-prompter-font" aria-label={t('aiworkspace.presentation.prompter.larger')} title={t('aiworkspace.presentation.prompter.larger')} data-testid="aiws-prompter-larger" disabled={font >= 64} onClick={larger}><AArrowUp size={18} aria-hidden="true" /></button>
      </div>
      {list && (
        <div className="aiws-prompter-steps" role="listbox" aria-label={t('aiworkspace.presentation.prompter.list')} data-testid="aiws-prompter-steps">
          {view.steps.map((s, i) => (
            <button key={s.id} type="button" role="option" aria-selected={s.id === view.stepId} autoFocus={s.id === view.stepId} className={s.id === view.stepId ? 'is-current' : ''} disabled={view.idle}
              onClick={() => { onGoto(s.id); setList(false) }}>{i + 1}. {s.title}</button>
          ))}
        </div>
      )}
    </div>
  )
}
