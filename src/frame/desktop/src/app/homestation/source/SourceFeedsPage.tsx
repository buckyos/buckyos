import { Rss } from 'lucide-react'
import { useCallback, useMemo } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { FeedCard } from '../card/FeedCard'
import type { SourceItem, SourceItemsPage } from '../datamodel/types'
import { usePagedList } from '../feed/usePagedList'
import type { HomeStationSource } from '../launch'
import { useHsNav } from '../navContext'
import { useHomeStationStore } from '../store/context'
import { ColumnBody, EmptyState, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'

/** Where the item is now: the reading feed and the Threads that hold it, or only the Inbox. */
function ItemPlace({ item }: { item: SourceItem }) {
  const { t, locale } = useI18n()
  const lists = item.lists.map(list => (list.id === 'feed' ? t('homestation.sourceFeeds.feed', 'your reading feed') : list.name ?? list.id))
  const text = lists.length
    ? t('homestation.sourceFeeds.inLists', 'In {{lists}}', { lists: new Intl.ListFormat(locale, { type: 'conjunction' }).format(lists) })
    : t('homestation.sourceFeeds.inbox', 'Only in your Inbox')
  return (
    <div className="hs-provenance" data-testid="hs-source-item-place" data-place={lists.length ? 'lists' : 'inbox'}>
      <span className="hs-provenance-dot" aria-hidden="true"><span /></span>
      <span className="hs-provenance-text min-w-0 flex-1 truncate" title={text}>{text}</span>
    </div>
  )
}

/**
 * Everything one source brought in (BK3, `sources.items`), newest first: what is still in the Inbox as well as what a
 * rule put into the reading feed or a Thread. Opened from the Agent browser's source list.
 */
export function SourceFeedsPage({ source }: { source: HomeStationSource }) {
  const { t } = useI18n()
  const nav = useHsNav()
  const store = useHomeStationStore()
  const { kind, id } = source
  const fetchPage = useCallback((_scope: string, cursor: string | null) => store.listSourceItems({ kind, id }, cursor), [id, kind, store])
  const list = usePagedList<SourceItemsPage>(`source:${kind}:${id}`, fetchPage, ['reading', 'candidates', 'threads'])
  const items = useMemo(() => list.pages.flatMap(page => page.items), [list.pages])
  const first = list.pages[0]
  const title = first?.title ?? source.title ?? id
  const ready = !list.isLoading && !list.error

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-source-page" data-source={id} data-kind={kind}>
      <PageHeader
        title={title}
        subtitle={first ? t('homestation.sourceFeeds.count', '{{n}} items from this source, newest first', { n: first.total }) : undefined}
        onBack={nav.back}
        backLabel={t('common.back', 'Back')}
      />
      <ColumnBody>
        {list.isLoading ? <ListSkeleton rows={3} /> : null}
        {list.error ? <ErrorState onRetry={list.reload} /> : null}
        {ready && items.length === 0 ? (
          <EmptyState icon={<Rss size={32} />} title={t('homestation.sourceFeeds.empty', 'Nothing from this source yet')} body={t('homestation.sourceFeeds.emptyBody', 'What it brings in shows up here, in the Inbox or in your lists.')} />
        ) : null}
        {items.map(item => <FeedCard key={item.objId} objId={item.objId} variant="source" reason={<ItemPlace item={item} />} />)}
        {list.isLoadingMore ? (
          <div className="flex items-center justify-center gap-2 py-6 text-[13px]" style={{ color: 'var(--cp-muted)' }}><LoadingOrb size={16} decorative />{t('homestation.state.loadingMore', 'Loading more…')}</div>
        ) : list.hasMore && ready ? (
          <div className="flex justify-center py-4"><button type="button" className="hs-btn" onClick={list.loadMore} data-testid="hs-load-more">{t('homestation.state.loadMore', 'Load more')}</button></div>
        ) : null}
        <div className="h-6" />
      </ColumnBody>
    </div>
  )
}
