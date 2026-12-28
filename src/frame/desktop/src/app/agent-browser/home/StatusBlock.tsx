/* Block 1 of home (TODO §3.6): the Agent browser's own notifications (a paper out, a garden built or failed, a source
 * added, …), the state of the browser with what repairs it when it cannot be used, and what needs the owner. */

import { useI18n } from '../../../i18n/provider'
import { useViewerIsAdmin } from '../../settings/hooks/use-viewer-is-admin'
import { openSettings } from '../../settings/launch'
import { BrowserDownload } from '../shell/BrowserDownload'
import { OwnerNotes } from '../site/notes'
import { formatMoment } from '../site/format'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { Block } from './Block'
import { useHome, useHomeController } from './useHome'

/** How many of the newest notifications are listed. */
const NOTIFIES_SHOWN = 5

/** Whether the browser runs, is stopped (it starts when needed), or cannot be used and why; with the way to repair it. */
function BrowserState() {
  const store = useAgentBrowserStore()
  const { t } = useI18n()
  const browser = useAgentBrowser((snapshot) => snapshot.browser)
  const failed = useAgentBrowser((snapshot) => snapshot.browserError)
  const name = useAgentBrowser((snapshot) => snapshot.agent?.name ?? '')
  const isAdmin = useViewerIsAdmin()
  const retry = <button type="button" className="ab-button" data-testid="ab-home-status-retry" onClick={() => void store.refreshStatus()}>{t('common.retry')}</button>
  if (!browser) {
    return failed ? (
      <div className="ab-site-note" data-tone="failed" role="alert" data-testid="ab-browser-state" data-state="unreachable">
        <span className="ab-site-dot" aria-hidden />
        <div className="ab-site-text">
          <p className="ab-site-main">{t('agentBrowser.unavailable.unreachable', '{{name}} cannot be reached right now.', { name })}</p>
          <p className="ab-site-sub">{t('agentBrowser.unavailable.unreachableHint', 'Its service did not answer. Check that the Agent is running, then try again.')}</p>
        </div>
        {retry}
      </div>
    ) : (
      <div className="ab-site-note" data-tone="idle" data-testid="ab-browser-state" data-state="loading">
        <span className="ab-site-dot" aria-hidden />
        <div className="ab-site-text"><p className="ab-site-sub">{t('agentBrowser.home.browser.reading', 'Reading the state of the browser…')}</p></div>
      </div>
    )
  }
  if (browser.enabled && browser.available) {
    return (
      <div className="ab-site-note" data-tone={browser.running ? 'ok' : 'idle'} data-testid="ab-browser-state" data-state={browser.running ? 'running' : 'stopped'}>
        <span className="ab-site-dot" aria-hidden />
        <div className="ab-site-text">
          <p className="ab-site-main">{browser.running ? t('agentBrowser.home.browser.running', 'The browser is running') : t('agentBrowser.home.browser.stopped', 'The browser is stopped')}</p>
          <p className="ab-site-sub">{browser.running ? t('agentBrowser.home.browser.runningHint', 'Home does not need it; it keeps running for the pages and the tasks.') : t('agentBrowser.home.browser.stoppedHint', 'It starts when you open a page or {{name}} needs it.', { name })}</p>
        </div>
      </div>
    )
  }
  const reason = browser.unavailable_code ?? (browser.enabled ? 'no_package' : 'disabled')
  const detail = {
    disabled: t('agentBrowser.unavailable.disabled', 'The browser is turned off in this Agent’s configuration ([loader.browser] enabled = false).'),
    no_package: t('agentBrowser.unavailable.noPackage', 'The node this Agent runs on does not have the “ext-core” extension tools, which bring the browser.'),
    not_downloaded: t('agentBrowser.unavailable.notDownloaded', 'The browser is not downloaded to this node yet.'),
    no_display: t('agentBrowser.unavailable.noDisplay', 'This Agent’s runtime has no virtual display for the browser to run on. Its container image is older than the browser needs: update BuckyOS on this node.'),
  }[reason]
  return (
    <div className="ab-home-unavailable" role="alert" data-testid="ab-browser-state" data-state="unavailable" data-reason={reason}>
      <div className="ab-site-note" data-tone="failed">
        <span className="ab-site-dot" aria-hidden />
        <div className="ab-site-text">
          <p className="ab-site-main">{t('agentBrowser.unavailable.title', 'The browser is not available on {{name}}', { name })}</p>
          <p className="ab-site-sub">{detail}</p>
          {reason === 'not_downloaded' && isAdmin === false ? <p className="ab-site-sub" data-testid="ab-home-ask-admin">{t('agentBrowser.unavailable.notDownloadedAsk', 'An administrator can download it in Settings › Extension tools. The browser connects here by itself once it is there.')}</p> : null}
          {reason === 'no_package' && isAdmin === false ? <p className="ab-site-sub" data-testid="ab-home-ask-admin">{t('agentBrowser.unavailable.noPackageAsk', 'Ask an administrator to enable ext-core in Settings › Extension tools.')}</p> : null}
          {browser.unavailable ? <p className="ab-site-sub ab-source-raw" data-testid="ab-home-unavailable-detail">{browser.unavailable}</p> : null}
        </div>
        {reason === 'no_package' && isAdmin ? <button type="button" className="ab-button ab-button-primary" data-testid="ab-home-open-ext-tools" onClick={() => openSettings('ext-tools')}>{t('agentBrowser.unavailable.openExtTools', 'Open Extension tools')}</button> : null}
        {retry}
      </div>
      {reason === 'not_downloaded' && isAdmin ? <BrowserDownload /> : null}
    </div>
  )
}

/** The newest notifications of the Agent browser; one opens what it is about, "Got it" dismisses it. */
function Notifications() {
  const home = useHomeController()
  const { t, locale } = useI18n()
  const notifies = useHome((snapshot) => snapshot.notifies)
  if (notifies === null) return null
  if (notifies.length === 0) return <p className="ab-reading-empty" data-testid="ab-notifies-empty">{t('agentBrowser.home.notifies.empty', 'No news yet. When a paper comes out, a garden is built or a source is added, it shows here.')}</p>
  return (
    <ul className="ab-list ab-notifies" data-testid="ab-notifies">
      {notifies.slice(0, NOTIFIES_SHOWN).map((item) => {
        const row = {
          className: 'ab-list-item ab-notify',
          'data-tone': item.status === 'open' ? 'busy' : 'idle',
          'data-testid': 'ab-notify',
          'data-notify': item.notifyId,
          'data-status': item.status,
        }
        const body = <>
          <span className="ab-site-dot" aria-hidden />
          <span className="ab-list-text">
            <span className="ab-list-title">{item.title}</span>
            {item.message ? <span className="ab-list-detail ab-site-clamp">{item.message}</span> : null}
            <span className="ab-list-detail">{formatMoment(item.timestamp, locale)}{item.status === 'open' ? <span className="ab-sr-only">{` · ${t('agentBrowser.home.notifies.new', 'new')}`}</span> : null}</span>
          </span>
        </>
        return (
          <li key={item.notifyId} className="ab-card-row ab-notify-row">
            {home.notifyOpens(item) ? <button type="button" {...row} onClick={() => home.openNotify(item)}>{body}</button> : <div {...row}>{body}</div>}
            {item.kind === 'notice' ? <button type="button" className="ab-button ab-notify-ack" data-testid="ab-notify-ack" onClick={() => void home.dismissNotify(item)}>{t('agentBrowser.home.notifies.gotIt', 'Got it')}</button> : null}
          </li>
        )
      })}
    </ul>
  )
}

export function StatusBlock() {
  const { t } = useI18n()
  return (
    <Block name="status" title={t('agentBrowser.home.status.title', 'News and status')}>
      <div className="ab-block-notes">
        <BrowserState />
        <OwnerNotes />
      </div>
      <Notifications />
    </Block>
  )
}
