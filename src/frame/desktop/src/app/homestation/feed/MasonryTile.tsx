import { Heart, Repeat2, Trash2 } from 'lucide-react'
import { useRef, type CSSProperties } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useItemActions } from '../actions'
import { ItemMenu, type ItemMenuHandle } from '../card/ItemMenu'
import { FeedImage } from '../card/MediaStrip'
import { CardAvatar, VideoBlock } from '../card/parts'
import { AudioPlaceholder, FilesPlaceholder, LinkPlaceholder, TitleCard } from '../card/Placeholders'
import { formatCount } from '../datamodel/format'
import type { CardView } from '../datamodel/types'
import { useHsNav } from '../navContext'
import { useCardView } from '../store/context'
import { coverOf, TEXT_LINE, TEXT_PAD, titleOf, visualOf, type TileCover } from './tileLayout'

function TileCoverView({ cover, view, width, onOpen }: { cover: TileCover; view: CardView; width: number; onOpen: () => void }) {
  const { t } = useI18n()
  switch (cover.kind) {
    case 'image':
      return <FeedImage part={cover.part} loading="lazy" className="h-full w-full object-cover" />
    case 'video':
      return <VideoBlock item={cover.item} resources={view.resources} onOpen={onOpen} fill />
    case 'article':
      return <TitleCard title={cover.title} className="h-full" />
    case 'link':
      return <LinkPlaceholder url={cover.url} title={cover.title} />
    case 'audio':
      return <AudioPlaceholder durationMs={cover.durationMs} />
    case 'files':
      return <FilesPlaceholder items={cover.items} />
    case 'withdrawn':
      return (
        <span className="hs-tile-text is-withdrawn">
          <Trash2 size={18} aria-hidden="true" />
          {t('homestation.withdrawn.title', '{{name}} withdrew this post', { name: view.item.publisher.name })}
        </span>
      )
    case 'text': {
      const hue = visualOf(view.item).publisher.hue
      const lines = Math.max(2, Math.floor((width / cover.ratio - TEXT_PAD * 2) / TEXT_LINE))
      return (
        <span className="hs-tile-text" style={{ '--hs-tile-hue': hue } as CSSProperties}>
          <span className="hs-tile-text-body" style={{ WebkitLineClamp: lines }}>{cover.text}</span>
        </span>
      )
    }
  }
}

export function MasonryTile({ objId, width }: { objId: string; width: number }) {
  const { t } = useI18n()
  const nav = useHsNav()
  const actions = useItemActions()
  const view = useCardView(objId)
  const menuRef = useRef<ItemMenuHandle>(null)
  const pressTimer = useRef(0)
  const pressed = useRef(false)
  if (!view) return null
  const { item } = view
  const cover = coverOf(view)
  const title = titleOf(view, cover)
  const open = () => nav.openDetail(objId)
  const interactive = cover.kind !== 'withdrawn'
  const liked = !!view.personal?.like.on
  const likes = view.stats?.likes ?? 0
  const cancelPress = () => window.clearTimeout(pressTimer.current)
  const name = item.isPrivateCapture ? item.capturedFrom ?? item.publisher.name : item.publisher.name
  return (
    <article
      className="hs-tile"
      data-testid="hs-tile"
      data-objid={objId}
      data-cover={cover.kind}
      onClick={() => {
        if (pressed.current) pressed.current = false
        else open()
      }}
      onPointerDown={event => {
        pressed.current = false
        if (event.pointerType !== 'touch' || !interactive) return
        cancelPress()
        pressTimer.current = window.setTimeout(() => {
          pressed.current = true
          menuRef.current?.open()
        }, 550)
      }}
      onPointerUp={cancelPress}
      onPointerMove={cancelPress}
      onPointerCancel={cancelPress}
      onContextMenu={event => {
        if (!interactive) return
        event.preventDefault()
        menuRef.current?.open()
      }}
    >
      <div className="hs-tile-cover" style={{ aspectRatio: String(cover.ratio) }}>
        <TileCoverView cover={cover} view={view} width={width} onOpen={open} />
      </div>
      <div className="hs-tile-body">
        {title ? <p className="hs-tile-title line-clamp-2">{title}</p> : null}
        <div className="hs-tile-meta">
          <CardAvatar item={item} size={20} />
          <span className="min-w-0 flex-1 truncate">{name}</span>
          {item.object.comment_type === 'repost' ? <Repeat2 size={13} aria-label={t('homestation.action.reposted', 'reposted')} /> : null}
          <button
            type="button"
            className="hs-tile-like"
            aria-pressed={liked}
            aria-label={liked ? t('homestation.like.unlike', 'Unlike') : t('homestation.like.like', 'Like')}
            disabled={!view.personal}
            style={liked ? { color: 'var(--hs-like)' } : undefined}
            onClick={event => {
              event.stopPropagation()
              void actions.toggleLike(view)
            }}
            data-testid="hs-tile-like"
          >
            <Heart size={14} fill={liked ? 'currentColor' : 'none'} />
            {likes > 0 ? formatCount(likes) : null}
          </button>
        </div>
      </div>
      {interactive ? <span className="hs-tile-more" onClick={event => event.stopPropagation()}><ItemMenu ref={menuRef} view={view} /></span> : null}
    </article>
  )
}

