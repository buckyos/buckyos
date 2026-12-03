/* The desktop top's browser controls (TODO §3.1): back, forward, reload / stop; the address with the "+" at its end;
 * home; the tabs. While home is shown the address is empty, an address entered there opens in the browser, back
 * returns to the page and reload reads home again. */

import { ArrowLeft, ArrowRight, House, Layers, Plus, RotateCw, X } from 'lucide-react'
import { useRef, useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { canOperate } from '../store/store'
import { displayUrl, toNavigableUrl } from './address'

/** The tabs of the browser, with how many there are, beside the menu. */
export function TabsButton({ onOpen }: { onOpen: () => void }) {
  const { t } = useI18n()
  const tabCount = useAgentBrowser((snapshot) => snapshot.group?.tabs.length ?? 0)
  return (
    <button type="button" className="ab-icon-button ab-tabs-button" aria-label={t('agentBrowser.tabs.open', 'Tabs: {{count}}', { count: tabCount })} aria-haspopup="dialog" data-testid="ab-tabs-button" onClick={onOpen}>
      <Layers size={18} aria-hidden />
      <span className="ab-tabs-count" data-testid="ab-tabs-count">{tabCount}</span>
    </button>
  )
}

/** Shows home, or goes back to the page from it. */
export function HomeButton() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home' && !snapshot.viewPending)
  return (
    <button type="button" className="ab-icon-button ab-home-button" aria-label={t('agentBrowser.nav.home', 'Home')} aria-pressed={home} data-testid="ab-home-button" onClick={() => (home ? store.showPage() : store.showHome())}>
      <House size={18} aria-hidden />
    </button>
  )
}

/**
 * Back, forward and reload (stop while loading): always there, greyed out when there is nowhere to go. `canReturn`:
 * the page was shown before, so back at home returns to it.
 */
export function NavButtons({ canReturn }: { canReturn: boolean }) {
  const store = useAgentBrowserStore()
  const site = useSiteController()
  const { t } = useI18n()
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home')
  const operable = useAgentBrowser(canOperate)
  const state = useAgentBrowser((snapshot) => snapshot.state)
  const loading = !home && (state?.loading ?? false)
  return (
    <div className="ab-nav" role="group" aria-label={t('agentBrowser.nav.label', 'Navigation')}>
      <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.nav.back', 'Back')} disabled={home ? !canReturn : !operable || !state?.can_go_back} data-testid="ab-back" onClick={() => (home ? store.showPage() : store.nav('back'))}><ArrowLeft size={18} aria-hidden /></button>
      <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.nav.forward', 'Forward')} disabled={home || !operable || !state?.can_go_forward} data-testid="ab-forward" onClick={() => store.nav('forward')}><ArrowRight size={18} aria-hidden /></button>
      <button
        type="button"
        className="ab-icon-button"
        aria-label={loading ? t('agentBrowser.nav.stop', 'Stop') : t('agentBrowser.nav.reload', 'Reload')}
        disabled={!home && (!operable || !state?.active_tab_id)}
        data-testid="ab-reload"
        data-loading={loading ? 'true' : undefined}
        onClick={() => (home ? void site.load() : store.nav(loading ? 'stop' : 'reload'))}
      >
        {loading ? <X size={18} aria-hidden /> : <RotateCw size={17} aria-hidden />}
      </button>
    </div>
  )
}

/** The address, with the "+" that gives the Agent a task at its end. At home it is empty and opens what is entered in the browser. */
export function AddressField({ onPlus }: { onPlus: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home')
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const url = useAgentBrowser((snapshot) => snapshot.state?.url ?? '')
  const operable = useAgentBrowser(canOperate)
  const inputRef = useRef<HTMLInputElement>(null)
  const [draft, setDraft] = useState<string | null>(null)
  const shown = home ? '' : url

  const submit = (event: React.FormEvent) => {
    event.preventDefault()
    if (draft === null) return
    if (home) {
      const target = toNavigableUrl(draft)
      if (!target) return
      inputRef.current?.blur()
      store.openInPage(target)
    } else if (store.navigate(draft)) inputRef.current?.blur()
  }

  return (
    <form className="ab-address-field" data-testid="ab-address" data-home={home ? 'true' : undefined} onSubmit={submit}>
      <input
        ref={inputRef}
        className="ab-address-input"
        data-testid="ab-address-input"
        type="text"
        inputMode="url"
        enterKeyHint="go"
        autoCapitalize="off"
        autoCorrect="off"
        autoComplete="off"
        spellCheck={false}
        aria-label={t('agentBrowser.address.label', 'Address')}
        placeholder={t('agentBrowser.address.placeholder', 'Search or enter an address')}
        readOnly={!operable}
        value={draft ?? displayUrl(shown)}
        onFocus={(event) => {
          if (!operable) return
          setDraft(shown)
          const input = event.currentTarget
          window.requestAnimationFrame(() => { if (document.activeElement === input) input.select() })
        }}
        onBlur={() => setDraft(null)}
        onChange={(event) => setDraft(event.target.value)}
        onKeyDown={(event) => { if (event.key === 'Escape') { event.stopPropagation(); event.currentTarget.blur() } }}
      />
      <button
        type="button"
        className="ab-icon-button ab-plus"
        aria-label={t('agentBrowser.plus.button', 'Give {{name}} a task', { name })}
        title={t('agentBrowser.plus.button', 'Give {{name}} a task', { name })}
        aria-haspopup="dialog"
        data-testid="ab-plus"
        onMouseDown={(event) => event.preventDefault()}
        onClick={onPlus}
      >
        <Plus size={18} aria-hidden />
      </button>
    </form>
  )
}
