/* The App's own panels: the tabs of the browser, and the settings. */

import { House, Plus, Trash2, Users, X } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { QualityItem } from '../screen/QualityItem'
import { sourceOf } from '../site/data'
import { useSite } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { canOperate } from '../store/store'
import { displayUrl } from './address'
import { Sheet } from './Sheet'

const hostOf = (url: string): string => {
  try { return new URL(url).hostname } catch { return '' }
}

/**
 * The tabs of the browser (TODO §3.2): switch, close, open a new one. A tab on one of the owner's sources is in green.
 * On a phone it comes down from the title and starts with home, which is always there.
 */
export function TabsSheet({ onClose }: { onClose: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const mobile = useFormFactor() === 'mobile'
  const tabs = useAgentBrowser((snapshot) => snapshot.group?.tabs)
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home')
  const operable = useAgentBrowser(canOperate)
  const spider = useSite((snapshot) => snapshot.spider)
  const pick = (tabId: string) => {
    store.showTab(tabId)
    onClose()
  }
  return (
    <Sheet testId="ab-tabs" title={t('agentBrowser.tabs.title', 'Tabs')} from={mobile ? 'top' : undefined} onClose={onClose}>
      <ul className="ab-list" data-testid="ab-tab-list">
        {mobile ? (
          <li className="ab-tab-row" data-testid="ab-tab-home" data-active={home ? 'true' : 'false'}>
            <button type="button" className="ab-list-item" aria-current={home ? 'page' : undefined} data-testid="ab-tab-home-open" onClick={() => { store.showHome(); onClose() }}>
              <House size={18} aria-hidden />
              <span className="ab-list-text"><span className="ab-list-title">{t('agentBrowser.tabs.home', 'Home')}</span></span>
            </button>
          </li>
        ) : null}
        {(tabs ?? []).map((tab) => {
          const current = tab.active && !home
          const source = spider ? sourceOf(spider, tab.url) : null
          return (
            <li key={tab.tab_id} className="ab-tab-row" data-testid="ab-tab" data-active={current ? 'true' : 'false'} data-source={source ? 'true' : undefined}>
              <button type="button" className="ab-list-item" aria-current={current ? 'page' : undefined} disabled={!operable && !tab.active} data-testid={`ab-tab-${tab.tab_id}`} onClick={() => pick(tab.tab_id)}>
                <span className="ab-list-text">
                  <span className="ab-list-title">{tab.title || t('agentBrowser.tabs.blank', 'New tab')}</span>
                  <span className="ab-list-detail">
                    {tab.loading ? t('agentBrowser.tabs.loading', 'Loading…') : hostOf(tab.url) || displayUrl(tab.url)}
                    {source ? <span className="ab-sr-only">{` · ${t('agentBrowser.tabs.source', 'one of your sources')}`}</span> : null}
                  </span>
                </span>
              </button>
              {/* Home does not connect the screen, which closes a tab: tabs are closed on the page. */}
              {home ? null : <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.tabs.close', 'Close tab')} disabled={!operable} data-testid={`ab-tab-close-${tab.tab_id}`} onClick={() => store.closeTab(tab.tab_id)}><X size={16} aria-hidden /></button>}
            </li>
          )
        })}
        <li>
          <button type="button" className="ab-list-item ab-tab-new" disabled={!operable} data-testid="ab-tab-new" onClick={() => { store.showTab(); onClose() }}>
            <Plus size={18} aria-hidden />
            <span className="ab-list-text"><span className="ab-list-title">{t('agentBrowser.tabs.new', 'New tab')}</span></span>
          </button>
        </li>
      </ul>
    </Sheet>
  )
}

/** Settings: the desktop layout, the screen's quality, and clearing the browser's sign-ins (with a confirmation). */
export function MenuSheet({ onClose }: { onClose: () => void }) {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const agentCount = useAgentBrowser((snapshot) => snapshot.agents.length)
  const desktopSite = useAgentBrowser((snapshot) => snapshot.desktopSite)
  const version = useAgentBrowser((snapshot) => snapshot.browser?.version)
  const pending = useAgentBrowser((snapshot) => snapshot.pending)
  const [confirming, setConfirming] = useState(false)
  if (confirming) {
    return (
      <Sheet
        testId="ab-clear-confirm"
        title={t('agentBrowser.clear.title', 'Clear sign-ins?')}
        onClose={() => setConfirming(false)}
        footer={<>
          <button type="button" className="ab-button" data-testid="ab-clear-cancel" onClick={() => setConfirming(false)}>{t('common.cancel')}</button>
          <button type="button" className="ab-button ab-button-danger" disabled={pending !== null} data-testid="ab-clear-accept" onClick={() => { void store.clearProfile().then((cleared) => { if (cleared) onClose() }) }}>{t('agentBrowser.clear.accept', 'Clear')}</button>
        </>}
      >
        <p className="ab-dialog-message">{t('agentBrowser.clear.body', '{{name}}’s browser will be signed out of every website, and its cookies and site data will be deleted. You will have to sign in again before {{name}} can use those websites.', { name: agent?.name ?? '' })}</p>
      </Sheet>
    )
  }
  return (
    <Sheet testId="ab-menu" title={t('agentBrowser.menu.title', 'Browser settings')} onClose={onClose}>
      <ul className="ab-list">
        <li>
          <button type="button" role="switch" aria-checked={desktopSite} className="ab-list-item" data-testid="ab-desktop-site" onClick={() => store.setDesktopSite(!desktopSite)}>
            <span className="ab-list-text">
              <span className="ab-list-title">{t('agentBrowser.menu.desktopSite', 'Desktop site')}</span>
              <span className="ab-list-detail">{t('agentBrowser.menu.desktopSiteHint', 'Show pages in their desktop layout, scaled to fit. Pinch to zoom.')}</span>
            </span>
            <span className="ab-switch" aria-hidden />
          </button>
        </li>
        <li><QualityItem /></li>
        <li>
          <button type="button" className="ab-list-item" data-testid="ab-clear-profile" onClick={() => setConfirming(true)}>
            <Trash2 size={18} aria-hidden />
            <span className="ab-list-text">
              <span className="ab-list-title">{t('agentBrowser.menu.clear', 'Clear sign-ins')}</span>
              <span className="ab-list-detail">{t('agentBrowser.menu.clearHint', 'Sign this browser out of every website.')}</span>
            </span>
          </button>
        </li>
        {agentCount > 1 ? (
          <li>
            <button type="button" className="ab-list-item" data-testid="ab-menu-switch-agent" onClick={() => { onClose(); store.leaveAgent() }}>
              <Users size={18} aria-hidden />
              <span className="ab-list-text"><span className="ab-list-title">{t('agentBrowser.agent.switchLong', 'Use another Agent’s browser')}</span></span>
            </button>
          </li>
        ) : null}
      </ul>
      {version ? <p className="ab-sheet-meta" data-testid="ab-version">Chromium {version.browser} · Playwright {version.playwright}</p> : null}
    </Sheet>
  )
}
