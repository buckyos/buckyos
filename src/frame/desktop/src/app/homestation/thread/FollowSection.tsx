import { CalendarClock, ExternalLink, Layers, Loader2, Newspaper } from 'lucide-react'
import { useState, type FormEvent } from 'react'
import { useWindowDialog, type WindowDialogControls } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import { ConfirmBody } from '../actionDialogs'
import { formatDateTime } from '../datamodel/format'
import type { Thread, ThreadFollow } from '../datamodel/types'
import { useHomeStationStore } from '../store/context'
import { useToast } from '../ui/toastContext'

type FollowInput = Omit<ThreadFollow, 'since'>

/** The pictorial templates offered here: picking one picks the mode, and the kind comes with it (§3.6). */
const TEMPLATES = {
  morning: { mode: 'issue', kind: 'reading', icon: Newspaper },
  season: { mode: 'living', kind: 'reading', icon: Layers },
} as const
type TemplateName = keyof typeof TEMPLATES

const pad = (n: number) => String(n).padStart(2, '0')
const browserZone = () => Intl.DateTimeFormat().resolvedOptions().timeZone

/** Minute and hour of a cron when each is one number, and the other three fields. */
function cronTime(cron: string): { hour: number; minute: number; rest: string } | null {
  const [minute = '', hour = '', ...rest] = cron.trim().split(/\s+/)
  if (!/^\d{1,2}$/.test(minute) || !/^\d{1,2}$/.test(hour) || rest.length !== 3) return null
  return { hour: Number(hour), minute: Number(minute), rest: rest.join(' ') }
}

function clock(hour: number, minute: number, locale: string) {
  return new Intl.DateTimeFormat(locale, { hour: 'numeric', minute: '2-digit', timeZone: 'UTC' }).format(Date.UTC(2000, 0, 1, hour, minute))
}

function templateOf(follow: ThreadFollow | null): TemplateName {
  if (follow && follow.template in TEMPLATES) return follow.template as TemplateName
  return follow?.mode === 'living' ? 'season' : 'morning'
}

/**
 * The follow-up sheet: the template is the mode (“every day at …” or “one pictorial, updated”), plus one sentence for
 * the Agent. An edit keeps where the pictorial is and its latest issue; the time zone is the browser's for a new one.
 */
function FollowBody({ controls, current }: { controls: WindowDialogControls<FollowInput>; current: ThreadFollow | null }) {
  const { t } = useI18n()
  const [template, setTemplate] = useState<TemplateName>(() => templateOf(current))
  const parsed = current?.schedule ? cronTime(current.schedule.cron) : null
  const [time, setTime] = useState(parsed ? `${pad(parsed.hour)}:${pad(parsed.minute)}` : '07:00')
  const [prefs, setPrefs] = useState(current?.prefs ?? '')
  const [invalid, setInvalid] = useState(false)
  const zone = current?.schedule?.timezone ?? browserZone()
  const choice = TEMPLATES[template]
  const issue = choice.mode === 'issue'

  const submit = (event: FormEvent) => {
    event.preventDefault()
    const [hour, minute] = time.split(':').map(Number)
    if (issue && !(Number.isInteger(hour) && Number.isInteger(minute))) {
      setInvalid(true)
      return
    }
    controls.close({
      mode: choice.mode,
      template,
      kind: choice.kind,
      ...(issue ? { schedule: { cron: `${minute} ${hour} ${parsed?.rest ?? '* * *'}`, timezone: zone } } : {}),
      ...(prefs.trim() ? { prefs: prefs.trim() } : {}),
      ...(current?.paper ? { paper: current.paper } : {}),
      ...(current?.last ? { last: current.last } : {}),
    })
  }

  return (
    <form className="hs-root text-[15px] leading-[22px]" noValidate onSubmit={submit} data-testid="hs-follow-sheet">
      <p style={{ color: 'var(--hs-text-2)' }}>{t('homestation.follow.sheetLead', 'Your Agent reads what this Thread finds, looks for more, and lays it out as a pictorial in AI Workspace. You and your Agent can both edit it.')}</p>
      <h3 className="hs-section-title mt-5">{t('homestation.follow.choice', 'How it comes out')}</h3>
      <div className="mt-2 flex flex-col gap-2" role="radiogroup" aria-label={t('homestation.follow.choice', 'How it comes out')}>
        {(Object.keys(TEMPLATES) as TemplateName[]).map(name => {
          const Icon = TEMPLATES[name].icon
          return (
            <button key={name} type="button" role="radio" aria-checked={template === name} className="hs-follow-option" onClick={() => setTemplate(name)} data-testid={`hs-follow-template-${name}`}>
              <Icon size={20} className="mt-[1px] flex-shrink-0" aria-hidden="true" />
              <span className="min-w-0 flex-1">
                <span className="block font-medium">{name === 'morning' ? t('homestation.follow.morning', 'A new issue every day') : t('homestation.follow.season', 'One pictorial, updated as news comes')}</span>
                <span className="block text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{name === 'morning' ? t('homestation.follow.morningHint', 'A new pictorial at the same time each day. Earlier issues stay in a folder by date.') : t('homestation.follow.seasonHint', 'The latest news on top, earlier updates below it.')}</span>
              </span>
            </button>
          )
        })}
      </div>
      {issue ? (
        <label className="mt-4 block">
          <span className="mb-2 block text-[13px] font-medium">{t('homestation.follow.time', 'Time')}</span>
          <input type="time" className="hs-input" style={{ width: 'auto' }} value={time} required onChange={event => { setTime(event.target.value); setInvalid(false) }} data-testid="hs-follow-time" />
          <span className="hs-section-note block">{t('homestation.follow.timeZone', 'Time zone: {{zone}}', { zone })}</span>
          {current?.schedule && parsed && parsed.rest !== '* * *' ? <span className="hs-section-note block">{t('homestation.follow.cronKept', 'The days stay as set before ({{cron}}); only the time changes here.', { cron: current.schedule.cron })}</span> : null}
          {current?.schedule && !parsed ? <span className="hs-section-note block">{t('homestation.follow.cronReplaced', 'Now on the schedule “{{cron}}”. Saving makes it every day at the time above.', { cron: current.schedule.cron })}</span> : null}
        </label>
      ) : null}
      {invalid ? <p className="mt-2 text-[13px]" role="alert" style={{ color: 'var(--hs-danger-ink)' }}>{t('homestation.follow.needTime', 'Pick a time.')}</p> : null}
      <label className="mt-4 block">
        <span className="mb-2 block text-[13px] font-medium">{t('homestation.follow.prefs', 'Anything your Agent should keep in mind? (optional)')}</span>
        <textarea className="hs-input resize-none" rows={2} maxLength={500} value={prefs} onChange={event => setPrefs(event.target.value)} placeholder={t('homestation.follow.prefsPlaceholder', 'e.g. Mostly results and injuries, no transfer rumors')} data-testid="hs-follow-prefs-input" />
      </label>
      <div className="mt-6 flex justify-end gap-2">
        <button type="button" className="hs-btn" onClick={() => controls.dismiss()}>{t('common.cancel', 'Cancel')}</button>
        <button type="submit" className="hs-btn is-primary" data-testid="hs-follow-save">{current ? t('homestation.follow.save', 'Save') : t('homestation.follow.start', 'Start following')}</button>
      </div>
    </form>
  )
}

function statusOf(follow: ThreadFollow, t: ReturnType<typeof useI18n>['t'], locale: string) {
  if (follow.mode === 'living' || !follow.schedule) return t('homestation.follow.season', 'One pictorial, updated as news comes')
  const parsed = cronTime(follow.schedule.cron)
  const text = parsed && parsed.rest === '* * *'
    ? t('homestation.follow.everyDay', 'A new issue every day at {{time}}', { time: clock(parsed.hour, parsed.minute, locale) })
    : t('homestation.follow.onSchedule', 'A new issue on the schedule “{{cron}}”', { cron: follow.schedule.cron })
  return follow.schedule.timezone === browserZone() ? text : `${text} · ${t('homestation.follow.timeZone', 'Time zone: {{zone}}', { zone: follow.schedule.timezone })}`
}

/**
 * “Follow up” on a Thread page (pictorial §3.6): hands the Thread to the user's Agent (`threads.set_follow`), then shows
 * how it comes out and the latest issue, with Change and Stop. Without an Agent it says one is needed first.
 */
export function FollowSection({ thread, keywordOnly }: { thread: Thread; keywordOnly: boolean }) {
  const { t, locale } = useI18n()
  const store = useHomeStationStore()
  const dialog = useWindowDialog()
  const toast = useToast()
  const [busy, setBusy] = useState(false)
  const follow = thread.follow

  const run = async (next: FollowInput | null, done: string) => {
    setBusy(true)
    try {
      await store.setThreadFollow(thread.id, next)
      toast({ text: done, tone: 'success' })
    } catch {
      toast({ text: t('homestation.follow.failed', 'Could not save. Try again.'), tone: 'warning' })
    } finally {
      setBusy(false)
    }
  }

  const edit = async () => {
    const next = await dialog.open<FollowInput>({
      title: t('homestation.follow.sheetTitle', 'Follow up “{{name}}”', { name: thread.name }),
      size: 'md',
      presentation: dialog.surface === 'mobile' ? 'sheet' : 'modal',
      renderBody: controls => <FollowBody controls={controls} current={follow} />,
    })
    if (next) await run(next, follow ? t('homestation.follow.saved', 'Saved. Your Agent uses it from its next check.') : t('homestation.follow.started', 'Handed to your Agent. It starts on its next check.'))
  }

  const stop = async () => {
    const ok = await dialog.open<boolean>({
      title: t('homestation.follow.stopTitle', 'Stop following “{{name}}”?', { name: thread.name }),
      size: 'sm',
      renderBody: controls => <ConfirmBody controls={controls} body={t('homestation.follow.stopBody', 'Your Agent makes no new issues for it. The pictorials already made stay in AI Workspace.')} confirmLabel={t('homestation.follow.stop', 'Stop following')} danger testId="hs-follow-stop-confirm" />,
    })
    if (ok) await run(null, t('homestation.follow.stopped', 'Stopped. The pictorials already made are kept.'))
  }

  if (!follow) {
    return (
      <div className="mt-3" data-testid="hs-follow" data-state={keywordOnly ? 'no-agent' : 'off'}>
        <button type="button" className="hs-btn is-small" disabled={busy || keywordOnly} onClick={() => void edit()} data-testid="hs-follow-open">
          {busy ? <Loader2 size={16} className="animate-spin" /> : <Newspaper size={16} />}
          {t('homestation.follow.title', 'Follow up')}
        </button>
        <p className="hs-section-note" data-testid="hs-follow-hint">
          {keywordOnly ? t('homestation.follow.needAgent', 'Following up needs an Agent. Add one in Users & Agents first.') : t('homestation.follow.hint', 'Your Agent turns what this Thread finds into a pictorial in AI Workspace.')}
        </p>
      </div>
    )
  }

  const last = follow.last
  const issue = follow.mode === 'issue'
  return (
    <section className="hs-embed mt-3" aria-label={t('homestation.follow.title', 'Follow up')} data-testid="hs-follow" data-state="on" data-template={follow.template}>
      <p className="flex items-start gap-2 text-[15px] font-medium leading-[22px]" data-testid="hs-follow-status">
        {issue ? <CalendarClock size={16} className="mt-[3px] flex-shrink-0" aria-hidden="true" /> : <Layers size={16} className="mt-[3px] flex-shrink-0" aria-hidden="true" />}
        <span className="min-w-0">{statusOf(follow, t, locale)}</span>
      </p>
      {follow.prefs ? <p className="mt-1 text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }} data-testid="hs-follow-prefs">“{follow.prefs}”</p> : null}
      <div className="mt-2 text-[13px] leading-5" data-testid="hs-follow-last">
        {last ? (
          <>
            <p style={{ color: 'var(--cp-muted)' }}>{issue ? t('homestation.follow.latestIssue', 'Latest issue · {{time}}', { time: formatDateTime(last.at, locale) }) : t('homestation.follow.lastUpdate', 'Last update · {{time}}', { time: formatDateTime(last.at, locale) })}</p>
            {last.url ? (
              <a className="hs-link mt-1 max-w-full text-[15px] leading-[22px]" href={last.url} target="_blank" rel="noreferrer" data-testid="hs-follow-last-open">
                <span className="min-w-0 truncate">{last.title || t('homestation.follow.untitled', 'Untitled')}</span>
                <ExternalLink size={14} className="flex-shrink-0" aria-hidden="true" />
              </a>
            ) : last.title ? <p className="mt-1 truncate text-[15px] leading-[22px]">{last.title}</p> : null}
          </>
        ) : (
          <p style={{ color: 'var(--cp-muted)' }}>{issue ? t('homestation.follow.noIssue', 'No issue yet. The first one comes at the next scheduled time.') : t('homestation.follow.noUpdate', 'Nothing yet. Your Agent makes the pictorial when it next checks.')}</p>
        )}
      </div>
      {keywordOnly ? <p className="hs-note is-warning mt-3" data-testid="hs-follow-no-agent">{t('homestation.follow.noAgentNow', 'You have no Agent now, so nothing follows this Thread up. Add one in Users & Agents.')}</p> : null}
      <div className="mt-3 flex flex-wrap items-center gap-x-4 gap-y-1 text-[13px] leading-5">
        <button type="button" className="hs-link" disabled={busy} onClick={() => void edit()} data-testid="hs-follow-change">{t('homestation.follow.change', 'Change')}</button>
        <button type="button" className="hs-link is-danger" disabled={busy} onClick={() => void stop()} data-testid="hs-follow-stop">{t('homestation.follow.stop', 'Stop following')}</button>
        {busy ? <Loader2 size={14} className="animate-spin" style={{ color: 'var(--cp-muted)' }} /> : null}
      </div>
    </section>
  )
}
