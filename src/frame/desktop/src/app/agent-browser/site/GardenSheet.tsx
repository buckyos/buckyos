/* One garden: the App to open, the sources it may read (written into `spider.json` `gardens` by the owner directly,
 * Spider–garden split TODO §3.4), a website to add for it (asked of the Agent with `Garden:`), and who can open it —
 * the App's availability, changed in the App's settings. */

import { ExternalLink, Settings2 } from 'lucide-react'
import { useEffect, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { displayUrl } from '../shell/address'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser } from '../store/context'
import type { AddOutcome } from './controller'
import { displayState, sourceOf } from './data'
import { gardenName, getReadingServices, type GardenApp, type GardenAudience } from './services'
import { audienceText, SOURCE_TONES, sourceText } from './status'
import { useSite, useSiteController } from './useSite'

const sameSet = (a: ReadonlySet<string>, b: readonly string[]) => a.size === b.length && b.every((item) => a.has(item))

/** Ticks of sources, as the bookmarks and the new garden have them. */
export function SourceChecks({ chosen, onToggle, testId }: { chosen: ReadonlySet<string>; onToggle: (id: string) => void; testId: string }) {
  const { t, locale } = useI18n()
  const spider = useSite((snapshot) => snapshot.spider)
  const feeds = useSite((snapshot) => snapshot.feeds)
  if (!spider || spider.sources.length === 0) return <p className="ab-sheet-empty" data-testid={`${testId}-empty`}>{t('agentBrowser.site.garden.noSources', 'You have no sources yet. Add websites below.')}</p>
  return (
    <ul className="ab-list" data-testid={testId}>
      {spider.sources.map((source) => {
        const state = displayState(spider, source, feeds[source.id] ?? null)
        return (
          <li key={source.id}>
            <button type="button" role="checkbox" aria-checked={chosen.has(source.id)} className="ab-list-item ab-source-check" data-testid={`${testId}-source`} data-source={source.id} data-tone={SOURCE_TONES[state]} onClick={() => onToggle(source.id)}>
              <span className="ab-check" aria-hidden />
              <span className="ab-list-text">
                <span className="ab-list-title">{source.title}</span>
                <span className="ab-list-detail">{source.needs === 'login' ? t('agentBrowser.site.garden.needsLogin', 'Needs your sign-in') : sourceText(t, locale, state, source, feeds[source.id] ?? null)}</span>
              </span>
            </button>
          </li>
        )
      })}
    </ul>
  )
}

/** A website to add for a garden; one the owner reads already is ticked instead. */
function AddForGarden({ garden, onKnown }: { garden: GardenApp; onKnown: (source: string) => void }) {
  const controller = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const spider = useSite((snapshot) => snapshot.spider)
  const [url, setUrl] = useState('')
  const [outcome, setOutcome] = useState<AddOutcome | null>(null)
  const add = () => {
    const address = url.trim()
    if (!address) return
    const known = spider ? sourceOf(spider, /^https?:\/\//i.test(address) ? address : `https://${address}`) : null
    if (known) {
      onKnown(known.id)
      setOutcome('known')
    } else setOutcome(controller.requestAdd({ url: /^https?:\/\//i.test(address) ? address : `https://${address}`, title: '', note: '', garden: garden.id }))
    setUrl('')
  }
  const said: Record<AddOutcome, string> = {
    queued: t('agentBrowser.site.garden.addQueued', '{{name}} is asked to add it. This garden reads it once it is ready.', { name }),
    known: t('agentBrowser.site.garden.addKnown', 'It is one of your sources already: it is ticked above.'),
    pending: t('agentBrowser.site.garden.addPending', 'It is being added already.'),
    invalid: t('agentBrowser.site.garden.addInvalid', 'Enter the address of a website.'),
  }
  return (
    <>
      <p className="ab-garden-hint">{t('agentBrowser.site.garden.addLabel', 'Address of a website for this garden')}</p>
      <form className="ab-inline-form" onSubmit={(event) => { event.preventDefault(); add() }}>
        <input
          className="ab-field"
          data-testid="ab-garden-add-url"
          type="text"
          inputMode="url"
          enterKeyHint="go"
          autoCapitalize="off"
          autoCorrect="off"
          spellCheck={false}
          aria-label={t('agentBrowser.site.garden.addLabel', 'Address of a website for this garden')}
          placeholder={t('agentBrowser.site.garden.addPlaceholder', 'https://…')}
          value={url}
          onChange={(event) => setUrl(event.target.value)}
        />
        <button type="submit" className="ab-button" disabled={!url.trim()} data-testid="ab-garden-add">{t('agentBrowser.site.add.confirm', 'Add')}</button>
      </form>
      {outcome ? <p className="ab-form-said" role="status" data-testid="ab-garden-add-said" data-outcome={outcome}>{said[outcome]}</p> : null}
    </>
  )
}

export function GardenSheet({ id, onClose }: { id: string; onClose: () => void }) {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const garden = useSite((snapshot) => snapshot.gardens?.find((item) => item.id === id) ?? null)
  const spider = useSite((snapshot) => snapshot.spider)
  const grant = spider?.gardens[id]
  const [chosen, setChosen] = useState<ReadonlySet<string>>(() => new Set(grant?.sources ?? []))
  const [login, setLogin] = useState(grant?.login ?? false)
  const [audience, setAudience] = useState<GardenAudience | null | undefined>(undefined)
  const [busy, setBusy] = useState(false)
  useEffect(() => {
    if (!garden) return
    let alive = true
    void getReadingServices().then((services) => services.audience(garden)).then((found) => { if (alive) setAudience(found) }, () => { if (alive) setAudience(null) })
    return () => { alive = false }
  }, [garden])
  if (!garden) return null
  const title = gardenName(garden, locale, grant?.title)
  const toggle = (source: string) => setChosen((before) => {
    const next = new Set(before)
    if (!next.delete(source)) next.add(source)
    return next
  })
  const tick = (source: string) => setChosen((before) => new Set(before).add(source))
  const needsLogin = spider?.sources.some((source) => chosen.has(source.id) && source.needs === 'login') ?? false
  const changed = !sameSet(chosen, grant?.sources ?? []) || (needsLogin && login !== (grant?.login ?? false))
  const save = async () => {
    setBusy(true)
    await controller.grantGarden(garden, title, { sources: [...chosen], login: needsLogin && login })
    setBusy(false)
  }
  return (
    <Sheet
      testId="ab-garden-sheet"
      title={title}
      onClose={onClose}
      footer={<>
        <button type="button" className="ab-button" data-testid="ab-garden-open" onClick={() => void controller.openGarden(garden)}><ExternalLink size={16} aria-hidden />{t('agentBrowser.site.garden.open', 'Open')}</button>
        <button type="button" className="ab-button ab-button-primary" disabled={!changed || busy} data-testid="ab-garden-save" onClick={() => void save()}>{t('agentBrowser.site.garden.save', 'Save')}</button>
      </>}
    >
      <p className="ab-page-ref" data-testid="ab-garden-address">
        <span className="ab-page-ref-url">{garden.url ? displayUrl(garden.url) : garden.appId}</span>
        <span className="ab-page-ref-url">{t('agentBrowser.site.garden.version', 'Version {{version}}', { version: garden.version })}</span>
      </p>

      <h3 className="ab-list-heading">{t('agentBrowser.site.garden.sources', 'Sources it reads')}</h3>
      <SourceChecks chosen={chosen} onToggle={toggle} testId="ab-garden-sources" />
      {needsLogin ? (
        <button type="button" role="switch" aria-checked={login} className="ab-list-item ab-garden-login" data-testid="ab-garden-login" onClick={() => setLogin(!login)}>
          <span className="ab-list-text">
            <span className="ab-list-title">{t('agentBrowser.site.garden.login', 'Visitors also read what needs your sign-in')}</span>
            <span className="ab-list-detail">{t('agentBrowser.site.garden.loginHint', 'Off: only you see the articles of sources that need your sign-in.')}</span>
          </span>
          <span className="ab-switch" aria-hidden />
        </button>
      ) : null}
      <AddForGarden garden={garden} onKnown={tick} />

      <h3 className="ab-list-heading">{t('agentBrowser.site.garden.access', 'Who can open it')}</h3>
      <div className="ab-garden-access">
        <p className="ab-garden-audience" data-testid="ab-garden-audience" data-preset={audience?.preset}>
          {audience === undefined ? '…' : audience === null ? t('agentBrowser.site.garden.audienceUnknown', 'Could not be read.') : audienceText(t, audience)}
        </p>
        <button type="button" className="ab-button" data-testid="ab-garden-settings" onClick={() => void controller.openGardenSettings(garden)}><Settings2 size={16} aria-hidden />{t('agentBrowser.site.garden.settings', 'App settings')}</button>
      </div>
      <p className="ab-garden-hint">{t('agentBrowser.site.garden.accessHint', 'A new garden is yours alone. Invite people or make it public in its App settings.')}</p>
    </Sheet>
  )
}
