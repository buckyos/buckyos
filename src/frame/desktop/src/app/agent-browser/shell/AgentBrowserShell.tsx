/* The App's frame (TODO §3.1): the stage, with home or the browser's page, and the browser conversation beside it.
 * On a desktop the App's own top carries back, forward and reload, the address with the "+", home, the Agent, the
 * tabs and the menu — the Agent's name goes first when the window narrows, then the address takes a row of its own —
 * and a status bar is under the stage. On a phone the shell's title row carries them (`MobileChrome`) and the Agent
 * floats on the stage. Before that: choosing one of the user's own Agents (D10). */

import { EllipsisVertical, MonitorOff } from 'lucide-react'
import { useCallback, useEffect, useRef, useState } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { useFormFactor } from '../../../models/DesktopUIDataModel'
import { openAgentSetup } from '../../agent-setup/launch'
import { HubAvatar } from '../../messagehub/HubAvatar'
import { useAppPath } from '../../pathContext'
import { appPath } from '../../standalone/address'
import { useViewerIsAdmin } from '../../settings/hooks/use-viewer-is-admin'
import { openSettings } from '../../settings/launch'
import { ConversationSheet } from '../conversation/ConversationSheet'
import { ContinueSheet } from '../conversation/HandoverSheets'
import { HomePanel } from '../panels/HomePanel'
import { RequestLayer } from '../requests/RequestLayer'
import { ScreenView } from '../screen/ScreenView'
import { useSiteController } from '../site/useSite'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { browserUsable, canOperate } from '../store/store'
import { avatarState } from '../tasks/model'
import { AddressField, HomeButton, NavButtons, TabsButton } from './AddressBar'
import { AgentButton, AgentMenuSheet } from './AgentButton'
import { BrowserDownload } from './BrowserDownload'
import { MobileChrome, type ShellSheet } from './MobileChrome'
import { PlusSheet } from './PlusSheet'
import { useSafeBottomOverlap } from './safeBottom'
import { MenuSheet, TabsSheet } from './sheets'
import { StatusBar } from './StatusBar'

function Message({ testId, title, detail, action }: { testId: string; title: string; detail?: string; action?: { label: string; onClick: () => void; testId: string } }) {
  return (
    <div className="ab-message" data-testid={testId}>
      <p className="ab-message-title">{title}</p>
      {detail ? <p className="ab-message-detail">{detail}</p> : null}
      {action ? <button type="button" className="ab-button ab-button-primary" data-testid={action.testId} onClick={action.onClick}>{action.label}</button> : null}
    </div>
  )
}

function AgentPicker() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agents = useAgentBrowser((snapshot) => snapshot.agents)
  return (
    <div className="ab-picker" data-testid="ab-agent-picker">
      <h2 className="ab-picker-title">{t('agentBrowser.agent.pick', 'Whose browser do you want to use?')}</h2>
      <p className="ab-picker-hint">{t('agentBrowser.agent.pickHint', 'Each of your Agents has its own browser, with its own tabs and sign-ins.')}</p>
      <ul className="ab-list">
        {agents.map((agent) => (
          <li key={agent.agentId}>
            <button type="button" className="ab-list-item ab-picker-item" data-testid={`ab-agent-${agent.agentId}`} onClick={() => store.selectAgent(agent.agentId)}>
              <HubAvatar type="agent" name={agent.name} avatar={agent.avatar} size={40} />
              <span className="ab-list-text">
                <span className="ab-list-title">{agent.name}</span>
                <span className="ab-list-detail">{agent.agentId}</span>
              </span>
            </button>
          </li>
        ))}
      </ul>
    </div>
  )
}

/** Why the browser cannot be used on this Agent, in the user's terms, with the service's own sentence under it. */
function Unavailable() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const browser = useAgentBrowser((snapshot) => snapshot.browser)
  const failed = useAgentBrowser((snapshot) => snapshot.browserError)
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const isAdmin = useViewerIsAdmin()
  if (!browser) {
    return failed
      ? <Message testId="ab-unreachable" title={t('agentBrowser.unavailable.unreachable', '{{name}} cannot be reached right now.', { name })} detail={t('agentBrowser.unavailable.unreachableHint', 'Its service did not answer. Check that the Agent is running, then try again.')} action={{ label: t('common.retry'), onClick: () => void store.refreshStatus(), testId: 'ab-status-retry' }} />
      : <div className="ab-message" data-testid="ab-status-loading"><LoadingOrb size={36} /></div>
  }
  const reason = browser.unavailable_code ?? (browser.enabled ? 'no_package' : 'disabled')
  const detail = {
    disabled: t('agentBrowser.unavailable.disabled', 'The browser is turned off in this Agent’s configuration ([loader.browser] enabled = false).'),
    no_package: t('agentBrowser.unavailable.noPackage', 'The node this Agent runs on does not have the “ext-core” extension tools, which bring the browser.'),
    not_downloaded: t('agentBrowser.unavailable.notDownloaded', 'The browser is not downloaded to this node yet.'),
    no_display: t('agentBrowser.unavailable.noDisplay', 'This Agent’s runtime has no virtual display for the browser to run on. Its container image is older than the browser needs: update BuckyOS on this node.'),
  }[reason]
  return (
    <div className="ab-message ab-unavailable" role="alert" data-testid="ab-unavailable" data-reason={reason}>
      <MonitorOff size={28} aria-hidden />
      <p className="ab-message-title">{t('agentBrowser.unavailable.title', 'The browser is not available on {{name}}', { name })}</p>
      <p className="ab-message-detail">{detail}</p>
      {reason === 'not_downloaded' && isAdmin ? <BrowserDownload /> : null}
      {reason === 'not_downloaded' && isAdmin === false ? <p className="ab-message-detail" data-testid="ab-ask-admin">{t('agentBrowser.unavailable.notDownloadedAsk', 'An administrator can download it in Settings › Extension tools. The browser connects here by itself once it is there.')}</p> : null}
      {reason === 'no_package' && isAdmin ? <button type="button" className="ab-button ab-button-primary" data-testid="ab-open-ext-tools" onClick={() => openSettings('ext-tools')}>{t('agentBrowser.unavailable.openExtTools', 'Open Extension tools')}</button> : null}
      {reason === 'no_package' && isAdmin === false ? <p className="ab-message-detail" data-testid="ab-ask-admin">{t('agentBrowser.unavailable.noPackageAsk', 'Ask an administrator to enable ext-core in Settings › Extension tools.')}</p> : null}
      {browser.unavailable ? <p className="ab-message-raw" data-testid="ab-unavailable-detail">{browser.unavailable}</p> : null}
      <button type="button" className="ab-button" data-testid="ab-status-retry" onClick={() => void store.refreshStatus()}>{t('common.retry')}</button>
    </div>
  )
}

function Toast() {
  const { t } = useI18n()
  const notice = useAgentBrowser((snapshot) => snapshot.notice)
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  if (!notice) return null
  const text = notice.kind === 'agent_in_control' ? t('agentBrowser.notice.agentInControl', '{{name}} is operating. Press the avatar to pause or stop it.', { name })
    : notice.kind === 'offline' ? t('agentBrowser.notice.offline', 'The browser is not connected yet.')
    : notice.kind === 'profile_cleared' ? t('agentBrowser.notice.profileCleared', 'Sign-ins cleared.')
    : t(`agentBrowser.error.${notice.code ?? 'unknown'}`, t('agentBrowser.error.unknown', 'That did not work. Try again.'), { name })
  return <div key={notice.id} className="ab-toast" role="status" data-testid="ab-toast" data-kind={notice.kind} data-code={notice.code}>{text}</div>
}

/** The desktop top by the App's width: one row; without the Agent's name; the address on a row of its own. */
type TopLayout = 'row' | 'compact' | 'stacked'
const topLayoutOf = (width: number): TopLayout => (width >= 700 ? 'row' : width >= 560 ? 'compact' : 'stacked')

function BrowserFrame() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const view = useAgentBrowser((snapshot) => snapshot.view)
  const viewPending = useAgentBrowser((snapshot) => snapshot.viewPending)
  const state = useAgentBrowser(avatarState)
  useAppPath(appPath('', { agent: agent?.agentId }))
  const usable = useAgentBrowser(browserUsable)
  const operable = useAgentBrowser(canOperate)
  const loading = useAgentBrowser((snapshot) => snapshot.state?.loading ?? false)
  const mobile = useFormFactor() === 'mobile'
  // On a phone the conversation covers the stage's bottom, where the avatar floats: it closes with its own button.
  const chatOpen = useAgentBrowser((snapshot) => snapshot.chatOpen)
  const [layout, setLayout] = useState<TopLayout>('row')
  const [sheet, setSheet] = useState<ShellSheet | null>(null)
  // Home is kept once it was shown, so what was being read is where it was after a look at the page.
  const shownHome = view === 'home' && !viewPending
  const shownPage = view === 'page' && !viewPending
  const [homeSeen, setHomeSeen] = useState(shownHome)
  if (shownHome && !homeSeen) setHomeSeen(true)
  const [pageSeen, setPageSeen] = useState(shownPage)
  if (shownPage && !pageSeen) setPageSeen(true)
  const site = useSiteController()
  useEffect(() => {
    site.attach()
    return () => site.detach()
  }, [site])
  const rootRef = useRef<HTMLDivElement>(null)
  useSafeBottomOverlap(rootRef)
  useEffect(() => {
    const root = rootRef.current
    if (!root) return
    const observer = new ResizeObserver(() => setLayout(topLayoutOf(root.clientWidth)))
    observer.observe(root)
    return () => observer.disconnect()
  }, [])
  const stageRef = useRef<HTMLDivElement>(null)
  useEffect(() => {
    const stage = stageRef.current
    if (!stage) return
    const observer = new ResizeObserver(() => store.setStageSize({ width: stage.clientWidth, height: stage.clientHeight }))
    observer.observe(stage)
    return () => observer.disconnect()
  }, [store])
  const close = useCallback(() => setSheet(null), [])
  const openPlus = () => setSheet('plus')
  return (
    <div ref={rootRef} className="ab-root" data-testid="agent-browser" data-form-factor={mobile ? 'mobile' : 'desktop'} data-view={viewPending ? 'pending' : view} data-agent={agent?.agentId} data-operable={operable ? 'true' : 'false'} data-agent-state={state}>
      {mobile ? <MobileChrome sheet={sheet} onOpenSheet={setSheet} canReturn={pageSeen} /> : (
        <>
          <div className="ab-top" data-layout={layout} data-testid="ab-top">
            <NavButtons canReturn={pageSeen} />
            {layout === 'stacked' ? <span className="ab-top-fill" aria-hidden /> : <AddressField onPlus={openPlus} />}
            <HomeButton />
            <AgentButton compact={layout !== 'row'} onSheet={setSheet} />
            <TabsButton onOpen={() => setSheet('tabs')} />
            <button type="button" className="ab-icon-button" aria-label={t('agentBrowser.menu.title', 'Browser settings')} aria-haspopup="dialog" data-testid="ab-menu-button" onClick={() => setSheet('menu')}><EllipsisVertical size={18} aria-hidden /></button>
          </div>
          {layout === 'stacked' ? <div className="ab-address"><AddressField onPlus={openPlus} /></div> : null}
          <div className="ab-progress" data-active={loading && shownPage ? 'true' : 'false'} aria-hidden />
        </>
      )}
      <div className="ab-body">
        <div ref={stageRef} className="ab-stage" data-testid="ab-stage">
          {viewPending ? <div className="ab-message" data-testid="ab-view-pending"><LoadingOrb size={36} /></div> : null}
          {homeSeen ? <HomePanel hidden={!shownHome} /> : null}
          {shownPage ? usable ? <ScreenView /> : <Unavailable /> : null}
          {usable && shownPage ? <RequestLayer /> : null}
          {mobile ? <ConversationSheet /> : null}
          {mobile && !chatOpen ? <AgentButton fab onSheet={setSheet} /> : null}
          <Toast />
        </div>
        {mobile ? null : <ConversationSheet />}
      </div>
      {mobile ? null : <StatusBar />}
      {sheet === 'tabs' ? <TabsSheet onClose={close} />
        : sheet === 'menu' ? <MenuSheet onClose={close} />
        : sheet === 'plus' ? <PlusSheet onClose={close} />
        : sheet === 'agent' ? <AgentMenuSheet onClose={close} onContinue={() => setSheet('continue')} />
        : sheet === 'continue' ? <ContinueSheet onClose={close} />
        : null}
    </div>
  )
}

export function AgentBrowserShell() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const phase = useAgentBrowser((snapshot) => snapshot.phase)
  switch (phase) {
    case 'loading':
      return <div className="ab-root ab-center" data-testid="agent-browser-loading"><LoadingOrb size={44} /></div>
    case 'error':
      return <div className="ab-root ab-center"><Message testId="agent-browser-error" title={t('agentBrowser.agent.loadFailed', 'Your Agents could not be loaded.')} action={{ label: t('common.retry'), onClick: () => store.retry(), testId: 'ab-retry' }} /></div>
    case 'empty':
      return <div className="ab-root ab-center"><Message testId="agent-browser-empty" title={t('agentBrowser.agent.none', 'You have no Agent yet')} detail={t('agentBrowser.agent.noneHint', 'The browser belongs to an Agent. Create one first, then open its browser here.')} action={{ label: t('agentBrowser.agent.create', 'Create an Agent'), onClick: () => { openAgentSetup({ source: 'users_agents' }) }, testId: 'ab-create-agent' }} /></div>
    case 'pick':
      return <div className="ab-root" data-testid="agent-browser"><AgentPicker /></div>
    case 'agent':
      return <BrowserFrame />
  }
}
