import { useCallback, useContext, useState, type CSSProperties, type ReactNode } from 'react'
import { Check, Pin } from 'lucide-react'
import type { AnnotationContent, Json } from '../../api/types'
import { useLoad, useStore, useVersion } from '../../state/hooks'
import type { RenderContext } from '../blocks/registry'
import { markOf, setNoteKey, who } from './model'
import { useWorkspaceSettings } from '../../state/settings'
import { useAiwsText } from '../../useAiwsText'
import { ThemeContext } from '../canvas/theme'
import { tilt } from '../directory/photos'
import { usePicture } from './usePicture'
import './notes.css'

type Picture = { asset: string; slice?: number[]; size?: number[]; at?: string; anchor?: string }
type Look = { title: string; background: string; color: string; accent?: string; background_image?: Picture; inset?: number[]
  fix?: Picture; decoration?: Picture[]; radius?: number; shadow?: number; tint?: boolean; tilt?: boolean; font?: string }
type Theme = { styles?: Record<string, Look & { for: string }>; note_look?: string }
const ink = '#392f16'
const image = (body: string) => 'url("data:image/svg+xml,' + encodeURIComponent(`<svg xmlns="http://www.w3.org/2000/svg" width="240" height="180" viewBox="0 0 240 180">${body}</svg>`) + '")'
const postcard = image('<rect x="4" y="4" width="232" height="172" rx="3" stroke="#b24739" stroke-width="6" stroke-dasharray="12 12" fill="none"/><rect x="4" y="4" width="232" height="172" rx="3" stroke="#315578" stroke-dashoffset="12" stroke-width="6" stroke-dasharray="12 12" fill="none"/><path d="M10 10H230V170H10Z" stroke="#b4a183" fill="none"/><g opacity=".35" stroke="#605849" fill="none"><circle cx="213" cy="25" r="12"/><circle cx="213" cy="25" r="9"/><path d="M186 21q8 -6 16 0t16 0M186 25q8 -6 16 0t16 0M186 29q8 -6 16 0t16 0"/></g>')
const bubble = image('<path d="M20 2H220Q238 2 238 20V144Q238 162 220 162H60L34 178L39 162H20Q2 162 2 144V20Q2 2 20 2Z" stroke="#39414f" stroke-width="3" fill="none"/>')
const labels: Record<string, string> = {
  sticky: 'aiworkspace.blocks.note.sticky', magnet: 'aiworkspace.blocks.note.magnet', pin: 'aiworkspace.blocks.note.pin',
  tape: 'aiworkspace.blocks.note.tape', postcard: 'aiworkspace.blocks.note.postcard', bubble: 'aiworkspace.blocks.note.bubble',
}
const system: Record<string, Omit<Look, 'title'>> = {
  sticky: { background: '#fff2cc', color: ink, tint: true },
  magnet: { background: '#d4ece7', color: '#193f40', radius: 16, tint: true, inset: [15, 12, 10, 12] },
  pin: { background: '#fffdfa', color: '#263647', inset: [16, 12, 10, 12] },
  tape: { background: '#ffe5cd', color: ink, tint: true, inset: [16, 12, 10, 12] },
  postcard: { background: '#fff7e5', color: '#352c23', background_image: { asset: '', slice: [40, 56, 16, 16] }, inset: [14, 16, 14, 16] },
  bubble: { background: '#e5ebff', color: '#1e3048', tint: true, background_image: { asset: '', slice: [24, 24, 40, 66] }, inset: [10, 14, 26, 14] },
}

const color = (c: unknown) => typeof c === 'string' && /^#[0-9a-f]{6}$/i.test(c)
function luminance(c: string) {
  return [1, 3, 5].reduce((sum, start, i) => {
    const v = parseInt(c.slice(start, start + 2), 16) / 255
    return sum + [0.2126, 0.7152, 0.0722][i] * (v <= 0.04045 ? v / 12.92 : ((v + 0.055) / 1.055) ** 2.4)
  }, 0) + 0.05
}
function contrast(bg: string, fg: string) {
  const ratio = luminance(bg) / luminance(fg)
  return Math.max(ratio, 1 / ratio) >= 4.5
}
function validInsets(v: unknown): v is number[] {
  return Array.isArray(v) && v.length === 4 && v.every((n) => Number.isFinite(n) && n >= 0 && n <= 256)
}

function useLooks() {
  const { t } = useAiwsText()
  const { value } = useWorkspaceSettings()
  const theme = useContext(ThemeContext) as Theme
  const looks = new Map<string, Look>()
  for (const [id, look] of Object.entries({ ...(value.theme as Theme | undefined)?.styles, ...theme.styles })) {
    if (look?.for === 'note' && typeof look.title === 'string' && color(look.background) && color(look.color)
      && contrast(look.background, look.color) && (!look.background_image || validInsets(look.inset)) && !Object.hasOwn(system, id)) looks.set(id, look)
  }
  for (const [id, look] of Object.entries(system)) looks.set(id, { ...look, title: t(labels[id]) })
  return { looks, fonts: value.fonts }
}

export function LookPicker({ value, change }: { value: string; change: (name: string) => void }) {
  const { t } = useAiwsText()
  const { looks } = useLooks()
  return <label>{t('aiworkspace.blocks.note.look')} <select value={value} onChange={e => change(e.target.value)}>
    {[...looks].map(([id, look]) => <option key={id} value={id}>{look.title}</option>)}
  </select></label>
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

export function Paper({ id, style, free, rotated, children, preview }: {
  id: string; style?: Record<string, Json>; free?: boolean; rotated?: boolean; children: ReactNode; preview?: boolean
}) {
  const { looks, fonts } = useLooks()
  const name = typeof style?.look === 'string' && looks.has(style.look) ? style.look : 'sticky'
  const look = looks.get(name)!
  const bg = look.tint && color(style?.color) ? String(style?.color) : look.background
  const fg = contrast(bg, look.color) ? look.color : luminance(bg) > 0.18 ? '#161616' : '#ffffff'
  const art = look.background_image
  const src = usePicture(art ? art.asset : undefined)
  const surface = name === 'postcard' ? postcard : name === 'bubble' ? bubble : src
  const slice = art && validInsets(art.slice) ? art.slice.join(' ') : undefined
  const box: CSSProperties = {
    color: fg, backgroundColor: bg, fontFamily: look.font && fonts?.[look.font] ? look.font : undefined,
    rotate: free && !rotated && look.tilt !== false ? `${tilt(id)}deg` : undefined,
    padding: (art || free) && validInsets(look.inset) ? look.inset.map((n) => Math.min(48, n) + 'px').join(' ') : undefined,
    ...(!free && (look.fix || look.decoration?.length || name === 'tape') ? { paddingTop: 32, paddingBottom: look.decoration?.length ? 32 : undefined } : {}),
    borderRadius: !art && Number.isFinite(look.radius) ? look.radius : undefined,
    boxShadow: !art && Number.isFinite(look.shadow) ? `0 3px ${Math.min(40, look.shadow!)}px #0003` : undefined,
    ...({ '--note-bg': bg, '--note-accent': color(look.accent) ? look.accent : fg } as CSSProperties),
  }
  return <div className={`aiws-note aiws-paper${free ? ' is-fixed' : ''}`} style={box} data-look={name} data-size={style?.size ?? 'm'} data-testid={preview ? undefined : 'aiws-note-' + id}>
    {art && surface && <i className="aiws-note-surface" style={slice ? { borderImage: `${surface} ${slice} fill / ${slice.split(' ').map((n) => n + 'px').join(' ')}` } : { backgroundImage: surface }} />}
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
