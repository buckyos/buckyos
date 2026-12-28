/* On a phone the shell's one title row carries what the top of the App carries on a desktop (TODO §3.2): the Agent as
 * the title and the page (or home) as the subtitle; the title pulls the tabs down (`title_panel`); the address is the
 * second row, with the page loading on it and the "+" at its end (its `action`); the page's Back (or the way back from
 * home to the page) is the row's Back; forward, reload and the settings are in the "more" menu. The App draws no top
 * row of its own there. */

import type { HeaderMenuItem } from 'buckyos/app-frame'
import { useCallback } from 'react'
import { useMobileBackHandler, useMobileHeader, useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import { useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { canOperate } from '../store/store'
import { displayUrl, toNavigableUrl } from './address'

export type ShellSheet = 'tabs' | 'menu' | 'plus' | 'agent' | 'continue'

function hostOf(url: string): string {
  try { return new URL(url).hostname } catch { return '' }
}

/**
 * Rendered first in the App, so the Back it registers yields to the panels that come up later. `canReturn`: the page
 * was shown before, so Back at home goes back to it.
 */
export function MobileChrome({ sheet, onOpenSheet, canReturn }: { sheet: ShellSheet | null; onOpenSheet: (sheet: ShellSheet | null) => void; canReturn: boolean }) {
  const store = useAgentBrowserStore()
  const site = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const home = useAgentBrowser((snapshot) => snapshot.view === 'home')
  const operable = useAgentBrowser(canOperate)
  const url = useAgentBrowser((snapshot) => snapshot.state?.url ?? '')
  const pageTitle = useAgentBrowser((snapshot) => snapshot.state?.title ?? '')
  const loading = useAgentBrowser((snapshot) => snapshot.state?.loading ?? false)
  const hasTab = useAgentBrowser((snapshot) => Boolean(snapshot.state?.active_tab_id))
  const canGoBack = useAgentBrowser((snapshot) => snapshot.state?.can_go_back ?? false)
  const canGoForward = useAgentBrowser((snapshot) => snapshot.state?.can_go_forward ?? false)

  const shownUrl = home ? '' : url
  const plusLabel = t('agentBrowser.plus.button', 'Give {{name}} a task', { name })
  useMobileHeader({
    title: name,
    subtitle: home ? t('agentBrowser.tabs.home', 'Home') : pageTitle || hostOf(url) || t('agentBrowser.tabs.blank', 'New tab'),
    title_panel: { open: sheet === 'tabs' },
    second_row: {
      kind: 'address',
      value: displayUrl(shownUrl),
      placeholder: t('agentBrowser.address.placeholder', 'Search or enter an address'),
      loading: !home && loading,
      secure: /^https:\/\//i.test(shownUrl),
      action: { id: 'plus', label: plusLabel, icon: 'plus' },
    },
  }, (event) => {
    if (event.kind === 'title') onOpenSheet(sheet === 'tabs' ? null : 'tabs')
    else if (event.kind === 'address_action' && event.id === 'plus') onOpenSheet('plus')
    else if (event.kind === 'address' && event.value) {
      // An address entered at home is opened in the browser, which leaves home.
      if (home) {
        const target = toNavigableUrl(event.value)
        if (target) store.openInPage(target)
      } else store.navigate(event.value)
    }
  })

  const pageBack = useCallback(() => store.nav('back'), [store])
  const toPage = useCallback(() => store.showPage(), [store])
  useMobileBackHandler(home ? (canReturn ? toPage : null) : operable && canGoBack ? pageBack : null)

  const items: HeaderMenuItem[] = []
  if (!home && operable && canGoForward) items.push({ id: 'forward', label: t('agentBrowser.nav.forward', 'Forward') })
  if (home) items.push({ id: 'reload', label: t('agentBrowser.nav.reload', 'Reload'), icon: 'reload' })
  else if (operable && hasTab) items.push(loading ? { id: 'stop', label: t('agentBrowser.nav.stop', 'Stop') } : { id: 'reload', label: t('agentBrowser.nav.reload', 'Reload'), icon: 'reload' })
  items.push({ id: 'settings', label: t('agentBrowser.menu.title', 'Browser settings'), icon: 'settings' })
  useWindowMenu(items, (id) => {
    if (id === 'forward' || id === 'stop') store.nav(id)
    else if (id === 'reload') { if (home) site.reload(); else store.nav('reload') }
    else if (id === 'settings') onOpenSheet('menu')
  })

  return null
}
