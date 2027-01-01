import { useState } from 'react'
import { useI18n } from '../../../i18n/provider'
import { Sheet } from '../shell/Sheet'
import { useAgentBrowser } from '../store/context'
import { earlierRequests, newerRequest, upgradeStage } from './data'
import { formatMoment } from './format'
import { stageText } from './status'
import { useSite, useSiteController } from './useSite'

/** An upgrade request of the sources' maintenance Goal: what it is about, the owner's answer, and what became of it. */
export function UpgradeSheet({ id, onClose }: { id: string; onClose: () => void }) {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const agent = useAgentBrowser((snapshot) => snapshot.agent)
  const session = useAgentBrowser((snapshot) => snapshot.session?.title ?? '')
  const spider = useSite((snapshot) => snapshot.spider)
  const work = useSite((snapshot) => snapshot.upgradeWorks[id])
  const [busy, setBusy] = useState(false)
  const upgrade = spider?.upgrades.find((item) => item.id === id)
  if (!spider || !upgrade || !agent) return null
  const source = spider.sources.find((item) => item.id === upgrade.source)
  const maintainer = spider.maintainer?.agent ?? null
  const name = agent.name
  const mine = maintainer === null || maintainer === agent.agentDid
  const stage = upgradeStage(spider, upgrade, !!work?.upstream)
  const newer = newerRequest(spider, upgrade)
  const earlier = earlierRequests(spider, upgrade)
  const time = upgrade.decided_at ? formatMoment(upgrade.decided_at, locale) : ''
  const decide = async (decision: 'accepted' | 'dismissed') => {
    setBusy(true)
    await controller.decide(id, decision)
    setBusy(false)
  }
  return (
    <Sheet
      testId="ab-upgrade-sheet"
      title={t('agentBrowser.site.upgrade.title', 'Upgrade request')}
      onClose={onClose}
      footer={stage === 'open' ? <>
        <button type="button" className="ab-button" disabled={busy} data-testid="ab-upgrade-dismiss" onClick={() => void decide('dismissed')}>{t('agentBrowser.site.upgrade.dismiss', 'Not now')}</button>
        <button type="button" className="ab-button ab-button-primary" disabled={busy || !mine} data-testid="ab-upgrade-accept" onClick={() => void decide('accepted')}>{t('agentBrowser.site.upgrade.accept', 'Upgrade')}</button>
      </> : stage === 'processing' || stage === 'waiting_upstream' ? (
        <button type="button" className="ab-button ab-button-primary" data-testid="ab-upgrade-progress" onClick={() => controller.showUpgradeProgress(id)}>{t('agentBrowser.site.upgrade.progress', 'View progress')}</button>
      ) : newer ? (
        <button type="button" className="ab-button ab-button-primary" data-testid="ab-upgrade-newer" onClick={() => controller.openSheet({ kind: 'upgrade', id: newer.id })}>{t('agentBrowser.site.upgrade.review', 'Review')}</button>
      ) : undefined}
    >
      <div className="ab-upgrade" data-testid="ab-upgrade" data-upgrade={upgrade.id} data-state={upgrade.state} data-stage={stage}>
        {source ? <p className="ab-upgrade-source">{source.title}</p> : null}
        <p className="ab-upgrade-title">{upgrade.title}</p>
        <p className="ab-upgrade-summary">{upgrade.summary}</p>
        {earlier.map((item) => (
          <div key={item.id} className="ab-upgrade-earlier" data-testid="ab-upgrade-earlier" data-upgrade={item.id}>
            <p className="ab-upgrade-source">{t('agentBrowser.site.upgrade.earlier', 'This asks for more than you agreed to before:')}</p>
            <p className="ab-upgrade-earlier-title">{item.title}</p>
            <p className="ab-upgrade-summary">{item.summary}</p>
          </div>
        ))}
        {stage === 'open' ? null : <p className="ab-upgrade-stage" data-testid="ab-upgrade-stage">{stageText(t, stage)}</p>}
        <p className="ab-upgrade-hint" data-testid="ab-upgrade-hint">
          {stage === 'open'
            ? !mine
              ? t('agentBrowser.site.upgrade.otherMaintainerSources', 'Another Agent maintains your sources. Open its browser to have it upgraded.')
              : earlier.length > 0
                ? t('agentBrowser.site.upgrade.hintWider', '“Upgrade” asks {{name}} in the conversation to do all of it. Until you decide, {{name}} changes nothing beyond the earlier request and the source stays off. “Not now” also ends the earlier request.', { name })
                : t('agentBrowser.site.upgrade.hint', '“Upgrade” asks {{name}} in the conversation to do it. What is published stays readable, and the new version takes over once it has been checked. With “Not now” nothing changes, and you are not asked again unless the problem changes.', { name })
            : stage === 'processing'
              ? t('agentBrowser.site.upgrade.handled', '{{name}} is doing this upgrade. Its progress and result come in your “{{session}}” conversation with {{name}}.', { name, session: session || t('agentBrowser.session.title', 'Browser') })
              : stage === 'waiting_decision'
                ? t('agentBrowser.site.upgrade.newer', '{{name}} found that this takes more than you agreed to, and asks again: “{{title}}”. Nothing more is changed until you decide on that request.', { name, title: newer?.title ?? '' })
                : stage === 'waiting_upstream'
                  ? t('agentBrowser.site.upgrade.upstream', '{{name}} cannot fix this from your Zone: it takes a fix of the software the sources run on. What {{name}} found:', { name })
                  : t('agentBrowser.site.upgrade.decided', 'This request has been answered already.')}
        </p>
        {stage === 'waiting_upstream' && work ? <p className="ab-upgrade-summary ab-upgrade-diagnosis" data-testid="ab-upgrade-upstream">{work.upstream}</p> : null}
        {stage === 'open' ? null : (
          <dl className="ab-manage-facts" data-testid="ab-upgrade-record">
            <dt>{t('agentBrowser.site.upgrade.record.file', 'Write-up')}</dt><dd data-testid="ab-upgrade-file">{upgrade.file}</dd>
            <dt>{t('agentBrowser.site.upgrade.record.opened', 'Asked')}</dt><dd>{formatMoment(upgrade.opened_at, locale)}</dd>
            <dt>{upgrade.state === 'closed' ? t('agentBrowser.site.upgrade.record.closed', 'Done') : t('agentBrowser.site.upgrade.record.decision', 'Your answer')}</dt>
            <dd data-testid="ab-upgrade-decision">{[upgrade.state === 'closed' ? '' : upgrade.state === 'dismissed' ? t('agentBrowser.site.upgrade.dismiss', 'Not now') : t('agentBrowser.site.upgrade.accept', 'Upgrade'), time].filter(Boolean).join(t('agentBrowser.site.listSeparator', ', '))}</dd>
            {work ? <><dt>{t('agentBrowser.site.upgrade.record.work', 'Task')}</dt><dd data-testid="ab-upgrade-work">{work.title}</dd></> : null}
          </dl>
        )}
      </div>
    </Sheet>
  )
}
