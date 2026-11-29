import { CalendarClock, CircleAlert, FilePen, Link2, Paperclip } from 'lucide-react'
import { useCallback, useMemo, useState } from 'react'
import useSWR from 'swr'
import { useWindowDialog, type WindowDialogControls } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import { ConfirmBody } from '../actionDialogs'
import { formatTimeAgo } from '../datamodel/format'
import type { DraftView } from '../datamodel/types'
import { useHsNav } from '../navContext'
import { useHomeStationStore, useNow, useStoreRevalidate } from '../store/context'
import { useRequireTerms } from '../terms/useTerms'
import { ColumnBody, EmptyState, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'
import { useToast } from '../ui/toastContext'
import { formatScheduled } from './schedule'

function toLocalInput(at: number) {
  const date = new Date(at)
  const pad = (value: number) => String(value).padStart(2, '0')
  return `${date.getFullYear()}-${pad(date.getMonth() + 1)}-${pad(date.getDate())}T${pad(date.getHours())}:${pad(date.getMinutes())}`
}

function nextHour(now: number) {
  const date = new Date(now + 3_600_000)
  date.setMinutes(0, 0, 0)
  return date.getTime()
}

function ScheduleBody({ controls, initial }: { controls: WindowDialogControls<number>; initial?: number }) {
  const { t } = useI18n()
  const now = useNow()
  const [value, setValue] = useState(() => toLocalInput(initial && initial > now ? initial : nextHour(now)))
  const [invalid, setInvalid] = useState(false)
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone
  return (
    <form
      className="hs-root text-[15px] leading-[22px]"
      noValidate
      onSubmit={event => {
        event.preventDefault()
        const at = new Date(value).getTime()
        if (Number.isFinite(at) && at > Date.now() + 30_000) controls.close(at)
        else setInvalid(true)
      }}
    >
      <label className="block">
        <span className="mb-2 block text-[13px] font-medium">{t('homestation.drafts.scheduleWhen', 'Publish at')}</span>
        <input type="datetime-local" className="hs-input" value={value} min={toLocalInput(now)} onChange={event => { setValue(event.target.value); setInvalid(false) }} required data-testid="hs-draft-schedule-input" />
      </label>
      {invalid ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t('homestation.drafts.scheduleFuture', 'Pick a time in the future.')}</p> : null}
      <p className="mt-3 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.drafts.scheduleNote', 'Time zone: {{zone}}. Your HomeStation publishes it then, even with this app closed. If it is offline at that time, it publishes as soon as it is back and marks the post “Published late”.', { zone })}</p>
      <div className="mt-6 flex justify-end gap-2">
        <button type="button" className="hs-btn" onClick={() => controls.dismiss()}>{t('common.cancel', 'Cancel')}</button>
        <button type="submit" className="hs-btn is-primary" data-testid="hs-draft-schedule-save">{t('homestation.drafts.schedule', 'Schedule')}</button>
      </div>
    </form>
  )
}

function DraftState({ draft }: { draft: DraftView }) {
  const { t, locale } = useI18n()
  if (draft.state === 'scheduled' && draft.scheduleAt) {
    return <span className="hs-badge is-accent" data-testid="hs-draft-state"><CalendarClock size={14} />{t('homestation.drafts.scheduled', 'Scheduled · {{time}}', { time: formatScheduled(draft.scheduleAt, locale) })}</span>
  }
  if (draft.state === 'failed') {
    return <span className="hs-badge is-danger whitespace-normal" data-testid="hs-draft-state"><CircleAlert size={14} />{t('homestation.drafts.failed', 'Failed · {{reason}}', { reason: draft.error ?? t('homestation.drafts.unknownError', 'unknown error') })}</span>
  }
  return <span className="hs-badge" data-testid="hs-draft-state">{draft.mode === 'article' ? t('homestation.drafts.articleDraft', 'Long read draft') : t('homestation.drafts.draft', 'Draft')}</span>
}

function DraftRow({ draft }: { draft: DraftView }) {
  const { t } = useI18n()
  const now = useNow()
  const nav = useHsNav()
  const store = useHomeStationStore()
  const dialog = useWindowDialog()
  const toast = useToast()
  const requireTerms = useRequireTerms()
  const [busy, setBusy] = useState(false)
  const { input } = draft
  const title = input.article?.title
  const text = input.article ? input.article.summary || input.article.markdown : input.text
  const scheduled = draft.state === 'scheduled'
  const run = (work: () => Promise<void>) => {
    setBusy(true)
    work().catch(() => toast({ text: t('homestation.drafts.actionFailed', 'That didn’t work. The draft is unchanged.'), tone: 'warning' })).finally(() => setBusy(false))
  }
  const open = () => nav.navigate({ name: 'publish', draftId: draft.id, mode: draft.mode })
  const publishNow = () => run(async () => {
    if (!(await requireTerms())) return
    const task = await store.publishDraft(draft.id)
    if (task.stage === 'failed') toast({ text: t('homestation.drafts.publishFailed', 'Publishing failed. The draft is kept.'), tone: 'warning' })
    else toast({ text: t('homestation.drafts.published', 'Published.'), tone: 'success', action: { label: t('homestation.toast.viewPublished', 'View'), onClick: () => nav.navigate({ name: 'published' }, { reset: true }) } })
  })
  const schedule = () => run(async () => {
    if (!(await requireTerms())) return
    const at = await dialog.open<number>({ title: scheduled ? t('homestation.drafts.changeTime', 'Change time') : t('homestation.drafts.scheduleTitle', 'Schedule this post'), size: 'sm', renderBody: controls => <ScheduleBody controls={controls} initial={draft.scheduleAt} /> })
    if (!at) return
    await store.saveDraft({ mode: draft.mode, input, scheduleAt: at }, draft.id)
  })
  const unschedule = () => run(async () => {
    await store.saveDraft({ mode: draft.mode, input, scheduleAt: null }, draft.id)
    toast({ text: t('homestation.drafts.unscheduled', 'Schedule cancelled. It stays in your drafts.') })
  })
  const remove = () => run(async () => {
    const ok = await dialog.open<boolean>({ title: t('homestation.drafts.deleteTitle', 'Delete this draft?'), size: 'sm', renderBody: controls => <ConfirmBody controls={controls} body={t('homestation.drafts.deleteBody', 'It was never published, so nobody else has it. This can’t be undone.')} confirmLabel={t('homestation.drafts.delete', 'Delete')} danger testId="hs-draft-delete-confirm" /> })
    if (ok) await store.deleteDraft(draft.id)
  })
  return (
    <article className="hs-card" data-testid="hs-draft" data-draft={draft.id} data-state={draft.state}>
      <div className="hs-meta">
        <DraftState draft={draft} />
        <span className="tabular-nums">{t('homestation.drafts.edited', 'Edited {{time}} ago', { time: formatTimeAgo(t, draft.updatedAt, now) })}</span>
      </div>
      <button type="button" className="hs-draft-open" onClick={open} data-testid="hs-draft-open">
        {title ? <span className="block text-[17px] font-semibold leading-6">{title}</span> : null}
        {text ? <span className="hs-draft-text">{text}</span> : !title ? <span className="block" style={{ color: 'var(--cp-muted)' }}>{t('homestation.drafts.noText', 'No text yet')}</span> : null}
        {input.attachments.length > 0 || input.link ? (
          <span className="hs-meta mt-1">
            {input.attachments.length > 0 ? <span className="inline-flex items-center gap-1"><Paperclip size={14} />{input.attachments.length === 1 ? t('homestation.drafts.attachment', '1 attachment') : t('homestation.drafts.attachments', '{{n}} attachments', { n: input.attachments.length })}</span> : null}
            {input.link ? <span className="inline-flex min-w-0 items-center gap-1"><Link2 size={14} /><span className="truncate">{input.link.title || input.link.url}</span></span> : null}
          </span>
        ) : null}
      </button>
      <div className="mt-2 flex flex-wrap items-center gap-x-4 gap-y-1 text-[13px] leading-5">
        <button type="button" className="hs-link" disabled={busy} onClick={open} data-testid="hs-draft-edit">{t('homestation.drafts.edit', 'Edit')}</button>
        <button type="button" className="hs-link" disabled={busy} onClick={publishNow} data-testid="hs-draft-publish">{draft.state === 'failed' ? t('homestation.drafts.retry', 'Try again now') : t('homestation.drafts.publishNow', 'Publish now')}</button>
        <button type="button" className="hs-link" disabled={busy} onClick={schedule} data-testid="hs-draft-schedule">{scheduled ? t('homestation.drafts.changeTime', 'Change time') : t('homestation.drafts.schedule', 'Schedule')}</button>
        {scheduled ? <button type="button" className="hs-link" disabled={busy} onClick={unschedule} data-testid="hs-draft-unschedule">{t('homestation.drafts.cancelSchedule', 'Cancel schedule')}</button> : null}
        <button type="button" className="hs-link is-danger" disabled={busy} onClick={remove} data-testid="hs-draft-delete">{t('homestation.drafts.delete', 'Delete')}</button>
      </div>
    </article>
  )
}

export function DraftsPage() {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const nav = useHsNav()
  const swr = useSWR(['hs-drafts', store.id], () => store.listDrafts(), { revalidateOnFocus: false, shouldRetryOnError: false })
  const { mutate } = swr
  useStoreRevalidate(['drafts'], useCallback(() => void mutate(), [mutate]))
  const drafts = useMemo(() => [...(swr.data ?? [])].sort((left, right) => right.updatedAt - left.updatedAt), [swr.data])
  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-drafts">
      <PageHeader title={t('homestation.nav.drafts', 'Drafts')} onBack={nav.isDesktop ? undefined : nav.back} backLabel={t('common.back', 'Back')} />
      <ColumnBody>
        <p className={nav.isDesktop ? 'px-6 py-4 text-[13px] leading-5' : 'px-4 py-4 text-[13px] leading-5'} style={{ color: 'var(--cp-muted)', borderBottom: '1px solid var(--hs-line)' }}>{t('homestation.drafts.subtitle', 'Kept on your HomeStation, the same on every device. Nobody else sees a draft until it is published.')}</p>
        {swr.isLoading ? <ListSkeleton rows={2} /> : null}
        {swr.error ? <ErrorState onRetry={() => void mutate()} /> : null}
        {swr.data && swr.data.length === 0 ? <EmptyState icon={<FilePen size={28} />} title={t('homestation.drafts.empty', 'No drafts')} body={t('homestation.drafts.emptyBody', 'Posts you save from the composer, and the ones you schedule, wait here.')} /> : null}
        {drafts.map(draft => <DraftRow key={draft.id} draft={draft} />)}
        <div className="h-6" />
      </ColumnBody>
    </div>
  )
}
