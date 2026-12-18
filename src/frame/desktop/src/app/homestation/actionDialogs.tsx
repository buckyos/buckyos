import { zodResolver } from '@hookform/resolvers/zod'
import { LoadingOrb } from '../../components/LoadingOrb'
import { useEffect, useMemo, useState } from 'react'
import { Controller, useForm, useWatch } from 'react-hook-form'
import type { WindowDialogControls } from '../../desktop/windows/dialogs'
import { useI18n } from '../../i18n/provider'
import { formatBytes, isNarrowerAudience, type Translate } from './datamodel/format'
import { audienceSchema, commentInputSchema, type AudienceInput } from './datamodel/inputs'
import type { AudienceSpec, QuoteShareInput, ShareTarget } from './datamodel/types'
import type { Did, ObjId } from './protocol/feed'
import { unseenMentions } from './publish/audience'
import { AudiencePicker } from './publish/AudiencePicker'
import { UnseenMentionsNote } from './publish/dialogs'
import { useHomeStationStore } from './store/context'
import { EmojiPickerButton } from './ui/EmojiPickerButton'
import { MentionTextarea } from './ui/MentionTextarea'
import { mentionsInText, type MentionPick } from './ui/mentions'

function DialogButtons({ onCancel, confirmLabel, onConfirm, danger, disabled, testId }: { onCancel: () => void; confirmLabel: string; onConfirm?: () => void; danger?: boolean; disabled?: boolean; testId?: string }) {
  const { t } = useI18n()
  return (
    <div className="mt-6 flex justify-end gap-2">
      <button type="button" className="hs-btn" onClick={onCancel}>{t('common.cancel', 'Cancel')}</button>
      <button type={onConfirm ? 'button' : 'submit'} data-testid={testId} className={danger ? 'hs-btn is-primary is-danger' : 'hs-btn is-primary'} disabled={disabled} onClick={onConfirm}>
        {confirmLabel}
      </button>
    </div>
  )
}

export function ConfirmBody({ controls, body, notes, confirmLabel, danger, testId }: { controls: WindowDialogControls<boolean>; body: string; notes?: string[]; confirmLabel: string; danger?: boolean; testId?: string }) {
  return (
    <div className="hs-root text-[15px] leading-[22px]">
      <p>{body}</p>
      {notes?.length ? (
        <ul className="mt-3 list-disc space-y-1 pl-5 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
          {notes.map(note => <li key={note}>{note}</li>)}
        </ul>
      ) : null}
      <DialogButtons onCancel={() => controls.close(false)} onConfirm={() => controls.close(true)} confirmLabel={confirmLabel} danger={danger} testId={testId} />
    </div>
  )
}

export function QuoteBody({ controls, defaultAudience }: { controls: WindowDialogControls<{ text: string; audience: AudienceSpec; mentions?: Did[] }>; defaultAudience: AudienceSpec }) {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const schema = useMemo(() => commentInputSchema.extend({ audience: audienceSchema }), [])
  const form = useForm<{ text: string; audience: AudienceInput }>({ resolver: zodResolver(schema), defaultValues: { text: '', audience: defaultAudience } })
  const textField = form.register('text')
  const [picked, setPicked] = useState<MentionPick[]>([])
  const [dropped, setDropped] = useState<Did[]>([])
  const [unseen, setUnseen] = useState<Did[]>([])
  const error = form.formState.errors.text?.message
  const submit = form.handleSubmit(values => {
    const mentions = mentionsInText(values.text, picked).filter(did => !dropped.includes(did))
    const missing = unseenMentions(values.audience, mentions, store.peekGroups(), store.owner)
    if (missing.length) {
      setUnseen(missing)
      return
    }
    controls.close({ ...values, mentions })
  })
  return (
    <form className="hs-root" onSubmit={submit}>
      <MentionTextarea
        field={textField}
        onMention={person => setPicked(current => [...current.filter(entry => entry.did !== person.did), person])}
        autoFocus
        rows={4}
        className="hs-input resize-none"
        aria-label={t('homestation.quote.placeholder', 'Add your thoughts…')}
        placeholder={t('homestation.quote.placeholder', 'Add your thoughts…')}
        data-testid="hs-quote-text"
      />
      <EmojiPickerButton field={textField} testId="hs-quote-emoji" />
      {error ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t(error, 'Write something first.')}</p> : null}
      <div className="mt-3">
        <Controller control={form.control} name="audience" render={({ field }) => <AudiencePicker idPrefix="hs-quote" value={field.value} onChange={next => { setUnseen([]); field.onChange(next) }} />} />
      </div>
      {unseen.length ? (
        <UnseenMentionsNote
          names={unseen.map(did => store.peekIdentity(did).name)}
          canAdd={form.getValues('audience').kind === 'dids'}
          onAdd={() => {
            const audience = form.getValues('audience')
            if (audience.kind === 'dids') form.setValue('audience', { kind: 'dids', dids: [...new Set([...audience.dids, ...unseen])] })
            setUnseen([])
          }}
          onRemove={() => {
            setDropped(current => [...current, ...unseen])
            setUnseen([])
          }}
        />
      ) : null}
      <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
        {t('homestation.quote.note', 'A quote is your own post that wraps this exact version. Edits to the original don’t change what you quoted.')}
      </p>
      <DialogButtons onCancel={() => controls.dismiss()} confirmLabel={t('homestation.quote.submit', 'Publish quote')} testId="hs-quote-submit" />
    </form>
  )
}

/** Quote-repost of a private capture (K11): your words are required; the full text only when storage allows it. */
export function QuoteShareBody({ controls, captureId, title, defaultAudience }: { controls: WindowDialogControls<QuoteShareInput>; captureId: ObjId; title?: string; defaultAudience: AudienceSpec }) {
  const { t, locale } = useI18n()
  const store = useHomeStationStore()
  const schema = useMemo(() => commentInputSchema.extend({ audience: audienceSchema }), [])
  const form = useForm<{ text: string; audience: AudienceInput }>({ resolver: zodResolver(schema), defaultValues: { text: '', audience: defaultAudience } })
  const textField = form.register('text')
  const text = useWatch({ control: form.control, name: 'text' })
  const [target, setTarget] = useState<ShareTarget | null>(null)
  const [full, setFull] = useState(false)
  useEffect(() => {
    let live = true
    store.shareTarget(captureId).then(result => { if (live) setTarget(result) }, () => { if (live) setTarget({ full_allowed: false, full_bytes: 0 }) })
    return () => { live = false }
  }, [captureId, store])
  const error = form.formState.errors.text?.message
  const submit = form.handleSubmit(values => controls.close({ text: values.text.trim(), audience: values.audience, full: full && !!target?.full_allowed }))
  return (
    <form className="hs-root" onSubmit={submit} data-testid="hs-quote-share">
      {title ? <p className="hs-embed mb-3 line-clamp-2 text-[13px] leading-5" style={{ color: 'var(--hs-text-2)' }}>{title}</p> : null}
      <textarea
        {...textField}
        autoFocus
        rows={4}
        className="hs-input resize-none"
        aria-label={t('homestation.share.textLabel', 'Your words (required)')}
        placeholder={t('homestation.share.textPlaceholder', 'Why are you sharing it? Your words are what others see first.')}
        data-testid="hs-quote-share-text"
      />
      <EmojiPickerButton field={textField} testId="hs-quote-share-emoji" />
      {error ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t(error, 'Write something first.')}</p> : null}
      <div className="mt-3">
        <Controller control={form.control} name="audience" render={({ field }) => <AudiencePicker idPrefix="hs-quote-share" value={field.value} onChange={field.onChange} />} />
      </div>
      {!target ? (
        <p className="mt-3 flex items-center gap-2 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}><LoadingOrb size={14} decorative />{t('homestation.share.checking', 'Checking your storage settings…')}</p>
      ) : target.full_allowed ? (
        <label className="mt-3 flex items-start gap-2 text-[15px] leading-[22px]" data-testid="hs-quote-share-full">
          <input type="checkbox" className="mt-[5px] h-4 w-4 flex-shrink-0" checked={full} onChange={event => setFull(event.target.checked)} data-testid="hs-quote-share-full-toggle" />
          <span>
            {t('homestation.share.full', 'Include the full text')}
            <span className="block text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.share.fullSpace', 'Uses about {{size}} of your published space.', { size: formatBytes(target.full_bytes, locale) })}</span>
          </span>
        </label>
      ) : null}
      <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
        {full
          ? t('homestation.share.noteFull', 'Others see your words and a card with the full text. The link to the source stays as provenance.')
          : t('homestation.share.note', 'Others see your words and a card: title, a short summary, the cover and the source link. Tapping the card opens the source site; the full text stays with you.')}
      </p>
      <DialogButtons onCancel={() => controls.dismiss()} confirmLabel={t('homestation.share.submit', 'Quote repost')} disabled={!text?.trim()} testId="hs-quote-share-submit" />
    </form>
  )
}

export function EditBody({ controls, initialText }: { controls: WindowDialogControls<string>; initialText: string }) {
  const { t } = useI18n()
  const form = useForm<{ text: string }>({ resolver: zodResolver(commentInputSchema), defaultValues: { text: initialText } })
  const textField = form.register('text')
  const error = form.formState.errors.text?.message
  return (
    <form className="hs-root" onSubmit={form.handleSubmit(values => controls.close(values.text))}>
      <textarea {...textField} autoFocus rows={5} className="hs-input resize-none" aria-label={t('homestation.edit.label', 'Post text')} />
      <EmojiPickerButton field={textField} testId="hs-edit-emoji" />
      {error ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t(error, 'Write something first.')}</p> : null}
      <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
        {t('homestation.edit.note', 'Saving publishes a new version with a new object ID and moves your entry to it. Comments and likes stay on the version they were made on, and copies of the old version that others already have can’t be recalled.')}
      </p>
      <DialogButtons onCancel={() => controls.dismiss()} confirmLabel={t('homestation.edit.submit', 'Publish new version')} testId="hs-edit-submit" />
    </form>
  )
}

export function AudienceBody({ controls, current, t, groupsLabel }: { controls: WindowDialogControls<AudienceSpec>; current: AudienceSpec; t: Translate; groupsLabel: (spec: AudienceSpec) => string }) {
  const [value, setValue] = useState<AudienceSpec>(current)
  const narrower = isNarrowerAudience(value, current)
  const valid = audienceSchema.safeParse(value).success
  return (
    <div className="hs-root">
      <p className="mb-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.audience.current', 'Current: {{label}}', { label: groupsLabel(current) })}</p>
      <AudiencePicker idPrefix="hs-audience-dialog" value={value} onChange={setValue} />
      {narrower ? (
        <p className="hs-note is-warning mt-3" role="note" data-testid="hs-audience-shrink">
          {t('homestation.audience.shrinkNote', 'Narrowing the audience doesn’t take back copies people already fetched. If they should stop seeing it, withdraw the post instead.')}
        </p>
      ) : (
        <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
          {t('homestation.audience.widenNote', 'People who gain access will see this post the next time they sync your feed. The post itself doesn’t change.')}
        </p>
      )}
      <DialogButtons onCancel={() => controls.dismiss()} onConfirm={() => controls.close(value)} disabled={!valid} confirmLabel={t('homestation.audience.apply', 'Apply')} testId="hs-audience-apply" />
    </div>
  )
}
