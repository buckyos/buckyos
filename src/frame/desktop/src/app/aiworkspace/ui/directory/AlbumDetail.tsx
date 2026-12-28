import { useWorkspaceEvent, useWorkspaceRoot } from '../window'
import { useEffect, useRef, useState } from 'react'
import { createPortal } from 'react-dom'
import { Ellipsis, Heart, MapPin, Maximize, MessageCircle, Play, Star, X } from 'lucide-react'
import { useAiwsText } from '../../useAiwsText'
import { anchorOf, type AnchorRect } from '../controls/data/ControlPopover'
import { hueStyle, initial } from '../framework/faces'
import { mediaKindOf } from '../media/kinds'
import type { AssetReader } from '../media/previewGrant'
import { usePhoneViewport } from '../phone/titleRow'
import { useOverlayMounted, usePopover } from '../shell/popover'
import { PhotoDiscussion } from './PhotoDiscussion'
import type { usePhotoComments } from './photoComments'
import { PreviewPane, Stars, Thumb } from './parts'
import { photoLabels, type Photo, type Picked } from './photos'

type Props = {
  directory: string
  file: Photo
  files: Photo[]
  reader: AssetReader
  canExport: boolean
  displayName: (id?: string) => string
  comments?: ReturnType<typeof usePhotoComments>
  rate: ((photo: Photo, rating: number | null) => void) | null
  caption: string
  close: () => void
  download: (photo: Photo) => void
  more: (photo: Photo, anchor: AnchorRect) => void
  error: string | null
  expanded: boolean
  expand: () => void
  covered: boolean
  onShown: (photo: Photo) => void
  pinned?: Picked
  curate?: (add: boolean) => void
  favorite: boolean
  toggle: () => void
}

export function AlbumDetail({ directory,file,files,reader,canExport,displayName,comments,rate,caption,close,download,more,error,expanded,
  expand,covered,onShown,pinned,curate,favorite,toggle }: Props) {
  const { t, num } = useAiwsText()
  const [tools, setTools] = useState(false)
  const { open: ratingOpen, toggle: toggleRating, close: closeRating, bindAnchor, bindTrigger } = usePopover()
  const layer = usePhoneViewport(true)
  const button = useRef<HTMLButtonElement>(null)
  const m = file.member
  const score = num(m.rating?.avg ?? 0, { maximumFractionDigits: 1 })
  const messages = comments?.get(m.object_id) ?? []
  const video = mediaKindOf(m.media_type, file.name) === 'video'
  const date = m.captured_local?.slice(0,16).replace('T', ' · ') ?? m.captured_date ?? t(photoLabels.noDate)
  const name = displayName(m.added_by)
  useOverlayMounted()
  const ownsEvent = useWorkspaceEvent()
  useEffect(() => {
    if (covered || expanded || ratingOpen) return
    const escape = (e: KeyboardEvent) => {
      if (!ownsEvent(e)) return
      if (e.key !== 'Escape') return
      e.stopPropagation()
      if (tools) setTools(false)
      else close()
    }
    window.addEventListener('keydown', escape, true)
    return () => window.removeEventListener('keydown', escape, true)
  }, [ownsEvent, close, covered, expanded, tools, ratingOpen])
  const heart = <button type="button" data-testid="aiws-album-favorite" aria-label={t('aiworkspace.directory.album.favorite')}
    aria-pressed={favorite} onClick={toggle}><Heart size={20} fill={favorite ? 'currentColor' : 'none'}/></button>
  return createPortal(<>
    <div ref={layer} className="aiws-album-modal" inert={expanded || covered}
      onPointerDown={e => { e.stopPropagation(); if (e.currentTarget === e.target) close() }}
      onClick={e => e.stopPropagation()} onDoubleClick={e => e.stopPropagation()} onKeyDown={e => e.stopPropagation()} onWheel={e => e.stopPropagation()}>
      <div role="dialog" aria-modal="true" aria-label={file.name} className="aiws-album-card" data-testid="aiws-album-detail" data-name={file.name}>
        <header>
          <i style={hueStyle(m.added_by ?? '')}>{initial(name)}</i>
          <div><strong>{name}</strong><time>{date}</time></div>
          <span><MapPin size={14}/>{m.place_title || m.place || t('aiworkspace.directory.album.noPlace')}</span>
          <button ref={button} data-testid="aiws-album-actions" aria-label={t('aiworkspace.directory.album.more')} aria-expanded={tools}
            onClick={() => setTools(!tools)}><Ellipsis size={19}/></button>
          <button data-testid="aiws-album-close" aria-label={t('aiworkspace.common.close')} onClick={close}><X size={20}/></button>
        </header>
        <div className="aiws-album-print">
          <div>
            <Thumb kind="file" name={file.name} member={m} reader={reader}/>
            <button aria-label={t('aiworkspace.directory.album.expand')} data-testid="aiws-album-expand" onClick={() => { setTools(false); expand() }}>
              {video ? <Play size={20}/> : <Maximize size={18}/>}
            </button>
          </div>
          <footer>
            <strong>{caption}</strong>
            {m.rating && <span className="aiws-album-rating" ref={bindAnchor}>
              <button type="button" ref={bindTrigger} data-testid="aiws-album-rating" disabled={!rate}
                aria-label={t(photoLabels.rating) + ' · ' + (m.rating.avg == null ? t('aiworkspace.directory.photo.unrated') : t(photoLabels.avg) + ' ' + score)}
                aria-expanded={ratingOpen} onClick={() => { setTools(false); toggleRating() }}>
                <Star size={19} aria-hidden="true" fill={m.rating.avg == null ? 'none' : 'currentColor'}/>× {score}
              </button>
              {ratingOpen && rate && <Stars rating={m.rating} name={file.name} onRate={value => { closeRating(); rate(file, value) }}/>}
            </span>}
            {heart}
          </footer>
        </div>
        {tools && <div className="aiws-album-tools">
          <button type="button" data-testid="aiws-album-download" disabled={!canExport} onClick={() => { setTools(false); download(file) }}>
            <span className="aiws-dir-menu-label">{t('aiworkspace.directory.download')}{!canExport && <small>{t('aiworkspace.directory.needsExport')}</small>}</span>
          </button>
          {curate && !pinned?.manual && <button data-testid="aiws-album-pin" onClick={() => { curate(true); setTools(false) }}>{t('aiworkspace.directory.album.pin')}</button>}
          {curate && pinned && <button data-testid="aiws-album-unpin" onClick={() => { curate(false); setTools(false) }}>{t('aiworkspace.directory.album.remove')}</button>}
          <button data-testid="aiws-directory-row-menu" onClick={() => { setTools(false); more(file, anchorOf(button.current)) }}>{t('aiworkspace.directory.more')}</button>
        </div>}
        {error && <div role="alert">{error}</div>}
        {comments && <PhotoDiscussion directory={directory} objectId={m.object_id} comments={messages}/>}
      </div>
    </div>
    {expanded && <PreviewPane key={JSON.stringify(files.map(f => [f.key,f.member.object_id]))} album immersive files={files} start={file.key}
      reader={reader} allowExport={canExport} onClose={close} onRate={null} raters={0} displayName={displayName} error={error}
      onShown={key => { const next = files.find(p => p.key === key); if (next && next.key !== file.key) onShown(next) }}
      actions={() => <footer className="aiws-album-fullbar">
        <span>{m.place_title ?? file.name} · {date}</span>{heart}
        {comments && <button onClick={close}><MessageCircle size={19}/>{messages.length}</button>}
      </footer>} />}
  </>, useWorkspaceRoot())
}
