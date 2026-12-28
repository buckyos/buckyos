/* A story to read from top to bottom in the order it will play (E3): each shot with its still, when it comes and how
 * long, where it is from, why it is there and what is heard. Every shot can be looked at in the original and changed by
 * hand; the words at the end change it through the Agent. The film is made only by the button. */

import { useMemo, useState, useSyncExternalStore } from 'react'
import { ArrowDown, ArrowUp, CalendarPlus, Captions, Check, Clapperboard, FolderSearch, Music, Pencil, Redo2, Trash2, Undo2, Volume1, Volume2, VolumeX, X } from 'lucide-react'
import { differences, editShots, moveShot } from '@video/edits.ts'
import { EditRefused } from '@video/manifest.ts'
import { JOINS, MOTIONS, overlaps, SOUND_MODES, type FileRef, type Motion, type Shot } from '@video/model.ts'
import { fileOf, MATERIALS, storyOf } from '@video/studio.ts'
import { blocking, lengthOf, problemsOf, timelineOf } from '@video/timeline.ts'
import { randomId } from '../../api/ids'
import { useEntity, useReadOnlyReason, useStore } from '../../state/hooks'
import { useAiwsText } from '../../useAiwsText'
import type { RenderContext } from '../blocks/registry'
import { ConfirmDialog } from '../directory/parts'
import { assetMediaType } from '../media/kinds'
import { CaptionDialog } from './CaptionDialog'
import { askChange, askFilm, bringBack, FILMS, isEnded, relink, saveStory, useAstray, useStudio, VideoError, type Row } from './data'
import { usePhone } from '../shell/shellContext'
import { EventDialog } from './EventDialog'
import { MomentCard } from './FilmBlock'
import { FilmTools, JobLine, Say, seconds, Still, useAct } from './pieces'
import { Player, type Playing } from './Player'
import { MaterialPicker } from './MaterialPicker'
import { JOIN_TEXT, MOTION_TEXT, musicIn, PROBLEM_TEXT, SOUND_TEXT } from './words'
import './video.css'

/** One step of the hand: half a second. */
const STEP = 500

export function StoryBlock(context: RenderContext) {
  const table = context.source?.entity_id ?? ''
  const id = String(context.payload.config?.story ?? '')
  const more = useMemo(() => [table], [table])
  const studio = useStudio(more)
  const { t } = useAiwsText()
  const row = studio.stories.find((r) => r.record_id === id)
  if (!studio.ready) return <p className="aiws-video-note" role="status">{t('aiworkspace.video.loading')}</p>
  if (studio.error || !row) return <p className="aiws-video-note" role="alert">{studio.error ?? t('aiworkspace.video.storyGone')}</p>
  return <StoryView key={id} context={context} studio={studio} row={row} rows={studio.rows(table)} table={table} />
}

function StoryView({ context, studio, row, rows, table }: { context: RenderContext; studio: ReturnType<typeof useStudio>; row: Row; rows: readonly Row[]; table: string }) {
  const store = useStore()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const entity = useEntity(table)
  const films = useEntity(FILMS)
  const story = useMemo(() => storyOf(row, rows), [row, rows])
  const line = useMemo(() => timelineOf(story), [story])
  const problems = useMemo(() => problemsOf(story, studio.lengths), [story, studio.lengths])
  const [editing, setEditing] = useState<string | null>(null)
  const [captioning, setCaptioning] = useState<string | null>(null)
  const [picked, setPicked] = useState<readonly string[]>([])
  const [tying, setTying] = useState<string | null>(null)
  const [removing, setRemoving] = useState<Shot | null>(null)
  const [playing, setPlaying] = useState<Playing | null>(null)
  const [allowed, setAllowed] = useState(false)
  const { busy, error, act } = useAct()
  const canEdit = context.mode !== 'show' && context.mode !== 'print' && !readOnly && Boolean(entity?.capabilities.includes('update'))
  const project = String(row.values.project ?? '')
  const jobs = studio.jobs.filter((j) => j.story === story.id).filter((j, i) => !isEnded(j) || (i === 0 && j.state === 'failed'))
  const made = studio.films.filter((f) => f.story === story.id)
  const lastChange = studio.jobs.find((j) => j.story === story.id && j.kind === 'revise' && j.state === 'done')
  const changed = new Map(((lastChange?.row.values.changes as { list?: ReturnType<typeof differences> } | undefined)?.list ?? []).map((d) => [d.shot, d]))
  const stopping = blocking(problems)
  const originals = useMemo(() => (canEdit ? [...story.shots.flatMap((s) => s.source ?? []), ...story.tracks.flatMap((x) => x.file ?? [])] : []), [canEdit, story])
  const astray = useAstray(originals)
  const materials = studio.rows(MATERIALS)
  const byObject = useMemo(() => new Map(materials.map((m) => [fileOf(m.values.file)?.object_id, m.values])), [materials])
  const lost = (file: FileRef | undefined) => {
    if (!file || !astray.has(file.object_id)) return null
    const was = byObject.get(file.object_id)
    return <Lost file={file} now={astray.get(file.object_id)!} was={{ name: String(was?.title ?? file.member), size: Number(was?.size ?? 0) }} onTake={(to) => relink(store, { row, rows, table, story, materials }, to)} />
  }
  const titles = new Map(story.shots.map((s) => [s.id, s.title]))
  const phone = usePhone()
  const [last, setLast] = useState<Step>()
  const keep = async (next: typeof story, label: string) => { await saveStory(store, row, rows, table, next, label); setLast(store.undo.snapshot().undo.at(-1)) }
  const change = (next: typeof story, label: string) => act(() => keep(next, label))
  const patch = (shot: Shot, values: Partial<Shot>) => change(editShots(story, { [shot.id]: values }), shot.title)
  const problemText = (p: (typeof problems)[number]) => t(PROBLEM_TEXT[p.code] ?? 'aiworkspace.video.problem.other', { shot: titles.get(p.shot ?? '') ?? '', detail: p.message })

  return (
    <section className="aiws-video" data-testid="aiws-video-story" data-story={story.id}>
      <p className="aiws-video-lead">
        <b>{seconds(line.duration_ms)}</b>
        <span>{t('aiworkspace.video.shotCount', { count: story.shots.length })}</span>
        <span>{t(story.limits.footage_only ? 'aiworkspace.video.footageOnly' : 'aiworkspace.video.mayGenerate')}</span>
      </p>
      <ol className="aiws-video-shots">
        {story.shots.map((shot, i) => {
          const at = line.shots[i]
          const difference = changed.get(shot.id)
          const photoType = shot.photo ? assetMediaType(String(byObject.get(shot.source?.object_id)?.media_type ?? ''), shot.source?.member) : undefined
          return (
            <li key={shot.id} className={picked.includes(shot.id) ? 'is-picked' : undefined} data-testid="aiws-video-shot" data-shot={shot.id}>
              <Still objectId={shot.still?.file.object_id ?? (shot.photo ? shot.source?.object_id : shot.made?.file.object_id)} photoType={shot.photo && shot.still ? 'image/jpeg' : photoType} video={!shot.still && Boolean(shot.made)} alt={shot.title} label={t(shot.photo ? 'aiworkspace.video.viewPhoto' : 'aiworkspace.video.playShot', { title: shot.title })}
                onPlay={shot.source || shot.made ? () => setPlaying({ objectId: (shot.source ?? shot.made!.file).object_id, title: shot.title, photoType, from_ms: shot.in_ms, to_ms: shot.out_ms }) : undefined} />
              <div className="aiws-video-words">
                <time data-testid="aiws-video-time">{seconds(at.start_ms)}–{seconds(at.end_ms)}</time>
                <h4>{shot.title}</h4>
                <p>{shot.text}</p>
                <p className="aiws-video-why">{shot.reason}</p>
                <p className="aiws-video-facts">
                  <span data-testid="aiws-video-range">{shot.kind === 'footage' ? t(shot.photo ? 'aiworkspace.video.photoFrom' : 'aiworkspace.video.from', { name: shot.source?.member ?? '', range: `${seconds(shot.in_ms)}–${seconds(shot.out_ms)}`, length: seconds(lengthOf(shot)) }) : t(shot.made ? 'aiworkspace.video.generated' : 'aiworkspace.video.toGenerate', { length: seconds(lengthOf(shot)) })}</span>
                  {!shot.photo && <SoundWord shot={shot} />}
                  {shot.join.type !== 'cut' && <span>{t(JOIN_TEXT[shot.join.type])} · {seconds(shot.join.ms)}</span>}
                  {shot.motion && <span>{t(MOTION_TEXT[shot.motion])}</span>}
                  {musicIn(story, line, shot.id).map((cue, n) => <span key={n} data-testid="aiws-video-cue"><Music size={13} aria-hidden="true" />{t(cue.text, { time: seconds(cue.time ?? 0) })}{cue.file || cue.from ? ` · ${cue.file ?? t(cue.from!)}` : ''}</span>)}
                </p>
                {shot.captions?.map((cue, index) => <p key={index} className="aiws-video-caption" data-testid="aiws-video-caption"><Captions size={15} aria-hidden="true" /><time>{cueTime(at.start_ms + cue.start_ms)}–{cueTime(at.start_ms + cue.end_ms)}</time> {cue.text}</p>)}
                {difference && difference.change === 'changed' && (difference.keys.includes('in_ms') || difference.keys.includes('out_ms')) && (
                  <p className="aiws-video-diff" data-testid="aiws-video-diff">{t('aiworkspace.video.wasNow', { was: rangeOf(difference.before, shot), now: rangeOf(difference.after, shot) })}</p>
                )}
                {story.events.filter((e) => e.shot === shot.id).map((e) => (
                  <span key={e.id} className="aiws-video-event" data-testid="aiws-video-event">
                    <MomentCard target={e.target} />
                    {canEdit && <button type="button" disabled={busy} aria-label={t('aiworkspace.video.untie')} title={t('aiworkspace.video.untie')} onClick={() => void change({ ...story, events: story.events.filter((x) => x.id !== e.id) }, shot.title)}><X size={15} aria-hidden="true" /></button>}
                  </span>
                ))}
                {problems.filter((p) => p.shot === shot.id).map((p) => <p key={p.code} className="aiws-error">{problemText(p)}</p>)}
                {lost(shot.source)}
                {editing === shot.id && canEdit && (
                  <ShotTools shot={shot} first={i === 0} last={i === story.shots.length - 1} busy={busy} length={shot.source && !shot.photo ? studio.lengths.get(shot.source.object_id) : undefined}
                    onPatch={(values) => void patch(shot, values)} onMove={(by) => void change(moveShot(story, shot.id, by), shot.title)} onRemove={() => setRemoving(shot)} onCaptions={() => setCaptioning(shot.id)} />
                )}
                {captioning === shot.id && canEdit && <CaptionDialog story={story} index={i} onClose={() => setCaptioning(null)} onSave={(next) => keep(next, shot.title)} />}
                {canEdit && (
                  <span className="aiws-video-tools">
                    <button type="button" aria-expanded={editing === shot.id} data-testid="aiws-video-adjust" onClick={() => setEditing(editing === shot.id ? null : shot.id)}>{editing === shot.id ? <Check size={15} aria-hidden="true" /> : <Pencil size={15} aria-hidden="true" />}{t(editing === shot.id ? 'aiworkspace.video.done' : 'aiworkspace.video.adjust')}</button>
                    <button type="button" aria-pressed={picked.includes(shot.id)} data-testid="aiws-video-point" onClick={() => setPicked(picked.includes(shot.id) ? picked.filter((x) => x !== shot.id) : [...picked, shot.id])}>{t('aiworkspace.video.pointAt')}</button>
                    <button type="button" aria-label={t('aiworkspace.video.tieEvent')} title={t('aiworkspace.video.tieEvent')} data-testid="aiws-video-tie" onClick={() => setTying(shot.id)}><CalendarPlus size={16} aria-hidden="true" /></button>
                  </span>
                )}
              </div>
            </li>
          )
        })}
      </ol>
      {problems.filter((p) => !p.shot).map((p) => <p key={p.code + (p.track ?? p.event ?? '')} className="aiws-error">{problemText(p)}</p>)}
      {[...new Map(story.tracks.flatMap((x) => (x.file ? [[x.file.object_id, x.file] as const] : []))).values()].map((file) => <div key={file.object_id}>{lost(file)}</div>)}
      {canEdit && !story.tracks.some((x) => x.kind === 'music') && (!story.limits.music_generation
        ? <p className="aiws-video-lead"><span>{t('aiworkspace.video.musicNone')}</span><button type="button" disabled={busy} data-testid="aiws-video-allow-music" onClick={() => void change({ ...story, limits: { ...story.limits, music_generation: true } }, t('aiworkspace.video.musicAllow')).then(setAllowed)}><Music size={15} aria-hidden="true" />{t('aiworkspace.video.musicAllow')}</button></p>
        : allowed && <p className="aiws-video-lead" role="status">{t('aiworkspace.video.musicAsk')}</p>)}
      {jobs.map((job) => <JobLine key={job.id} job={job} />)}
      {error && <p className="aiws-error" role="alert" data-testid="aiws-video-error">{error}</p>}
      {canEdit && (
        <div className="aiws-video-end">
          <button type="button" className="is-primary aiws-video-make" disabled={busy || stopping.length > 0 || astray.size > 0} data-testid="aiws-video-make"
            onClick={() => void act(async () => {
              try { await askFilm(store, project, story, table, studio.lengths) } catch (e) { throw e instanceof EditRefused ? new VideoError(e.problems.map(problemText).join(' ')) : e }
            })}><Clapperboard size={18} aria-hidden="true" />{t('aiworkspace.video.makeFilm')}</button>
          <Say testId="aiws-video-change" label={t('aiworkspace.video.change')} submit={t('aiworkspace.video.sendChange')} busy={busy}
            placeholder={picked.length ? t('aiworkspace.video.changeAt', { shots: picked.map((x) => titles.get(x) ?? '').join(t('aiworkspace.common.listSeparator')) }) : t('aiworkspace.video.changeHint')}
            voice
            onSay={async (words, voice) => { const ok = await act(() => askChange(store, project, story, words, picked, voice)); if (ok) setPicked([]); return ok }} />
        </div>
      )}
      {made.length > 0 && (
        <div className="aiws-video-films">
          <h4>{t('aiworkspace.video.films')}</h4>
          {made.map((film) => (
            <article key={film.id} data-testid="aiws-video-film">
              <Still objectId={film.file.object_id} video alt={film.title} label={t('aiworkspace.video.playFilm', { title: film.title })} onPlay={() => setPlaying({ objectId: film.file.object_id, title: film.title })} />
              <div><b>{film.title}</b> <span>{seconds(film.duration_ms)}</span><FilmTools film={film} canExport={Boolean(films?.capabilities.includes('export'))} /></div>
            </article>
          ))}
        </div>
      )}
      {canEdit && phone && last && <TakeBack step={last} onStep={setLast} />}
      {playing && <Player of={playing} onClose={() => setPlaying(null)} />}
      {tying && <EventDialog onClose={() => setTying(null)} onPick={(target) => {
        setTying(null)
        void change({ ...story, events: [...story.events, { id: `e-${randomId().slice(0, 8).toLowerCase()}`, shot: tying, offset_ms: 0, target }] }, titles.get(tying) ?? '')
      }} />}
      {removing && <ConfirmDialog title={t('aiworkspace.video.removeShot')} body={t('aiworkspace.video.removeShotBody', { title: removing.title })} confirm={t('aiworkspace.common.delete')} onClose={() => setRemoving(null)}
        onConfirm={() => keep(editShots(story, { [removing.id]: null }), removing.title)} />}
    </section>
  )
}

type Step = ReturnType<ReturnType<typeof useStore>['undo']['snapshot']>['undo'][number]

/** A phone has no toolbar beside the canvas: the last change made here by hand can be taken back, and made again, here. */
function TakeBack({ step, onStep }: { step: Step; onStep: (step?: Step) => void }) {
  const { undo } = useStore()
  const { t } = useAiwsText()
  const { busy, error, act } = useAct()
  const history = useSyncExternalStore(undo.subscribe, undo.snapshot)
  const back = history.undo.at(-1) === step
  if (!back && history.redo.at(-1) !== step && !error) return null
  const turn = () => act(async () => {
    await (back ? undo.undo() : undo.redo())
    const now = undo.snapshot()
    onStep((back ? now.redo : now.undo).at(-1))
    if (now.problem) throw new VideoError(now.problem)
  })
  return (
    <p className="aiws-video-back">
      {error ? <span className="aiws-error" role="alert">{error}</span> : <button type="button" disabled={busy} data-testid={back ? 'aiws-video-undo' : 'aiws-video-redo'} onClick={() => void turn()}>
        {back ? <Undo2 size={16} aria-hidden="true" /> : <Redo2 size={16} aria-hidden="true" />}{t(back ? 'aiworkspace.canvas.tool.undo' : 'aiworkspace.canvas.tool.redo')}</button>}
    </p>
  )
}

/** An original that is not where the story takes it from, and the way back to it. */
function Lost({ file, now, was, onTake }: { file: FileRef; now: FileRef | null; was: { name: string; size: number }; onTake: (to: FileRef) => Promise<void> }) {
  const store = useStore()
  const { t } = useAiwsText()
  const { busy, error, act } = useAct()
  const place = now && store.outline.get(now.entity_id)
  return (
    <div className="aiws-video-lost" data-testid="aiws-video-lost">
      <p className="aiws-error" role={error ? 'alert' : undefined}>{error ?? (now ? t('aiworkspace.video.originalMoved', { name: file.member, place: place?.title ?? place?.name ?? now.member }) : t('aiworkspace.video.originalGone', { name: file.member }))}</p>
      {now ? <button type="button" disabled={busy} data-testid="aiws-video-take" onClick={() => void act(() => onTake(now))}><FolderSearch size={15} aria-hidden="true" />{t('aiworkspace.video.takeFromThere')}</button>
        : <MaterialPicker busy={busy} act={act} onPick={async ([chosen]) => onTake(await bringBack(store, chosen, file, was))} />}
    </div>
  )
}

const rangeOf = (part: Partial<Shot> | undefined, shot: Shot) => `${seconds(part?.in_ms ?? shot.in_ms)}–${seconds(part?.out_ms ?? shot.out_ms)}`
const cueTime = (ms: number) => ms % 100 ? `${seconds(ms - ms % 1000)}.${String(ms % 1000).padStart(3, '0').replace(/0+$/, '')}` : seconds(ms)

function SoundWord({ shot }: { shot: Shot }) {
  const { t } = useAiwsText()
  const Icon = shot.sound.mode === 'mute' ? VolumeX : shot.sound.mode === 'under' ? Volume1 : Volume2
  return <span><Icon size={13} aria-hidden="true" />{t(SOUND_TEXT[shot.sound.mode])}{shot.sound_note ? ` · ${shot.sound_note}` : ''}</span>
}

function ShotTools({ shot, first, last, busy, length, onPatch, onMove, onRemove, onCaptions }: { shot: Shot; first: boolean; last: boolean; busy: boolean; length?: number; onPatch: (values: Partial<Shot>) => void; onMove: (by: number) => void; onRemove: () => void; onCaptions: () => void }) {
  const { t } = useAiwsText()
  const step = (key: 'in_ms' | 'out_ms', by: number) => {
    const to = Math.max(0, Math.min(length ?? Number.MAX_SAFE_INTEGER, shot[key] + by))
    return { to, off: busy || to === shot[key] || (key === 'in_ms' ? to >= shot.out_ms - 200 : to <= shot.in_ms + 200) }
  }
  const ends = shot.photo ? [['out_ms', t('aiworkspace.video.hold')]] as const : [['in_ms', t('aiworkspace.video.begins')], ['out_ms', t('aiworkspace.video.ends')]] as const
  const maxJoin = Math.min(10_000, lengthOf(shot) * (first || overlaps(shot.join.type) ? 1 : 2))
  return (
    <div className="aiws-video-adjust" data-testid="aiws-video-adjusting">
      {shot.kind === 'footage' && ends.map(([key, label]) => (
        <div key={key} role="group" aria-label={label}>
          <span>{label}</span>
          <button type="button" disabled={step(key, -STEP).off} aria-label={t('aiworkspace.video.earlier', { what: label })} data-testid={`aiws-video-${key}-less`} onClick={() => onPatch({ [key]: step(key, -STEP).to })}>−</button>
          <output>{seconds(shot[key])}</output>
          <button type="button" disabled={step(key, STEP).off} aria-label={t('aiworkspace.video.later', { what: label })} data-testid={`aiws-video-${key}-more`} onClick={() => onPatch({ [key]: step(key, STEP).to })}>+</button>
        </div>
      ))}
      {!shot.photo && <label><span>{t('aiworkspace.video.sound')}</span>
        <select value={shot.sound.mode} disabled={busy} data-testid="aiws-video-sound" onChange={(e) => onPatch({ sound: { ...shot.sound, mode: e.target.value as Shot['sound']['mode'] } })}>
          {SOUND_MODES.map((m) => <option key={m} value={m}>{t(SOUND_TEXT[m])}</option>)}
        </select></label>}
      {shot.kind === 'footage' && <label><span>{t('aiworkspace.video.motion')}</span>
        <select value={shot.motion ?? ''} disabled={busy} data-testid="aiws-video-motion" onChange={(e) => onPatch({ motion: e.target.value ? e.target.value as Motion : undefined })}>
          <option value="">{t('aiworkspace.video.motion.none')}</option>
          {MOTIONS.map((m) => <option key={m} value={m}>{t(MOTION_TEXT[m])}</option>)}
        </select></label>}
      <label><span>{t('aiworkspace.video.comesIn')}</span>
        <select value={shot.join.type} disabled={busy} data-testid="aiws-video-join" onChange={(e) => { const type = e.target.value as Shot['join']['type']; onPatch({ join: type === 'cut' ? { type, ms: 0 } : { type, ms: shot.join.ms || 800 } }) }}>
          {JOINS.filter((j) => !overlaps(j) || !(first || shot.reveal)).map((j) => <option key={j} value={j}>{t(JOIN_TEXT[j])}</option>)}
        </select></label>
      {shot.join.type !== 'cut' && <div role="group" aria-label={t('aiworkspace.video.joinLength')}>
        <span>{t('aiworkspace.video.joinLength')}</span>
        <button type="button" disabled={busy || shot.join.ms <= 100} aria-label={t('aiworkspace.video.joinLess')} data-testid="aiws-video-join-less" onClick={() => onPatch({ join: { ...shot.join, ms: Math.max(100, shot.join.ms - 100) } })}>−</button>
        <output>{seconds(shot.join.ms)}</output>
        <button type="button" disabled={busy || shot.join.ms >= maxJoin} aria-label={t('aiworkspace.video.joinMore')} data-testid="aiws-video-join-more" onClick={() => onPatch({ join: { ...shot.join, ms: Math.min(maxJoin, shot.join.ms + 100) } })}>+</button>
      </div>}
      <span className="aiws-video-tools">
        <button type="button" disabled={busy} data-testid="aiws-video-captions" onClick={onCaptions}><Captions size={16} aria-hidden="true" />{t(shot.captions?.length ? 'aiworkspace.video.editCaptions' : 'aiworkspace.video.addCaption')}</button>
        <button type="button" disabled={busy || first} aria-label={t('aiworkspace.video.up')} title={t('aiworkspace.video.up')} data-testid="aiws-video-up" onClick={() => onMove(-1)}><ArrowUp size={16} aria-hidden="true" /></button>
        <button type="button" disabled={busy || last} aria-label={t('aiworkspace.video.down')} title={t('aiworkspace.video.down')} data-testid="aiws-video-down" onClick={() => onMove(1)}><ArrowDown size={16} aria-hidden="true" /></button>
        <button type="button" disabled={busy} aria-label={t('aiworkspace.video.removeShot')} title={t('aiworkspace.video.removeShot')} data-testid="aiws-video-remove" onClick={onRemove}><Trash2 size={16} aria-hidden="true" /></button>
      </span>
    </div>
  )
}
