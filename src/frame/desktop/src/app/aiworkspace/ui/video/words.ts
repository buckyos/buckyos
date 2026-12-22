/* The words for what the tables hold as codes. Written out: a text key is never put together from pieces. */

import type { Shot } from '@video/model.ts'
import type { JobKind, JobState, Role } from '@video/studio.ts'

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
}
export const SOUND_TEXT: Record<Shot['sound']['mode'], string> = { keep: 'aiworkspace.video.sound.keep', under: 'aiworkspace.video.sound.under', mute: 'aiworkspace.video.sound.mute' }
/** What a person can do something about; the rest is `problem.other` with the message of the check. */
export const PROBLEM_TEXT: Record<string, string | undefined> = {
  beyond_source: 'aiworkspace.video.problem.beyond_source', join_too_long: 'aiworkspace.video.problem.join_too_long', reveals_early: 'aiworkspace.video.problem.reveals_early',
  footage_only: 'aiworkspace.video.problem.footage_only', not_made: 'aiworkspace.video.problem.not_made', anchor_missing: 'aiworkspace.video.problem.anchor', anchor_outside: 'aiworkspace.video.problem.anchor',
  track_short: 'aiworkspace.video.problem.track_short', music_not_allowed: 'aiworkspace.video.problem.music_not_allowed', no_shots: 'aiworkspace.video.problem.no_shots',
}
