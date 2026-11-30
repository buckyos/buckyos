/* On a phone the shell's one title row carries what the top of the App carries on a desktop (TODO.md T4.2): the Agent
 * as the title and the page as the subtitle, the mode as the title's menu, the address as the second row (with the
 * page loading on it), the page's Back (or the site's, in home mode) as the row's Back, and the page's other controls
 * and the settings in the "more" menu. The App draws no top row of its own there. */

import type { HeaderMenuItem } from 'buckyos/app-frame'
import { useCallback } from 'react'
import { useMobileBackHandler, useMobileHeader, useWindowMenu } from '../../../desktop/windows/MobileNavContext'
import { useI18n } from '../../../i18n/provider'
import { browserModes } from '../launch'
import { ReflowSheets } from '../site/ReflowButton'
import { useReflowAction } from '../site/useReflowAction'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { canOperate } from '../store/store'
import { displayUrl, toNavigableUrl } from './address'

function hostOf(url: string): string {
  try { return new URL(url).hostname } catch { return '' }
}

/** Rendered first in the App, so the Back it registers yields to the panels that come up later. */
export function MobileChrome({ onOpenSheet }: { onOpenSheet: (sheet: 'tabs' | 'menu') => void }) {
  const store = useAgentBrowserStore()
  const site = useSiteController()
  const { t } = useI18n()
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const mode = useAgentBrowser((snapshot) => snapshot.mode)
  const operable = useAgentBrowser(canOperate)
  const url = useAgentBrowser((snapshot) => snapshot.state?.url ?? '')
  const pageTitle = useAgentBrowser((snapshot) => snapshot.state?.title ?? '')
  const loading = useAgentBrowser((snapshot) => snapshot.state?.loading ?? false)
  const hasTab = useAgentBrowser((snapshot) => Boolean(snapshot.state?.active_tab_id))
  const canGoBack = useAgentBrowser((snapshot) => snapshot.state?.can_go_back ?? false)
  const canGoForward = useAgentBrowser((snapshot) => snapshot.state?.can_go_forward ?? false)
  const tabCount = useAgentBrowser((snapshot) => snapshot.group?.tabs.length ?? 0)
  const place = useSite((snapshot) => snapshot.place)
  const siteCanGoBack = useSite((snapshot) => snapshot.canGoBack)
  const reflow = useReflowAction()

  // Home mode shows where what is being read comes from: the tidied page (nothing at the reading).
  const tidied = place.kind === 'page'
  const homeUrl = tidied ? place.url : ''
  const shownUrl = mode === 'home' ? homeUrl : mode === 'page' ? url : ''
  const subtitle = mode === 'page' ? pageTitle || hostOf(url)
    : mode === 'home' ? (tidied ? place.title || hostOf(place.url) : '')
    : ''

  useMobileHeader({
    title: name,
    subtitle: subtitle || t(`agentBrowser.mode.${mode}`, mode),
    title_menu: browserModes.map((item) => ({ id: item, label: t(`agentBrowser.mode.${item}`, item), active: item === mode })),
    second_row: mode === 'chat' ? null : {
      kind: 'address',
      value: displayUrl(shownUrl),
      placeholder: t('agentBrowser.address.placeholder', 'Search or enter an address'),
      loading: mode === 'page' && loading,
      secure: /^https:\/\//i.test(shownUrl),
    },
  }, (event) => {
    if (event.kind === 'title') {
      const next = browserModes.find((item) => item === event.id)
      if (next) store.setMode(next)
    } else if (event.kind === 'address' && event.value) {
      // An address at home shows what the owner has for it; the original page mode opens it in the browser.
      if (mode === 'home') {
        const target = toNavigableUrl(event.value)
        if (target) void site.openUrl(target)
      } else store.navigate(event.value)
    }
  })

  const pageBack = useCallback(() => store.nav('back'), [store])
  const siteBack = useCallback(() => site.back(), [site])
  useMobileBackHandler(mode === 'page' && operable && canGoBack ? pageBack : mode === 'home' && siteCanGoBack ? siteBack : null)

  const items: HeaderMenuItem[] = []
  if (mode === 'page') {
    if (operable && canGoForward) items.push({ id: 'forward', label: t('agentBrowser.nav.forward', 'Forward') })
    if (operable && hasTab) items.push(loading ? { id: 'stop', label: t('agentBrowser.nav.stop', 'Stop') } : { id: 'reload', label: t('agentBrowser.nav.reload', 'Reload') })
    items.push({ id: 'tabs', label: t('agentBrowser.tabs.open', 'Tabs: {{count}}', { count: tabCount }) })
    if (reflow.available) items.push({ id: 'reflow', label: t('agentBrowser.site.reflow.button', 'Reflow') })
  } else if (mode === 'home') {
    items.push({ id: 'reload', label: tidied ? t('agentBrowser.reflow.refresh', 'Make this page again') : t('agentBrowser.nav.reload', 'Reload') })
  }
  items.push({ id: 'settings', label: t('agentBrowser.menu.title', 'Browser settings') })
  useWindowMenu(items, (id) => {
    if (id === 'forward' || id === 'stop') store.nav(id)
    else if (id === 'reload') { if (mode === 'home') site.reload(); else store.nav('reload') }
    else if (id === 'tabs') onOpenSheet('tabs')
    else if (id === 'reflow') reflow.press()
    else if (id === 'settings') onOpenSheet('menu')
  })

  return <ReflowSheets reflow={reflow} />
}
