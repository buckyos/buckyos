/* A film on a page for others (G1–G3): it plays without being talked over; when it stands still, what belongs to that
 * moment is under it — of what this reader may read, decided by the service (`media.moments`). The film and its times
 * are of one answer; a film changed meanwhile is offered, not swapped under the reader. */

import { useCallback, useEffect, useMemo, useRef, useState } from 'react'
import { ChevronRight } from 'lucide-react'
import { eventsAt } from '@video/timeline.ts'
import { clock } from '@video/model.ts'
import { useMobileBackHandler } from '../../../../desktop/windows/MobileNavContext'
import { describeError } from '../../api/session'
import type { MediaMoments } from '../../api/types'
import { perWorkspace } from '../../state/emitter'
import { useEntity, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import type { RenderContext } from '../blocks/registry'
import { requestRecordFocus } from '../controls/data/focus'
import { useRecordSets } from '../controls/data/records'
import { DirDialog } from '../directory/parts'
import { CellDisplay } from '../table/RecordForm'
import { formatValue } from '../values'
import { Stretch } from './Player'
import './video.css'

type Target = MediaMoments['moments'][number]['target']
/** Where each film was left, for coming back from what a moment led to. */
const places = perWorkspace(() => new Map<string, number>())

export function FilmBlock(context: RenderContext) {
  const store = useStore()
  const { t } = useAiwsText()
  const cell = context.cell.entity_id
  const [shown, setShown] = useState<MediaMoments | null>(null)
  const [newer, setNewer] = useState<MediaMoments | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [paused, setPaused] = useState(() => places(store).has(cell))
  const [at, setAt] = useState(() => places(store).get(cell) ?? 0)
  const video = useRef<HTMLVideoElement>(null)
  const film = useRef<string | null>(null)
  const [reading, setReading] = useState<Target | null>(null)

  // asked at opening and whenever the film stands still: a right taken away counts from then on
  const ask = useCallback(async () => {
    try {
      const now = await store.session.mediaMoments(cell)
      setError(null)
      if (film.current && film.current !== now.media.object_id) { setNewer(now); setShown((was) => was && { ...was, moments: [] }); return }
      film.current = now.media.object_id
      setShown(now)
    } catch (e) {
      setError(describeError(e))
      setShown(null)
    }
  }, [store, cell])
  useEffect(() => { void Promise.resolve().then(ask) }, [ask])

  const moments = useMemo(() => (shown ? eventsAt(shown.moments.map((m) => ({ event: m.id, start_ms: m.start_ms, end_ms: m.end_ms })), at).map((e) => shown.moments.find((m) => m.id === e.event)!) : []), [shown, at])
  if (error) return <p className="aiws-video-note" role="alert" data-testid="aiws-video-film-error">{error}</p>
  if (!shown) return <p className="aiws-video-note" role="status">{t('aiworkspace.video.loading')}</p>
  const open = (target: Target) => {
    // where the record is shown on a page of the Workspace, else its table
    const page = target.record_id && store.outline.all().find((e) => e.type_id === 'buckyos.cell' && !e.deleted && e.source_id === target.entity_id)
    const place = page ? page.entity_id : target.entity_id
    if (target.record_id) requestRecordFocus(store, place, target.record_id)
    context.openEntity(place)
  }
  return (
    <section className="aiws-video aiws-video-watch" data-testid="aiws-video-watch" data-film={shown.media.object_id}>
      <Stretch key={shown.media.object_id} of={{ objectId: shown.media.object_id, title: shown.media.file_name ?? '', at_ms: places(store).get(cell) }} video={video}
        onTime={(ms) => { places(store).set(cell, ms); if (video.current?.paused) setAt(ms) }}
        onPaused={(still) => { setPaused(still); if (still) { setAt((video.current?.currentTime ?? 0) * 1000); void ask() } }} />
      {newer && <p className="aiws-video-newer" role="status">{t('aiworkspace.video.newerFilm')} <button type="button" data-testid="aiws-video-newer" onClick={() => {
        places(store).delete(cell); film.current = newer.media.object_id; setShown(newer); setNewer(null); setAt(0); setPaused(false)
      }}>{t('aiworkspace.video.watchNewer')}</button></p>}
      {paused && moments.length > 0 && (
        <div className="aiws-video-moments" data-testid="aiws-video-moments">
          <h4>{t('aiworkspace.video.atMoment', { time: clock(Math.floor(at / 1000) * 1000) })}</h4>
          {moments.map((m) => <MomentCard key={m.id} target={m.target} onOpen={() => (m.target.record_id ? setReading(m.target) : open(m.target))} />)}
        </div>
      )}
      {reading && <MomentDialog target={reading} onClose={() => setReading(null)} onOpen={() => open(reading)} />}
    </section>
  )
}

const BRIEF = new Set(['text', 'date', 'datetime', 'select', 'location', 'person'])

/** The record or page a moment belongs to, as this reader reads it: its title, and its other values as they are shown. */
function useMoment(target: Target) {
  const entity = useEntity(target.entity_id)
  const ids = useMemo(() => (target.record_id ? [target.entity_id] : []), [target.entity_id, target.record_id])
  const { snapshots } = useRecordSets(ids)
  const table = snapshots.get(target.entity_id)
  const row = table?.rows.find((r) => r.record_id === target.record_id)
  const name = entity?.title ?? entity?.name ?? ''
  if (!target.record_id) return { gone: !entity, title: name, place: '', fields: [] }
  if (!table || !row) return { gone: true, title: '', place: name, fields: [] }
  const shown = table.fields.map((def) => ({ def, value: row.values[def.field_id], shown: formatValue(def, row.values[def.field_id], table.base) })).filter((f) => f.shown)
  const titled = table.titleField ?? table.fields[0]?.field_id
  return { gone: false, title: shown.find((f) => f.def.field_id === titled)?.shown ?? '', place: name, fields: shown.filter((f) => f.def.field_id !== titled) }
}

/** All of what a moment belongs to, over the film: closed, the film stands where it stood. */
function MomentDialog({ target, onOpen, onClose }: { target: Target; onOpen: () => void; onClose: () => void }) {
  const { t } = useAiwsText()
  const { gone, title, place, fields } = useMoment(target)
  useMobileBackHandler(onClose)
  return (
    <DirDialog label={title || t('aiworkspace.table.record.untitled')} testId="aiws-video-moment-dialog" onClose={onClose} actions={<>
      {!gone && <button type="button" data-testid="aiws-video-moment-open" onClick={onOpen}>{t('aiworkspace.video.openIn', { name: place })}</button>}
      <button type="button" className="is-primary" data-testid="aiws-video-moment-close" onClick={onClose}>{t('aiworkspace.common.close')}</button>
    </>}>
      {gone ? <p>{t('aiworkspace.table.ref.unavailable')}</p>
        : <dl className="aiws-video-fields">{fields.map((f) => <div key={f.def.field_id}><dt>{f.def.name}</dt><dd><CellDisplay def={f.def} value={f.value} shown={f.shown} /></dd></div>)}</dl>}
    </DirDialog>
  )
}

/** What a moment belongs to, in a few words: its title and what it says first. */
export function MomentCard({ target, onOpen }: { target: Target; onOpen?: () => void }) {
  const { t } = useAiwsText()
  const { gone, title, fields } = useMoment(target)
  if (gone) return null
  const more = fields.filter((f) => BRIEF.has(f.def.type)).map((f) => f.shown).slice(0, 3)
  const inside = <><span><b>{title || t('aiworkspace.table.record.untitled')}</b>{more.map((x, i) => <small key={i}>{x}</small>)}</span></>
  return onOpen ? <button type="button" className="aiws-video-moment" data-testid="aiws-video-moment" onClick={onOpen}>{inside}<ChevronRight size={18} aria-hidden="true" /></button> : <span className="aiws-video-moment">{inside}</span>
}
