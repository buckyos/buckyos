/* Block 3 of home (TODO §3.6): the papers (HomeStation threads handed to the Agent, made on AI Workspace canvases) and
 * the secret gardens (the owner's garden Apps), in one list with the newest update first. A garden's last update is
 * the newest article published by a source it reads; a paper's is its latest issue. A garden opens as its App (what it
 * reads is changed from ⋯), a paper on the canvas of its latest issue. The cards are the owner's: they show in any
 * Agent's browser. */

import { MoreHorizontal, Newspaper, Plus, Sprout } from 'lucide-react'
import { useI18n } from '../../../i18n/provider'
import { formatMoment } from '../site/format'
import { GardenNote } from '../site/notes'
import { gardenName, type GardenApp, type Paper } from '../site/services'
import { useSite, useSiteController } from '../site/useSite'
import { useAgentBrowser } from '../store/context'
import type { Feed, Spider } from '../site/data'
import { Block } from './Block'

type Card = { kind: 'garden'; garden: GardenApp; name: string; updated: number | null } | { kind: 'paper'; paper: Paper; name: string; updated: number | null }

/** When a garden last got something new: the newest publishing of the sources it reads. */
function gardenUpdated(spider: Spider | null, feeds: Record<string, Feed | null>, garden: GardenApp): number | null {
  const times = (spider?.gardens[garden.id]?.sources ?? []).flatMap((id) => feeds[id]?.status.published_at ?? [])
  return times.length > 0 ? Math.max(...times) : null
}

function GardenCard({ card }: { card: Extract<Card, { kind: 'garden' }> }) {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const { garden } = card
  return (
    <li className="ab-card-row">
      <button type="button" className="ab-list-item ab-card" data-testid="ab-garden" data-garden={garden.id} onClick={() => void controller.openGarden(garden)}>
        {garden.iconUrl ? <img className="ab-garden-icon" src={garden.iconUrl} alt="" /> : <span className="ab-garden-icon" aria-hidden><Sprout size={18} /></span>}
        <span className="ab-list-text">
          <span className="ab-list-title">{card.name}</span>
          <span className="ab-list-detail">{t('agentBrowser.home.cards.garden', 'Secret garden')} · {card.updated === null ? t('agentBrowser.home.cards.notUpdated', 'Nothing published yet') : t('agentBrowser.home.cards.updated', 'Updated {{time}}', { time: formatMoment(card.updated, locale) })}</span>
        </span>
      </button>
      <button type="button" className="ab-icon-button" aria-haspopup="dialog" aria-label={t('agentBrowser.home.cards.gardenMore', 'What {{garden}} reads, and who can open it', { garden: card.name })} data-testid="ab-garden-more" data-garden={garden.id} onClick={() => controller.openSheet({ kind: 'garden', id: garden.id })}><MoreHorizontal size={18} aria-hidden /></button>
    </li>
  )
}

function PaperCard({ card }: { card: Extract<Card, { kind: 'paper' }> }) {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const { paper } = card
  const last = paper.last
  return (
    <li className="ab-card-row">
      <button type="button" className="ab-list-item ab-card" disabled={!last?.url} data-testid="ab-paper" data-paper={paper.id} onClick={() => void controller.openPaper(paper)}>
        <span className="ab-garden-icon ab-paper-icon" aria-hidden><Newspaper size={18} /></span>
        <span className="ab-list-text">
          <span className="ab-list-title">{card.name}</span>
          <span className="ab-list-detail">{t('agentBrowser.home.cards.paper', 'Paper')} · {last
            ? (paper.mode === 'living' ? t('agentBrowser.home.cards.updated', 'Updated {{time}}', { time: formatMoment(last.at, locale) }) : t('agentBrowser.home.cards.issue', 'Latest issue {{time}}', { time: formatMoment(last.at, locale) }))
            : t('agentBrowser.home.cards.noIssue', 'No issue yet')}</span>
          {last?.title ? <span className="ab-list-detail">{last.title}</span> : null}
        </span>
      </button>
    </li>
  )
}

export function CardsBlock() {
  const controller = useSiteController()
  const { t, locale } = useI18n()
  const readOnly = useAgentBrowser((snapshot) => snapshot.agent?.readOnly ?? false)
  const gardens = useSite((snapshot) => snapshot.gardens)
  const papers = useSite((snapshot) => snapshot.papers)
  const spider = useSite((snapshot) => snapshot.spider)
  const feeds = useSite((snapshot) => snapshot.feeds)
  const pending = useSite((snapshot) => snapshot.pendingGardens)
  const cards: Card[] = [
    ...(gardens ?? []).map((garden): Card => ({ kind: 'garden', garden, name: gardenName(garden, locale, spider?.gardens[garden.id]?.title), updated: gardenUpdated(spider, feeds, garden) })),
    ...(papers ?? []).map((paper): Card => ({ kind: 'paper', paper, name: paper.title, updated: paper.last?.at ?? null })),
  ].sort((a, b) => (b.updated ?? -1) - (a.updated ?? -1) || a.name.localeCompare(b.name, locale))
  return (
    <Block
      name="cards"
      title={t('agentBrowser.home.cards.title', 'Papers and secret gardens')}
      actions={<>
        <button type="button" className="ab-button" aria-label={t('agentBrowser.home.cards.newPaperLabel', 'Add a paper')} data-testid="ab-paper-new" onClick={() => void controller.newPaper()}><Plus size={16} aria-hidden />{t('agentBrowser.home.cards.newPaper', 'Paper')}</button>
        <button type="button" className="ab-button" disabled={readOnly} aria-haspopup="dialog" aria-label={t('agentBrowser.home.cards.newGardenLabel', 'Add a secret garden')} data-testid="ab-garden-new" onClick={() => controller.openSheet({ kind: 'new_garden' })}><Plus size={16} aria-hidden />{t('agentBrowser.home.cards.newGarden', 'Secret garden')}</button>
      </>}
    >
      {pending.map((garden) => <GardenNote key={garden.name} garden={garden} />)}
      {cards.length > 0 ? <ul className="ab-list" data-testid="ab-card-list">{cards.map((card) => (card.kind === 'garden' ? <GardenCard key={`garden:${card.garden.id}`} card={card} /> : <PaperCard key={`paper:${card.paper.id}`} card={card} />))}</ul> : null}
      {gardens === null ? <p className="ab-reading-empty" data-testid="ab-gardens-unavailable">{t('agentBrowser.site.gardens.unavailable', 'Your Apps could not be read, so your gardens are not shown.')}</p> : null}
      {cards.length === 0 && gardens !== null ? <p className="ab-reading-empty" data-testid="ab-cards-empty">{t('agentBrowser.home.cards.empty', 'A paper is made for you on a schedule from what you follow in HomeStation. A secret garden is a reading website of your own: the sources you choose, for you or the people you invite.')}</p> : null}
    </Block>
  )
}
