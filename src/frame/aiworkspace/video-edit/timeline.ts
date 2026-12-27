/* The film's own time line, computed from the order, the lengths and the joins of the shots
 * (notepads/smart-video-editing-todo.md §3.1). The renderer (Workflow `media.montage`) computes the same; what a person
 * reads, what is rendered and what a viewer's page shows all come from here. */

import { isMs, MAX_CAPTIONS, MAX_CAPTION_CHARS, MOTIONS, overlaps, SILENT_DB, type Anchor, type EventLink, type Problem, type Quiet, type Shot, type Story, type Track } from './model.ts'

export interface Placed { shot: string; start_ms: number; end_ms: number }
export interface PlacedQuiet { start_ms: number; end_ms: number; gain_db: number }
export interface PlacedTrack { track: string; start_ms: number; end_ms: number; quiet?: PlacedQuiet[] }
export interface PlacedEvent { event: string; start_ms: number; end_ms: number }
export interface Timeline { duration_ms: number; shots: Placed[]; tracks: PlacedTrack[]; events: PlacedEvent[] }

/** The length a shot plays: its stretch of the original, or what a generated one was asked for until it is there. */
export function lengthOf(shot: Pick<Shot, 'kind' | 'in_ms' | 'out_ms'>): number { return shot.out_ms - shot.in_ms }

/** How far a shot lies over the end of the one before it. */
export function overlapOf(shot: Pick<Shot, 'join'>, index: number): number {
  return index > 0 && overlaps(shot.join.type) ? shot.join.ms : 0
}

/** How much of a shot a join uses up: a dissolve all of its length in both shots, a fade through a colour half of it in
 * each, and the fade that opens the film all of it in the first. */
export function joinTakes(join: Shot['join'], end: 'opening' | 'in' | 'out'): number {
  return join.type === 'cut' ? 0 : overlaps(join.type) || end === 'opening' ? join.ms : Math.ceil(join.ms / 2)
}

export function placeShots(shots: readonly Pick<Shot, 'id' | 'kind' | 'in_ms' | 'out_ms' | 'join'>[]): Placed[] {
  const out: Placed[] = []
  let end = 0
  shots.forEach((shot, i) => {
    const start = end - overlapOf(shot, i)
    end = start + lengthOf(shot)
    out.push({ shot: shot.id, start_ms: start, end_ms: end })
  })
  return out
}

/** The film time of an anchor; null when its shot is gone or it lies outside it. */
export function anchorTime(anchor: Anchor, placed: readonly Placed[]): number | null {
  if ('at_ms' in anchor) return anchor.at_ms
  const at = placed.find((p) => p.shot === anchor.shot)
  if (!at || anchor.offset_ms < 0 || anchor.offset_ms > at.end_ms - at.start_ms) return null
  return at.start_ms + anchor.offset_ms
}

export function placeTrack(track: Track, placed: readonly Placed[], duration: number): PlacedTrack | null {
  const start = anchorTime(track.from, placed)
  const end = track.to ? anchorTime(track.to, placed) : duration
  if (start === null || end === null || end <= start) return null
  const within = { start_ms: start, end_ms: Math.min(end, duration) }
  const quiet = (track.quiet ?? []).flatMap((q) => placeQuiet(q, placed, within) ?? []).sort((a, b) => a.start_ms - b.start_ms)
  return { track: track.id, ...within, ...(quiet.length ? { quiet } : {}) }
}

/** The part of a quiet place that lies in the track; none when its shot is gone or was cut before it. */
function placeQuiet(q: Quiet, placed: readonly Placed[], track: { start_ms: number; end_ms: number }): PlacedQuiet | null {
  const at = placed.find((p) => p.shot === q.shot)
  if (!at) return null
  const start = at.start_ms + q.offset_ms
  const start_ms = Math.max(track.start_ms, start)
  const end_ms = Math.min(track.end_ms, at.end_ms, q.length_ms === undefined ? at.end_ms : start + q.length_ms)
  return end_ms > start_ms ? { start_ms, end_ms, gain_db: q.gain_db } : null
}

export function placeEvent(event: EventLink, placed: readonly Placed[]): PlacedEvent | null {
  const at = placed.find((p) => p.shot === event.shot)
  if (!at || event.offset_ms < 0 || event.offset_ms >= at.end_ms - at.start_ms) return null
  const start = at.start_ms + event.offset_ms
  return { event: event.id, start_ms: start, end_ms: event.length_ms ? Math.min(at.end_ms, start + event.length_ms) : at.end_ms }
}

/** The events under a moment, the shot coming in first: in a dissolve both shots are seen, and the new one is what the
 * picture is turning into. */
export function eventsAt(events: readonly PlacedEvent[], at_ms: number): PlacedEvent[] {
  return events.filter((e) => at_ms >= e.start_ms && at_ms < e.end_ms).sort((a, b) => b.start_ms - a.start_ms)
}

/** What is wrong with the cut. `lengths` are the measured lengths of the originals by object id; one not in it is not
 * judged against its end. */
export function problemsOf(story: Pick<Story, 'shots' | 'tracks' | 'events' | 'limits' | 'output'>, lengths: ReadonlyMap<string, number> = new Map()): Problem[] {
  const out: Problem[] = []
  const { shots } = story
  if (shots.length === 0) out.push({ code: 'no_shots', message: 'the story has no shots' })
  const ids = new Set<string>()
  const placed = placeShots(shots)
  const frame = (ms: number) => Math.round(ms * story.output.fps / 1000)
  const captions: Placed[] = []
  shots.forEach((shot, i) => {
    const say = (code: string, message: string, data?: Record<string, unknown>) => out.push({ code, message, shot: shot.id, ...(data ? { data } : {}) })
    if (ids.has(shot.id)) say('duplicate_shot', `two shots are named ${shot.id}`)
    ids.add(shot.id)
    if (!isMs(shot.in_ms) || !isMs(shot.out_ms)) return say('bad_time', 'times are whole milliseconds from 0')
    const length = lengthOf(shot)
    if (length <= 0) return say('empty_range', 'the shot ends where it starts, or before')
    const file = shot.kind === 'footage' ? shot.source : shot.made?.file
    const known = shot.kind === 'footage' ? (file && lengths.get(file.object_id)) : shot.made?.duration_ms
    if (shot.photo && (shot.kind !== 'footage' || shot.in_ms !== 0 || shot.sound.mode !== 'mute')) {
      say('bad_photo', 'a photo starts at zero, holds to its end and has no sound')
    }
    if (shot.motion !== undefined && !MOTIONS.includes(shot.motion)) say('bad_motion', 'unknown camera movement')
    if (shot.captions !== undefined) {
      if (!Array.isArray(shot.captions) || shot.captions.length > MAX_CAPTIONS) say('bad_caption', `give at most ${MAX_CAPTIONS} captions per shot`)
      else for (const cue of shot.captions) {
        if (typeof cue?.text !== 'string' || !cue.text.trim() || [...cue.text].length > MAX_CAPTION_CHARS || /[\p{Cc}\p{Zl}\p{Zp}]/u.test(cue.text)) {
          say('bad_caption', `a caption is one line of 1–${MAX_CAPTION_CHARS} characters`)
          break
        }
        if (!isMs(cue.start_ms) || !isMs(cue.end_ms) || cue.start_ms >= cue.end_ms || cue.end_ms > length) {
          say('bad_caption', `caption times must lie within the shot (0–${length} ms)`)
          break
        }
        const start_ms = placed[i].start_ms + cue.start_ms
        const end_ms = placed[i].start_ms + cue.end_ms
        if (frame(start_ms) === frame(end_ms)) {
          say('bad_caption', 'a caption must last at least one output frame')
          break
        }
        captions.push({ shot: shot.id, start_ms, end_ms })
      }
    }
    if (shot.kind === 'footage') {
      if (!file) say('no_source', 'the shot names no original')
      if (shot.generate || shot.made) say('mixed_source', 'a shot is either footage or generated')
    } else {
      if (story.limits.footage_only) say('footage_only', 'only pictures the person took may be used, and this shot is generated')
      if (!shot.generate) say('no_prompt', 'a generated shot says what is to be made')
    }
    if (!shot.photo && known !== undefined && shot.out_ms > known) {
      say('beyond_source', `the original is ${known} ms long, the shot ends at ${shot.out_ms}`, { length_ms: known, out_ms: shot.out_ms })
    }
    const join = shot.join
    if (!isMs(join.ms) || join.ms > 10000 || (join.type === 'cut') !== (join.ms === 0)) say('bad_join', 'a cut has no length, every other join takes 1–10000 ms')
    if (overlaps(join.type)) {
      if (i === 0) say('first_dissolve', 'the first shot has no previous shot to overlap')
      if (shot.reveal) say('reveals_early', 'overlapping this shot would show it early, cut to it')
    }
    // the joins at both ends of a shot have to fit in it, or a neighbour would be swallowed
    const next = shots[i + 1]
    const taken = joinTakes(join, i === 0 ? 'opening' : 'in') + (next ? joinTakes(next.join, 'out') : 0)
    if (taken > length) say('join_too_long', `the joins of the shot take ${taken} ms of its ${length}`, { taken_ms: taken, length_ms: length })
  })
  let previous: Placed | undefined
  for (const cue of captions.sort((a, b) => a.start_ms - b.start_ms)) {
    if (previous && cue.start_ms < previous.end_ms) {
      out.push({ code: 'caption_overlap', shot: cue.shot, data: { other_shot: previous.shot }, message: 'captions overlap on the film timeline, check the join and cue times' })
    }
    if (!previous || cue.end_ms > previous.end_ms) previous = cue
  }
  const duration = placed.at(-1)?.end_ms ?? 0
  if (!isMs(story.output.fade_out_ms) || story.output.fade_out_ms > duration) out.push({ code: 'bad_fade_out', message: 'the film is shorter than its closing fade' })
  for (const track of story.tracks) {
    const say = (code: string, message: string, data?: Record<string, unknown>) => out.push({ code, message, track: track.id, ...(data ? { data } : {}) })
    if (track.generate && !story.limits.music_generation) say('music_not_allowed', 'the person has not allowed music to be generated')
    if (!track.file && !track.generate) say('no_source', 'the track names no file')
    for (const at of [track.from, ...(track.to ? [track.to] : [])]) {
      if ('shot' in at ? !ids.has(at.shot) : !isMs(at.at_ms)) say('anchor_missing', 'shot' in at ? `the track is tied to ${at.shot}, which is no longer in the story` : 'the track is tied to no moment')
      else if (anchorTime(at, placed) === null) say('anchor_outside', 'the track is tied to a moment its shot no longer has')
    }
    for (const q of track.quiet ?? []) {
      if (!isMs(q.offset_ms) || (q.length_ms !== undefined && !isMs(q.length_ms))) say('bad_time', 'times are whole milliseconds from 0')
      if (!(q.gain_db >= SILENT_DB && q.gain_db < 0)) say('bad_quiet', `a quiet place lowers the track by up to ${-SILENT_DB} dB, not ${q.gain_db}`)
    }
    const at = placeTrack(track, placed, duration)
    if (!at) continue
    const need = at.end_ms - at.start_ms
    if (track.fade_in_ms + track.fade_out_ms > need) say('fades_too_long', `the fades take longer than the ${need} ms the track plays`)
    const have = (track.made?.duration_ms ?? track.duration_ms)
    if (have !== undefined && track.in_ms >= have) say('beyond_source', 'the track is entered after its end')
    else if (have !== undefined && have - track.in_ms < need) say('track_short', `the track has ${have - track.in_ms} ms for the ${need} it should play`, { have_ms: have - track.in_ms, need_ms: need })
  }
  for (const event of story.events) {
    if (!ids.has(event.shot)) out.push({ code: 'anchor_missing', message: `the event is tied to ${event.shot}, which is no longer in the story`, event: event.id })
    else if (!placeEvent(event, placed)) out.push({ code: 'anchor_outside', message: 'the event is tied to a moment its shot no longer has', event: event.id })
  }
  return out
}

/** Problems a film can be made with: the person is told, the rendering goes on (a short track ends early, the shots'
 * own sound stays). */
export const NOTICES: readonly string[] = ['track_short']
export const blocking = (problems: readonly Problem[]) => problems.filter((p) => !NOTICES.includes(p.code))

export function timelineOf(story: Pick<Story, 'shots' | 'tracks' | 'events'>): Timeline {
  const shots = placeShots(story.shots)
  const duration = shots.at(-1)?.end_ms ?? 0
  return {
    duration_ms: duration,
    shots,
    tracks: story.tracks.flatMap((t) => placeTrack(t, shots, duration) ?? []),
    events: story.events.flatMap((e) => placeEvent(e, shots) ?? []),
  }
}
