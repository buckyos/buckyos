import { Pencil, ScanSearch, Trash2 } from 'lucide-react'
import { useCallback, useMemo, useState } from 'react'
import useSWR from 'swr'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useWindowDialog } from '../../../desktop/windows/dialogs'
import { useI18n } from '../../../i18n/provider'
import { ConfirmBody } from '../actionDialogs'
import { FeedCard } from '../card/FeedCard'
import { shortObjId } from '../datamodel/format'
import type { CardView, ReadingMeta, ThreadPage as ThreadPageData } from '../datamodel/types'
import { usePagedList } from '../feed/usePagedList'
import { useHsNav } from '../navContext'
import type { ObjId } from '../protocol/feed'
import { useCardView, useHomeStationStore, useStoreRevalidate } from '../store/context'
import { ColumnBody, EmptyState, ErrorState, ListSkeleton, PageHeader } from '../ui/primitives'
import { useToast } from '../ui/toastContext'
import { FollowSection } from './FollowSection'

/** Where the item came from when the list does not say: the Spider host of a capture, otherwise who published it. */
function sourceName(view: CardView | null, meta?: ReadingMeta) {
  if (meta?.source) return meta.source
  if (!view) return ''
  return view.item.isCapture ? view.item.capturedFrom ?? view.item.publisher.name : view.item.publisher.name
}

/** “From <source> · <why>” over a Thread's card, with “Corrected” and “Not relevant” (K7, K8). */
function ThreadReason({ objId, meta, onRemove }: { objId: ObjId; meta?: ReadingMeta; onRemove: () => void }) {
  const { t } = useI18n()
  const toast = useToast()
  const view = useCardView(objId)
  const source = sourceName(view, meta)
  const text = meta?.why
    ? t('homestation.threads.provenance', 'From {{source}} · {{why}}', { source, why: meta.why })
    : t('homestation.threads.provenanceSource', 'From {{source}}', { source })
  const corrected = meta?.corrected_from
  return (
    <div className="hs-provenance" style={{ alignItems: 'flex-start' }} data-testid="hs-thread-reason">
      <span className="hs-provenance-dot" style={{ height: 20, alignItems: 'center' }} aria-hidden="true"><span /></span>
      <span className="hs-provenance-text line-clamp-2 min-w-0 flex-1" title={text}>
        {text}
        {corrected ? (
          <>
            {' · '}
            <button
              type="button"
              className="hs-link inline"
              title={t('homestation.threads.correctedFrom', 'Replaces {{objId}}', { objId: shortObjId(corrected) })}
              onClick={() => toast({ text: t('homestation.threads.correctedFrom', 'Replaces {{objId}}', { objId: corrected }), action: { label: t('homestation.threads.copy', 'Copy'), onClick: () => void navigator.clipboard?.writeText(corrected) } })}
              data-testid="hs-thread-corrected"
            >
              {t('homestation.threads.corrected', 'Corrected')}
            </button>
          </>
        ) : null}
      </span>
      <button type="button" className="hs-link flex-shrink-0" onClick={onRemove} data-testid="hs-thread-remove">{t('homestation.threads.notRelevant', 'Not relevant')}</button>
    </div>
  )
}

/** An AI Thread (SR6): its sentence, how much it found, whether the Agent follows it up, and its own list (`reading.list {list: 'th-…'}`). */
export function ThreadPage({ id }: { id: string }) {
  const { t } = useI18n()
  const nav = useHsNav()
  const store = useHomeStationStore()
  const dialog = useWindowDialog()
  const toast = useToast()
  const detail = useSWR(['hs-thread', store.id, id], () => store.getThread(id), { revalidateOnFocus: false, revalidateOnMount: true, dedupingInterval: 0, shouldRetryOnError: false })
  const { mutate } = detail
  useStoreRevalidate(['threads', 'reading'], useCallback(() => void mutate(), [mutate]))
  const fetchPage = useCallback((_scope: string, cursor: string | null) => store.listThread(id, cursor), [id, store])
  const list = usePagedList<ThreadPageData>(`thread:${id}`, fetchPage, ['threads', 'reading'])
  const [removed, setRemoved] = useState<Set<ObjId>>(() => new Set())
  const [deleting, setDeleting] = useState(false)
  const meta = useMemo(() => Object.assign({}, ...list.pages.map(page => page.meta)) as Record<ObjId, ReadingMeta>, [list.pages])
  const objIds = useMemo(() => list.pages.flatMap(page => page.objIds).filter(objId => !removed.has(objId)), [list.pages, removed])
  const thread = detail.data?.thread
  const counts = detail.data?.counts
  const keywordOnly = detail.data?.keyword_only
  const keywords = [...new Set((detail.data?.rules ?? []).flatMap(rule => rule.when.keywords_any ?? []))]

  const remove = async (objId: ObjId) => {
    setRemoved(current => new Set(current).add(objId))
    try {
      await store.removeThreadItem(id, objId)
      toast({ text: t('homestation.threads.removed', 'Removed. This Thread won’t take it in again.') })
    } catch {
      setRemoved(current => {
        const next = new Set(current)
        next.delete(objId)
        return next
      })
      toast({ text: t('homestation.threads.removeFailed', 'Could not remove it. Try again.'), tone: 'warning' })
    }
  }

  const confirmDelete = async () => {
    if (!thread) return
    const ok = await dialog.open<boolean>({
      title: t('homestation.threads.deleteTitle', 'Delete “{{name}}”?', { name: thread.name }),
      size: 'sm',
      renderBody: controls => <ConfirmBody controls={controls} body={t('homestation.threads.deleteBody', 'Its rules and its list are deleted. Your reading feed doesn’t change.')} confirmLabel={t('homestation.threads.delete', 'Delete')} danger testId="hs-thread-delete-confirm" />,
    })
    if (!ok) return
    setDeleting(true)
    try {
      await store.deleteThread(id)
      toast({ text: t('homestation.threads.deleted', 'Thread deleted.') })
      nav.navigate({ name: 'feed' }, { reset: true })
    } catch {
      setDeleting(false)
      toast({ text: t('homestation.threads.deleteFailed', 'Could not delete the Thread. Try again.'), tone: 'warning' })
    }
  }

  const actions = thread ? (
    <button type="button" className="hs-icon-btn" disabled={deleting} aria-label={t('homestation.threads.delete', 'Delete')} title={t('homestation.threads.delete', 'Delete')} onClick={() => void confirmDelete()} data-testid="hs-thread-delete">
      {deleting ? <LoadingOrb size={18} decorative /> : <Trash2 size={18} />}
    </button>
  ) : undefined
  const ready = !list.isLoading && !list.error
  const edge = nav.isDesktop ? 'px-6' : 'px-4'

  return (
    <div className="flex h-full min-h-0 flex-col" data-testid="hs-thread-page" data-thread={id}>
      <PageHeader title={thread?.name ?? t('homestation.threads.title', 'AI Thread')} onBack={nav.back} backLabel={t('common.back', 'Back')} actions={actions} menu={thread && !deleting ? [{ id: 'delete', label: t('homestation.threads.delete', 'Delete'), icon: 'delete', danger: true, run: () => void confirmDelete() }] : undefined} />
      <ColumnBody>
        {detail.isLoading ? <ListSkeleton rows={1} /> : detail.error ? <ErrorState onRetry={() => void mutate()} /> : !thread ? (
          <EmptyState icon={<ScanSearch size={32} />} title={t('homestation.threads.gone', 'This Thread no longer exists')} />
        ) : (
          <>
            <section className={`${edge} py-4`} style={{ borderBottom: '1px solid var(--hs-line)' }} data-testid="hs-thread-head">
              <div className="flex items-start gap-2">
                <p className="min-w-0 flex-1 text-[15px] leading-[22px]" data-testid="hs-thread-query">“{thread.query}”</p>
                <button type="button" className="hs-icon-btn -mr-2 -mt-1" aria-label={t('homestation.threads.editSentence', 'Change the sentence')} title={t('homestation.threads.editSentence', 'Change the sentence')} onClick={() => nav.navigate({ name: 'thread-wizard', threadId: id })} data-testid="hs-thread-edit">
                  <Pencil size={16} />
                </button>
              </div>
              <p className="hs-meta mt-2 tabular-nums" data-testid="hs-thread-status">
                <span>{t('homestation.threads.found', 'Found {{n}}', { n: counts?.items ?? 0 })}</span>
                {!keywordOnly && counts?.pending_scan ? <span data-testid="hs-thread-pending">{t('homestation.threads.pending', '{{n}} more waiting for your Agent', { n: counts.pending_scan })}</span> : null}
                {keywordOnly ? <span data-testid="hs-thread-keyword-only">{t('homestation.threads.keywordOnly', 'Keywords only')}</span> : null}
              </p>
              {keywords.length ? <p className="mt-1 truncate text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>{t('homestation.threads.keywordList', 'Keywords: {{list}}', { list: keywords.join(', ') })}</p> : null}
              <FollowSection thread={thread} keywordOnly={!!keywordOnly} />
            </section>
            {list.isLoading ? <ListSkeleton rows={3} /> : null}
            {list.error ? <ErrorState onRetry={list.reload} /> : null}
            {ready && objIds.length === 0 ? (
              <EmptyState icon={<ScanSearch size={32} />} title={t('homestation.threads.empty', 'Nothing in what you already have. New items will show up here.')} />
            ) : null}
            {objIds.map(objId => <FeedCard key={objId} objId={objId} variant="thread" reason={<ThreadReason objId={objId} meta={meta[objId]} onRemove={() => void remove(objId)} />} />)}
            {list.isLoadingMore ? (
              <div className="flex items-center justify-center gap-2 py-6 text-[13px]" style={{ color: 'var(--cp-muted)' }}><LoadingOrb size={16} decorative />{t('homestation.state.loadingMore', 'Loading more…')}</div>
            ) : list.hasMore && ready ? (
              <div className="flex justify-center py-4"><button type="button" className="hs-btn" onClick={list.loadMore} data-testid="hs-load-more">{t('homestation.state.loadMore', 'Load more')}</button></div>
            ) : null}
          </>
        )}
        <div className="h-6" />
      </ColumnBody>
    </div>
  )
}
