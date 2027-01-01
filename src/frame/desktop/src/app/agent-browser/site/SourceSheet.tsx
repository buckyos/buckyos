/* One of the Agent's sources: what it is doing (its state, its job's last and next run, what waits, which gardens read
 * it), its upgrade requests, and what the owner can do about it. Signing in, syncing and pausing are the owner's own,
 * with the owner's session; only adding again and removing are asked of the Agent. */

import { Globe, LogIn, Pause, Play, RotateCw, Trash2 } from 'lucide-react'
import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { formatMoment } from './format'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser, useAgentBrowserStore } from '../store/context'
import { jobOf, maintainedBy, type SourceAction } from './controller'
import { displayState } from './data'
import { MaintainerNote } from './ManagePanel'
import { UpgradeNote } from './notes'
import { addedText, pendingText, sourceText } from './status'
import { useGardenNames, useSite, useSiteController } from './useSite'

export function SourceSheet({ id, onClose }: { id: string; onClose: () => void }) {
  const controller = useSiteController()
  const store = useAgentBrowserStore()
  const { t, locale } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const spider = useSite((snapshot) => snapshot.spider)
  const source = spider?.sources.find((item) => item.id === id)
  const feed = useSite((snapshot) => snapshot.feeds[id] ?? null)
  const job = useSite((snapshot) => (source ? snapshot.jobs?.find((item) => item.job_id === jobOf(source)) ?? null : null))
  const acting = useSite((snapshot) => snapshot.acting[id] ?? null)
  const removing = useSite((snapshot) => snapshot.removing.includes(id))
  const gardens = useGardenNames(id)
  const [confirming, setConfirming] = useState(false)
  if (!spider || !source || !agent) return null
  const name = agent.name
  const state = displayState(spider, source, feed)
  const mine = maintainedBy(spider, agent) === 'this'
  if (confirming) {
    return (
      <Sheet
        testId="ab-source-remove-confirm"
        title={t('agentBrowser.manage.remove.title', 'Remove {{site}}?', { site: source.title })}
        onClose={() => setConfirming(false)}
        footer={<>
          <button type="button" className="ab-button" data-testid="ab-source-remove-cancel" onClick={() => setConfirming(false)}>{t('common.cancel')}</button>
          <button type="button" className="ab-button ab-button-danger" data-testid="ab-source-remove-accept" onClick={() => { onClose(); void controller.removeSource(source.id) }}>{t('agentBrowser.manage.remove.accept', 'Remove')}</button>
        </>}
      >
        <p className="ab-dialog-message">{t('agentBrowser.manage.remove.bodySource', '{{name}} is asked in the conversation to take this website out of your sources: it stops being collected. Articles you already have stay readable until they expire.', { name })}</p>
        {gardens.length > 0 ? (
          <div className="ab-remove-gardens" data-testid="ab-source-remove-gardens">
            <p>{t('agentBrowser.manage.remove.gardens', 'These gardens read it, and will not show it any more:')}</p>
            <ul>{gardens.map((garden) => <li key={garden}>{garden}</li>)}</ul>
          </div>
        ) : null}
      </Sheet>
    )
  }
  // A website that could not be added has no job to run: trying again is the Agent's.
  const added = source.state !== 'failed' && source.state !== 'preparing'
  const login = state === 'needs_login' ? feed?.status.login_url ?? source.home_url : ''
  const addedBy = addedText(t, source)
  const actions: Array<{ id: SourceAction | 'sign-in' | 'original' | 'retry'; icon: React.ReactNode; label: string; run: () => void; off?: boolean; danger?: boolean }> = [
    ...(login ? [{ id: 'sign-in' as const, icon: <LogIn size={18} aria-hidden />, label: t('agentBrowser.manage.source.signIn', 'Sign in on the original site'), run: () => { onClose(); store.openInPage(login) } }] : []),
    ...(added && source.state !== 'paused' ? [{ id: 'sync' as const, icon: <RotateCw size={18} aria-hidden />, label: state === 'needs_login' ? t('agentBrowser.manage.source.signedIn', 'I have signed in — try again') : state === 'failed' ? t('agentBrowser.manage.source.retry', 'Try again') : t('agentBrowser.manage.source.sync', 'Sync now'), run: () => void controller.syncSource(source.id), off: !mine }] : []),
    ...(source.state === 'failed' ? [{ id: 'retry' as const, icon: <RotateCw size={18} aria-hidden />, label: t('agentBrowser.manage.source.addAgain', 'Ask {{name}} to try adding it again', { name }), run: () => { onClose(); void controller.retrySource(source.id) }, off: !mine }] : []),
    ...(source.state === 'active' ? [{ id: 'pause' as const, icon: <Pause size={18} aria-hidden />, label: t('agentBrowser.manage.source.pause', 'Pause'), run: () => void controller.pauseSource(source.id, true), off: !mine }] : []),
    ...(source.state === 'paused' ? [{ id: 'resume' as const, icon: <Play size={18} aria-hidden />, label: t('agentBrowser.manage.source.resume', 'Resume'), run: () => void controller.pauseSource(source.id, false), off: !mine }] : []),
    ...(source.home_url ? [{ id: 'original' as const, icon: <Globe size={18} aria-hidden />, label: t('agentBrowser.manage.source.original', 'Open the original site'), run: () => { onClose(); store.openInPage(source.home_url) } }] : []),
    { id: 'remove', icon: <Trash2 size={18} aria-hidden />, label: removing ? t('agentBrowser.manage.source.removing', '{{name}} was asked to remove it', { name }) : t('agentBrowser.manage.source.removeSource', 'Remove from my sources…'), run: () => setConfirming(true), off: !mine || removing, danger: true },
  ]
  return (
    <Sheet testId="ab-source-sheet" title={source.title} onClose={onClose}>
      <dl className="ab-manage-facts" data-testid="ab-source-facts" data-state={state}>
        <dt>{t('agentBrowser.manage.source.state', 'Now')}</dt><dd data-testid="ab-source-state">{sourceText(t, locale, state, source, feed)}</dd>
        {job?.last_run ? <><dt>{t('agentBrowser.manage.source.lastRun', 'Last run')}</dt><dd data-testid="ab-source-last-run">{t(`agentBrowser.manage.run.${job.last_run.status}`, job.last_run.status)} · {formatMoment(job.last_run.ended_at_ms, locale)}{job.last_run.summary ? ` · ${job.last_run.summary}` : ''}</dd></> : null}
        {job ? <><dt>{t('agentBrowser.manage.source.next', 'Next sync')}</dt><dd data-testid="ab-source-next">{job.running ? t('agentBrowser.manage.job.running', 'Running now') : !job.enabled ? t('agentBrowser.manage.job.off', 'Off') : job.next_at_ms ? formatMoment(job.next_at_ms, locale) : t('agentBrowser.manage.job.unscheduled', 'Not scheduled')}</dd></> : null}
        {addedBy ? <><dt>{t('agentBrowser.manage.source.added', 'Added')}</dt><dd data-testid="ab-source-added">{addedBy}</dd></> : null}
        <dt>{t('agentBrowser.manage.source.gardens', 'Gardens')}</dt><dd data-testid="ab-source-gardens">{gardens.length > 0 ? gardens.join(t('agentBrowser.site.listSeparator', ', ')) : t('agentBrowser.manage.source.noGarden', 'None reads it yet')}</dd>
      </dl>
      {feed?.status.pending ? <p className="ab-source-more" data-testid="ab-source-pending" data-reason={feed.status.pending.reason}>{pendingText(t, feed.status.pending)}</p> : null}
      {state === 'failed' && source.state !== 'failed' && feed?.status.error?.message ? <p className="ab-source-more ab-source-raw" data-testid="ab-source-error">{feed.status.error.message}</p> : null}
      {spider.upgrades.filter((upgrade) => upgrade.source === source.id && (upgrade.state === 'open' || upgrade.state === 'accepted')).map((upgrade) => <UpgradeNote key={upgrade.id} upgrade={upgrade} />)}
      {mine ? null : <MaintainerNote />}
      <ul className="ab-list" data-testid="ab-source-actions">
        {actions.map((action) => (
          <li key={action.id}>
            <button type="button" className="ab-list-item" disabled={action.off || acting !== null} data-danger={action.danger ? 'true' : undefined} data-testid={`ab-source-${action.id}`} data-acting={acting === action.id ? 'true' : undefined} onClick={action.run}>
              {action.icon}
              <span className="ab-list-text"><span className="ab-list-title">{action.label}</span></span>
            </button>
          </li>
        ))}
      </ul>
    </Sheet>
  )
}
