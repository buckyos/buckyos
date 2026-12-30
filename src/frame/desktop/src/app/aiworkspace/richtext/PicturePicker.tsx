/* The panels of a picture in a rich text: which picture (a new file, or one the workspace has), and its words. */

import { useEffect, useMemo, useRef, useState } from 'react'
import { ImagePlus } from 'lucide-react'
import { useStore } from '../state/hooks'
import { NotePhoto } from '../ui/notes/Card'
import { useAiwsText } from '../useAiwsText'
import { isPictureAsset } from './incoming'

const SHOWN = 60

export function PicturePicker({ reason, onFile, onPick }: {
  /** Why no new file can be added here. */
  reason: string | null
  onFile: () => void
  onPick: (assetId: string) => void
}) {
  const { t } = useAiwsText()
  const store = useStore()
  const [query, setQuery] = useState('')
  const pictures = useMemo(() => store.outline.all().filter((entity) => isPictureAsset(store, entity.entity_id)).reverse(), [store])
  const shown = pictures.filter((entity) => !query || (entity.name ?? '').toLowerCase().includes(query.toLowerCase())).slice(0, SHOWN)
  return (
    <div className="aiws-near-panel aiws-picture-picker" data-testid="aiws-picture-picker">
      <button type="button" className="aiws-primary" disabled={reason !== null} data-testid="aiws-picture-file" onClick={onFile}><ImagePlus size={16} aria-hidden="true" /> {t('aiworkspace.richtext.picture.fromFile')}</button>
      {reason !== null && <div className="aiws-muted" role="note" data-testid="aiws-picture-reason">{reason}</div>}
      {pictures.length > 0 && <>
        <div className="aiws-picture-picker-title">{t('aiworkspace.richtext.picture.fromWorkspace')}</div>
        {pictures.length > 8 && <input type="search" aria-label={t('aiworkspace.richtext.picture.search')} placeholder={t('aiworkspace.richtext.picture.search')} value={query} data-testid="aiws-picture-search" onChange={(event) => setQuery(event.target.value)} />}
        <div className="aiws-picture-grid">
          {shown.map((entity) => (
            <button key={entity.entity_id} type="button" title={entity.name ?? ''} aria-label={entity.name ?? t('aiworkspace.blocks.note.image')} data-testid={`aiws-picture-pick-${entity.entity_id}`} onClick={() => onPick(entity.entity_id)}>
              <NotePhoto id={entity.entity_id} />
            </button>
          ))}
          {shown.length === 0 && <div className="aiws-muted">{t('aiworkspace.richtext.link.empty')}</div>}
        </div>
      </>}
    </div>
  )
}

/** Caption and description of the picture at hand; kept when the panel closes, however it does. */
export function PictureWords({ caption, alt, onChange, onDone }: { caption: string; alt: string; onChange: (words: { caption: string; alt: string }) => void; onDone: () => void }) {
  const { t } = useAiwsText()
  const [words, setWords] = useState({ caption, alt })
  const kept = useRef({ caption, alt })
  const keep = () => {
    if (kept.current.caption === words.caption && kept.current.alt === words.alt) return
    kept.current = words
    onChange({ caption: words.caption.trim(), alt: words.alt.trim() })
  }
  const last = useRef(keep)
  useEffect(() => { last.current = keep })
  useEffect(() => () => last.current(), [])
  return (
    <form className="aiws-near-panel aiws-picture-words" data-testid="aiws-picture-words" onSubmit={(event) => { event.preventDefault(); event.stopPropagation(); keep(); onDone() }}>
      <label>{t('aiworkspace.richtext.picture.caption')}<input type="text" autoFocus maxLength={1000} value={words.caption} data-testid="aiws-picture-caption" onBlur={keep} onChange={(event) => setWords({ ...words, caption: event.target.value })} /></label>
      <label>{t('aiworkspace.richtext.picture.alt')}<input type="text" maxLength={1000} value={words.alt} data-testid="aiws-picture-alt" onBlur={keep} onChange={(event) => setWords({ ...words, alt: event.target.value })} />
        <small className="aiws-muted">{t('aiworkspace.richtext.picture.altHint')}</small></label>
      <button type="submit" className="aiws-primary" data-testid="aiws-picture-words-done">{t('aiworkspace.common.ok')}</button>
    </form>
  )
}
