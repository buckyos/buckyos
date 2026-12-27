/* Where smart video editing lives in a Workspace (notepads/smart-video-editing-todo.md §3.1): one folder of tables and
 * directories, the same ids in every Workspace, a board to start from, and a canvas per story. Everything is an
 * ordinary entity — the tables open as tables, the directories as albums — and every change an ordinary Commit.
 *
 *   vs                folder            vs-projects   one batch of footage and what is to be made of it
 *   vs-raw            directory         vs-materials  the files of a batch, in the person's order, each with its use
 *   vs-stills         directory         vs-analysis   what of an original was looked at, how closely, by what rules
 *   vs-made           directory         vs-clips      the usable stretches found in it, and the lines heard
 *   vs-films          directory         vs-stories    the ways of telling it, a canvas each
 *   vs-home (canvas)  vs-board (Block)  vs-jobs       what was asked of the Agent, and how far it is
 *                                       vs-list       the finished films
 *
 * A story's shots are a table of its own in its canvas's content folder: the record id is the shot's id for good, the
 * number `order` says where it plays. Nobody's own sorting of rows, nor the tree, decides an order. */

import {
  CUT, DEFAULT_LIMITS, DEFAULT_OUTPUT, JOINS, MOTIONS, SOUND_MODES,
  type Caption, type EventLink, type FileRef, type Limits, type Made, type Output, type Shot, type Story, type Track,
} from './model.ts'
import { canonical } from './digest.ts'
import type { Manifest } from './manifest.ts'
import type { Timeline } from './timeline.ts'

export type Json = null | boolean | number | string | Json[] | { [key: string]: Json }
export type Op = { op: string; [key: string]: unknown }
export interface Row { record_id: string; values: Record<string, unknown>; revs: Record<string, number>; rev?: number }

export const STUDIO = 'vs'
export const RAW = 'vs-raw'
export const STILLS = 'vs-stills'
export const MADE = 'vs-made'
export const FILMS = 'vs-films'
export const PROJECTS = 'vs-projects'
export const MATERIALS = 'vs-materials'
export const ANALYSIS = 'vs-analysis'
export const CLIPS = 'vs-clips'
export const STORIES = 'vs-stories'
export const JOBS = 'vs-jobs'
export const FILM_LIST = 'vs-list'
export const HOME = 'vs-home'
export const BOARD = 'vs-board'
export const LIBRARY = 'vs-library'
export const LIBRARY_FILES = 'vs-library-files'
export const DIRECTORIES = [RAW, STILLS, MADE, FILMS]

/** The Desktop's own Blocks (`view.type`): the board, a story's shots, and a film with what belongs to it (M3). */
export const BOARD_VIEW = 'video_board'
export const STORY_VIEW = 'video_story'
export const FILM_VIEW = 'video_film'
/** The pages films are shown on to others, and what belongs to their moments. Neither is shared with the page: a
 * visitor gets the moments they may read from `media.moments` (server). */
export const PAGES = 'vs-pages'
export const MOMENTS = 'vs-moments'

const ZH = {
  library: '素材库',
  folder: '视频剪辑', raw: '原片', stills: '取帧', made: '配乐与生成片段', films: '成片', projects: '素材批次', materials: '素材', analysis: '素材分析', clips: '可用片段',
  stories: '故事', jobs: '制作请求', list: '成片记录', pages: '给别人看的页面', moments: '片中事件', home: '视频剪辑', shots: '分镜', overview: '故事',
}
const EN: typeof ZH = {
  library: 'Media library',
  folder: 'Video editing', raw: 'Footage', stills: 'Stills', made: 'Music and generated clips', films: 'Films', projects: 'Batches', materials: 'Material', analysis: 'Analysis', clips: 'Clips',
  stories: 'Stories', jobs: 'Requests', list: 'Film records', pages: 'Pages for others', moments: 'Moments', home: 'Video editing', shots: 'Shots', overview: 'Story',
}
export const namesOf = (locale: string): typeof ZH => (locale.toLowerCase().startsWith('zh') ? ZH : EN)

type Field = Record<string, unknown>
const words = (id: string) => id[0].toUpperCase() + id.slice(1).replaceAll('_', ' ')
const text = (field_id: string, more: Field = {}): Field => ({ field_id, name: words(field_id), type: 'text', ...more })
const number = (field_id: string): Field => ({ field_id, name: words(field_id), type: 'number' })
const json = (field_id: string): Field => ({ field_id, name: words(field_id), type: 'json' })
const flag = (field_id: string): Field => ({ field_id, name: words(field_id), type: 'boolean' })
const choice = (field_id: string, ids: readonly string[], more: Field = {}): Field => ({ field_id, name: words(field_id), type: 'select', options: ids.map((id) => ({ option_id: id, label: words(id) })), ...more })
const canvas = (field_id: string): Field => ({ field_id, name: words(field_id), type: 'object_ref', ref_purpose: 'canvas', target_types: ['buckyos.container'] })

export const ROLES = ['footage', 'style', 'music', 'voice'] as const
export type Role = typeof ROLES[number]
export const LEVELS = ['survey', 'close'] as const
export type Level = typeof LEVELS[number]
export const JOB_KINDS = ['story', 'revise', 'film'] as const
export type JobKind = typeof JOB_KINDS[number]
/** `saved`: written here, nobody told yet. `sent`: the message is with the Agent. `taken`: a work session has it. */
export const JOB_STATES = ['saved', 'sent', 'taken', 'analysing', 'writing', 'generating', 'cutting', 'filing', 'waiting', 'done', 'failed', 'stopped'] as const
export type JobState = typeof JOB_STATES[number]
export const WORKING: readonly JobState[] = ['taken', 'analysing', 'writing', 'generating', 'cutting', 'filing']
export const ENDED: readonly JobState[] = ['done', 'failed', 'stopped']
export const STORY_STATES = ['ready', 'archived'] as const

export const FIELDS: Record<string, Field[]> = {
  [PROJECTS]: [text('title', { required: true }), text('topic'), text('audience'), text('language'), json('limits'), text('chosen_film'), text('author'), text('created_at')],
  [MATERIALS]: [text('title', { required: true }), text('project', { required: true }), number('order'), choice('role', ROLES), json('file'), number('size'), text('media_type'), text('note')],
  [ANALYSIS]: [text('title', { required: true }), text('object', { required: true }), choice('level', LEVELS), text('rules'), json('media'), json('covered'), json('gaps'), choice('speech', ['ok', 'no_speech', 'absent', 'unavailable']), text('speech_note'), json('used'), text('made_at')],
  [CLIPS]: [text('title', { required: true }), text('object', { required: true }), choice('kind', ['shot', 'line']), choice('level', LEVELS), number('in_ms'), number('out_ms'), text('text'), choice('certainty', ['seen', 'inferred', 'unsure']), choice('precision', ['phrase', 'segment']), json('stills'), text('rules')],
  [STORIES]: [text('title', { required: true }), text('project'), text('summary'), text('why'), choice('state', STORY_STATES), canvas('canvas'), text('shots'), text('overview'), json('limits'), json('output'), json('tracks'), json('events'), json('base'), text('job'), text('created_at')],
  [JOBS]: [text('title', { required: true }), choice('kind', JOB_KINDS), choice('state', JOB_STATES), text('project'), text('story'), text('request'), text('manifest'), text('digest'), text('detail'), text('stage'), json('changes'), text('film'), text('author'), text('agent'), text('session'), text('parent_session'), text('run'), json('tasks'), json('used'), number('attempt'), text('created_at'), text('updated_at')],
  [FILM_LIST]: [text('title', { required: true }), text('project'), text('story'), text('job'), text('revision'), text('digest'), json('file'), number('duration_ms'), number('size'), json('media'), text('timeline'), json('origin'), json('warnings'), text('made_at')],
  [PAGES]: [text('title', { required: true }), text('project'), text('film'), canvas('canvas'), text('updated_at')],
  [MOMENTS]: [text('title', { required: true }), text('page'), text('object'), number('start_ms'), number('end_ms'), json('target')],
}

export const SHOT_FIELDS: Field[] = [
  text('title', { required: true }), number('order'), choice('kind', ['footage', 'generated']), json('source'), number('in_ms'), number('out_ms'), text('text'), text('reason'),
  json('join'), json('sound'), text('sound_note'), json('still'), choice('fit', ['contain', 'cover']), flag('reveal'), json('generate'), json('made'),
]

const nullable = (fields: Field[]): Field[] => fields.map((f) => (f.required ? f : { ...f, nullable: true }))
const table = (id: string, parent: string, order_key: string, name: string, fields: Field[]): Op => ({
  op: 'entity.create', entity_id: id, type_id: 'buckyos.table-source', parent_id: parent, order_key, name, payload: { title_field_id: 'title', fields: nullable(fields) },
})

/** `order_key`: lower-case letters and digits, and never a `0` at its end, which the kernel refuses. */
export function canvasOps(id: string, title: string, order_key: string, config?: Json): Op[] {
  return [
    { op: 'entity.create', entity_id: `${id}-content`, type_id: 'buckyos.container', parent_id: 'canvas-content', order_key, payload: { kind: 'folder', title, system: 'surface_content', surface_id: id } },
    { op: 'entity.create', entity_id: id, type_id: 'buckyos.container', parent_id: 'surfaces', order_key, payload: { kind: 'surface', layout: { mode: 'flow' }, title, content_folder_id: `${id}-content`, ...(config ? { config } : {}) } },
  ]
}

export function libraryOps(locale: string): Op[] {
  const title = namesOf(locale).library
  return [
    ...canvasOps(LIBRARY, title, 'v1'),
    { op: 'entity.create', entity_id: LIBRARY_FILES, type_id: 'buckyos.cell', parent_id: LIBRARY, order_key: 'a', payload: {
      title, view: { type: 'directory' }, source_ref: { entity_id: RAW }, config: { layout: 'grid' },
    } },
  ]
}

/** What makes a Workspace one to edit videos in. All of it in one Commit, once. */
export function studioOps(locale: string): Op[] {
  const n = namesOf(locale)
  const at = (i: number) => `v${(i + 10).toString(36)}`
  const dir = (id: string, i: number, name: string): Op => ({ op: 'entity.create', entity_id: id, type_id: 'buckyos.dir', parent_id: STUDIO, order_key: at(i), name, payload: { members: {} } })
  return [
    { op: 'entity.create', entity_id: STUDIO, type_id: 'buckyos.container', parent_id: 'data', order_key: 'v', name: n.folder, payload: { kind: 'folder', title: n.folder } },
    dir(RAW, 0, n.raw), dir(STILLS, 1, n.stills), dir(MADE, 2, n.made), dir(FILMS, 3, n.films),
    ...([[PROJECTS, n.projects], [MATERIALS, n.materials], [ANALYSIS, n.analysis], [CLIPS, n.clips], [STORIES, n.stories], [JOBS, n.jobs], [FILM_LIST, n.list], [PAGES, n.pages], [MOMENTS, n.moments]] as const).map(([id, name], i) => table(id, STUDIO, at(i + 4), name, FIELDS[id])),
    ...canvasOps(HOME, n.home, 'v'),
    { op: 'entity.create', entity_id: BOARD, type_id: 'buckyos.cell', parent_id: HOME, order_key: 'v', payload: {
      view: { type: BOARD_VIEW }, title: n.home, source_ref: { entity_id: STORIES },
      bindings: Object.fromEntries([['projects', PROJECTS], ['materials', MATERIALS], ['analysis', ANALYSIS], ['clips', CLIPS], ['jobs', JOBS], ['films', FILM_LIST], ['raw', RAW], ['stills', STILLS], ['made', MADE], ['film_files', FILMS]].map(([k, id]) => [k, { entity_id: id }])),
    } },
    ...libraryOps(locale),
  ]
}

// ---- rows

const given = (values: Record<string, unknown>): Record<string, unknown> => Object.fromEntries(Object.entries(values).filter(([, v]) => v !== undefined && v !== null && v !== ''))
export const insert = (source_id: string, records: { record_id: string; values: Record<string, unknown> }[]): Op => ({ op: 'table.insert_records', source_id, records: records.map((r) => ({ record_id: r.record_id, values: given(r.values) })) })

/** Values of a row that change, each guarded by the version it was read at. */
export function change(source_id: string, row: Row, values: Record<string, unknown>): Op[] {
  const same = (a: unknown, b: unknown) => canonical(a ?? null) === canonical(b ?? null)
  const set: unknown[] = []
  const unset: unknown[] = []
  for (const [field_id, value] of Object.entries(values)) {
    if (same(row.values[field_id], value)) continue
    const cell = { record_id: row.record_id, field_id, expect: { rev: row.revs[field_id] ?? 0 } }
    if (value === null || value === undefined || value === '') unset.push(cell)
    else set.push({ ...cell, value })
  }
  return [...(set.length ? [{ op: 'table.set_values', source_id, values: set }] : []), ...(unset.length ? [{ op: 'table.unset_values', source_id, values: unset }] : [])]
}
export const remove = (source_id: string, rows: Row[]): Op[] => (rows.length ? [{ op: 'table.delete_records', source_id, records: rows.map((r) => ({ record_id: r.record_id, ...(r.rev === undefined ? {} : { expect: { rev: r.rev } }) })) }] : [])
export const setFile = (dir: string, name: string, object_id: string, rev = 0): Op => ({ op: 'dir.set_member', entity_id: dir, name, member: { kind: 'file', object_id }, expect: { rev } })

const isObject = (v: unknown): v is Record<string, unknown> => !!v && typeof v === 'object' && !Array.isArray(v)
const str = (v: unknown): string => (typeof v === 'string' ? v : '')
const num = (v: unknown): number => (typeof v === 'number' && Number.isFinite(v) ? v : Number.NaN)
export const fileOf = (v: unknown): FileRef | undefined => (isObject(v) && str(v.entity_id) && str(v.object_id) ? { entity_id: str(v.entity_id), member: str(v.member), object_id: str(v.object_id) } : undefined)

/** Lists in a `json` cell, which holds objects only. */
export const listOf = <T>(v: unknown): T[] => (isObject(v) && Array.isArray(v.list) ? v.list as T[] : [])
export const asList = (list: readonly unknown[]): Json | null => (list.length ? { list: JSON.parse(JSON.stringify(list)) } as Json : null)

export const orderOf = (row: Row): number => (Number.isFinite(num(row.values.order)) ? num(row.values.order) : Number.MAX_SAFE_INTEGER)
/** The one order shots play in: their number, then their id. */
export const inOrder = (rows: readonly Row[]): Row[] => [...rows].sort((a, b) => orderOf(a) - orderOf(b) || (a.record_id < b.record_id ? -1 : 1))

function captionsOf(value: unknown): Caption[] {
  if (value === undefined) return []
  return (Array.isArray(value) ? value : [null]).map((item) => {
    const c = isObject(item) ? item : {}
    return { text: str(c.text), start_ms: num(c.start_ms), end_ms: num(c.end_ms) }
  })
}

export function shotOf(row: Row): Shot {
  const v = row.values
  const visual = isObject(v.join) ? v.join : {}
  const join = JOINS.includes(visual.type as never) ? { type: visual.type as Shot['join']['type'], ms: num(visual.ms) } : CUT
  const captions = captionsOf(visual.captions)
  const sound = isObject(v.sound) && SOUND_MODES.includes(v.sound.mode as never) ? { mode: v.sound.mode as Shot['sound']['mode'], ...(Number.isFinite(num(v.sound.gain_db)) ? { gain_db: num(v.sound.gain_db) } : {}) } : { mode: 'keep' as const }
  const still = isObject(v.still) ? { file: fileOf(v.still.file), at_ms: num(v.still.at_ms) } : undefined
  return {
    id: row.record_id, title: str(v.title), kind: v.kind === 'generated' ? 'generated' : 'footage', source: fileOf(v.source), in_ms: num(v.in_ms), out_ms: num(v.out_ms),
    text: str(v.text), reason: str(v.reason), join, sound, ...(str(v.sound_note) ? { sound_note: str(v.sound_note) } : {}),
    ...(isObject(v.source) && v.source.photo === true ? { photo: true } : {}),
    ...(MOTIONS.includes(visual.motion as never) ? { motion: visual.motion as Shot['motion'] } : {}),
    ...(captions.length ? { captions } : {}),
    ...(still?.file ? { still: { file: still.file, at_ms: still.at_ms } } : {}), ...(v.fit === 'cover' ? { fit: 'cover' as const } : {}), ...(v.reveal === true ? { reveal: true } : {}),
    ...(isObject(v.generate) ? { generate: v.generate as unknown as Shot['generate'] } : {}), ...(isObject(v.made) ? { made: v.made as unknown as Made } : {}),
  }
}

export function shotValues(shot: Shot, order?: number): Record<string, unknown> {
  const source = shot.photo ? { ...shot.source, photo: true } : shot.source
  const join = { ...shot.join, ...(shot.motion ? { motion: shot.motion } : {}), ...(shot.captions?.length ? { captions: shot.captions } : {}) }
  return {
    title: shot.title || shot.id, ...(order === undefined ? {} : { order }), kind: shot.kind, source: source ?? null, in_ms: shot.in_ms, out_ms: shot.out_ms, text: shot.text, reason: shot.reason,
    join, sound: shot.sound, sound_note: shot.sound_note ?? null, still: shot.still ?? null, fit: shot.fit === 'cover' ? 'cover' : null, reveal: shot.reveal ? true : null,
    generate: shot.generate ?? null, made: shot.made ?? null,
  }
}

export const limitsOf = (v: unknown): Limits => ({ ...DEFAULT_LIMITS, ...(isObject(v) ? Object.fromEntries(Object.keys(DEFAULT_LIMITS).filter((k) => typeof v[k] === 'boolean').map((k) => [k, v[k]])) : {}) })
export const outputOf = (v: unknown): Output => ({ ...DEFAULT_OUTPUT, ...(isObject(v) ? v : {}) } as Output)

export function storyOf(row: Row, shots: readonly Row[]): Story {
  return {
    id: row.record_id, title: str(row.values.title), summary: str(row.values.summary), shots: inOrder(shots).map(shotOf),
    tracks: listOf<Track>(row.values.tracks), events: listOf<EventLink>(row.values.events), output: outputOf(row.values.output), limits: limitsOf(row.values.limits),
  }
}

export interface NewStory { story: Story; project: string; why: string; base?: Json; job?: string; at: string; /** What the reader is told first, as rich text blocks. */ overview: Json[] }

export const canvasOf = (story: string) => `vs-${story}`
export const shotsOf = (story: string) => `vs-${story}-shots`

/** A story as a canvas of its own: what it is about, then its shots. */
export function storyOps({ story, project, why, base, job, at, overview }: NewStory, locale: string, order_key: string): Op[] {
  const n = namesOf(locale)
  const id = canvasOf(story.id)
  const content = `${id}-content`
  return [
    ...canvasOps(id, story.title, order_key),
    { op: 'entity.create', entity_id: `${id}-text`, type_id: 'buckyos.richtext', parent_id: content, order_key: 'a', name: n.overview, payload: { content: { type: 'doc', content: overview } } },
    table(shotsOf(story.id), content, 'b', n.shots, SHOT_FIELDS),
    insert(shotsOf(story.id), story.shots.map((s, i) => ({ record_id: s.id, values: shotValues(s, (i + 1) * 1000) }))),
    insert(STORIES, [{ record_id: story.id, values: {
      title: story.title, project, summary: story.summary, why, state: 'ready', canvas: { entity_id: id }, shots: shotsOf(story.id), overview: `${id}-text`,
      limits: story.limits, output: story.output, tracks: asList(story.tracks), events: asList(story.events), base: base ?? null, job, created_at: at,
    } }]),
    { op: 'entity.create', entity_id: `${id}-about`, type_id: 'buckyos.cell', parent_id: id, order_key: 'a', payload: { view: { type: 'richtext' }, source_ref: { entity_id: `${id}-text` }, title: n.overview } },
    { op: 'entity.create', entity_id: `${id}-play`, type_id: 'buckyos.cell', parent_id: id, order_key: 'b', payload: {
      view: { type: STORY_VIEW }, source_ref: { entity_id: shotsOf(story.id) }, title: n.shots, config: { story: story.id },
      bindings: Object.fromEntries([['stories', STORIES], ['projects', PROJECTS], ['materials', MATERIALS], ['jobs', JOBS], ['films', FILM_LIST], ['stills', STILLS]].map(([k, e]) => [k, { entity_id: e }])),
    } },
  ]
}

// ---- requests

/** What a request asks (`vs-jobs.request`): everything the Agent has to go by; the message only points here. */
export interface Request {
  /** What the person said, as they said it. */
  words: string
  /** What they said aloud instead, still to be written down. */
  voice?: FileRef
  /** The batch as it was then, in its order: a later change of the batch does not change this request. */
  materials?: { title: string; role: Role; file: FileRef; photo?: true }[]
  /** Stories it starts from (a change, another telling, a blend): which revision was on the screen, which shots. */
  from?: { story: string; revision: string; shots?: string[] }[]
  /** The story to change; absent: a new one. */
  story?: string
  /** The shots pointed at. */
  shots?: string[]
  limits: Limits
  language: string
}

export const requestText = (r: Request): string => JSON.stringify(r)
export function requestOf(row: Row): Request | null {
  try {
    const r = JSON.parse(str(row.values.request)) as Request
    return isObject(r) && typeof r.words === 'string' ? { ...r, limits: limitsOf(r.limits) } : null
  } catch { return null }
}

export interface FilmRecord { file: FileRef; duration_ms: number; size: number; media: Json; timeline: Timeline; origin: Json; warnings: unknown[]; made_at: string; name: string }

/** A finished film, its request closed, in one Commit: a request that came through twice finds the film there. */
export function filmOps(id: string, job: Row, manifest: Manifest, film: FilmRecord, values: Record<string, unknown>): Op[] {
  return [
    setFile(FILMS, film.name, film.file.object_id),
    insert(FILM_LIST, [{ record_id: id, values: {
      title: manifest.story.title, project: job.values.project, story: manifest.story.id, job: job.record_id, revision: manifest.story.revision, digest: job.values.digest,
      file: { ...film.file, entity_id: FILMS, member: film.name }, duration_ms: film.duration_ms, size: film.size, media: film.media, timeline: JSON.stringify(film.timeline),
      origin: film.origin, warnings: asList(film.warnings), made_at: film.made_at,
    } }]),
    ...change(JOBS, job, { ...values, state: 'done', film: id, stage: null, detail: null }),
  ]
}

// ---- a film on a page for others

/** What a film shows when: the film's own times, with what each belongs to. */
export interface Moment { start_ms: number; end_ms: number; target: EventLink['target'] }
export interface OnPage { title: string; project: string; film: string; file: FileRef; duration_ms: number; moments: readonly Moment[]; at: string }

export const pageVideo = (page: string) => `${page}-video`
export const pageBlock = (page: string) => `${page}-film`
const momentRows = (page: string, key: string, on: OnPage): Op[] => (on.moments.length ? [insert(MOMENTS, on.moments.map((m, i) => ({
  record_id: `${page}-${key}-${i + 1}`, values: { title: `${on.title} ${i + 1}`, page: pageBlock(page), object: on.file.object_id, start_ms: m.start_ms, end_ms: m.end_ms, target: m.target },
})))] : [])
const videoOf = (on: OnPage) => ({ object_id: on.file.object_id, file_name: on.file.member, duration_ms: Math.round(on.duration_ms) })

/** A page with one film on it and nothing else: sharing it shares no footage, no story and no other film. */
export function pageOps(page: string, on: OnPage, order_key: string): Op[] {
  return [
    ...canvasOps(page, on.title, order_key),
    { op: 'entity.create', entity_id: pageVideo(page), type_id: 'buckyos.asset-ref', parent_id: `${page}-content`, order_key: 'a', name: on.file.member, payload: videoOf(on) },
    { op: 'entity.create', entity_id: pageBlock(page), type_id: 'buckyos.cell', parent_id: page, order_key: 'a', payload: { view: { type: FILM_VIEW }, source_ref: { entity_id: pageVideo(page) }, config: { moments: MOMENTS } } },
    ...momentRows(page, '1', on),
    insert(PAGES, [{ record_id: page, values: { title: on.title, project: on.project, film: on.film, canvas: { entity_id: page }, updated_at: on.at } }]),
  ]
}

/** The same page with another film: the video and its times change in one Commit, so nobody gets one without the other.
 * `revs`: of the page's video as it was read. `key`: new for each change. */
export function repageOps(page: Row, revs: Record<string, number>, old: readonly Row[], on: OnPage, key: string): Op[] {
  return [
    { op: 'entity.set_keys', entity_id: pageVideo(page.record_id), keys: Object.entries(videoOf(on)).map(([k, value]) => ({ key: k, value, expect: { rev: revs[k] ?? 0 } })) },
    ...remove(MOMENTS, old.filter((r) => r.values.page === pageBlock(page.record_id))),
    ...momentRows(page.record_id, key, on),
    ...change(PAGES, page, { film: on.film, updated_at: on.at }),
  ]
}
