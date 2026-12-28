/* The presenter's private notes of the step on stage and what comes next (演示 UI 改版 E2, G2): the public room's side
 * panel and the local show's. The text comes from each one's own state; a place in the notes stays where it was left. */

import { AArrowDown, AArrowUp, Lock } from 'lucide-react'
import type { StageSize } from '../api/types'
import { useAiwsText } from '../useAiwsText'
import type { ResolvedStep } from './model'
import { Tool, useFontSize, useReadingPlace } from './shell'
import { StepPicture, type StepPictures } from './thumbs'

/** `text`: undefined while it loads, null when the step has none. */
export function NotesPanel({ text, problem, onRetry, steps, index, pictures, stage, compact, nextNotes, fontKey, prefix }: {
  text: string | null | undefined; problem?: string | null; onRetry?: () => void; steps: ResolvedStep[]; index: number; pictures: StepPictures; stage: StageSize; compact: boolean
  /** Whether the next step has notes (undefined: not known). */
  nextNotes?: boolean; fontKey: string; prefix: string
}) {
  const { t } = useAiwsText()
  const current = steps[index]
  const { font, smaller, larger } = useFontSize(fontKey, 16, 12, 40)
  const { ref: placeRef, onScroll } = useReadingPlace(current?.step.id)
  return (
    <>
      <div className="aiws-live-notes-head">
        <span className="aiws-live-private"><Lock size={13} aria-hidden="true" />{t('aiworkspace.presentation.notes.onlyYou')}</span>
        <span className="aiws-grow" />
        <Tool label={t('aiworkspace.presentation.notes.smaller')} icon={<AArrowDown size={18} />} testId={`${prefix}-notes-smaller`} disabled={font <= 12} onClick={smaller} />
        <Tool label={t('aiworkspace.presentation.notes.larger')} icon={<AArrowUp size={18} />} testId={`${prefix}-notes-larger`} disabled={font >= 40} onClick={larger} />
      </div>
      <div ref={placeRef} onScroll={onScroll} className="aiws-live-notes" tabIndex={0} role="region" aria-label={t('aiworkspace.presentation.notes.title')} data-testid={`${prefix}-notes-body`} style={{ fontSize: font }}>
        {current && <h2 dir="auto">{current.title}</h2>}
        {problem ? <div className="aiws-warning" role="alert">{t('aiworkspace.presentation.notes.failed', { detail: problem })} {onRetry && <button type="button" className="aiws-link" onClick={onRetry}>{t('aiworkspace.common.retry')}</button>}</div>
          : text === undefined ? <p className="aiws-muted">{t('aiworkspace.presentation.notes.loading')}</p>
          : text ? <p className="aiws-live-notes-text" dir="auto">{text}</p>
          : <p className="aiws-muted">{t('aiworkspace.presentation.notes.empty')}</p>}
      </div>
      <NextStep steps={steps} index={index} pictures={pictures} stage={stage} compact={compact} nextNotes={nextNotes} prefix={prefix} />
    </>
  )
}

function NextStep({ steps, index, pictures, stage, compact, nextNotes, prefix }: { steps: ResolvedStep[]; index: number; pictures: StepPictures; stage: StageSize; compact: boolean; nextNotes?: boolean; prefix: string }) {
  const { t } = useAiwsText()
  if (steps.length === 0) return null
  const next = steps[index + 1]
  return (
    <div className={`aiws-live-next${compact ? ' is-compact' : ''}`} data-testid={`${prefix}-next-step`} data-step={next?.step.id}>
      {next ? <>
        <span className="aiws-live-next-label">{t('aiworkspace.presentation.notes.next')}<small className="aiws-muted">{index + 2} / {steps.length}</small></span>
        <StepPicture pictures={pictures} step={next} stage={stage} />
        <span className="aiws-live-next-title"><bdi>{next.title}</bdi>{nextNotes !== undefined && <small className="aiws-muted">{nextNotes ? t('aiworkspace.presentation.notes.nextHas') : t('aiworkspace.presentation.notes.nextNone')}</small>}</span>
      </> : <span className="aiws-muted" role="status">{t('aiworkspace.presentation.notes.last')}</span>}
    </div>
  )
}
