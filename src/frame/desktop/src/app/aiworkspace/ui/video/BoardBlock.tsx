/* The board of a Workspace's videos (E1, E3): choose footage — from this phone or from an album that is here already —
 * say what it is about or nothing at all, and get a story. Below it every batch with its stories, what is being worked
 * on, and the films to compare and keep. */

import { useCallback, useEffect, useMemo, useState, useSyncExternalStore } from 'react'
import { Check, Film as FilmIcon, FolderOpen, Images, MonitorPlay, Plus, X } from 'lucide-react'
import { isPhoto, type Limits } from '@video/model.ts'
import { STORIES, storyOf } from '@video/studio.ts'
import { timelineOf } from '@video/timeline.ts'
import { formatBytes } from '../directory/format'
import { useEntity, useReadOnlyReason, useStore, useUserState } from '../../state/hooks'
import type { Json } from '../../api/types'
import { uploadSizeError } from '../../api/session'
import { useAiwsText } from '../../useAiwsText'
import type { RenderContext } from '../blocks/registry'
import { keepBothName, type DirectoryContent, type FileMember } from '../directory/model'
import { DirDialog, Thumb } from '../directory/parts'
import { assetMediaType } from '../media/kinds'
import { uploadQueue, type UploadJob } from '../directory/uploads'
import { askStory, choose, FILMS, footageDirs, isEnded, putOnPage, RAW, startProject, useStudio, type FileRef, type Film, type Page, type Project, type Role, type Studio } from './data'
import { FilmTools, JobLine, Say, seconds, Still, useAct } from './pieces'
import { MaterialPicker } from './MaterialPicker'
import { Player, type Playing } from './Player'
import { draftKey, NOTHING, openLibrary, readDraft, roleOf, withPicks, writeDraft, type Draft, type Picked } from './start'
import { NO_MUSIC_TEXT, ROLE_TEXT } from './words'
import './video.css'

export function BoardBlock(context: RenderContext) {
  const studio = useStudio()
  const { t } = useAiwsText()
  const [playing, setPlaying] = useState<Playing | null>(null)
  if (studio.error) return <p className="aiws-video-note" role="alert">{studio.error}</p>
  if (!studio.ready) return <p className="aiws-video-note" role="status">{t('aiworkspace.video.loading')}</p>
  return (
    <section className="aiws-video" data-testid="aiws-video-board">
      <NewStory cellId={context.cell.entity_id} first={studio.projects.length === 0} onOpen={context.openEntity} />
      {studio.projects.map((project) => <ProjectPart key={project.id} studio={studio} project={project} onOpen={context.openEntity} onPlay={setPlaying} />)}
      {playing && <Player of={playing} onClose={() => setPlaying(null)} />}
    </section>
  )
}

function NewStory({ cellId, first, onOpen }: { cellId: string; first: boolean; onOpen: (id: string) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const raw = useEntity(RAW)
  const stored = useUserState<Json>(draftKey(cellId)) as unknown as Draft | null | undefined
  const draft = stored?.picks ? stored : NOTHING
  const [open, setOpen] = useState(first)
  const [refused, setRefused] = useState<string[]>([])
  const [album, setAlbum] = useState(false)
  const { busy, error, act } = useAct()
  const queue = uploadQueue(store)
  const version = useSyncExternalStore(queue.subscribe, queue.snapshot)
  const uploads = useMemo(() => { void version; return new Map(queue.list(cellId).map((j) => [j.id, j])) }, [queue, version, cellId])
  const write = useCallback((change: (now: Draft) => Draft) => writeDraft(store, cellId, change(readDraft(store, cellId))), [store, cellId])

  // an upload that is in: from now on the batch names the file in the Workspace, not the one on the phone
  useEffect(() => {
    const arrived = [...uploads.values()].filter((u): u is UploadJob & { objectId: string } => u.state === 'done' && Boolean(u.objectId))
    const waiting = arrived.filter((u) => draft.picks.some((p) => p.key === u.id && !p.file))
    if (waiting.length === 0) return
    write((now) => {
      const seen = new Set(now.picks.map((p) => p.file?.object_id))
      const picks = now.picks.flatMap((p): Draft['picks'] => {
        const upload = waiting.find((x) => x.id === p.key)
        if (!upload || p.file) return [p]
        if (seen.has(upload.objectId)) return []
        seen.add(upload.objectId)
        const member = upload.added ?? upload.name
        return [{ ...p, title: member.split('/').pop()!, file: { entity_id: RAW, member, object_id: upload.objectId } }]
      })
      return { ...now, picks }
    })
  }, [uploads, draft.picks, write])

  const pick = async (files: File[]) => {
    const said: string[] = []
    const read = await store.session.read<DirectoryContent>(RAW)
    const current = readDraft(store, cellId).picks
    const taken = new Set([...Object.keys(read.content.payload.members ?? {}), ...current.map((p) => p.title)])
    const good = files.filter((file) => {
      const problem = !roleOf(file.type, file.name) ? t('aiworkspace.video.notMedia', { name: file.name }) : uploadSizeError(file)
      if (problem) said.push(problem.includes(file.name) ? problem : `${file.name}: ${problem}`)
      return !problem
    })
    setRefused(said)
    if (good.length === 0) return
    const items = good.map((file) => {
      const name = taken.has(file.name) ? keepBothName(file.name, (n) => taken.has(n)) : file.name
      taken.add(name)
      return { file, name, mode: 'new' as const }
    })
    const jobs = queue.add(cellId, { entityId: RAW, prefix: '' }, items)
    write((now) => ({ ...now, picks: [...now.picks, ...jobs.map((j, i) => ({ key: j.id, title: j.name, role: roleOf(good[i].type, good[i].name)!, size: good[i].size, media_type: good[i].type }))] }))
  }
  const add = (list: Picked[]) => write((now) => withPicks(now, list))
  const drop = (id: string) => { if (uploads.has(id)) { queue.cancel(id); queue.dismiss(id) } write((now) => ({ ...now, picks: now.picks.filter((p) => p.key !== id) })) }

  if (readOnly || !raw?.capabilities.some((c) => c === 'append' || c === 'update')) return null
  const onTheWay = draft.picks.filter((p) => !p.file && uploads.has(p.key) && uploads.get(p.key)!.state !== 'failed')
  const library = <button type="button" disabled={busy || onTheWay.length > 0} data-testid="aiws-video-library" onClick={() => void act(() => openLibrary(store, onOpen))}><FolderOpen size={17} aria-hidden="true" />{t('aiworkspace.video.library')}</button>
  if (!open && draft.picks.length === 0) return <>
    <div className="aiws-video-tools">
      <button type="button" className="aiws-video-new" data-testid="aiws-video-new" onClick={() => setOpen(true)}><Plus size={18} aria-hidden="true" />{t('aiworkspace.video.newBatch')}</button>
      {library}
    </div>
    {error && <p className="aiws-error" role="alert">{error}</p>}
  </>
  const ready = draft.picks.filter((p): p is Draft['picks'][number] & { file: FileRef } => Boolean(p.file))
  const messages = [...refused, ...[...uploads.values()].filter((u) => u.already && ready.some((p) => p.key !== u.id && p.file.object_id === u.objectId)).map((u) => t('aiworkspace.video.twice', { name: u.added ?? u.name }))]
  const total = draft.picks.reduce((n, p) => n + (p.size ?? 0), 0)
  const limit = (k: keyof Limits, on: boolean) => write((now) => ({ ...now, limits: { ...now.limits, [k]: on } }))
  return (
    <div className="aiws-video-start" data-testid="aiws-video-start">
      <h3>{t('aiworkspace.video.startTitle')}</h3>
      <div className="aiws-video-sources">
        <MaterialPicker multiple primary={!draft.picks.length} busy={busy} act={act} onPick={pick} />
        {library}
        <button type="button" disabled={busy} data-testid="aiws-video-album" onClick={() => setAlbum(true)}><Images size={17} aria-hidden="true" />{t('aiworkspace.video.fromAlbum')}</button>
      </div>
      {messages.length > 0 && <ul className="aiws-error" role="alert" data-testid="aiws-video-refused">{[...new Set(messages)].map((r) => <li key={r}>{r}</li>)}</ul>}
      {draft.picks.length > 0 && <>
        <p className="aiws-video-count" role="status" data-testid="aiws-video-count">{t('aiworkspace.video.chosen', { count: draft.picks.length })}{total > 0 && ` · ${formatBytes(total)}`}{onTheWay.length > 0 && ` · ${t('aiworkspace.video.uploading', { count: onTheWay.length })}`}</p>
        <ol className="aiws-video-picks">
          {draft.picks.map((p) => <PickRow key={p.key} pick={p} upload={uploads.get(p.key)} onRetry={() => queue.retry(p.key)} onDrop={() => drop(p.key)}
            onRole={(role) => write((now) => ({ ...now, picks: now.picks.map((x) => (x.key === p.key ? { ...x, role } : x)) }))} />)}
        </ol>
        <fieldset className="aiws-video-limits">
          <legend>{t('aiworkspace.video.allowed')}</legend>
          <label><input type="checkbox" checked={draft.limits.footage_only} data-testid="aiws-video-footage-only" onChange={(e) => limit('footage_only', e.target.checked)} />{t('aiworkspace.video.footageOnly')}</label>
          <label><input type="checkbox" checked={draft.limits.music_generation} data-testid="aiws-video-music" onChange={(e) => limit('music_generation', e.target.checked)} />{t('aiworkspace.video.allowMusic')}</label>
          <label><input type="checkbox" checked={draft.limits.local_only} data-testid="aiws-video-local" onChange={(e) => limit('local_only', e.target.checked)} />{t('aiworkspace.video.localOnly')}</label>
          <small>{t(draft.limits.local_only ? 'aiworkspace.video.staysHere' : 'aiworkspace.video.goesOut')}</small>
        </fieldset>
        <Say testId="aiws-video-topic" optional label={t('aiworkspace.video.topic')} placeholder={t('aiworkspace.video.topicHint')} submit={t('aiworkspace.video.generate')}
          draft={{ value: draft.topic ?? '', change: (topic) => writeDraft(store, cellId, { ...readDraft(store, cellId), topic }, false) }}
          busy={busy || onTheWay.length > 0 || !ready.some((p) => p.role === 'footage')}
          onSay={async (words) => {
            const ok = await act(async () => { await startProject(store, ready.map((p) => ({ title: p.title, role: p.role, file: p.file, size: p.size, media_type: p.media_type })), words, draft.limits) })
            if (ok) { writeDraft(store, cellId, null); setOpen(false) }
            return ok
          }} />
      </>}
      {error && <p className="aiws-error" role="alert" data-testid="aiws-video-error">{error}</p>}
      {album && <AlbumPicker chosen={draft.picks} onClose={() => setAlbum(false)} onPick={(list) => { add(list); setAlbum(false) }} />}
    </div>
  )
}

const ROLE_CHOICES: Record<'video' | 'audio', Role[]> = { video: ['footage', 'style'], audio: ['music', 'voice'] }

function PickRow({ pick, upload, onRetry, onDrop, onRole }: { pick: Draft['picks'][number]; upload?: UploadJob; onRetry: () => void; onDrop: () => void; onRole: (role: Role) => void }) {
  const { t } = useAiwsText()
  const roles = ROLE_CHOICES.video.includes(pick.role) ? ROLE_CHOICES.video : ROLE_CHOICES.audio
  const lost = !pick.file && !upload
  const state = pick.file ? 'here' : lost ? 'reselect' : upload!.state === 'failed' ? 'failed' : upload!.state === 'paused' ? 'paused' : 'sending'
  return (
    <li data-testid="aiws-video-pick-row" data-state={state}>
      <Thumb kind="file" name={pick.title} member={pick.file ? { kind: 'file', object_id: pick.file.object_id, media_type: pick.media_type, size: pick.size } as FileMember : undefined} />
      <div>
        <span className="aiws-video-name">{pick.title}</span>
        {state === 'sending' && <progress max={upload!.total || 1} value={upload!.sent} aria-label={t('aiworkspace.video.uploadingOne', { name: pick.title })} />}
        {state === 'failed' && <small className="aiws-error">{upload!.error}</small>}
        {state === 'paused' && <small>{t('aiworkspace.video.paused')}</small>}
        {state === 'reselect' && <small>{t('aiworkspace.video.reselect')}</small>}
      </div>
      {isPhoto(pick.title, pick.media_type) ? <small>{t('aiworkspace.video.photo')}</small>
        : <select value={pick.role} aria-label={t('aiworkspace.video.usedAs', { name: pick.title })} data-testid="aiws-video-role" onChange={(e) => onRole(e.target.value as Role)}>{roles.map((r) => <option key={r} value={r}>{t(ROLE_TEXT[r])}</option>)}</select>}
      {(state === 'failed' || state === 'paused') && <button type="button" onClick={onRetry}>{t('aiworkspace.common.retry')}</button>}
      <button type="button" aria-label={t('aiworkspace.video.leaveOut', { name: pick.title })} data-testid="aiws-video-drop" onClick={onDrop}><X size={16} aria-hidden="true" /></button>
    </li>
  )
}

/** Videos and music that are in the Workspace already: every directory the person may take files out of. */
function AlbumPicker({ chosen, onPick, onClose }: { chosen: Draft['picks']; onPick: (list: Picked[]) => void; onClose: () => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const [files, setFiles] = useState<{ title: string; list: Picked[] }[] | null>(null)
  const [picked, setPicked] = useState<readonly Picked[]>([])
  useEffect(() => {
    let alive = true
    void Promise.all(footageDirs(store).map(async (dir) => {
      const members = (await store.session.read<DirectoryContent>(dir.entity_id).catch(() => null))?.content.payload.members ?? {}
      const list = Object.entries(members).flatMap(([member, m]): Picked[] => {
        const role = m.kind === 'file' && !member.startsWith('voice/') ? roleOf(m.media_type ?? '', member) : null
        return role && m.kind === 'file' ? [{ title: member.split('/').pop()!, role, file: { entity_id: dir.entity_id, member, object_id: m.object_id }, size: m.size, media_type: m.media_type }] : []
      })
      return { title: dir.title ?? dir.name ?? dir.entity_id, list }
    })).then((all) => { if (alive) setFiles(all.filter((d) => d.list.length > 0)) })
    return () => { alive = false }
  }, [store])
  const has = (p: Picked) => chosen.some((c) => c.file?.object_id === p.file.object_id) || picked.some((c) => c !== p && c.file.object_id === p.file.object_id)
  return (
    <DirDialog label={t('aiworkspace.video.fromAlbum')} testId="aiws-video-album-dialog" onClose={onClose} actions={<>
      <button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>
      <button type="button" className="is-primary" disabled={picked.length === 0} data-testid="aiws-video-album-add" onClick={() => onPick([...picked])}>{t('aiworkspace.video.addChosen', { count: picked.length })}</button>
    </>}>
      {!files ? <p role="status">{t('aiworkspace.video.loading')}</p> : files.length === 0 ? <p>{t('aiworkspace.video.noAlbum')}</p> : files.map((dir) => (
        <section key={dir.title} className="aiws-video-album">
          <h4>{dir.title}</h4>
          <div>{dir.list.map((p) => {
            const n = picked.indexOf(p) + 1
            return (
              <button key={p.file.member} type="button" aria-pressed={n > 0} disabled={has(p)} title={p.title} data-testid="aiws-video-album-file" onClick={() => setPicked(n ? picked.filter((x) => x !== p) : [...picked, p])}>
                <Thumb kind="file" name={p.title} member={{ kind: 'file', object_id: p.file.object_id, media_type: p.media_type, size: p.size } as FileMember} />
                <span className="aiws-video-name">{p.title}</span>{n > 0 && <b aria-hidden="true">{n}</b>}
              </button>
            )
          })}</div>
        </section>
      ))}
    </DirDialog>
  )
}

function ProjectPart({ studio, project, onOpen, onPlay }: { studio: Studio; project: Project; onOpen: (id: string) => void; onPlay: (p: Playing) => void }) {
  const store = useStore()
  const { t } = useAiwsText()
  const readOnly = useReadOnlyReason()
  const table = useEntity(STORIES)
  const filmFiles = useEntity(FILMS)
  const { busy, error, act } = useAct()
  const [from, setFrom] = useState<readonly string[]>([])
  const [asking, setAsking] = useState(false)
  const [paging, setPaging] = useState<Film | null>(null)
  const stories = studio.stories.filter((r) => r.values.project === project.id)
  const tables = useMemo(() => stories.map((r) => String(r.values.shots ?? '')).filter(Boolean), [stories])
  const withShots = useStudio(tables)
  const films = studio.films.filter((f) => f.project === project.id)
  // a request that failed stays until something newer was asked for
  const jobs = studio.jobs.filter((j) => j.project === project.id).filter((j, i) => !isEnded(j) || (i === 0 && j.state === 'failed'))
  const canAsk = !readOnly && Boolean(table?.capabilities.includes('update'))
  const told = stories.map((r) => ({ row: r, story: storyOf(r, withShots.rows(String(r.values.shots ?? ''))) }))
  const projectRow = studio.rows('vs-projects').find((r) => r.record_id === project.id)
  const materials = studio.materials(project.id)
  return (
    <section className="aiws-video-project" data-testid="aiws-video-project" data-project={project.id}>
      <header><h3>{project.title}</h3><small>{t('aiworkspace.video.chosen', { count: materials.length })}</small></header>
      {jobs.map((job) => <JobLine key={job.id} job={job} />)}
      {told.length > 0 && <ul className="aiws-video-stories">
        {told.map(({ row, story }) => {
          const canvas = (row.values.canvas as { entity_id?: string } | undefined)?.entity_id
          const cover = story.shots.find((s) => s.still || (s.photo && s.source))
          const photoType = cover?.photo && !cover.still ? assetMediaType(materials.find((m) => m.file.object_id === cover.source?.object_id)?.media_type, cover.source?.member) : undefined
          return (
            <li key={story.id} data-testid="aiws-video-story-card" data-story={story.id}>
              <button type="button" className="aiws-video-open" disabled={!canvas} onClick={() => canvas && onOpen(canvas)}>
                <Still objectId={cover?.still?.file.object_id ?? cover?.source?.object_id} photoType={photoType} alt="" />
                <span><b>{story.title}</b><small>{story.shots.length > 0 && `${seconds(timelineOf(story).duration_ms)} · ${t('aiworkspace.video.shotCount', { count: story.shots.length })}`}</small><span>{story.summary}</span></span>
              </button>
              {asking && <label className="aiws-video-from"><input type="checkbox" checked={from.includes(story.id)} data-testid="aiws-video-from" onChange={(e) => setFrom(e.target.checked ? [...from, story.id] : from.filter((x) => x !== story.id))} />{t('aiworkspace.video.useParts')}</label>}
            </li>
          )
        })}
      </ul>}
      {films.length > 0 && <FilmList films={films} chosen={project.chosen} canChoose={canAsk && !busy} canExport={Boolean(filmFiles?.capabilities.includes('export'))} onPlay={onPlay}
        onChoose={(film) => projectRow && void act(() => choose(store, projectRow, film))} pages={studio.pages.filter((p) => store.outline.get(p.id)?.deleted === false)} onOpen={onOpen} onPage={setPaging} />}
      {paging && <PageDialog film={paging} pages={studio.pages.filter((p) => p.project === project.id && store.outline.get(p.id)?.deleted === false)} onClose={() => setPaging(null)}
        onPut={async (page) => { const id = await putOnPage(store, paging, studio.jobs, page); setPaging(null); onOpen(id) }} />}
      {canAsk && told.length > 0 && (asking
        ? <Say testId="aiws-video-another" optional voice label={t('aiworkspace.video.another')} submit={t('aiworkspace.video.generate')} busy={busy} placeholder={t(from.length > 1 ? 'aiworkspace.video.blendHint' : 'aiworkspace.video.anotherHint')}
          onSay={async (words, voice) => {
            const ok = await act(() => askStory(store, project, materials, words, told.filter((x) => from.includes(x.story.id)).map((x) => x.story), voice))
            if (ok) { setAsking(false); setFrom([]) }
            return ok
          }} />
        : <button type="button" className="aiws-video-new" data-testid="aiws-video-ask-another" onClick={() => setAsking(true)}><Plus size={17} aria-hidden="true" />{t('aiworkspace.video.another')}</button>)}
      {error && <p className="aiws-error" role="alert">{error}</p>}
    </section>
  )
}

function FilmList({ films, chosen, canChoose, canExport, onChoose, onPlay, pages, onOpen, onPage }: { pages: Page[]; onOpen: (id: string) => void; onPage: (film: Film) => void; films: Film[]; chosen: string; canChoose: boolean; canExport: boolean; onChoose: (film: string) => void; onPlay: (p: Playing) => void }) {
  const { t } = useAiwsText()
  return (
    <div className="aiws-video-films">
      <h4><FilmIcon size={15} aria-hidden="true" />{t('aiworkspace.video.films')}</h4>
      {films.map((film) => (
        <article key={film.id} className={film.id === chosen ? 'is-chosen' : undefined} data-testid="aiws-video-film" data-film={film.id}>
          <Still objectId={film.file.object_id} video alt={film.title} label={t('aiworkspace.video.playFilm', { title: film.title })} onPlay={() => onPlay({ objectId: film.file.object_id, title: film.title })} />
          <div>
            <b>{film.title}</b> <span>{seconds(film.duration_ms)} · {formatBytes(film.size)}</span>
            {(film.generated > 0 || film.music) && <small>{t(film.generated > 0 ? 'aiworkspace.video.hasGenerated' : 'aiworkspace.video.hasMusic')}</small>}
            {film.warnings.filter((w) => w.code === 'music_fallback').map((w) => <small key={w.track} data-testid="aiws-video-music-fallback">{t('aiworkspace.video.musicFallback', { title: w.title ?? '' })}</small>)}
            {film.warnings.filter((w) => w.code === 'no_music').slice(0, 1).map((w) => <small key={w.code} data-testid="aiws-video-no-music">{t(NO_MUSIC_TEXT[w.reason ?? ''] ?? 'aiworkspace.video.noMusic')}</small>)}
            {film.id === chosen ? <p className="aiws-video-chosen" data-testid="aiws-video-chosen"><Check size={15} aria-hidden="true" />{t('aiworkspace.video.inUse')}</p>
              : canChoose && <button type="button" data-testid="aiws-video-choose" onClick={() => onChoose(film.id)}>{t('aiworkspace.video.use')}</button>}
            <FilmTools film={film} canExport={canExport} />
            {pages.filter((p) => p.film === film.id).map((p) => <button key={p.id} type="button" data-testid="aiws-video-open-page" onClick={() => onOpen(p.id)}><MonitorPlay size={16} aria-hidden="true" />{t('aiworkspace.video.onPage', { title: p.title })}</button>)}
            {canChoose && <button type="button" data-testid="aiws-video-page" onClick={() => onPage(film)}><MonitorPlay size={16} aria-hidden="true" />{t('aiworkspace.video.page')}</button>}
          </div>
        </article>
      ))}
    </div>
  )
}

/** Which page: a new one, or one that is out already — the people who have its address then see this film. */
function PageDialog({ film, pages, onPut, onClose }: { film: Film; pages: Page[]; onPut: (page?: Page) => Promise<void>; onClose: () => void }) {
  const { t } = useAiwsText()
  const { busy, error, act } = useAct()
  return (
    <DirDialog label={t('aiworkspace.video.page')} testId="aiws-video-page-dialog" onClose={onClose} actions={<button type="button" onClick={onClose}>{t('aiworkspace.common.cancel')}</button>}>
      <div className="aiws-video-pages">
        <p>{t('aiworkspace.video.pageNote')}</p>
        <button type="button" className="is-primary" disabled={busy} data-testid="aiws-video-page-new" onClick={() => void act(() => onPut())}>{t('aiworkspace.video.pageNew')}</button>
        {pages.filter((p) => p.film !== film.id).map((p) => <button key={p.id} type="button" disabled={busy} data-testid="aiws-video-page-replace" onClick={() => void act(() => onPut(p))}>{t('aiworkspace.video.pageReplace', { title: p.title })}</button>)}
        {error && <p className="aiws-error" role="alert">{error}</p>}
      </div>
    </DirDialog>
  )
}
