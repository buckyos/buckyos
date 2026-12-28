import { useId, useState } from 'react'
import { Plus, Trash2 } from 'lucide-react'
import { editShots } from '@video/edits.ts'
import { MAX_CAPTIONS, MAX_CAPTION_CHARS, type Story } from '@video/model.ts'
import { lengthOf, overlapOf, problemsOf } from '@video/timeline.ts'
import { useAiwsText } from '../../useAiwsText'
import { DirDialog } from '../directory/parts'
import { useAct } from './pieces'
import { PROBLEM_TEXT } from './words'

export function CaptionDialog({ story, index, onSave, onClose }: { story: Story; index: number; onSave: (next: Story) => Promise<void>; onClose: () => void }) {
  const { t } = useAiwsText()
  const form = useId()
  const { act, busy, error, clear } = useAct()
  const shot = story.shots[index]
  const after = story.shots[index + 1]
  const duration = lengthOf(shot) / 1000
  const blank = (from = overlapOf(shot, index) / 1000) => {
    const end = (lengthOf(shot) - (after ? overlapOf(after, index + 1) : 0)) / 1000
    return { text: '', from: String(from < end ? from : 0), to: String(end > 0 ? end : duration) }
  }
  const [original] = useState(shot.captions)
  const [draft, setDraft] = useState(() => original?.length ? original.map((cue) => ({ text: cue.text, from: String(cue.start_ms / 1000), to: String(cue.end_ms / 1000) })) : [blank()])
  const save = async () => {
    if (JSON.stringify(original) !== JSON.stringify(shot.captions)) throw new Error(t('aiworkspace.video.changedMeanwhile'))
    const captions = draft.map((cue) => ({ text: cue.text.trim(), start_ms: Math.round(Number(cue.from) * 1000), end_ms: Math.round(Number(cue.to) * 1000) })).sort((a, b) => a.start_ms - b.start_ms)
    const next = editShots(story, { [shot.id]: { captions: captions.length ? captions : undefined } })
    const issue = problemsOf(next).find((p) => (p.code === 'bad_caption' || p.code === 'caption_overlap') && (p.shot === shot.id || p.data?.other_shot === shot.id))
    if (issue) throw new Error(t(PROBLEM_TEXT[issue.code]!, { shot: shot.title }))
    await onSave(next)
    onClose()
  }
  return (
    <DirDialog label={t(shot.captions?.length ? 'aiworkspace.video.editCaptions' : 'aiworkspace.video.addCaption')} testId="aiws-video-caption-dialog" onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="submit" form={form} className="is-primary" data-testid="aiws-video-caption-save" disabled={busy}>{t('aiworkspace.common.save')}</button>
    </>}>
      <p>{t('aiworkspace.video.captionHint', { duration, max: MAX_CAPTION_CHARS })}</p>
      <form id={form} className="aiws-video-captions" onSubmit={(e) => { e.preventDefault(); void act(save) }}>
        {draft.map((cue, i) => {
          const set = (key: keyof typeof cue, value: string) => { clear(); setDraft(draft.map((c, n) => n === i ? { ...c, [key]: value } : c)) }
          return (
            <fieldset key={i} disabled={busy}>
              <label className="aiws-field">{t('aiworkspace.video.captionText', { number: i + 1 })}
                <input type="text" required value={cue.text} data-testid="aiws-video-caption-text" onChange={(e) => set('text', e.target.value)} />
              </label>
              <label className="aiws-field">{t('aiworkspace.video.captionStart')}
                <input type="number" required min={0} max={duration} step="0.001" inputMode="decimal" value={cue.from} data-testid="aiws-video-caption-start" onChange={(e) => set('from', e.target.value)} />
              </label>
              <label className="aiws-field">{t('aiworkspace.video.captionEnd')}
                <input type="number" required min={0} max={duration} step="0.001" inputMode="decimal" value={cue.to} data-testid="aiws-video-caption-end" onChange={(e) => set('to', e.target.value)} />
              </label>
              <button type="button" aria-label={t('aiworkspace.video.deleteCaption', { number: i + 1 })} data-testid="aiws-video-caption-delete" onClick={() => { clear(); setDraft(draft.filter((_, n) => n !== i)) }}><Trash2 size={16} aria-hidden="true" /></button>
            </fieldset>
          )
        })}
        <button type="button" disabled={busy || draft.length >= MAX_CAPTIONS} data-testid="aiws-video-caption-add" onClick={() => { clear(); setDraft([...draft, blank(draft.length ? Number(draft.at(-1)!.to) : undefined)]) }}><Plus size={16} aria-hidden="true" />{t('aiworkspace.video.addCaption')}</button>
      </form>
      {error && <p className="aiws-error" role="alert">{error}</p>}
    </DirDialog>
  )
}
