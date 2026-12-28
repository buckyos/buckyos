import { useState } from 'react'
import type { WindowDialogControls } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'

export type MentionAudienceChoice = 'add' | 'remove'

/** P10: someone mentioned can't see the post. The audience is never widened without asking. */
export function MentionAudienceBody({ controls, names, canAdd }: { controls: WindowDialogControls<MentionAudienceChoice>; names: string[]; canAdd: boolean }) {
  const { t } = useI18n()
  return (
    <div className="hs-root text-[15px] leading-[22px]" data-testid="hs-mention-audience">
      <p>{names.length === 1
        ? t('homestation.compose.mentionUnseen.one', '{{name}} can’t see this post, so they won’t be notified.', { name: names[0] })
        : t('homestation.compose.mentionUnseen.many', '{{names}} can’t see this post, so they won’t be notified.', { names: names.join(', ') })}</p>
      <p className="mt-2 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{canAdd
        ? t('homestation.compose.mentionUnseen.addHint', 'Add them to the people who can see it, or keep the audience and drop the mention.')
        : t('homestation.compose.mentionUnseen.removeHint', 'The audience can’t change here. The mention is dropped; the name stays in the text.')}</p>
      <div className="mt-6 flex flex-wrap justify-end gap-2">
        <button type="button" className="hs-btn" onClick={() => controls.dismiss()}>{t('common.cancel', 'Cancel')}</button>
        <button type="button" className={canAdd ? 'hs-btn' : 'hs-btn is-primary'} onClick={() => controls.close('remove')} data-testid="hs-mention-remove">{t('homestation.compose.mentionUnseen.remove', 'Remove the mention')}</button>
        {canAdd ? <button type="button" className="hs-btn is-primary" onClick={() => controls.close('add')} data-testid="hs-mention-add-audience">{t('homestation.compose.mentionUnseen.add', 'Add to audience')}</button> : null}
      </div>
    </div>
  )
}

export type LeaveChoice = 'save' | 'discard'

/** P4: closing a composer that has something in it. */
export function LeaveBody({ controls, edit }: { controls: WindowDialogControls<LeaveChoice>; edit: boolean }) {
  const { t } = useI18n()
  return (
    <div className="hs-root text-[15px] leading-[22px]" data-testid="hs-compose-leave">
      <p>{edit
        ? t('homestation.compose.leave.editBody', 'Your changes haven’t been published. Discard them?')
        : t('homestation.compose.leave.body', 'You can finish it later from Drafts, on this or another device.')}</p>
      <div className="mt-6 flex flex-wrap justify-end gap-2">
        <button type="button" className="hs-btn" onClick={() => controls.dismiss()} data-testid="hs-compose-leave-stay">{t('homestation.compose.leave.stay', 'Keep editing')}</button>
        <button type="button" className={edit ? 'hs-btn is-primary is-danger' : 'hs-btn'} onClick={() => controls.close('discard')} data-testid="hs-compose-leave-discard">{t('homestation.compose.leave.discard', 'Discard')}</button>
        {edit ? null : <button type="button" className="hs-btn is-primary" onClick={() => controls.close('save')} data-testid="hs-compose-leave-save">{t('homestation.compose.leave.save', 'Save draft')}</button>}
      </div>
    </div>
  )
}

function localInput(at: number, seconds = false) {
  const date = new Date(at)
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}${seconds ? `:${pad(date.getSeconds())}` : ''}`
}

/** P5: when to publish, in the user's own time zone. */
export function ScheduleBody({ controls, initial }: { controls: WindowDialogControls<number>; initial?: number }) {
  const { t } = useI18n()
  const [now] = useState(() => Date.now())
  const [value, setValue] = useState(() => {
    if (initial && initial > now) return localInput(initial)
    const next = new Date(now + 3_600_000)
    next.setMinutes(0, 0, 0)
    return localInput(next.getTime())
  })
  const [invalid, setInvalid] = useState(false)
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  return (
    <form
      className="hs-root text-[15px] leading-[22px]"
      noValidate
      onSubmit={event => {
        event.preventDefault()
        const at = new Date(value).getTime()
        if (Number.isFinite(at) && at > Date.now()) controls.close(at)
        else setInvalid(true)
      }}
    >
      <label className="block">
        <span className="mb-2 block text-[13px] font-medium">{t('homestation.compose.schedule.when', 'Publish at')}</span>
        <input type="datetime-local" className="hs-input" value={value} min={localInput(now)} onChange={event => { setValue(event.target.value); setInvalid(false) }} data-testid="hs-publish-schedule-input" />
      </label>
      {invalid ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t('homestation.compose.schedule.future', 'Pick a time in the future.')}</p> : null}
      <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.compose.schedule.note', 'Time zone: {{zone}}. Your HomeStation publishes it then, even with this app closed. If it is offline at that time, it publishes once it is back and marks the post “Published late”.', { zone })}</p>
      <div className="mt-6 flex justify-end gap-2">
        <button type="button" className="hs-btn" onClick={() => controls.dismiss()}>{t('common.cancel', 'Cancel')}</button>
        <button type="submit" className="hs-btn is-primary" data-testid="hs-publish-schedule-save">{t('homestation.compose.schedule.save', 'Schedule')}</button>
      </div>
    </form>
  )
}

/** The inline form of the mention check, inside a dialog or under a comment box (P10). */
export function UnseenMentionsNote({ names, canAdd, onAdd, onRemove, testId = 'hs-mention-unseen' }: { names: string[]; canAdd: boolean; onAdd?: () => void; onRemove: () => void; testId?: string }) {
  const { t } = useI18n()
  return (
    <div className="hs-note is-warning mt-3 flex-wrap items-center" role="alert" data-testid={testId}>
      <span className="min-w-0 flex-1">{names.length === 1
        ? t('homestation.compose.mentionUnseen.one', '{{name}} can’t see this post, so they won’t be notified.', { name: names[0] })
        : t('homestation.compose.mentionUnseen.many', '{{names}} can’t see this post, so they won’t be notified.', { names: names.join(', ') })}</span>
      <button type="button" className="hs-btn is-small" onClick={onRemove} data-testid="hs-mention-remove">{t('homestation.compose.mentionUnseen.remove', 'Remove the mention')}</button>
      {canAdd && onAdd ? <button type="button" className="hs-btn is-small" onClick={onAdd} data-testid="hs-mention-add-audience">{t('homestation.compose.mentionUnseen.add', 'Add to audience')}</button> : null}
    </div>
  )
}
