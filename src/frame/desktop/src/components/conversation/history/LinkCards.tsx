/* BuckyOS links in a message (site-group-trip-story-todo T1): under the text, a card for each link the SDK recognizes
 * (`recognizeBuckyosLink`: a Workspace, a Files share, an invitation, an Agent's browser, an App page), with what it
 * is, its title, the Zone it belongs to and a way to open it. Other links stay plain. A card of the viewer's own Zone
 * opens the way the Desktop opens it: an App window here, a Workspace signed in; anything else opens in a new tab.
 * The card is read from the address alone, so a member of another Zone sees the same card. */

import { ChevronRight, ExternalLink, LayoutGrid, UserRoundPlus, type LucideIcon } from 'lucide-react'
import { recognizeBuckyosLink, type BuckyosLink, type BuckyosLinkIcon } from 'buckyos'
import { useMemo, type MouseEvent } from 'react'
import { appIcons } from '../../appIcons'
import { useI18n } from '../../../i18n/provider'
import { currentZoneHost } from '../../../presentation/zone'
import { openAppRequest, openWorkspacePage } from '../backend'
import { messageLinks, openInAppShell } from './messageLinks'

/** More than this many become plain links only: a list of links is not a wall of cards. */
const MAX_CARDS = 3

const icons: Record<BuckyosLinkIcon, LucideIcon> = {
  workspace: appIcons.aiworkspace,
  file: appIcons.files,
  invite: UserRoundPlus,
  browser: appIcons['agent-browser'],
  app: LayoutGrid,
}

/** The cards for a message's text, in the order its links appear; each address once. */
function linkCardsOf(text: string, markdown: boolean, zoneHost: string): BuckyosLink[] {
  const cards: BuckyosLink[] = []
  const seen = new Set<string>()
  for (const { href, text: label } of messageLinks(text, markdown)) {
    const link = recognizeBuckyosLink(href, { text: label, currentZoneHost: zoneHost })
    if (!link || seen.has(link.open.url)) continue
    seen.add(link.open.url)
    cards.push(link)
    if (cards.length === MAX_CARDS) break
  }
  return cards
}

function openLink(event: MouseEvent<HTMLAnchorElement>, link: BuckyosLink) {
  if (event.button !== 0 || event.metaKey || event.ctrlKey || event.shiftKey || event.altKey) return
  if (link.open.target === 'desktop' && link.open.app && openAppRequest(link.open.app).ok) {
    event.preventDefault()
  } else if (link.kind === 'workspace' && link.currentZone) {
    // The Workspace is an origin of its own: the Desktop's session is handed over to it on the way.
    event.preventDefault()
    void openWorkspacePage(link.open.url, { newTab: true })
  } else {
    openInAppShell(event)
  }
}

function LinkCard({ link }: { link: BuckyosLink }) {
  const { t } = useI18n()
  const kind = link.kind === 'workspace' ? t('apps.aiworkspace')
    : link.kind === 'agent_browser' ? t('apps.agentBrowser')
    : t(`messagehub.linkCard.kind.${link.kind}`)
  const Icon = (link.appId && appIcons[link.appId as keyof typeof appIcons]) || icons[link.icon]
  const byKind = link.titleFrom === 'kind'
  return (
    <a
      className="mh-link-card"
      href={link.open.url}
      target="_blank"
      rel="noreferrer noopener"
      onClick={event => openLink(event, link)}
      data-testid="link-card"
      data-kind={link.kind}
      data-target={link.open.target}
    >
      <span className="mh-link-card-icon" aria-hidden><Icon size={18} /></span>
      <span className="min-w-0 flex-1">
        <span className="block truncate text-sm font-medium" data-testid="link-card-title">{byKind ? kind : link.title}</span>
        <span className="block truncate text-[11px] opacity-75" data-testid="link-card-meta">{byKind ? link.zoneHost : `${kind} · ${link.zoneHost}`}</span>
      </span>
      {link.open.target === 'desktop' ? <ChevronRight size={16} className="shrink-0 opacity-75" aria-hidden /> : <ExternalLink size={14} className="shrink-0 opacity-75" aria-hidden />}
    </a>
  )
}

export function LinkCards({ text, markdown }: { text: string; markdown: boolean }) {
  const cards = useMemo(() => linkCardsOf(text, markdown, currentZoneHost()), [text, markdown])
  if (!cards.length) return null
  return (
    <div className="mt-2 flex flex-col gap-1.5" data-testid="link-cards">
      {cards.map(link => <LinkCard key={link.open.url} link={link} />)}
    </div>
  )
}
