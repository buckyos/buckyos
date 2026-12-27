/* Smart video editing (notepads/smart-video-editing-todo.md §3): the data one edit is made of, shared by the Desktop
 * (`@video/`), the Agent's `video_edit` command and the tests. A story is an ordered list of shots, each a stretch of
 * one original (or a generated clip), with how it is joined to the shot before, what happens to its sound, and the
 * music and voice laid over them. Times are whole milliseconds, ranges are [in_ms, out_ms). Pure: no clock, no random,
 * no network. */

/** A file of a directory (`buckyos.dir`) of the Workspace: the member that holds it and the immutable object itself.
 * The object says which bytes; the directory says who may read them. */
export interface FileRef { entity_id: string; member: string; object_id: string }

export type ShotKind = 'footage' | 'generated'
export const JOINS = ['cut', 'dissolve', 'fade_black', 'fade_white', 'wipe_left', 'wipe_right', 'slide_left', 'slide_right'] as const
/** How a shot comes in after the one before it. `dissolve` overlaps the two by `ms`; the fades go through a colour
 * inside the two shots and change no time. On the first shot a fade opens the film. */
export interface Join { type: typeof JOINS[number]; ms: number }
export const CUT: Join = { type: 'cut', ms: 0 }
export const overlaps = (type: Join['type']) => type !== 'cut' && type !== 'fade_black' && type !== 'fade_white'

export const DEFAULT_PHOTO_MS = 3000
export function isPhoto(name: string, mediaType = ''): boolean {
  const type = mediaType.split(';')[0].trim().toLowerCase()
  if (type && type !== 'application/octet-stream' && type !== 'binary/octet-stream') return /^image\/(?:jpe?g|png|webp)$/.test(type)
  return /\.(?:jpe?g|png|webp)$/i.test(name)
}

export const MOTIONS = ['zoom_in', 'zoom_out', 'pan_left', 'pan_right', 'pan_up', 'pan_down'] as const
export type Motion = typeof MOTIONS[number]
export const MAX_CAPTIONS = 16
export const MAX_CAPTION_CHARS = 120
export interface Caption { text: string; start_ms: number; end_ms: number }

export const SOUND_MODES = ['keep', 'under', 'mute'] as const
/** The shot's own sound: kept, kept low under music and voice, or left out. */
export interface Sound { mode: typeof SOUND_MODES[number]; gain_db?: number }

/** What a generated shot is made from (M2). `refs` are the only pieces of footage that may leave for the model. */
export interface GenerateSpec {
  prompt: string
  duration_ms: number
  motion?: string
  /** The shot it bridges (a transition) or stands in for (a missing shot). */
  purpose: 'bridge' | 'missing'
  refs?: { source: string; in_ms: number; out_ms: number; as: 'first_frame' | 'last_frame' | 'clip'; keep_sound?: boolean }[]
  /** What to cut instead when nothing may be generated. */
  instead?: string
}

/** A clip or a track a model made: the file, what was measured of it, and the paid task it came from. For a score,
 * how long the music written in it is. */
export interface Made { file: FileRef; duration_ms: number; model?: string; task_id?: string; key: string; cost?: { amount: number; currency: string } }

export interface Shot {
  id: string
  title: string
  kind: ShotKind
  /** The original, for footage. */
  source?: FileRef
  photo?: true
  motion?: Motion
  captions?: Caption[]
  in_ms: number
  out_ms: number
  /** For the reader: what is seen, and why it is here. */
  text: string
  reason: string
  join: Join
  sound: Sound
  /** What must stay audible in it (a line, footsteps), said to the reader. */
  sound_note?: string
  /** The still shown beside it: a file of the stills directory and the moment of the original it was taken at. */
  still?: { file: FileRef; at_ms: number }
  fit?: 'contain' | 'cover'
  /** The film first shows this here: nothing before it may let it through (no dissolve into it). */
  reveal?: boolean
  generate?: GenerateSpec
  made?: Made
}

/** A point of the film: in a shot, or (only when the person fixed it there) of the whole film. */
export type Anchor = { shot: string; offset_ms: number } | { at_ms: number }

export const TURNS = ['enter', 'lift', 'open', 'soften', 'stop', 'close'] as const
/** What the music does at a moment of the film. */
export interface Turn { shot: string; offset_ms: number; change: typeof TURNS[number] }

/** Music a model is asked for: the words sent, never footage. How long it has to be follows from the time line. */
export interface MusicSpec {
  prompt: string
  instrumental: boolean
  /** `score`: a model writes the notes, the Zone plays them. `audio`: a music model gives the sound. Whichever the Zone
   * has when it is left out, the score first. */
  by?: 'score' | 'audio'
  /** Instruments of the score played by others: `{ strings: 'piano' }`. The notes stay. */
  voices?: Record<string, string>
  turns?: Turn[]
}

/** Where the track steps back for what is heard in the footage; to the end of the shot when no length is given. */
export interface Quiet { shot: string; offset_ms: number; length_ms?: number; gain_db: number }
/** This far down nothing of the track is left. */
export const SILENT_DB = -60

export interface Track {
  id: string
  kind: 'music' | 'voice'
  title?: string
  file?: FileRef
  /** Where the file is entered. */
  in_ms: number
  from: Anchor
  /** Where it stops; the film's end when absent. */
  to?: Anchor
  gain_db: number
  fade_in_ms: number
  fade_out_ms: number
  /** How long the file is, as measured. */
  duration_ms?: number
  quiet?: Quiet[]
  /** The person wants music here: without it the film waits. */
  required?: boolean
  generate?: MusicSpec
  /** The notes, once written: other instruments or a lost sound file are played from them, not written again. */
  score?: Made
  made?: Made
}

/** Something of the Workspace a viewer may go to from a moment of the film (M3). */
export interface EventLink { id: string; shot: string; offset_ms: number; length_ms?: number; target: { entity_id: string; record_id?: string } }

export const SHAPES = ['portrait', 'landscape', 'square'] as const
export type Shape = typeof SHAPES[number]
export interface Output { shape: Shape; height: number; fps: number; fade_out_ms: number }
export const DEFAULT_OUTPUT: Output = { shape: 'portrait', height: 1920, fps: 30, fade_out_ms: 0 }

/** What the person allows. Each is asked separately: understanding by an outside model, making pictures, making music. */
export interface Limits {
  /** Only pictures the person took: no generated shot, no generated transition. */
  footage_only: boolean
  /** Footage never leaves the Zone, to be understood or as a reference. */
  local_only: boolean
  /** A model may compose music. */
  music_generation: boolean
}
export const DEFAULT_LIMITS: Limits = { footage_only: true, local_only: false, music_generation: false }

export interface Story {
  id: string
  title: string
  /** One or two sentences: for whom, what it tells. */
  summary: string
  shots: Shot[]
  tracks: Track[]
  events: EventLink[]
  output: Output
  limits: Limits
}

/** Something wrong with a story, tied to the shot or track it is about. */
export interface Problem { code: string; message: string; shot?: string; track?: string; event?: string; data?: Record<string, unknown> }

export const isMs = (v: unknown): v is number => typeof v === 'number' && Number.isInteger(v) && v >= 0

export function sizeOf(output: Output): { width: number; height: number } {
  const even = (n: number) => Math.round(n / 2) * 2
  const long = output.height
  if (output.shape === 'portrait') return { width: even(long * 9 / 16), height: even(long) }
  if (output.shape === 'square') return { width: even(long), height: even(long) }
  return { width: even(long * 16 / 9), height: even(long) }
}

/** `1:02.5`, `0:08`: a moment as a person reads it. */
export function clock(ms: number): string {
  const tenths = Math.round(ms / 100)
  const s = Math.floor(tenths / 10)
  const rest = tenths % 10
  const two = (n: number) => String(n).padStart(2, '0')
  const head = s >= 3600 ? `${Math.floor(s / 3600)}:${two(Math.floor(s % 3600 / 60))}` : String(Math.floor(s / 60))
  return `${head}:${two(s % 60)}${rest ? `.${rest}` : ''}`
}

/** `1:02.5`, `62.5`, `62500ms` → milliseconds; null when it is none of them. */
export function parseClock(text: string): number | null {
  const t = text.trim()
  const ms = /^(\d+)\s*ms$/.exec(t)
  if (ms) return Number(ms[1])
  const m = /^(?:(?:(\d+):)?(\d{1,3}):)?(\d+)(?:\.(\d{1,3}))?$/.exec(t)
  if (!m) return null
  const seconds = Number(m[1] ?? 0) * 3600 + Number(m[2] ?? 0) * 60 + Number(m[3])
  return seconds * 1000 + Number((m[4] ?? '').padEnd(3, '0') || 0)
}
