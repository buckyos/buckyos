/* The "+" at the end of the address (TODO §3.4): what can be done for the website on the screen. Its two items are the
 * two ways out of a page — a task for the Agent on this website, or the website as one of the owner's sources — in the
 * order `browser.page_hint` suggests. Without a website to act on (home, a blank tab) it is the task's box at once.
 * Every task goes to the browser conversation, whose Agent does one at a time: the confirmation says whether it starts
 * now or waits in the queue. */

import { BookOpen, Check, ListChecks } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import type { PageHint } from '../api/types'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { agentFree, tasksAhead } from '../tasks/model'
import { displayUrl } from './address'
import { Sheet } from './Sheet'

type Page = { url: string; title: string }
type Choice = 'task' | 'add'

const ORDER: Record<PageHint['hint'], Choice[]> = { reading: ['add', 'task'], unknown: ['add', 'task'], task: ['task', 'add'] }

const hostOf = (url: string): string => {
  try { return new URL(url).hostname || url } catch { return url }
}

/** What the confirmation of a new task says: given to the Agent now, or queued behind the tasks ahead. */
function useConfirmLabel(): string {
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const free = useAgentBrowser(agentFree)
  const halted = useAgentBrowser((snapshot) => !!snapshot.tasks?.halted)
  const ahead = useAgentBrowser((snapshot) => tasksAhead(snapshot.tasks))
  if (halted) return t('agentBrowser.task.confirmHalted', 'Add to the queue (the queue is stopped)')
  if (free) return t('agentBrowser.task.confirmNow', 'Give it to {{name}}', { name })
  return t('agentBrowser.task.confirmQueue', 'Add to the queue ({{count}} ahead)', { count: Math.max(1, ahead) })
}

/** When the task starts: now, after the ones ahead, or once the stopped queue is continued. */
function QueueNote() {
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const free = useAgentBrowser(agentFree)
  const halted = useAgentBrowser((snapshot) => !!snapshot.tasks?.halted)
  if (free && !halted) return null
  return (
    <p className="ab-note-hint" role="note" data-testid="ab-queue-note">
      {halted
        ? t('agentBrowser.task.haltedHint', 'The queue is stopped after a task that did not succeed: this one waits until you continue the queue in Home.')
        : t('agentBrowser.task.queueHint', '{{name}} is busy: this starts after the tasks ahead, and the page stays yours meanwhile.', { name })}
    </p>
  )
}

function PageRef({ page, testId }: { page: Page; testId: string }) {
  return (
    <p className="ab-page-ref" data-testid={testId}>
      {page.title ? <span className="ab-page-ref-title">{page.title}</span> : null}
      <span className="ab-page-ref-url">{displayUrl(page.url)}</span>
    </p>
  )
}

/** A task for the Agent (K6 "Please do this task in my browser."): with the page it starts from, or without one (`page: null`). */
export function TaskSheet({ page, onClose }: { page: Page | null; onClose: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const busy = useAgentBrowser((snapshot) => snapshot.pending !== null)
  const confirmLabel = useConfirmLabel()
  const [note, setNote] = useState('')
  const label = t('agentBrowser.task.note', 'What should it do?')
  const confirm = () => {
    if (!note.trim()) return
    onClose()
    void store.giveTask({ ...(page ? { url: page.url, title: page.title } : {}), note })
  }
  return (
    <Sheet
      testId="ab-task-sheet"
      title={t('agentBrowser.task.title', 'A task for {{name}}', { name })}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-task-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-primary" disabled={busy || !note.trim()} data-testid="ab-task-confirm" onClick={confirm}>{confirmLabel}</button>
      </>}
    >
      <p className="ab-dialog-message">{page ? t('agentBrowser.task.bodyPage', '{{name}} starts from this page.', { name }) : t('agentBrowser.task.bodyNoPage', 'Tell {{name}} what to do. It opens the websites it needs.', { name })}</p>
      {page ? <PageRef page={page} testId="ab-task-page" /> : null}
      <textarea className="ab-note-field" data-testid="ab-task-note" aria-label={label} placeholder={label} autoFocus value={note} onChange={(event) => setNote(event.target.value)} />
      <QueueNote />
    </Sheet>
  )
}

/** Adding the website as a source: what happens, and a line the owner may add for the Agent. */
function AddSourceSheet({ page, onClose }: { page: Page; onClose: () => void }) {
  const site = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const confirmLabel = useConfirmLabel()
  const [note, setNote] = useState('')
  const confirm = () => {
    onClose()
    site.requestAdd({ url: page.url, title: page.title, note })
  }
  return (
    <Sheet
      testId="ab-add-sheet"
      title={t('agentBrowser.addSource.title', 'Add {{site}} to your sources', { site: hostOf(page.url) })}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-add-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-primary" data-testid="ab-add-confirm" onClick={confirm}>{confirmLabel}</button>
      </>}
    >
      <p className="ab-dialog-message">{t('agentBrowser.addSource.body', '{{name}} looks at the website, works out how to collect it and syncs it a first time. From then on it keeps it up to date: its articles go to your HomeStation and the gardens you choose. Adding it is a task of its own, in the same queue as the others.', { name })}</p>
      <PageRef page={page} testId="ab-add-page" />
      <label className="ab-note-label" htmlFor="ab-add-note">{t('agentBrowser.addSource.note', 'Anything {{name}} should know? (optional)', { name })}</label>
      <input
        id="ab-add-note"
        className="ab-field"
        data-testid="ab-add-note"
        type="text"
        maxLength={200}
        enterKeyHint="done"
        value={note}
        onChange={(event) => setNote(event.target.value)}
        onKeyDown={(event) => { if (event.key === 'Enter' && !event.nativeEvent.isComposing) confirm() }}
      />
      <QueueNote />
    </Sheet>
  )
}

function ChoiceItem({ choice, first, icon, title, detail, disabled, onClick }: { choice: Choice; first: boolean; icon: ReactNode; title: string; detail: string; disabled?: boolean; onClick: () => void }) {
  return (
    <li>
      <button type="button" className="ab-list-item ab-plus-choice" data-first={first ? 'true' : undefined} disabled={disabled} data-testid={`ab-plus-${choice}`} onClick={onClick}>
        {icon}
        <span className="ab-list-text">
          <span className="ab-list-title">{title}</span>
          <span className="ab-list-detail">{detail}</span>
        </span>
      </button>
    </li>
  )
}

/** The list for a website, then the box of the item chosen. */
function PlusList({ page, onClose }: { page: Page; onClose: () => void }) {
  const store = useAgentBrowserStore()
  const site = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  // What the website is to the reading follows the Spider library and the adds under way.
  useSite((snapshot) => snapshot.spider)
  useSite((snapshot) => snapshot.adds)
  const [hint, setHint] = useState<PageHint['hint'] | null>(null)
  const [step, setStep] = useState<'choose' | Choice>('choose')
  useEffect(() => {
    let alive = true
    void store.pageHint().then((value) => { if (alive) setHint(value) })
    return () => { alive = false }
  }, [store])
  const source = site.sourceStateOf(page.url)
  if (step === 'task') return <TaskSheet page={page} onClose={onClose} />
  if (step === 'add') return <AddSourceSheet page={page} onClose={onClose} />
  const host = hostOf(page.url)
  const items: Record<Choice, (first: boolean) => ReactNode> = {
    task: (first) => <ChoiceItem key="task" choice="task" first={first} icon={<ListChecks size={20} aria-hidden />} title={t('agentBrowser.plus.task', 'Ask {{name}} to do something on this website', { name })} detail={t('agentBrowser.plus.taskHint', 'It starts from this page. Say what you want done.')} onClick={() => setStep('task')} />,
    add: (first) => source.state === 'source'
      ? <ChoiceItem key="add" choice="add" first={first} icon={<Check size={20} aria-hidden />} title={t('agentBrowser.plus.source', 'Already one of your sources')} detail={t('agentBrowser.plus.sourceHint', 'See everything {{site}} brought in HomeStation.', { site: source.title || host })} onClick={() => { onClose(); site.openSourceFeeds(source.sourceId) }} />
      : source.state === 'adding'
        ? <ChoiceItem key="add" choice="add" first={first} icon={<LoadingOrb size={20} decorative />} title={t('agentBrowser.plus.adding', 'Being added to your sources')} detail={t('agentBrowser.plus.addingHint', '{{name}} is setting it up. It shows in your sources when it is ready.', { name })} disabled onClick={() => undefined} />
        : <ChoiceItem key="add" choice="add" first={first} icon={<BookOpen size={20} aria-hidden />} title={t('agentBrowser.plus.add', 'Add this website to your sources')} detail={t('agentBrowser.plus.addHint', '{{name}} collects {{site}} from now on: new articles go to your HomeStation and your gardens.', { name, site: host })} onClick={() => setStep('add')} />,
  }
  return (
    <Sheet testId="ab-plus-sheet" title={t('agentBrowser.plus.title', 'For this website')} onClose={onClose}>
      <PageRef page={page} testId="ab-plus-page" />
      <ul className="ab-list" data-testid="ab-plus-choices" data-hint={hint ?? undefined} data-source={source.state}>
        {ORDER[hint ?? 'unknown'].map((choice, index) => items[choice](index === 0))}
      </ul>
    </Sheet>
  )
}

/** The "+": the list for the website on the screen, or the task's box when there is no website. */
export function PlusSheet({ onClose }: { onClose: () => void }) {
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home')
  const url = useAgentBrowser((snapshot) => snapshot.state?.url ?? '')
  const title = useAgentBrowser((snapshot) => snapshot.state?.title ?? '')
  // The page it was opened for, kept while the box is up.
  const [page] = useState<Page | null>(() => (!home && /^https?:\/\//i.test(url) ? { url, title } : null))
  return page ? <PlusList page={page} onClose={onClose} /> : <TaskSheet page={null} onClose={onClose} />
}
