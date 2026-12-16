import { useCallback, useState, type CSSProperties, type ReactNode } from 'react'
import { Check, Pin } from 'lucide-react'
import type { AnnotationContent, Json } from '../../api/types'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import type { RenderContext } from '../blocks/registry'
import { markOf, setNoteKey, who } from './model'
import { useAiwsText } from '../../useAiwsText'
import { paperLook, shades, useLooks, validInsets, type Picture } from './useLooks'
import { tilt } from '../directory/photos'
import { usePicture } from './usePicture'
import './notes.css'

const image = (body: string) => 'url("data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="240" height="180" viewBox="0 0 240 180">${body}</svg>`) + '")'
const postcard = image('<rect x="4" y="4" width="232" height="172" rx="3" stroke="#b24739" stroke-width="6" stroke-dasharray="12 12" fill="none"/><rect x="4" y="4" width="232" height="172" rx="3" stroke="#315578" stroke-dashoffset="12" stroke-width="6" stroke-dasharray="12 12" fill="none"/><path d="M10 10H230V170H10Z" stroke="#b4a183" fill="none"/><g opacity=".35" stroke="#605849" fill="none"><circle cx="213" cy="25" r="12"/><circle cx="213" cy="25" r="9"/><path d="M186 21q8 -6 16 0t16 0M186 25q8 -6 16 0t16 0M186 29q8 -6 16 0t16 0"/></g>')
const bubble = image('<path d="M20 2H220Q238 2 238 20V144Q238 162 220 162H60L34 178L39 162H20Q2 162 2 144V20Q2 2 20 2Z" stroke="#39414f" stroke-width="3" fill="none"/>')

export function LookPicker({ value, change }: { value: string; change: (name: string) => void }) {
  const { t } = useAiwsText()
  const { looks } = useLooks()
  return <label>{t('aiworkspace.blocks.note.look')} <select value={value} onChange={e => change(e.target.value)}>
    {[...looks].map(([id, look]) => <option key={id} value={id}>{look.title}</option>)}
  </select></label>
}

export function PaperColors({ value, change }: { value?: string; change: (color: string) => void }) {
  const { t } = useAiwsText()
  return <div role="group" aria-label={t('aiworkspace.blocks.note.color')} className="aiws-note-colors">
    {Object.values(shades).map(({ color, label }) => <button type="button" key={color} aria-pressed={color === value}
      aria-label={t(label)} onClick={() => change(color)}>
      <span style={{ backgroundColor: color }}>{color === value && <Check size={15}/>}</span>
    </button>)}
  </div>
}

function Ornament({ item, fix }: { item: Picture; fix?: boolean }) {
  const src = usePicture(item.asset)
  if (!src) return null
  const pos = String(item.at ?? item.anchor ?? 'top')
  const side = pos.endsWith('left') ? { left: 0 } : pos.endsWith('right') ? { right: 0 } : { left: '50%', translate: '-50%' }
  const size = (n?: number) => n && Number.isFinite(n) ? Math.min(96, Math.max(1, n)) : 28
  return <i className="aiws-note-art" style={{ ...side, ...(pos.startsWith('bottom') ? { bottom: 0 } : { top: fix ? -size(item.size?.[1]) / 2 : 0 }),
    width: size(item.size?.[0]), height: size(item.size?.[1]), backgroundImage: src }} />
}

export function Paper({ id, style, free, rotated, children, preview, wall, onClick }: {
  id: string; style?: Record<string, Json>; free?: boolean; rotated?: boolean; children: ReactNode; preview?: boolean; wall?: boolean; onClick?: () => void
}) {
  const { looks, fonts } = useLooks()
  const { name, look, bg, fg, accent } = paperLook(looks, style, wall)
  const tack = wall && name === 'sticky' ? tilt(id + '/note') : undefined
  const art = look.background_image
  const src = usePicture(art ? art.asset : undefined)
  const surface = name === 'postcard' ? postcard : name === 'bubble' ? bubble : src
  const slice = art && validInsets(art.slice) ? art.slice.join(' ') : undefined
  const box: CSSProperties = {
    color: fg, backgroundColor: bg, fontFamily: look.font && fonts?.[look.font] ? look.font : undefined,
    rotate: free && !rotated && look.tilt !== false ? `${wall ? tilt(id + '/wall') * .68 : tilt(id)}deg` : undefined,
    padding: (art || free) && validInsets(look.inset) ? look.inset.map((n) => Math.min(48, n) + 'px').join(' ') : undefined,
    ...(!free && (look.fix || look.decoration?.length || name === 'tape') ? { paddingTop: 32, paddingBottom: look.decoration?.length ? 32 : undefined } : {}),
    borderRadius: !art && Number.isFinite(look.radius) ? look.radius : undefined,
    boxShadow: !art && Number.isFinite(look.shadow) ? `0 3px ${Math.min(40, look.shadow!)}px #0003` : undefined,
    ...({ '--note-bg': bg, '--note-accent': accent } as CSSProperties),
  }
  return <div className={`aiws-note aiws-paper${free ? ' is-fixed' : ''}${wall ? ' is-wall' : ''}`} style={box} onClick={onClick} data-look={name} data-size={style?.size ?? 'm'} data-testid={preview ? undefined : 'aiws-note-' + id}>
    {art && surface && <i className="aiws-note-surface" style={slice ? { borderImage: `${surface} ${slice} fill / ${slice.split(' ').map((n) => n + 'px').join(' ')}` } : { backgroundImage: surface }} />}
    {tack !== undefined && (tack > 0 ? <i className="aiws-note-fix is-tape" style={{ rotate: (tack * 3 - 2) + 'deg' }} /> :
      <i className="aiws-note-fix is-tack" style={{ filter: tack < -2.8 ? 'hue-rotate(156deg)' : tack < -1.4 ? 'hue-rotate(195deg)' : undefined }} />)}
    {look.fix && <Ornament item={look.fix} fix={free} />}
    {free && name === 'pin' && <Pin className="aiws-note-fix" size={24} fill="#cf4837" />}
    {free && name === 'magnet' && <svg className="aiws-note-fix" width="34" height="27" viewBox="0 0 34 27"><ellipse cx="17" cy="15" rx="15" ry="11" fill="#772218"/><ellipse cx="17" cy="11" rx="15" ry="10" fill="#df5342"/><path d="M7 9Q10 4 19 5" stroke="#ffa99b" strokeWidth="3" fill="none" strokeLinecap="round"/></svg>}
    {name === 'tape' && <i className="aiws-note-fix is-tape" />}
    {Array.isArray(look.decoration) && look.decoration.slice(0, !free && look.fix ? 1 : 2).map((item, i) => item && <Ornament key={i} item={item} />)}
    {children}
  </div>
}

export function NoteLookInspector({ source, readOnlyReason }: RenderContext) {
  const { looks } = useLooks()
  const store = useStore()
  const { t } = useAiwsText()
  const [busy, setBusy] = useState(false)
  const noteId = source?.entity_id ?? ''
  const load = useCallback(() => store.readBatched<AnnotationContent>(noteId), [store, noteId])
  const read = useLoad(load, useVersion('e:' + noteId))
  if (read.error) return <div role="alert">{read.error}</div>
  if (!read.data || read.data.entity_id !== noteId || !source) return null
  const note = markOf(read.data)
  const canChange = source.capabilities.includes('manage') || (who(note) === store.session.principal && source.capabilities.includes('comment'))
  const reason = readOnlyReason ?? (!canChange ? t('aiworkspace.blocks.note.noPermission') : undefined)
  const style = note.payload.style
  const selected = typeof style?.look === 'string' && looks.has(style.look) ? style.look : 'sticky'
  const change = async (look: string) => {
    if (reason || busy || selected === look) return
    setBusy(true)
    try {
      const result = await store.submit({ editId: 'note:' + noteId, label: t('aiworkspace.blocks.note.look'),
        operations: [setNoteKey(note, 'style', { ...style, look })] })
      if (result.status === 'accepted' || result.status === 'saved_locally') store.userState.set('ui:note-look', look)
    } finally { setBusy(false) }
  }
  return <div className="aiws-note-looks" data-testid="aiws-note-looks" title={reason}>{[...looks].map(([id, look]) =>
    <button type="button" key={id} disabled={!!reason || busy} aria-label={look.title} aria-pressed={id === selected} onClick={() => void change(id)}>
      <span><Paper preview free rotated id={id} style={{ look: id }}><b>Aa</b></Paper></span>{look.title}
      {id === selected && <Check size={14} aria-hidden="true" />}
    </button>)}</div>
}
