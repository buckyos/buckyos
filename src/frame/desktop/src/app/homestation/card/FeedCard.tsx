import { Bookmark, CheckCircle2, CircleAlert, RotateCw, Trash2 } from 'lucide-react'
import { useRef } from 'react'
import { LoadingOrb } from '../../../components/LoadingOrb'
import { useI18n } from '../../../i18n/provider'
import { formatCount, formatTimeAgo } from '../datamodel/format'
import type { CardView, PublishTask } from '../datamodel/types'
import { useHsNav } from '../navContext'
import { useCardView, useNow } from '../store/context'
import type { CardVariant, ReadingMode } from '../types'
import { ActionBar, ReadOnlyCounts } from './ActionBar'
import { ItemMenu, type ItemMenuHandle } from './ItemMenu'
import { CardAvatar, CardByline, ContentBody, EmbeddedCard, ReasonLine, TagRow } from './parts'

function WithdrawnCard({ view, variant, footer }: { view: CardView; variant: CardVariant; footer?: React.ReactNode }) {
  const { t } = useI18n()
  const now = useNow()
  return (
    <article className="hs-card hs-card-row" data-testid="hs-card" data-objid={view.item.objId} data-state="withdrawn">
      <span className="flex h-9 w-9 flex-shrink-0 items-center justify-center rounded-full" style={{ background: 'var(--hs-chip-bg)', color: 'var(--cp-muted)' }}><Trash2 size={16} /></span>
      <div className="hs-card-main">
        <p className="text-[15px] font-medium leading-[22px]">{t('homestation.withdrawn.title', '{{name}} withdrew this post', { name: view.item.publisher.name })}</p>
        <p className="text-[13px] leading-5" style={{ color: 'var(--cp-muted)' }}>
          {t('homestation.withdrawn.copyDeleted', 'Your HomeStation deleted its copy, as the author asked. Comments by others are their own posts.')}
          {' · '}
          {formatTimeAgo(t, view.item.createdAt, now)}
        </p>
        {variant === 'saved' && view.personal?.bookmark.on ? (
          <p className="mt-1 flex items-center gap-1 text-[13px] leading-5" style={{ color: 'var(--hs-text-2)' }}><Bookmark size={14} />{t('homestation.withdrawn.bookmarkRecord', 'Only this placeholder and your bookmark record remain.')}</p>
        ) : null}
        {footer}
      </div>
    </article>
  )
}

export function PublishStatus({ task, onRetry }: { task?: PublishTask; onRetry?: () => void }) {
  const { t } = useI18n()
  if (!task) return null
  if (task.stage === 'uploading') {
    return <span className="hs-badge" data-testid="hs-publish-status" data-stage="uploading"><LoadingOrb size={14} decorative />{t('homestation.publish.uploading', 'Uploading…')}</span>
  }
  if (task.stage === 'failed') {
    return (
      <span className="inline-flex items-center gap-3" data-testid="hs-publish-status" data-stage="failed">
        <span className="hs-badge is-danger"><CircleAlert size={14} />{t('homestation.publish.failed', 'Not published')}</span>
        {onRetry ? <button type="button" className="hs-badge" onClick={onRetry}><RotateCw size={14} />{t('common.retry', 'Retry')}</button> : null}
      </span>
    )
  }
  const delivery = task.delivery
  return (
    <span className="inline-flex flex-wrap items-center gap-x-3" data-testid="hs-publish-status" data-stage="published" data-delivery={delivery?.state}>
      <span className="hs-badge"><CheckCircle2 size={14} />{t('homestation.publish.published', 'Published')}</span>
      {delivery?.state === 'delivering' ? <span className="hs-badge tabular-nums"><LoadingOrb size={14} decorative />{t('homestation.publish.delivering', 'Delivering {{done}}/{{total}}', { done: delivery.delivered, total: delivery.total })}</span> : null}
      {delivery?.state === 'delivered' ? <span className="hs-badge tabular-nums">{t('homestation.publish.delivered', 'Delivered {{done}}/{{total}}', { done: delivery.delivered, total: delivery.total })}</span> : null}
      {delivery?.state === 'partially_failed' ? (
        <>
          <span className="hs-badge is-warning tabular-nums">{t('homestation.publish.partial', 'Delivered {{done}}/{{total}} · some receivers unreachable', { done: delivery.delivered, total: delivery.total })}</span>
          {onRetry ? <button type="button" className="hs-badge" onClick={onRetry}><RotateCw size={14} />{t('homestation.publish.retryDelivery', 'Retry delivery')}</button> : null}
        </>
      ) : null}
    </span>
  )
}

/** `reason`: the provenance line of lists other than the feed (a Thread's “From … · why”). */
export function FeedCard({ objId, variant = 'feed', mode = 'standard', footer, reason }: { objId: string; variant?: CardVariant; mode?: ReadingMode; footer?: React.ReactNode; reason?: React.ReactNode }) {
  const { t } = useI18n()
  const nav = useHsNav()
  const view = useCardView(objId)
  const menuRef = useRef<ItemMenuHandle>(null)
  const pressTimer = useRef(0)

  if (!view) return null
  const { item } = view
  const withdrawn = item.entry?.state === 'withdrawn'
  if (withdrawn && variant !== 'published') return <WithdrawnCard view={view} variant={variant} footer={footer} />

  const open = () => nav.openDetail(objId)
  const interactive = variant !== 'visitor'
  const startPress = (event: React.PointerEvent) => {
    if (event.pointerType !== 'touch' || !interactive) return
    window.clearTimeout(pressTimer.current)
    pressTimer.current = window.setTimeout(() => menuRef.current?.open(), 550)
  }
  const cancelPress = () => window.clearTimeout(pressTimer.current)

  return (
    <article
      className="hs-card"
      data-testid="hs-card"
      data-objid={objId}
      data-content-type={item.contentType}
      onPointerDown={startPress}
      onPointerUp={cancelPress}
      onPointerMove={cancelPress}
      onPointerCancel={cancelPress}
      onContextMenu={event => {
        if (!interactive) return
        event.preventDefault()
        menuRef.current?.open()
      }}
    >
      {variant === 'feed' ? <ReasonLine view={view} /> : reason}
      <div className="hs-card-row">
        <div className="hs-card-aside"><CardAvatar item={item} /></div>
        <div className="hs-card-main">
          <CardByline item={item} trailing={interactive ? <ItemMenu ref={menuRef} view={view} /> : null} />
          <ContentBody view={view} mode={mode} onOpen={open} />
          {item.embedded ? <EmbeddedCard embedded={item.embedded} onOpen={nav.openDetail} /> : null}
          {variant === 'feed' ? <TagRow reading={view.reading} /> : null}
          {view.stats?.claimed?.likes && variant !== 'published' ? (
            <p className="hs-meta mt-2 tabular-nums" data-testid="hs-claimed">
              <span>{t('homestation.stats.claimedLikes', 'Author claims {{n}} likes', { n: formatCount(view.stats.claimed.likes) })}</span>
              <span>{t('homestation.stats.verifiedLikes', '{{n}} verified locally', { n: formatCount(view.stats.likes) })}</span>
            </p>
          ) : null}
          {variant === 'feed' || variant === 'saved' || variant === 'thread' || variant === 'source' ? <ActionBar view={view} onComment={open} showScope={false} /> : null}
          {(variant === 'published' || variant === 'profile' || variant === 'visitor') && item.contentType !== 'reaction' && item.object.comment_type !== 'repost' ? <ReadOnlyCounts view={view} /> : null}
          {footer}
        </div>
      </div>
    </article>
  )
}
