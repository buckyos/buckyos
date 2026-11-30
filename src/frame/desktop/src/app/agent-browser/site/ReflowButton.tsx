/* "Reflow" for the original page: beside its address on a desktop, in the title row's menu on a phone. A page the
 * owner already has (tidied before, its website a source or being added) opens in home mode at once. For any
 * other page the owner says what is wanted: the website as a lasting source, the Agent doing something on
 * this page, or this one page tidied. `browser.page_hint` decides which comes first. */

import { BookOpen, FileText, LayoutList, ListChecks } from 'lucide-react'
import type { ReactNode } from 'react'
import { useI18n } from '../../../i18n/provider'
import type { PageHint } from '../api/types'
import { HandToAgentSheet } from '../conversation/HandoverSheets'
import { displayUrl } from '../shell/address'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser } from '../store/context'
import { RequestSheet } from './RequestSheet'
import { useReflowAction, type ReflowAction, type ReflowAsked, type ReflowChoice } from './useReflowAction'

const ORDER: Record<PageHint['hint'], ReflowChoice[]> = { reading: ['add', 'task', 'tidy'], unknown: ['add', 'task', 'tidy'], task: ['task', 'add', 'tidy'] }

function ChoiceSheet({ asked, onChoose, onClose }: { asked: ReflowAsked; onChoose: (choice: ReflowChoice) => void; onClose: () => void }) {
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  let host = asked.url
  try { host = new URL(asked.url).hostname } catch { /* shown as it is */ }
  const choices: Record<ReflowChoice, { icon: ReactNode; title: string; detail: string }> = {
    add: { icon: <BookOpen size={20} aria-hidden />, title: t('agentBrowser.site.reflow.add', 'Add to my reading'), detail: t('agentBrowser.site.reflow.addHintSource', '{{name}} keeps collecting {{site}}: new articles go to your HomeStation and your gardens.', { name, site: host }) },
    task: { icon: <ListChecks size={20} aria-hidden />, title: t('agentBrowser.site.reflow.task', 'Ask {{name}} to do something here', { name }), detail: t('agentBrowser.site.reflow.taskHint', 'Hand it this page and say what you want done.') },
    tidy: { icon: <FileText size={20} aria-hidden />, title: t('agentBrowser.site.reflow.tidy', 'Tidy this page only'), detail: t('agentBrowser.site.reflow.tidyHint', 'A version of just this page that is easy to read on your phone.') },
  }
  return (
    <Sheet testId="ab-reflow-sheet" title={t('agentBrowser.site.reflow.title', 'Reflow')} onClose={onClose}>
      <p className="ab-page-ref" data-testid="ab-reflow-page">
        {asked.title ? <span className="ab-page-ref-title">{asked.title}</span> : null}
        <span className="ab-page-ref-url">{displayUrl(asked.url)}</span>
      </p>
      <ul className="ab-list" data-testid="ab-reflow-choices" data-hint={asked.hint}>
        {ORDER[asked.hint].map((choice, index) => (
          <li key={choice}>
            <button type="button" className="ab-list-item ab-choice" data-first={index === 0 ? 'true' : undefined} data-testid={`ab-reflow-choice-${choice}`} onClick={() => onChoose(choice)}>
              {choices[choice].icon}
              <span className="ab-list-text">
                <span className="ab-list-title">{choices[choice].title}</span>
                <span className="ab-list-detail">{choices[choice].detail}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </Sheet>
  )
}

/** What Reflow asks the owner, given `useReflowAction`: the choices, then the request chosen (or the handover). */
export function ReflowSheets({ reflow }: { reflow: ReflowAction }) {
  const { asked, step, choose, close } = reflow
  if (!asked) return null
  return step === 'task' ? <HandToAgentSheet onClose={close} />
    : step === 'choose' ? <ChoiceSheet asked={asked} onChoose={choose} onClose={close} />
    : <RequestSheet kind={step} url={asked.url} title={asked.title} onClose={close} />
}

export function ReflowButton() {
  const { t } = useI18n()
  const reflow = useReflowAction()
  const label = t('agentBrowser.site.reflow.button', 'Reflow')
  return (
    <>
      <button type="button" className="ab-button ab-reflow-button" aria-label={label} aria-haspopup="dialog" title={label} disabled={reflow.busy || !reflow.available} data-testid="ab-reflow-button" onClick={reflow.press}>
        <LayoutList size={18} aria-hidden className={reflow.busy ? 'ab-spin' : undefined} /><span className="ab-reflow-button-label">{label}</span>
      </button>
      <ReflowSheets reflow={reflow} />
    </>
  )
}
