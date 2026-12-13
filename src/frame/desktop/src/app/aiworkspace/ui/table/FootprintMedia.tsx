import { useEffect, useRef, useState } from 'react'
import { ImageOff, Play, X } from 'lucide-react'
import { ndn } from 'buckyos'
import { useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import { sessionAssetReader } from '../media/previewGrant'
import { useAssetStill } from '../media/rendition'

type Stream = { url: string; media_type: string; size: number }

export function FootprintMedia({ id, stamp = false }: { id: string; stamp?: boolean }) {
  const { session } = useStore()
  const { t } = useAiwsText()
  const [stream, setStream] = useState<Stream>()
  const dialog = useRef<HTMLDialogElement>(null)
  const [playing, setPlaying] = useState('')
  useEffect(() => {
    let active = true
    if (ndn.isFileRef(id)) void session.call<Stream>('asset.stream_url', { workspace_id: session.workspaceId, object_id: id })
      .then(s => { if (active && s.url && s.media_type) setStream(s) }).catch(() => {})
    return () => { active = false }
  }, [session, id])
  const video = stream?.media_type.startsWith('video/')
  const audio = stream?.media_type.startsWith('audio/')
  const still = useAssetStill(sessionAssetReader(session), stream && !audio ? { object_id: id, media_type: stream.media_type, size: stream.size } : null,
    '', { width: stamp ? 76 : 42, height: stamp ? 76 : 42 }, video ? { allowOriginal: false } : undefined)
  const image = still.status === 'ready' ? <img alt="" src={still.url} /> : null
  if (!stream || (!video && !audio)) return <span className="aiws-foot-media">{image ?? <ImageOff size={16} aria-label={t('aiworkspace.foot.unavailable')} />}</span>
  return <span className="aiws-foot-media" onPointerDown={e => e.stopPropagation()} onClick={e => e.stopPropagation()}>
    <button type="button" aria-label={t('aiworkspace.foot.play')} onClick={async () => {
      const url = await session.assetStreamUrl(id)
      if (url) { setPlaying(url); dialog.current?.showModal() }
    }}>{image}<Play size={16} /></button>
    <dialog ref={dialog} onClose={() => setPlaying('')}>
      <button type="button" onClick={() => dialog.current?.close()} aria-label={t('aiworkspace.common.close')}><X /></button>
      {playing && (audio ? <audio controls autoPlay src={playing} /> : <video controls autoPlay src={playing} />)}
    </dialog>
  </span>
}
