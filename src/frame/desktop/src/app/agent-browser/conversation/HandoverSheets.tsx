/* "Let the Agent continue" from the avatar's menu (TODO §3.5): the message that goes with the page can be changed. */

import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import './conversation.css'

export function ContinueSheet({ onClose }: { onClose: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const requested = useAgentBrowser((snapshot) => !!snapshot.group?.handover)
  const [text, setText] = useState(() => (requested ? t('agentBrowser.continue.default', 'Done, please continue.') : t('agentBrowser.continue.defaultOwn', 'I am done here, please continue.')))
  const label = t('agentBrowser.continue.message', 'Message to {{name}}', { name })
  return (
    <Sheet
      testId="ab-continue-sheet"
      title={t('agentBrowser.continue.title', 'Let {{name}} continue', { name })}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-continue-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-primary" data-testid="ab-continue-confirm" onClick={() => { onClose(); void store.resumeTask(text) }}>{t('agentBrowser.continue.confirm', 'Continue')}</button>
      </>}
    >
      <p className="ab-dialog-message">{t('agentBrowser.continue.body', '{{name}} gets the page back and goes on from the page as it is now, with this message.', { name })}</p>
      <label className="ab-note-label" htmlFor="ab-continue-note">{label}</label>
      <textarea id="ab-continue-note" className="ab-note-field" data-testid="ab-continue-note" value={text} onChange={(event) => setText(event.target.value)} />
      {text.trim() ? null : <p className="ab-note-hint" role="note" data-testid="ab-continue-empty">{t('agentBrowser.continue.empty', 'Without a message {{name}} only gets the page back.', { name })}</p>}
    </Sheet>
  )
}
