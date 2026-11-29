import { Fragment, useCallback, useMemo, type MouseEvent } from 'react'
import { LinkifiedText } from '../../../components/conversation/history/MessageMarkdown'
import { useI18n } from '../../../i18n/provider'
import { didDisplayName } from '../../../presentation/model'
import { portalHref } from '../links'
import type { FeedObject } from '../protocol/feed'
import type { HomeStationStore } from '../store/types'
import { useStoreSelector } from '../store/context'

interface MentionLink {
  did: string
  /** The reader's name for the DID: what `@Name` in the text is matched against. */
  name: string
  label: string
  href: string
}

const escapeRegExp = (value: string) => value.replace(/[.*+?^${}()|[\]\\]/g, '\\$&')
const stop = (event: MouseEvent) => event.stopPropagation()

function useMentionLinks(object: FeedObject): MentionLink[] {
  const { t } = useI18n()
  const key = (object.mentions?.dids ?? []).join(' ')
  const select = useCallback((store: HomeStationStore) => (key ? key.split(' ') : []).map(did => {
    const name = store.peekIdentity(did).name
    return { did, name, label: did === store.owner ? t('homestation.mentions.you', 'you') : name, href: portalHref(didDisplayName(did)) }
  }), [key, t])
  return useStoreSelector(select)
}

function MentionAnchor({ link, children }: { link: MentionLink; children: React.ReactNode }) {
  return <a className="hs-mention" href={link.href} target="_blank" rel="noreferrer" onClick={stop} data-testid="hs-mention" data-did={link.did}>{children}</a>
}

/**
 * Post text with its @-mentions (P10): `@Name` links to that person's portal page. The object's
 * `mentions.dids` is the truth; a mention whose name the text doesn't carry gets a quiet line instead.
 */
export function PostText({ object, text, className, onClick }: { object: FeedObject; text: string; className?: string; onClick?: (event: MouseEvent<HTMLParagraphElement>) => void }) {
  const { t } = useI18n()
  const links = useMentionLinks(object)
  const { nodes, missing } = useMemo(() => {
    const named = links.filter(link => link.name).sort((left, right) => right.name.length - left.name.length)
    if (!named.length) return { nodes: [<LinkifiedText key="text" text={text} />], missing: links }
    const pattern = new RegExp(`@(${named.map(link => escapeRegExp(link.name)).join('|')})(?![\\p{L}\\p{N}_])`, 'gu')
    const found = new Set<string>()
    const parts: React.ReactNode[] = []
    let last = 0
    for (const match of text.matchAll(pattern)) {
      const start = match.index ?? 0
      const link = named.find(entry => entry.name === match[1])!
      found.add(link.did)
      if (start > last) parts.push(<LinkifiedText key={`t${last}`} text={text.slice(last, start)} />)
      parts.push(<MentionAnchor key={`m${start}`} link={link}>{match[0]}</MentionAnchor>)
      last = start + match[0].length
    }
    if (last < text.length) parts.push(<LinkifiedText key={`t${last}`} text={text.slice(last)} />)
    return { nodes: parts, missing: links.filter(link => !found.has(link.did)) }
  }, [links, text])
  return (
    <>
      <p className={className} onClick={onClick}>{nodes}</p>
      {missing.length ? (
        <p className="hs-mentions-note" data-testid="hs-mentions-note">
          {t('homestation.mentions.line', 'Mentions')}{' '}
          {missing.map((link, index) => (
            <Fragment key={link.did}>
              {index > 0 ? ', ' : null}
              <MentionAnchor link={link}>{link.label}</MentionAnchor>
            </Fragment>
          ))}
        </p>
      ) : null}
    </>
  )
}
