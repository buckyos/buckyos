/* What the video Blocks show (notepads/smart-video-editing-todo.md E1–E3): the studio's tables as they are now, and the
 * few writes a person makes — a batch, a request, a change to a shot, the choice of a film. Everything an Agent does
 * comes in the same way, through the rows. */

import { useEffect, useMemo, useState } from 'react'
import type { FilmRecord, JobKind, Moment, JobState, Request, Role, Row } from '@video/studio.ts'
import { ANALYSIS, asList, change, ENDED, FILM_LIST, FILMS, fileOf, insert, JOBS, limitsOf, listOf, MADE, MATERIALS, MOMENTS, pageOps, PAGES, pageVideo, repageOps, PROJECTS, RAW, requestOf, requestText, setFile, STILLS, STORIES, storyOf, WORKING } from '@video/studio.ts'
import { isPhoto, type FileRef, type Limits, type Story } from '@video/model.ts'
import { manifestDigest, manifestOf, manifestText, revisionOf } from '@video/manifest.ts'
import { REQUEST_HEADER, requestMessage } from '@video/message.ts'
import { writeStory } from '@video/edits.ts'
import type { Timeline } from '@video/timeline.ts'
import { parseManifest } from '@video/manifest.ts'
import { randomId } from '../../api/ids'
import type { EntityEnvelope, Json, Operation } from '../../api/types'
import { aiwsT, currentAiwsLocale } from '../../i18n'
import { useOutlineVersion, useStore } from '../../state/hooks'
import type { WorkspaceStore } from '../../state/store'
import { useRecordSets } from '../controls/data/records'
import { keepBothName, type DirectoryContent } from '../directory/model'
import { CONTEXT_HEADER, objectUrl } from '../jarvis/context'
import { ensureStudio, type Picked } from './start'
import { panelAgent, panelSession, sendToPanelSession } from '../jarvis/session'

export type { FileRef, Request, Role, Row }
export const STUDIO_TABLES = [PROJECTS, MATERIALS, ANALYSIS, STORIES, JOBS, FILM_LIST, PAGES]
const NONE: readonly Row[] = []
const text = (v: unknown) => (typeof v === 'string' ? v : '')

export interface Project { id: string; title: string; topic: string; limits: Limits; chosen: string; at: string }
export interface Material extends Picked { id: string; order: number }
export interface Job { row: Row; id: string; kind: JobKind; state: JobState; project: string; story: string; detail: string; agent: string; session: string; film: string; at: number; updated: number; attempt: number; request: Request | null }
/** A page a film is shown on to others. */
export interface Page { row: Row; id: string; title: string; project: string; film: string }
interface FilmWarning { code?: string; reason?: string; track?: string; title?: string }
export interface Film { row: Row; id: string; title: string; project: string; story: string; file: FileRef; duration_ms: number; size: number; timeline: Timeline | null; warnings: FilmWarning[]; generated: number; music: boolean; at: string; width: number; height: number; revision: string }

/** The studio of this Workspace, live. `ready` once every table was read. */
export function useStudio(more: readonly string[] = []) {
  const wanted = [...STUDIO_TABLES, ...more].join('\n')
  const ids = useMemo(() => wanted.split('\n'), [wanted])
  const { snapshots, version } = useRecordSets(ids)
  const now = useMemo(() => {
    void version
    const rows = (id: string) => (snapshots.get(id)?.rows as readonly Row[] | undefined) ?? NONE
    const failed = ids.map((id) => snapshots.get(id)?.error).find(Boolean) ?? null
    return {
      rows, error: failed, ready: ids.every((id) => snapshots.has(id) && !snapshots.get(id)!.loading),
      projects: rows(PROJECTS).map((r): Project => ({ id: r.record_id, title: text(r.values.title), topic: text(r.values.topic), limits: limitsOf(r.values.limits), chosen: text(r.values.chosen_film), at: text(r.values.created_at) })).sort((a, b) => b.at.localeCompare(a.at)),
      materials: (project: string) => rows(MATERIALS).filter((r) => r.values.project === project).flatMap((r): Material[] => {
        const file = fileOf(r.values.file)
        return file ? [{ id: r.record_id, title: text(r.values.title), role: (r.values.role as Role) ?? 'footage', file, media_type: text(r.values.media_type), order: Number(r.values.order ?? 0) }] : []
      }).sort((a, b) => a.order - b.order),
      jobs: rows(JOBS).map(jobOf).sort((a, b) => b.at - a.at),
      films: rows(FILM_LIST).flatMap(filmOf).sort((a, b) => b.at.localeCompare(a.at)),
      stories: rows(STORIES).filter((r) => r.values.state !== 'archived').sort((a, b) => text(b.values.created_at).localeCompare(text(a.values.created_at))),
      pages: rows(PAGES).map((r): Page => ({ row: r, id: r.record_id, title: text(r.values.title), project: text(r.values.project), film: text(r.values.film) })),
      lengths: new Map(rows(ANALYSIS).flatMap((r) => { const ms = (r.values.media as { duration_ms?: number } | undefined)?.duration_ms; return ms ? [[text(r.values.object), ms] as const] : [] })),
    }
  }, [snapshots, version, ids])
  // somebody's rights changed and everything is read again: what is on the screen stays, with the words being typed in it
  const [shown, setShown] = useState(now)
  if (shown !== now && (now.ready || now.error || !shown.ready)) setShown(now)
  return now.ready || now.error || !shown.ready ? now : shown
}
export type Studio = ReturnType<typeof useStudio>

function jobOf(row: Row): Job {
  const v = row.values
  return {
    row, id: row.record_id, kind: (v.kind as JobKind) ?? 'story', state: (v.state as JobState) ?? 'saved', project: text(v.project), story: text(v.story), detail: text(v.detail), agent: text(v.agent), session: text(v.session), film: text(v.film),
    at: Date.parse(text(v.created_at)) || 0, updated: Date.parse(text(v.updated_at) || text(v.created_at)) || 0, attempt: Number(v.attempt ?? 0), request: requestOf(row),
  }
}

function filmOf(row: Row): Film[] {
  const v = row.values
  const file = fileOf(v.file)
  if (!file) return []
  const media = (v.media ?? {}) as { width?: number; height?: number }
  const origin = (v.origin ?? {}) as { generated?: string[]; music?: string[] }
  let timeline: Timeline | null = null
  try { timeline = JSON.parse(text(v.timeline)) as Timeline } catch { /* a film without its times still plays */ }
  return [{ row, id: row.record_id, title: text(v.title), project: text(v.project), story: text(v.story), file, duration_ms: Number(v.duration_ms ?? 0), size: Number(v.size ?? 0), timeline, warnings: listOf<FilmWarning>(v.warnings), generated: origin.generated?.length ?? 0, music: Boolean(origin.music?.length), at: text(v.made_at), width: media.width ?? 0, height: media.height ?? 0, revision: text(v.revision) }]
}

export const isWorking = (j: Job) => WORKING.includes(j.state)
export const isEnded = (j: Job) => ENDED.includes(j.state)

export class VideoError extends Error {}

/** One Commit; what was not accepted is said with the reason the store keeps. */
export async function save(store: WorkspaceStore, editId: string, label: string, operations: readonly object[], undoable = false): Promise<void> {
  if (operations.length === 0) return
  const outcome = await store.submit({ editId, label, operations: operations as Operation[], undoable })
  if (outcome.status !== 'accepted') {
    const detail = store.edits.get(editId)?.detail
    store.edits.remove(editId)
    throw new VideoError(outcome.status === 'conflict' ? aiwsT('aiworkspace.video.changedMeanwhile') : outcome.status === 'saved_locally' ? aiwsT('aiworkspace.shell.needsOnline') : detail ?? aiwsT('aiworkspace.video.notSaved'))
  }
}

const now = () => new Date().toISOString()
const me = (store: WorkspaceStore) => store.session.principal
const jobRow = (store: WorkspaceStore, id: string, values: Record<string, unknown>) => insert(JOBS, [{ record_id: id, values: { state: 'saved', author: me(store), created_at: now(), updated_at: now(), ...values } }])
const requested = ({ title, role, file, media_type }: Picked) => ({ title, role, file, ...(isPhoto(title, media_type) ? { photo: true as const } : {}) })

async function resolveLibraryPicks(store: WorkspaceStore, selected: readonly Picked[]): Promise<readonly Picked[]> {
  if (!selected.some((p) => p.file.entity_id === RAW)) return selected
  const { members } = (await store.session.read<DirectoryContent>(RAW)).content.payload
  const names = new Map(Object.entries(members ?? {}).flatMap(([name, m]) => m.kind === 'file' ? [[m.object_id, name] as const] : []))
  return selected.map((pick) => {
    if (pick.file.entity_id !== RAW) return pick
    const member = names.get(pick.file.object_id)
    if (!member) throw new VideoError(aiwsT('aiworkspace.video.missingPick', { name: pick.title }))
    return member === pick.file.member ? pick : { ...pick, title: member.split('/').pop()!, file: { ...pick.file, member } }
  })
}

/** A batch and the request for its story, in one Commit: from here on it can be found again, whoever was told. */
export async function startProject(store: WorkspaceStore, selected: readonly Picked[], words: string, limits: Limits): Promise<string> {
  await ensureStudio(store)
  const picks = await resolveLibraryPicks(store, selected)
  const project = `p-${randomId().slice(0, 12).toLowerCase()}`
  const job = `j-${randomId().slice(0, 12).toLowerCase()}`
  const title = words.trim().split('\n')[0].slice(0, 60) || aiwsT('aiworkspace.video.untitledBatch', { date: new Date().toLocaleDateString(currentAiwsLocale()) })
  const request: Request = { words: words.trim(), limits, language: currentAiwsLocale(), materials: picks.map(requested) }
  await save(store, `video:${project}`, aiwsT('aiworkspace.video.generate'), [
    insert(PROJECTS, [{ record_id: project, values: { title, topic: words.trim(), limits, language: currentAiwsLocale(), author: me(store), created_at: now() } }]),
    insert(MATERIALS, picks.map((p, i) => ({ record_id: `${project}-${i + 1}`, values: { title: p.title, project, order: i + 1, role: p.role, file: p.file, size: p.size, media_type: p.media_type } }))),
    jobRow(store, job, { title, kind: 'story', project, request: requestText(request) }),
  ])
  await tell(store, job)
  return project
}

/** Something said instead of written: kept with the request it belongs to, for the Agent to hear — never a message of its
 * own that could be about anything. */
async function spoken(store: WorkspaceStore, job: string, voice?: File): Promise<{ voice?: FileRef; operations: object[] }> {
  if (!voice) return { operations: [] }
  const { object_id } = await store.session.uploadAsset(voice, voice.name)
  const member = `voice/${job}.${voice.name.split('.').pop() || 'webm'}`
  return { voice: { entity_id: MADE, member, object_id }, operations: [setFile(MADE, member, object_id)] }
}

/** Another telling, or one made of parts of others: the material as it is now, the stories as they are on the screen. */
export async function askStory(store: WorkspaceStore, project: Project, materials: readonly Material[], words: string, from: readonly Story[], recording?: File): Promise<string> {
  const job = `j-${randomId().slice(0, 12).toLowerCase()}`
  const { voice, operations } = await spoken(store, job, recording)
  const request: Request = {
    words: words.trim(), ...(voice ? { voice } : {}), limits: project.limits, language: currentAiwsLocale(), materials: materials.map(requested),
    ...(from.length ? { from: from.map((s) => ({ story: s.id, revision: revisionOf(s) })) } : {}),
  }
  await save(store, `video:${job}`, aiwsT('aiworkspace.video.another'), [...operations, jobRow(store, job, { title: words.trim().slice(0, 60) || project.title, kind: 'story', project: project.id, request: requestText(request) })])
  await tell(store, job)
  return job
}

/** A change in the person's words, to the story as they see it and the shots they pointed at. */
export async function askChange(store: WorkspaceStore, project: string, story: Story, words: string, shots: readonly string[], recording?: File): Promise<string> {
  const job = `j-${randomId().slice(0, 12).toLowerCase()}`
  const { voice, operations } = await spoken(store, job, recording)
  const request: Request = { words: words.trim(), ...(voice ? { voice } : {}), story: story.id, limits: story.limits, language: currentAiwsLocale(), from: [{ story: story.id, revision: revisionOf(story) }], ...(shots.length ? { shots: [...shots] } : {}) }
  await save(store, `video:${job}`, aiwsT('aiworkspace.video.change'), [...operations, jobRow(store, job, { title: words.trim().slice(0, 60) || story.title, kind: 'revise', project, story: story.id, request: requestText(request) })])
  await tell(store, job)
  return job
}

/** The story as the service has it at this moment: its row and all its shots of one head. */
export async function storyNow(store: WorkspaceStore, story: string, table: string): Promise<{ row: Row; shots: Row[]; story: Story }> {
  const { rows } = await store.session.sql({ sql: `SELECT 's', _record FROM "~${STORIES}" WHERE _id = ? UNION ALL SELECT 'x', _record FROM "~${table}"`, params: [story], max_rows: 5000 })
  const read = rows.map(([t, r]) => [t, (typeof r === 'string' ? JSON.parse(r) : r) as Row] as const)
  const row = read.find(([t]) => t === 's')?.[1]
  if (!row) throw new VideoError(aiwsT('aiworkspace.video.storyGone'))
  const shots = read.filter(([t]) => t === 'x').map(([, r]) => r)
  return { row, shots, story: storyOf(row, shots) }
}

/** Ask for the film of exactly what is on the screen: the edit list is frozen here, once and for all. */
export async function askFilm(store: WorkspaceStore, project: string, seen: Story, table: string, lengths: ReadonlyMap<string, number>): Promise<string> {
  if (store.session.status().kind !== 'live') throw new VideoError(aiwsT('aiworkspace.shell.needsOnline'))
  const unsent = store.session.offline?.pending().some((p) => p.request.operations.some((op) => op.source_id === table))
  if (unsent) throw new VideoError(aiwsT('aiworkspace.video.notSyncedYet'))
  const there = await storyNow(store, seen.id, table)
  if (revisionOf(there.story) !== revisionOf(seen)) throw new VideoError(aiwsT('aiworkspace.video.changedMeanwhile'))
  const manifest = manifestOf(there.story, lengths)
  const digest = manifestDigest(manifest)
  const job = `j-${randomId().slice(0, 12).toLowerCase()}`
  await save(store, `video:${job}`, aiwsT('aiworkspace.video.makeFilm'), [jobRow(store, job, { title: seen.title, kind: 'film', project, story: seen.id, manifest: manifestText(manifest), digest })])
  await tell(store, job)
  return job
}

export class NoAgent extends VideoError {}

/** Tell the person's Agent of a request. The row stays `saved` when that fails, and telling it again asks for nothing
 * twice: the message carries the request's id, and the Agent takes a request once. */
export async function tell(store: WorkspaceStore, id: string): Promise<void> {
  const workspace = store.session.workspaceId
  const read = async () => {
    const { rows } = await store.session.sql({ sql: `SELECT _record FROM "~${JOBS}" WHERE _id = ?`, params: [id] })
    return (typeof rows[0]?.[0] === 'string' ? JSON.parse(rows[0][0]) : rows[0]?.[0]) as Row
  }
  const agent = await panelAgent()
  if (!agent) throw new NoAgent(aiwsT('aiworkspace.video.noAgent'))
  const row = await read()
  const job = jobOf(row)
  const words = job.request?.words ?? ''
  const message = [requestMessage({ id, workspace, kind: job.kind, title: text(row.values.title), words, zh: currentAiwsLocale().startsWith('zh') }), '', CONTEXT_HEADER, `workspace: ${objectUrl(workspace)}`, `request: ${id}`].join('\n')
  const parent = await panelSession(agent)
  await sendToPanelSession(agent, message, { workspace, requestId: `${id}${job.attempt ? `-${job.attempt}` : ''}` })
  const after = await read()
  // the Agent may have been quicker than this line
  if (after.values.state === 'saved') await save(store, `video:${id}:sent`, aiwsT('aiworkspace.video.title'), change(JOBS, after, { state: 'sent', agent: agent.did, parent_session: parent, updated_at: now() })).catch(() => undefined)
}

/** Stop a request: the row first, which whatever is still running looks at, then the work session itself. */
export async function stop(store: WorkspaceStore, job: Job, end: (agent: string, session: string) => Promise<void>): Promise<void> {
  await save(store, `video:${job.id}:stop`, aiwsT('aiworkspace.video.stop'), change(JOBS, job.row, { state: 'stopped', stage: null, updated_at: now() }))
  if (job.agent && job.session) await end(job.agent, job.session).catch(() => undefined)
}

/** Ask again for a request that waits, failed or was never delivered. */
export async function again(store: WorkspaceStore, job: Job): Promise<void> {
  if (job.state !== 'saved') await save(store, `video:${job.id}:again`, aiwsT('aiworkspace.common.retry'), change(JOBS, job.row, { state: 'saved', detail: null, session: null, attempt: job.attempt + 1, updated_at: now() }))
  await tell(store, job.id)
}

export const choose = (store: WorkspaceStore, project: Row, film: string) => save(store, `video:${project.record_id}:chosen`, aiwsT('aiworkspace.video.use'), change(PROJECTS, project, { chosen_film: film }), true)

/** What the film shows when, of the events its story was tied to when the film was asked for. */
function momentsOf(film: Film, jobs: readonly Job[]): Moment[] {
  const manifest = jobs.find((j) => j.id === film.row.values.job)?.row.values.manifest
  if (!film.timeline || typeof manifest !== 'string') return []
  const events = new Map((parseManifest(manifest).events ?? []).map((e) => [e.id, e.target]))
  return film.timeline.events.flatMap((e) => { const target = events.get(e.event); return target ? [{ start_ms: e.start_ms, end_ms: e.end_ms, target }] : [] })
}

/** The film on a page of its own, or on `page` in place of what is there now. Nobody else gets to see the page by this:
 * its maker looks at it and shares it. */
export async function putOnPage(store: WorkspaceStore, film: Film, jobs: readonly Job[], page?: Page): Promise<string> {
  const on = { title: film.title, project: film.project, film: film.id, file: film.file, duration_ms: film.duration_ms, moments: momentsOf(film, jobs), at: now() }
  if (!page) {
    const id = `vs-watch-${randomId().slice(0, 10).toLowerCase()}`
    await save(store, `video:${id}`, aiwsT('aiworkspace.video.page'), pageOps(id, on, `w${id.slice(9)}z`))
    return id
  }
  const [video, old] = await Promise.all([
    store.session.read(pageVideo(page.id)),
    store.session.sql({ sql: `SELECT _record FROM "~${MOMENTS}"`, max_rows: 5000 }),
  ])
  const rows = old.rows.map(([r]) => (typeof r === 'string' ? JSON.parse(r) : r) as Row)
  await save(store, `video:${page.id}`, aiwsT('aiworkspace.video.page'), repageOps(page.row, (video.content as { key_revs?: Record<string, number> }).key_revs ?? {}, rows, on, randomId().slice(0, 6).toLowerCase()), true)
  return page.id
}

export async function saveStory(store: WorkspaceStore, row: Row, shots: readonly Row[], table: string, next: Story, label: string): Promise<void> {
  await save(store, `video:${row.record_id}`, label, writeStory(row, shots, table, next), true)
}

/** The directories a person may take an original from. */
export const footageDirs = (store: WorkspaceStore): EntityEnvelope[] =>
  store.outline.all().filter((e) => e.type_id === 'buckyos.dir' && !e.deleted && !e.source && e.capabilities.includes('export') && !['vs-stills', 'vs-films'].includes(e.entity_id))

/** Originals that are not where a story takes them from — removed, moved, or no longer this person's to use — each with
 * the place that has the same content now, or null. A file of the same name is not the same: only content counts. What
 * cannot be read at the moment is not said to be gone. */
export function useAstray(files: readonly FileRef[]): ReadonlyMap<string, FileRef | null> {
  const store = useStore()
  useOutlineVersion()
  const wanted = JSON.stringify(files.map((f) => [f.entity_id, f.object_id]))
  const seen = files.length ? footageDirs(store).map((d) => `${d.entity_id}:${d.content_rev}`).join(' ') : ''
  const [astray, setAstray] = useState<ReadonlyMap<string, FileRef | null>>(new Map())
  useEffect(() => {
    let alive = true
    void whereAre(store, JSON.parse(wanted) as [string, string][]).then((now) => { if (alive) setAstray(now) }, () => undefined)
    return () => { alive = false }
  }, [store, wanted, seen])
  return astray
}

async function whereAre(store: WorkspaceStore, files: readonly [string, string][]): Promise<Map<string, FileRef | null>> {
  const dirs = footageDirs(store).map((d) => d.entity_id)
  const read = new Map<string, Promise<Map<string, string>>>()
  const held = (id: string) => {
    if (!read.has(id)) read.set(id, store.session.read<DirectoryContent>(id).then(({ content }) => new Map(Object.entries(content.payload.members ?? {}).flatMap(([name, m]) => (m.kind === 'file' ? [[m.object_id, name] as const] : [])))))
    return read.get(id)!
  }
  const out = new Map<string, FileRef | null>()
  for (const [entity, object] of files) {
    if (dirs.includes(entity) && (await held(entity)).has(object)) continue
    out.set(object, null)
    for (const id of dirs) {
      const member = (await held(id)).get(object)
      if (member) { out.set(object, { entity_id: id, member, object_id: object }); break }
    }
  }
  return out
}

/** Takes an original from `to` from now on, in this story and in the batch. The content is the same: nothing is decided anew. */
export async function relink(store: WorkspaceStore, at: { row: Row; rows: readonly Row[]; table: string; story: Story; materials: readonly Row[] }, to: FileRef): Promise<void> {
  const same = (file?: FileRef | null) => file?.object_id === to.object_id
  const next = { ...at.story, shots: at.story.shots.map((s) => (same(s.source) ? { ...s, source: to } : s)), tracks: at.story.tracks.map((x) => (same(x.file) ? { ...x, file: to } : x)) }
  await save(store, `video:${at.row.record_id}`, to.member, [...writeStory(at.row, at.rows, at.table, next), ...at.materials.filter((m) => same(fileOf(m.values.file))).flatMap((m) => change(MATERIALS, m, { file: to }))])
}

/** The original chosen again on this device, put back among the footage under the name it came in with (`was.name`): the
 * same content is then the same object, whatever the file is called by now. Another file is refused, whatever its name. */
export async function bringBack(store: WorkspaceStore, chosen: File, original: FileRef, was: { name: string; size: number }): Promise<FileRef> {
  const other = () => new VideoError(aiwsT('aiworkspace.video.notTheOriginal', { name: chosen.name }))
  if (was.size && chosen.size !== was.size) throw other()
  const read = () => store.session.read<DirectoryContent>(RAW)
  const members = (await read()).content.payload.members ?? {}
  const done = await store.session.uploadIntoDirectory(RAW, was.name in members ? keepBothName(was.name, (n) => n in members) : was.name, new File([chosen], was.name, { type: chosen.type }))
  if (done.object_id === original.object_id) return { entity_id: RAW, member: done.already ?? done.name, object_id: done.object_id }
  if (!done.already) await save(store, `video:back:${done.name}`, chosen.name, [{ op: 'dir.remove_member', entity_id: RAW, name: done.name, expect: { rev: (await read()).content.key_revs[`m:${done.name}`] ?? 0 } }])
  throw other()
}

export { asList, FILMS, MADE, RAW, REQUEST_HEADER, STILLS, storyOf }
export type { FilmRecord, Json }
