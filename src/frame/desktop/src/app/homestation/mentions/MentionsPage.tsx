import { AtSign } from 'lucide-react'
import { useCallback, useMemo } from 'react'
import { useI18n } from '../../../i18n/provider'
import { FeedCard } from '../card/FeedCard'
import { formatTimeAgo } from '../datamodel/format'
import type { MentionItem, MentionPage } from '../datamodel/types'
import { usePagedList } from '../feed/usePagedList'
import { useHsNav } from '../navContext'
import { useHomeStationStore, useNow } from '../store/context'
import { ColumnBody, EmptyState, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'

function MentionFooter({ mention }: { mention: MentionItem }) {
  const { t } = useI18n()
  const now = useNow()
  return (
    <p className="hs-meta mt-3" data-testid="hs-mention-meta">
      <span className="inline-flex items-center gap-1"><AtSign size={14} />{t('homestation.mentions.mentionedYou', 'Mentioned you {{time}} ago', { time: formatTimeAgo(t, mention.at, now) })}</span>
    </p>
  )
}

/** Posts that @-mention you (P10): delivered to your HomeStation and listed here, not put in your feed. */
export function MentionsPage() {
  const { t } = useI18n()
  const store = useHomeStationStore()
  const nav = useHsNav()
  const fetchPage = useCallback((_scope: string, cursor: string | null): Promise<MentionPage> => store.listMentions(cursor), [store])
  const list = usePagedList<MentionPage>('mentions', fetchPage, ['mentions'])
  const items = useMemo(() => list.pages.flatMap(page => page.items), [list.pages])
  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-mentions">
      <PageHeader title={t('homestation.nav.mentions', 'Mentions')} onBack={nav.isDesktop ? undefined : nav.back} backLabel={t('common.back', 'Back')} />
      <ColumnBody>
        <p className={nav.isDesktop ? 'px-6 py-4 text-[13px] leading-5' : 'px-4 py-4 text-[13px] leading-5'} style={{ color: 'var(--cp-muted)', borderBottom: '1px solid var(--hs-line)' }}>{t('homestation.mentions.subtitle', 'Posts and comments that @-mention you. They come here without joining your feed; following and filters decide that.')}</p>
        {list.isLoading ? <ListSkeleton rows={2} /> : null}
        {list.error ? <ErrorState onRetry={list.reload} /> : null}
        {!list.isLoading && !list.error && items.length === 0 ? <EmptyState icon={<AtSign size={28} />} title={t('homestation.mentions.empty', 'Nobody has mentioned you yet')} /> : null}
        {items.map(mention => <FeedCard key={mention.objId} objId={mention.objId} variant="saved" footer={<MentionFooter mention={mention} />} />)}
        {list.hasMore ? <div className="flex justify-center py-4"><button type="button" className="hs-btn" disabled={list.isLoadingMore} onClick={list.loadMore} data-testid="hs-mentions-more">{t('homestation.state.loadMore', 'Load more')}</button></div> : null}
        <div className="h-6" />
      </ColumnBody>
    </div>
  )
}
