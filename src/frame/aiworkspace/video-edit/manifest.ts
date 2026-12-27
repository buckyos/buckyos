/* The edit list a film is made from (notepads/smart-video-editing-todo.md §3.1 "出片清单", C5): the story as it was when
 * the person asked for the film, frozen. The renderer never reads the story again, so what is changed afterwards — or
 * another order of the rows on somebody's screen — cannot reach a film already asked for. */

import { canonical, digestOf } from './digest.ts'
import { sizeOf, type FileRef, type Join, type Limits, type Made, type Problem, type Shot, type Sound, type Story, type Track, type Turn } from './model.ts'
import { blocking, placeShots, problemsOf, timelineOf, type PlacedQuiet, type PlacedTrack, type Timeline } from './timeline.ts'

export const MANIFEST_SCHEMA = 'buckyos.video-edit@1'
/** Raised when the same edit list would be rendered into another film. */
export const RENDER_RULES = 3

export interface ManifestSource { id: string; file: FileRef; role: 'footage' | 'generated' | 'music' | 'voice' }
type Visual = Pick<Shot, 'photo' | 'motion' | 'captions'>
const visualOf = ({ photo, motion, captions }: Visual): Visual => ({
  ...(photo ? { photo } : {}), ...(motion ? { motion } : {}),
  ...(captions?.length ? { captions: captions.map(({ text, start_ms, end_ms }) => ({ text, start_ms, end_ms })) } : {}),
})

export interface ManifestShot extends Visual {
  id: string; title: string; kind: Shot['kind']; source: string | null; in_ms: number; out_ms: number
  join: Join; sound: Sound; fit: 'contain' | 'cover'; generate?: Shot['generate']
}
/** What music that is not there yet has to do, in times from its own beginning. */
export interface MusicBrief { duration_ms: number; turns: { at_ms: number; change: Turn['change'] }[]; quiet: { from_ms: number; to_ms: number }[] }
export interface ManifestTrack {
  id: string; kind: Track['kind']; source: string | null; in_ms: number; from: Track['from']; to?: Track['to']
  gain_db: number; fade_in_ms: number; fade_out_ms: number; quiet?: Track['quiet']; required?: boolean
  generate?: Track['generate']; brief?: MusicBrief; score?: Made; made?: Made
}
export interface Manifest {
  schema: typeof MANIFEST_SCHEMA
  rules: number
  story: { id: string; title: string; revision: string }
  limits: Limits
  output: { width: number; height: number; fps: number; fade_out_ms: number }
  sources: ManifestSource[]
  shots: ManifestShot[]
  tracks: ManifestTrack[]
  events: Story['events']
  timeline: Timeline
}

/** The revision of a story: a name for exactly these decisions, however they were written down (what is left out means
 * its usual value). Two equal shots exchanged give another one. */
export function revisionOf(story: Story): string {
  const { id: _, shots, ...rest } = story
  return digestOf({ ...rest, shots: shots.map((s) => ({ ...s, captions: s.captions?.length ? s.captions : undefined, fit: s.fit ?? 'contain', reveal: s.reveal ?? false, sound_note: s.sound_note ?? '' })) }).slice(0, 16)
}

export class EditRefused extends Error {
  readonly problems: Problem[]
  constructor(problems: Problem[]) { super(problems.map((p) => p.message).join('; ')); this.problems = problems }
}

/** Freeze `story`. Refuses one that cannot be made as it stands. */
export function manifestOf(story: Story, lengths?: ReadonlyMap<string, number>): Manifest {
  const problems = blocking(problemsOf(story, lengths))
  if (problems.length > 0) throw new EditRefused(problems)
  const sources: ManifestSource[] = []
  const use = (file: FileRef | undefined, role: ManifestSource['role']): string | null => {
    if (!file) return null
    const known = sources.find((s) => s.file.object_id === file.object_id && s.file.entity_id === file.entity_id && s.role === role)
    if (known) return known.id
    const id = `s${sources.length + 1}`
    sources.push({ id, file: { entity_id: file.entity_id, member: file.member, object_id: file.object_id }, role })
    return id
  }
  const { width, height } = sizeOf(story.output)
  const shots = story.shots.map((s): ManifestShot => ({
    id: s.id, title: s.title, kind: s.kind,
    source: s.kind === 'footage' ? use(s.source, 'footage') : use(s.made?.file, 'generated'),
    in_ms: s.in_ms, out_ms: s.out_ms, join: s.join, sound: s.sound, fit: s.fit ?? 'contain', ...visualOf(s),
    ...(s.kind === 'generated' ? { generate: s.generate } : {}),
  }))
  const timeline = timelineOf(story)
  const tracks = story.tracks.map((t): ManifestTrack => {
    const file = t.made?.file ?? t.file
    const at = timeline.tracks.find((p) => p.track === t.id)
    return {
      id: t.id, kind: t.kind, source: use(file, t.kind), in_ms: t.in_ms, from: t.from, ...(t.to ? { to: t.to } : {}),
      gain_db: t.gain_db, fade_in_ms: t.fade_in_ms, fade_out_ms: t.fade_out_ms, ...(t.quiet?.length ? { quiet: t.quiet } : {}), ...(t.required ? { required: true } : {}),
      ...(t.generate ? { generate: t.generate, ...(!file && at ? { brief: briefOf(t, at, story) } : {}) } : {}), ...(t.score ? { score: t.score } : {}), ...(t.made ? { made: t.made } : {}),
    }
  })
  return {
    schema: MANIFEST_SCHEMA, rules: RENDER_RULES,
    story: { id: story.id, title: story.title, revision: revisionOf(story) },
    limits: story.limits,
    output: { width, height, fps: story.output.fps, fade_out_ms: story.output.fade_out_ms },
    sources, shots, tracks, events: story.events, timeline,
  }
}

function briefOf(track: Track, at: PlacedTrack, story: Story): MusicBrief {
  const own = (ms: number) => ms - at.start_ms + track.in_ms
  const placed = placeShots(story.shots)
  const turns = (track.generate?.turns ?? []).flatMap(({ shot, offset_ms, change }) => {
    const film = (placed.find((p) => p.shot === shot)?.start_ms ?? NaN) + offset_ms
    return film >= at.start_ms && film < at.end_ms ? [{ at_ms: own(film), change }] : []
  })
  return { duration_ms: own(at.end_ms), turns: turns.sort((a, b) => a.at_ms - b.at_ms), quiet: (at.quiet ?? []).map((q) => ({ from_ms: own(q.start_ms), to_ms: own(q.end_ms) })) }
}

export const manifestText = (m: Manifest): string => canonical(m)
export const manifestDigest = (m: Manifest): string => digestOf(m)

export function parseManifest(text: string): Manifest {
  const m = JSON.parse(text) as Manifest
  if (m?.schema !== MANIFEST_SCHEMA || !Array.isArray(m.shots) || !Array.isArray(m.sources) || !Array.isArray(m.tracks)) throw new Error('not an edit list this version reads')
  return m
}

/** What still has to be made before the film can be cut: generated shots and tracks without a file. */
export function missingOf(m: Manifest): { shots: ManifestShot[]; tracks: ManifestTrack[] } {
  return { shots: m.shots.filter((s) => s.source === null), tracks: m.tracks.filter((t) => t.source === null) }
}

/** The input of a Workflow `media.montage` run: which object each source is, and the edit. Nothing in it is a path, an
 * address or a filter; the renderer builds its own command. */
export interface MontageInput {
  sources: { id: string; obj_id: string }[]
  shots: (Omit<ManifestShot, 'kind' | 'title' | 'generate' | 'source'> & { source: string })[]
  tracks: { id: string; kind: Track['kind']; source: string; in_ms: number; start_ms: number; end_ms: number; gain_db: number; fade_in_ms: number; fade_out_ms: number; quiet?: PlacedQuiet[] }[]
  output: Manifest['output']
  name: string
}

export function montageInput(m: Manifest, made: ReadonlyMap<string, string> = new Map()): MontageInput {
  const sources = m.sources.map((s) => ({ id: s.id, obj_id: s.file.object_id }))
  const of = (id: string, source: string | null): string => {
    const found = made.get(id)
    if (found) {
      const known = sources.find((s) => s.obj_id === found)
      if (known) return known.id
      sources.push({ id: `g${sources.length + 1}`, obj_id: found })
      return sources.at(-1)!.id
    }
    if (!source) throw new EditRefused([{ code: 'not_made', message: `${id} has not been made yet`, shot: id }])
    return source
  }
  const at = new Map(m.timeline.tracks.map((t) => [t.track, t]))
  const shots = m.shots.map((s) => ({
    id: s.id, source: of(s.id, s.source), in_ms: s.in_ms, out_ms: s.out_ms, join: s.join,
    sound: { mode: s.sound.mode, gain_db: s.sound.gain_db ?? 0 }, fit: s.fit, ...visualOf(s),
  }))
  const tracks = m.tracks.flatMap((t) => {
    const p = at.get(t.id)
    // generated music that could not be had leaves the shots with their own sound
    if (!p || (!t.source && !made.has(t.id))) return []
    return [{ id: t.id, kind: t.kind, source: of(t.id, t.source), in_ms: t.in_ms, start_ms: p.start_ms, end_ms: p.end_ms, gain_db: t.gain_db, fade_in_ms: t.fade_in_ms, fade_out_ms: t.fade_out_ms, ...(p.quiet ? { quiet: p.quiet } : {}) }]
  })
  const used = new Set([...shots.map((s) => s.source), ...tracks.map((t) => t.source)])
  return { sources: sources.filter((s) => used.has(s.id)), shots, tracks, output: m.output, name: fileName(m.story.title) }
}

/** A file name every system takes. */
export function fileName(title: string): string {
  const clean = [...title.normalize('NFC')].map((c) => (c < ' ' || '\\/:*?"<>|'.includes(c) ? ' ' : c)).join('').replace(/\s+/g, ' ').trim().replace(/^\.+|[. ]+$/g, '')
  return (clean.slice(0, 80).trim() || 'film') + '.mp4'
}
