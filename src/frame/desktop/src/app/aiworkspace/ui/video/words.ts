/* The words for what the tables hold as codes. Written out: a text key is never put together from pieces. */

import { SILENT_DB, type Motion, type Shot, type Story, type Turn } from '@video/model.ts'
import type { JobKind, JobState, Role } from '@video/studio.ts'
import type { Timeline } from '@video/timeline.ts'

export const ROLE_TEXT: Record<Role, string> = {
  footage: 'aiworkspace.video.role.footage', style: 'aiworkspace.video.role.style', music: 'aiworkspace.video.role.music', voice: 'aiworkspace.video.role.voice',
}
export const KIND_TEXT: Record<JobKind, string> = { story: 'aiworkspace.video.kind.story', revise: 'aiworkspace.video.kind.revise', film: 'aiworkspace.video.kind.film' }
/** `lost`: sent, and nobody took it. `stuck`: taken, and nothing has moved for long. */
export const STATE_TEXT: Record<JobState | 'lost' | 'stuck', string> = {
  saved: 'aiworkspace.video.state.saved', sent: 'aiworkspace.video.state.sent', taken: 'aiworkspace.video.state.taken', analysing: 'aiworkspace.video.state.analysing',
  writing: 'aiworkspace.video.state.writing', generating: 'aiworkspace.video.state.generating', cutting: 'aiworkspace.video.state.cutting', filing: 'aiworkspace.video.state.filing',
  waiting: 'aiworkspace.video.state.waiting', done: 'aiworkspace.video.state.done', failed: 'aiworkspace.video.state.failed', stopped: 'aiworkspace.video.state.stopped',
  lost: 'aiworkspace.video.state.lost', stuck: 'aiworkspace.video.state.stuck',
}
export const JOIN_TEXT: Record<Shot['join']['type'], string> = {
  cut: 'aiworkspace.video.join.cut', dissolve: 'aiworkspace.video.join.dissolve', fade_black: 'aiworkspace.video.join.fade_black', fade_white: 'aiworkspace.video.join.fade_white',
  wipe_left: 'aiworkspace.video.join.wipe_left', wipe_right: 'aiworkspace.video.join.wipe_right', slide_left: 'aiworkspace.video.join.slide_left', slide_right: 'aiworkspace.video.join.slide_right',
}
export const MOTION_TEXT: Record<Motion, string> = {
  zoom_in: 'aiworkspace.video.motion.zoom_in', zoom_out: 'aiworkspace.video.motion.zoom_out', pan_left: 'aiworkspace.video.motion.pan_left', pan_right: 'aiworkspace.video.motion.pan_right',
  pan_up: 'aiworkspace.video.motion.pan_up', pan_down: 'aiworkspace.video.motion.pan_down',
}
export const SOUND_TEXT: Record<Shot['sound']['mode'], string> = { keep: 'aiworkspace.video.sound.keep', under: 'aiworkspace.video.sound.under', mute: 'aiworkspace.video.sound.mute' }
/** What a person can do something about; the rest is `problem.other` with the message of the check. */
export const PROBLEM_TEXT: Record<string, string | undefined> = {
  beyond_source: 'aiworkspace.video.problem.beyond_source', join_too_long: 'aiworkspace.video.problem.join_too_long', reveals_early: 'aiworkspace.video.problem.reveals_early',
  footage_only: 'aiworkspace.video.problem.footage_only', not_made: 'aiworkspace.video.problem.not_made', anchor_missing: 'aiworkspace.video.problem.anchor', anchor_outside: 'aiworkspace.video.problem.anchor',
  track_short: 'aiworkspace.video.problem.track_short', music_not_allowed: 'aiworkspace.video.problem.music_not_allowed', no_shots: 'aiworkspace.video.problem.no_shots',
  bad_photo: 'aiworkspace.video.problem.bad_photo', bad_motion: 'aiworkspace.video.problem.bad_motion', bad_caption: 'aiworkspace.video.problem.bad_caption', caption_overlap: 'aiworkspace.video.problem.caption_overlap',
}
/** Why a film came without its music; any other reason is `noMusic`. */
export const NO_MUSIC_TEXT: Record<string, string | undefined> = {
  no_way_to_music: 'aiworkspace.video.noMusicModel', account: 'aiworkspace.video.noMusicAccount', bad_score: 'aiworkspace.video.noMusicScore',
}
const TURN_TEXT: Record<Turn['change'], string> = {
  enter: 'aiworkspace.video.turn.enter', lift: 'aiworkspace.video.turn.lift', open: 'aiworkspace.video.turn.open', soften: 'aiworkspace.video.turn.soften', stop: 'aiworkspace.video.turn.stop', close: 'aiworkspace.video.turn.close',
}

/** What the music does during a shot: where it begins and where it comes from, how it changes, where it makes room for
 * what is heard, how it ends. `time` in the film's milliseconds. */
export interface Cue { text: string; time?: number; file?: string; from?: string }
export function musicIn(story: Story, line: Timeline, shot: string): Cue[] {
  const at = line.shots.find((s) => s.shot === shot)
  if (!at) return []
  return story.tracks.flatMap((track): Cue[] => {
    const plays = track.kind === 'music' ? line.tracks.find((t) => t.track === track.id) : undefined
    if (!plays) return []
    const begins = 'shot' in track.from ? track.from.shot === shot : plays.start_ms >= at.start_ms && plays.start_ms < at.end_ms
    const ends = (line.shots.find((s) => plays.end_ms <= s.end_ms) ?? line.shots.at(-1)) === at
    const quiet = (track.quiet ?? []).filter((q) => q.shot === shot && at.start_ms + q.offset_ms < plays.end_ms)
    return [
      ...(begins ? [{ text: 'aiworkspace.video.musicFrom', time: plays.start_ms, ...(track.file ? { file: track.file.member } : { from: track.score ? 'aiworkspace.video.musicScore' : track.made ? 'aiworkspace.video.musicModel' : 'aiworkspace.video.musicToMake' }) }] : []),
      ...(track.generate?.turns ?? []).filter((x) => x.shot === shot && !(begins && x.change === 'enter')).map((x) => ({ text: TURN_TEXT[x.change] })),
      ...(quiet.length ? [{ text: quiet.some((q) => q.gain_db <= SILENT_DB) ? 'aiworkspace.video.musicSilent' : 'aiworkspace.video.musicQuiet' }] : []),
      ...(ends && track.fade_out_ms > 0 ? [{ text: 'aiworkspace.video.musicFades', time: plays.end_ms - track.fade_out_ms }] : ends && plays.end_ms < line.duration_ms ? [{ text: 'aiworkspace.video.musicEnds', time: plays.end_ms }] : []),
    ]
  })
}
