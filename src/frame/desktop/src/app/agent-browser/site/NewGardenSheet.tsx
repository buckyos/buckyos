/* "New secret garden": what the owner wants it to be — its title and App name, the sources it reads, websites to add
 * for it, a line for the Agent — sent to the browser conversation as the fixed request (K17). The Agent builds the
 * App in a Work and installs it; it shows in the gardens once it is there. */

import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { normalizeUrl, siteOfHost } from '../reflow/library'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser } from '../store/context'
import { SourceChecks } from './GardenSheet'
import { GARDEN_APP } from './services'
import { useSite, useSiteController } from './useSite'

const NAME_MAX = 32

/** The App name a title suggests: lower case letters and digits, dashes between (nothing for a title in other scripts). */
const nameOf = (title: string): string => title.toLowerCase().normalize('NFKD').replace(/[^a-z0-9]+/g, '-').replace(/^-+|-+$/g, '').slice(0, NAME_MAX).replace(/-+$/, '')

/** The addresses of a box with one per line: the websites, and the lines that are not one. */
function addresses(text: string): { urls: string[]; wrong: string[] } {
  const urls: string[] = []
  const wrong: string[] = []
  for (const line of text.split('\n').map((item) => item.trim()).filter(Boolean)) {
    try {
      const { url, host } = normalizeUrl(/^[a-z][a-z0-9+.-]*:/i.test(line) ? line : `https://${line}`)
      if (!host.includes('.')) throw Error(`not a website: ${line}`)
      siteOfHost(host)
      if (!urls.includes(url)) urls.push(url)
    } catch {
      wrong.push(line)
    }
  }
  return { urls, wrong }
}

export function NewGardenSheet({ onClose }: { onClose: () => void }) {
  const controller = useSiteController()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const gardens = useSite((snapshot) => snapshot.gardens)
  const pending = useSite((snapshot) => snapshot.pendingGardens)
  const [title, setTitle] = useState('')
  const [name, setName] = useState<string | null>(null)
  const [chosen, setChosen] = useState<ReadonlySet<string>>(new Set())
  const [websites, setWebsites] = useState('')
  const [note, setNote] = useState('')
  const [busy, setBusy] = useState(false)
  const slug = name ?? nameOf(title)
  const { urls, wrong } = addresses(websites)
  const taken = [...(gardens ?? []).map((garden) => garden.appId), ...pending.map((garden) => garden.name)].includes(`garden-${slug}`)
  const nameError = !slug ? '' : !GARDEN_APP.test(`garden-${slug}`) ? t('agentBrowser.site.newGarden.nameInvalid', 'Use lower case letters, digits and dashes, at most 32.') : taken ? t('agentBrowser.site.newGarden.nameTaken', 'You have a garden with this name already.') : ''
  const ready = !!title.trim() && !!slug && !nameError && wrong.length === 0 && (chosen.size > 0 || urls.length > 0) && !!agent?.agentId && !agent.readOnly
  const toggle = (source: string) => setChosen((before) => {
    const next = new Set(before)
    if (!next.delete(source)) next.add(source)
    return next
  })
  const send = async () => {
    if (!ready) return
    setBusy(true)
    const sent = await controller.requestGarden({ name: slug, title, sources: [...chosen], urls, note })
    setBusy(false)
    if (sent) onClose()
  }
  const agentName = agent?.name ?? ''
  return (
    <Sheet
      testId="ab-new-garden-sheet"
      title={t('agentBrowser.site.newGarden.title', 'New secret garden')}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-new-garden-cancel" onClick={onClose}>{t('common.cancel')}</button>
        <button type="button" className="ab-button ab-button-primary" disabled={!ready || busy} data-testid="ab-new-garden-send" onClick={() => void send()}>{t('agentBrowser.site.newGarden.send', 'Ask {{name}} to build it', { name: agentName })}</button>
      </>}
    >
      <p className="ab-dialog-message">{t('agentBrowser.site.newGarden.body', 'A garden is a reading website of your own, made of the sources you choose. {{name}} builds it as an App of your Zone; only you can open it until you invite people.', { name: agentName })}</p>
      <label className="ab-field-label">
        {t('agentBrowser.site.newGarden.titleLabel', 'Title')}
        <input className="ab-field" data-testid="ab-new-garden-title" type="text" maxLength={60} enterKeyHint="next" value={title} onChange={(event) => setTitle(event.target.value)} />
      </label>
      <label className="ab-field-label">
        {t('agentBrowser.site.newGarden.nameLabel', 'App name')}
        <span className="ab-field-prefixed">
          <span className="ab-field-prefix" aria-hidden>garden-</span>
          <input
            className="ab-field"
            data-testid="ab-new-garden-name"
            type="text"
            maxLength={NAME_MAX}
            autoCapitalize="off"
            autoCorrect="off"
            spellCheck={false}
            enterKeyHint="next"
            aria-invalid={nameError ? 'true' : undefined}
            value={slug}
            onChange={(event) => setName(event.target.value.toLowerCase())}
          />
        </span>
        <span className={nameError ? 'ab-field-error' : 'ab-field-hint'} data-testid="ab-new-garden-name-hint">{nameError || t('agentBrowser.site.newGarden.nameHint', 'Part of its address. Lower case letters, digits and dashes.')}</span>
      </label>
      <h3 className="ab-list-heading">{t('agentBrowser.site.newGarden.sources', 'Sources it reads')}</h3>
      <SourceChecks chosen={chosen} onToggle={toggle} testId="ab-new-garden-sources" />
      <label className="ab-field-label">
        {t('agentBrowser.site.newGarden.websites', 'Websites to add for it, one address per line')}
        <textarea className="ab-field ab-field-area" data-testid="ab-new-garden-websites" rows={3} autoCapitalize="off" autoCorrect="off" spellCheck={false} value={websites} onChange={(event) => setWebsites(event.target.value)} />
        {wrong.length > 0 ? <span className="ab-field-error" data-testid="ab-new-garden-websites-wrong">{t('agentBrowser.site.newGarden.websitesWrong', 'Not a website: {{lines}}', { lines: wrong.join(t('agentBrowser.site.listSeparator', ', ')) })}</span> : null}
      </label>
      <label className="ab-field-label">
        {t('agentBrowser.site.add.note', 'Anything {{name}} should know? (optional)', { name: agentName })}
        <input className="ab-field" data-testid="ab-new-garden-note" type="text" maxLength={200} enterKeyHint="done" value={note} onChange={(event) => setNote(event.target.value)} />
      </label>
    </Sheet>
  )
}
