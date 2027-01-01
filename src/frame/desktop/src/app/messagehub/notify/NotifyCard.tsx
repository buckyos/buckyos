import { useContext, useEffect, useRef, useState, type CSSProperties, type ReactNode, type RefObject } from 'react'
import { Bell, Circle, CircleDot, ExternalLink, MessageCircleQuestion, RefreshCw } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { friendlyDidName } from '../api/projection'
import { recordMeta } from '../api/reader'
import { ConversationMessageActionsContext } from '../../../components/conversation/history/actions'
import { LinkifiedText } from '../../../components/conversation/history/MessageMarkdown'
import { messageObjId } from '../../../components/conversation/history/relations'
import type { NotifyMessageData, NotifyStatus } from 'buckyos'
import type { MessageObject } from '../../../components/conversation/model/msgobj'
import { openAgentBrowserLink } from '../../agent-browser/launch'
import { openAppLink } from '../../openApp'
import { committedApp, isNotifyClosed, promptOptions, promptTextInput, resultOption, resultText, type NotifyAnswer, type NotifyView } from './model'
import { getNotifyWatch, useNotifyEntry } from './index'
import type { NotifyCommit, NotifyEntry } from './watch'

/** Links an App may put on a notification: web pages and paths of this zone. */
function safeLink(link: string | undefined): string | undefined {
  if (!link) return undefined
  for (const char of link) if (char === '\\' || char < ' ') return undefined
  if (link.startsWith('/') && !link.startsWith('//')) return link
  try { return ['http:', 'https:'].includes(new URL(link).protocol) ? link : undefined } catch { return undefined }
}

function time(ms: number | undefined): string {
  return ms ? new Date(ms).toLocaleString(undefined, { month: 'short', day: 'numeric', hour: '2-digit', minute: '2-digit' }) : ''
}

const statusTone: Record<NotifyStatus | NonNullable<NotifyEntry['answerState']>, string> = {
  open: 'var(--cp-accent)',
  read: 'var(--cp-muted)',
  answered: 'var(--cp-success)',
  dismissed: 'var(--cp-muted)',
  expired: 'var(--cp-warning)',
  canceled: 'var(--cp-muted)',
  submitting: 'var(--cp-accent)',
  unknown: 'var(--cp-warning)',
  committed: 'var(--cp-success)',
  closed: 'var(--cp-muted)',
  failed: 'var(--cp-danger)',
}

const knownReasons = new Set(['ask_timeout', 'turn_stopped', 'goal_dropped', 'expired', 'resolved'])

/** How long a card stays shown before it counts as seen. */
const SEEN_DWELL_MS = 1_000
/** A card within half a view of the list's view starts reading its state. */
const NEAR_MARGIN = '50% 0px'

/** The page is in front, and the middle of the card is on screen with nothing over it. */
function isShown(element: Element, visible: DOMRectReadOnly): boolean {
  const box = element.getBoundingClientRect()
  const x = box.left + box.width / 2, y = box.top + box.height / 2
  return document.visibilityState === 'visible' && document.hasFocus()
    && x >= visible.left && x <= visible.right && y >= visible.top && y <= visible.bottom
    && element.contains(document.elementFromPoint(x, y))
}

/**
 * Runs `onSeen` once the card has stayed on screen for `SEEN_DWELL_MS` with the page in front and the window
 * focused, and its middle is in view and not covered then; otherwise it is looked at again after another wait.
 * Leaving the screen, the background or the focus starts the wait over. After a run it waits for the card to be
 * shown anew, so a failed write is tried again then and not in a loop. `onScreen` runs whenever the card comes
 * on screen.
 */
function useSeen(card: RefObject<HTMLElement | null>, onSeen: (() => void) | undefined, onScreen: () => void) {
  const seen = useRef(onSeen)
  const screen = useRef(onScreen)
  useEffect(() => { seen.current = onSeen; screen.current = onScreen })
  const wanted = !!onSeen
  useEffect(() => {
    const element = card.current
    if (!element) return
    let timer: ReturnType<typeof setTimeout> | undefined
    let confirming: IntersectionObserver | undefined
    const stop = () => {
      if (timer) clearTimeout(timer)
      timer = undefined
      confirming?.disconnect()
      confirming = undefined
    }
    const wait = () => {
      timer = setTimeout(() => {
        confirming = new IntersectionObserver(([item]) => {
          stop()
          if (!item.isIntersecting || document.visibilityState !== 'visible' || !document.hasFocus()) return
          if (isShown(element, item.intersectionRect)) seen.current?.()
          else wait()
        })
        confirming.observe(element)
      }, SEEN_DWELL_MS)
    }
    const observer = new IntersectionObserver(([item]) => {
      if (item.isIntersecting) screen.current()
      if (!wanted || !item.isIntersecting || document.visibilityState !== 'visible' || !document.hasFocus()) stop()
      else if (!timer && !confirming) wait()
    }, { threshold: [0, 0.5, 1] })
    observer.observe(element)
    const again = () => { stop(); observer.unobserve(element); observer.observe(element) }
    document.addEventListener('visibilitychange', again)
    window.addEventListener('focus', again)
    window.addEventListener('blur', again)
    return () => {
      stop()
      observer.disconnect()
      document.removeEventListener('visibilitychange', again)
      window.removeEventListener('focus', again)
      window.removeEventListener('blur', again)
    }
  }, [card, wanted])
}

/** The list the card scrolls in: a margin around the view only counts against this, not against the window. */
function scrollParent(element: Element): Element | null {
  for (let parent = element.parentElement; parent; parent = parent.parentElement) {
    if (/auto|scroll/.test(getComputedStyle(parent).overflowY)) return parent
  }
  return null
}

/** Whether the card is in the list's view or close to it; stays true once it was. */
function useNear(card: RefObject<HTMLElement | null>): boolean {
  const [near, setNear] = useState(false)
  useEffect(() => {
    const element = card.current
    if (!element || near) return
    const observer = new IntersectionObserver(items => { if (items.some(item => item.isIntersecting)) setNear(true) }, { root: scrollParent(element), rootMargin: NEAR_MARGIN })
    observer.observe(element)
    return () => observer.disconnect()
  }, [card, near])
  return near
}

/**
 * A System Notify message (`buckyos.notify`): the record in a category
 * session or a copy in a conversation. Its state is the notification's, read
 * with `notify.get` once the card is near the screen and shared by every card
 * of it; the message only gives what to show before that read arrives. Shown
 * to its owner, a `notice` is acknowledged and a question's own record is
 * marked read: seeing a question is not answering it. Handling it never
 * touches the composer of the conversation it is in.
 */
export function NotifyCard({ message, data, className, style, footer }: { message: MessageObject; data: NotifyMessageData; className: string; style: CSSProperties; footer: ReactNode }) {
  const { t } = useI18n()
  const { displayName, handleNotify, markNotifyRead } = useContext(ConversationMessageActionsContext)
  const card = useRef<HTMLDivElement>(null)
  const entry = useNotifyEntry(data.notify_id, useNear(card))
  const watch = getNotifyWatch()
  const me = watch.me()
  const [pending, setPending] = useState<string | null>(null)
  const [error, setError] = useState('')
  const [lost, setLost] = useState(false)
  const [text, setText] = useState('')
  const view: NotifyView | undefined = entry?.view
  const own = handleNotify === true && entry?.status === 'ready' && !entry.stale
  const record = message.kind === 'notify' ? recordMeta(message) : undefined
  const seen = !own || !view ? undefined
    : view.kind === 'notice' ? (view.status === 'open' ? () => {
      setError('')
      void watch.ack(view.notify_id).catch(() => setError(t('messagehub.notify.failed')))
    } : undefined)
      : markNotifyRead && record?.direction === 'in' && record.recipientState === 'UNREAD' ? () => markNotifyRead(message) : undefined
  useSeen(card, seen, () => watch.hurry(data.notify_id))
  if (message.kind === 'chat' && (!view?.question || view.question.msg_id !== messageObjId(message))) {
    return <div ref={card} className={className} style={style}>{message.content.content}</div>
  }
  const kind = view?.kind ?? data.kind
  const prompt = view?.prompt ?? data.prompt
  const source = view?.source ?? data.source
  const level = view?.level ?? data.level
  const status = view?.status
  const closed = status ? isNotifyClosed(status) : false
  const answerState = entry?.answerState
  const receipt = answerState === 'unknown' || answerState === 'committed' || answerState === 'closed' ? answerState : undefined
  const locked = !!pending || answerState === 'submitting' || !!receipt
  const chip = answerState ?? status
  // Withdrawn because what it told of is over: to the reader it is resolved, not taken back.
  const resolved = chip === 'canceled' && view?.closed_reason === 'resolved'
  const statusKey = chip === 'submitting' ? 'messagehub.notify.submitting'
    : resolved ? 'messagehub.notify.reason.resolved'
    : chip ? `messagehub.notify.status.${kind === 'notice' && chip === 'open' ? 'unread' : chip}`
    : !entry || entry.status === 'loading' ? 'messagehub.notify.status.loading' : `messagehub.notify.state.${entry.status}`
  const failure = answerState === 'failed' ? t('messagehub.notify.failed') : error
  const options = promptOptions(prompt)
  const textInput = kind === 'input' ? promptTextInput(prompt) : undefined
  const nameOf = (did: string) => displayName?.(did) ?? friendlyDidName(did, true)
  const sourceName = source.agent_did ? nameOf(source.agent_did) : source.app_id ?? t('messagehub.notify.source.system')
  const context = source.goal_id ? t('messagehub.notify.source.goal', undefined, { name: source.operation ?? source.goal_id })
    : source.session_id ? t('messagehub.notify.source.work', undefined, { name: source.operation ?? source.session_id })
    : source.operation ?? ''
  const link = safeLink(source.link)
  const canAct = handleNotify === true && entry?.status === 'ready' && !!status && !closed

  const run = (key: string, operation: () => Promise<NotifyCommit | void>) => {
    if (locked) return
    setPending(key); setError('')
    void operation().then(outcome => {
      if (outcome === 'already_closed') setLost(true)
      else if (outcome === 'committed' && key === 'text') setText('')
    }, reason => {
      if (kind === 'notice') setError(t('messagehub.notify.failed'))
      else if (reason instanceof Error && ['unknown_option', 'text_not_accepted', 'empty'].includes(reason.message)) setError(t(`messagehub.notify.invalid.${reason.message}`))
    }).finally(() => setPending(null))
  }
  const answer = (key: string, value: NotifyAnswer) => run(key, () => watch.answer(data.notify_id, value))
  const who = (name: string | undefined) => !name ? '' : name === me ? t('messagehub.you') : name
  const optionLabel = (value: string | undefined) => value ? options.find(option => option.value === value)?.label ?? value : undefined

  const result = (() => {
    if (!view || !status || receipt) return null
    const at = time(view.result?.submitted_at ?? view.closed_at_ms)
    const by = who(view.result?.submitted_by)
    const proxy = view.result && source.agent_did && committedApp(view.result) && committedApp(view.result) === source.app_id ? nameOf(source.agent_did) : undefined
    const meta = [by ? t(proxy ? 'messagehub.notify.result.byProxy' : 'messagehub.notify.result.by', undefined, { name: by, agent: proxy ?? '' }) : '', at].filter(Boolean).join(' · ')
    if (status === 'answered') {
      const picked = optionLabel(resultOption(view.result))
      const typed = resultText(view.result)
      return <>
        <p className="text-[14px] font-medium" data-testid="notify-answer">{t('messagehub.notify.result.answer', undefined, { answer: [picked, typed].filter(Boolean).join(' · ') })}</p>
        {meta ? <p className="text-[12px]" style={{ color: 'var(--cp-muted)' }} data-testid="notify-result-meta">{meta}</p> : null}
      </>
    }
    if (status === 'read') return view.acked_by ? <p className="text-[12px]" style={{ color: 'var(--cp-muted)' }}>{t('messagehub.notify.result.ackedBy', undefined, { name: nameOf(view.acked_by) })}</p> : null
    if (status === 'open') return null
    const reason = view.closed_reason && status === 'canceled' ? (knownReasons.has(view.closed_reason) ? t(`messagehub.notify.reason.${view.closed_reason}`) : view.closed_reason) : ''
    return <p className="text-[13px]" style={{ color: 'var(--cp-muted)' }}>{[resolved ? '' : t(`messagehub.notify.result.${status}`), reason, meta].filter(Boolean).join(' · ')}</p>
  })()

  return (
    <div
      ref={card}
      className={`mh-bubble mh-notify ${className}`}
      style={style}
      data-testid="notify-card"
      data-notify-id={data.notify_id}
      data-kind={kind}
      data-home={data.home}
      data-status={status ?? entry?.status ?? 'loading'}
      data-answer-state={answerState}
      data-message-id={messageObjId(message)}
    >
      <div className="flex items-center gap-2">
        <span className="mh-notify-icon flex h-8 w-8 shrink-0 items-center justify-center rounded-full" aria-hidden>{kind === 'input' ? <MessageCircleQuestion size={16} /> : <Bell size={16} />}</span>
        <div className="min-w-0 flex-1">
          <p className="truncate text-[12px] font-medium" style={{ color: 'var(--cp-muted)' }} data-testid="notify-source" title={source.agent_did ?? source.app_id}>{sourceName}{context ? ` · ${context}` : ''}</p>
          <div className="mt-0.5 flex flex-wrap items-center gap-1">
            {/* Only a level above normal is worth a tag; every other card would carry the same "Normal". */}
            {level !== 'normal' ? <span className="mh-notify-chip" data-level={level} data-testid="notify-level" title={t('messagehub.notify.levelHint')}>{t(`messagehub.notify.level.${level}`)}</span> : null}
            <span className="mh-notify-chip" style={{ '--mh-chip': resolved ? 'var(--cp-success)' : chip ? statusTone[chip] : 'var(--cp-muted)' } as CSSProperties} data-testid="notify-status" role="status">{t(statusKey)}</span>
          </div>
        </div>
      </div>
      {prompt.title ? <p className="mt-2 break-words text-[15px] font-medium leading-snug" data-testid="notify-title">{prompt.title}</p> : null}
      {prompt.message ? <p className="mt-1 whitespace-pre-wrap break-words text-[14px] leading-[1.45]" data-testid="notify-message"><LinkifiedText text={prompt.message} /></p> : null}
      {link ? <a className="mt-1.5 inline-flex items-center gap-1 text-[13px] underline underline-offset-2" style={{ color: 'var(--cp-accent)' }} href={link} target={link.startsWith('/') ? undefined : '_blank'} rel="noreferrer" onClick={event => { if (openAgentBrowserLink(link)) event.preventDefault(); else openAppLink(event) }} data-testid="notify-link"><ExternalLink size={13} aria-hidden />{t('messagehub.notify.openLink')}</a> : null}

      {canAct && kind === 'input' ? (
        <div className="mt-3 flex flex-col gap-1.5" data-testid="notify-controls" data-no-details>
          {options.length > 0 ? <div role="group" aria-label={t('messagehub.notify.options')} className="flex flex-col gap-1.5">
            {options.map(option => (
              <button key={option.value} type="button" className="mh-answer-option" aria-pressed={pending === `option:${option.value}`} disabled={locked} onClick={() => answer(`option:${option.value}`, { option: option.value })} data-testid="notify-option" data-option={option.value}>
                {pending === `option:${option.value}` ? <CircleDot size={16} aria-hidden style={{ color: 'var(--cp-accent)' }} /> : <Circle size={16} aria-hidden style={{ color: 'var(--cp-muted)' }} />}
                <span className="min-w-0 flex-1 break-words">{option.label}</span>
                {pending === `option:${option.value}` && answerState === 'submitting' ? <span className="text-[12px]">{t('messagehub.notify.submitting')}</span> : null}
              </button>
            ))}
          </div> : null}
          {textInput ? <form className="flex flex-col gap-1.5" onSubmit={event => { event.preventDefault(); if (text.trim()) answer('text', { text }) }}>
            <label className="sr-only" htmlFor={`notify-text-${data.notify_id}-${messageObjId(message)}`}>{textInput.label ?? t('messagehub.notify.textLabel')}</label>
            <textarea id={`notify-text-${data.notify_id}-${messageObjId(message)}`} className="mh-notify-input" rows={textInput.multiline === false ? 1 : 2} value={text} placeholder={textInput.placeholder ?? t(options.length ? 'messagehub.notify.textOther' : 'messagehub.notify.textPlaceholder')} disabled={locked} onChange={event => setText(event.target.value)} onKeyDown={event => { if (event.key === 'Enter' && (event.metaKey || event.ctrlKey) && text.trim()) { event.preventDefault(); answer('text', { text }) } }} data-testid="notify-text" />
            <div className="flex justify-end"><button type="submit" className="mh-notify-primary" disabled={locked || !text.trim()} data-testid="notify-submit">{t(pending === 'text' && !receipt ? 'messagehub.notify.submitting' : 'messagehub.notify.submit')}</button></div>
          </form> : null}
          <div className="flex justify-end"><button type="button" className="mh-answer-action" disabled={locked} onClick={() => { if (window.confirm(t('messagehub.notify.endQuestion'))) answer('dismiss', { dismiss: true }) }} data-testid="notify-dismiss">{t('messagehub.notify.dismiss')}</button></div>
        </div>
      ) : null}
      {canAct && kind === 'notice' ? (
        <div className="mt-3 flex flex-wrap items-center justify-end gap-2" data-testid="notify-controls" data-no-details>
          <button type="button" className="mh-answer-action" disabled={!!pending} onClick={() => run('dismiss', () => watch.dismiss(data.notify_id))} data-testid="notify-dismiss">{t('messagehub.notify.dismiss')}</button>
        </div>
      ) : null}

      {result ? <div className="mh-notify-result mt-3 rounded-xl px-3 py-2" data-testid="notify-result">{result}</div> : null}
      {receipt ? (
        <div className="mh-notify-result mt-3 flex flex-wrap items-center justify-end gap-2 rounded-xl px-3 py-2" data-no-details>
          <p className="min-w-0 flex-auto basis-40 text-[13px]" role="status" data-testid="notify-receipt">{t(`messagehub.notify.receipt.${receipt}`)}</p>
          {handleNotify === true ? (
            <button type="button" className="mh-notify-primary gap-1.5" disabled={entry?.checking} onClick={() => void watch.recheck(data.notify_id)} data-testid="notify-recheck">
              <RefreshCw size={14} aria-hidden className={entry?.checking ? 'motion-safe:animate-spin' : undefined} />
              {t(entry?.checking ? 'messagehub.notify.checking' : 'messagehub.notify.recheck')}
            </button>
          ) : null}
        </div>
      ) : null}
      {lost && closed && !receipt ? <p role="status" className="mt-2 text-[12px]" style={{ color: 'var(--cp-muted)' }} data-testid="notify-conflict">{t('messagehub.notify.handledElsewhere')}</p> : null}
      {entry?.stale && !answerState && !closed ? <p className="mt-2 text-[12px]" style={{ color: 'var(--cp-muted)' }}>{t('messagehub.notify.stale')}</p> : null}
      {entry && !answerState && entry.status !== 'ready' && entry.status !== 'loading' && !entry.view ? (
        <div className="mt-2 flex items-center gap-2 text-[12px]" style={{ color: 'var(--cp-muted)' }}>
          {entry.status === 'error' ? <button type="button" className="mh-answer-action" onClick={() => void watch.refresh(data.notify_id)} data-testid="notify-retry"><RefreshCw size={12} aria-hidden />{t('messagehub.retry')}</button> : null}
        </div>
      ) : null}
      {failure && !closed && !locked ? <p role="alert" className="mt-2 text-[12px]" style={{ color: 'var(--cp-danger)' }} data-testid="notify-error">{failure}</p> : null}
      {footer}
    </div>
  )
}
