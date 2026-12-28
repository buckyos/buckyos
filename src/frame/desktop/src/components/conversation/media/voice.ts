import { formatVoiceDuration, VOICE_WAVEFORM_MAX, VOICE_WAVEFORM_SAMPLES } from '../model/msgobj'

export { formatVoiceDuration }

/** Longest voice note; recording stops and sends when it is reached. */
export const VOICE_MAX_MS = 5 * 60_000

/**
 * Levels sampled while recording, folded into `samples` buckets (the loudest
 * of each) and scaled to 0–`VOICE_WAVEFORM_MAX` against the loudest bucket,
 * so a quiet clip still draws a readable waveform.
 */
export function compressWaveform(levels: readonly number[], samples = VOICE_WAVEFORM_SAMPLES): number[] {
  if (levels.length === 0) return []
  const count = Math.min(samples, levels.length)
  const buckets = Array.from({ length: count }, (_, index) => {
    const start = Math.floor((index * levels.length) / count)
    const end = Math.max(start + 1, Math.floor(((index + 1) * levels.length) / count))
    return Math.max(...levels.slice(start, end).map(level => (Number.isFinite(level) ? Math.max(0, level) : 0)))
  })
  const peak = Math.max(...buckets)
  return buckets.map(level => (peak > 0 ? Math.round((level / peak) * VOICE_WAVEFORM_MAX) : 0))
}

/** `waveform` stretched or squeezed to `bars` levels for drawing; a missing waveform is a flat line. */
export function resampleWaveform(waveform: readonly number[], bars: number): number[] {
  if (waveform.length === 0) return Array.from({ length: bars }, () => 0)
  return Array.from({ length: bars }, (_, index) => {
    const start = Math.floor((index * waveform.length) / bars)
    const end = Math.max(start + 1, Math.floor(((index + 1) * waveform.length) / bars))
    return Math.max(...waveform.slice(start, end))
  })
}

/** Bars a voice bubble draws: longer clips get a wider waveform, as in Telegram. */
export function voiceBarCount(durationMs: number): number {
  return Math.round(Math.min(48, Math.max(24, 24 + (durationMs / 1000 - 2) * 0.9)))
}

/** The recording timer: `m:ss,t` with tenths of a second. */
export function formatRecordingTime(ms: number): string {
  return `${formatVoiceDuration(ms)},${Math.floor((Math.max(0, ms) % 1000) / 100)}`
}

const RECORDER_TYPES: ReadonlyArray<readonly [mimeType: string, extension: string]> = [
  ['audio/webm;codecs=opus', 'webm'],
  ['audio/ogg;codecs=opus', 'ogg'],
  ['audio/mp4;codecs=mp4a.40.2', 'm4a'],
  ['audio/mp4', 'm4a'],
  ['audio/webm', 'webm'],
]

/** The first recording format the browser supports (Opus where it can), with its file extension. */
export function pickRecorderType(isTypeSupported: (type: string) => boolean): { mimeType: string; extension: string } | null {
  const match = RECORDER_TYPES.find(([type]) => isTypeSupported(type))
  return match ? { mimeType: match[0], extension: match[1] } : null
}

/** File name of a voice note recorded at `at`, e.g. `voice-20261019-153012.webm`. */
export function voiceFileName(at: Date, extension: string): string {
  const pad = (value: number) => String(value).padStart(2, '0')
  return `voice-${at.getFullYear()}${pad(at.getMonth() + 1)}${pad(at.getDate())}-${pad(at.getHours())}${pad(at.getMinutes())}${pad(at.getSeconds())}.${extension}`
}

interface EbmlElement { id: number; dataStart: number; size: number | null; dataEnd: number; sizeStart: number }

function vintLength(first: number): number {
  for (let length = 1; length <= 8; length++) if (first & (0x80 >> (length - 1))) return length
  return 0
}

function ebmlElement(bytes: Uint8Array, at: number): EbmlElement | null {
  const idLength = at < bytes.length ? vintLength(bytes[at]) : 0
  if (idLength === 0 || idLength > 4 || at + idLength >= bytes.length) return null
  let id = 0
  for (let index = 0; index < idLength; index++) id = id * 256 + bytes[at + index]
  const sizeStart = at + idLength
  const sizeLength = vintLength(bytes[sizeStart])
  if (sizeLength === 0 || sizeStart + sizeLength > bytes.length) return null
  const mask = 0xff >> sizeLength
  let size = bytes[sizeStart] & mask
  let unknown = size === mask
  for (let index = 1; index < sizeLength; index++) {
    size = size * 256 + bytes[sizeStart + index]
    unknown &&= bytes[sizeStart + index] === 0xff
  }
  const dataStart = sizeStart + sizeLength
  return { id, sizeStart, dataStart, size: unknown ? null : size, dataEnd: unknown ? bytes.length : dataStart + size }
}

function ebmlSize(value: number): Uint8Array<ArrayBuffer> {
  let length = 1
  while (value >= 2 ** (7 * length) - 1) length++
  const out = new Uint8Array(length)
  for (let index = length - 1, rest = value; index >= 0; index--, rest = Math.floor(rest / 256)) out[index] = rest % 256
  out[0] |= 0x80 >> (length - 1)
  return out
}

/**
 * A WebM recording with its duration written into the Segment Info, which
 * MediaRecorder leaves out (speech recognition refuses such a file). Anything
 * else, or a file that already has one, comes back as it is.
 */
export function withWebmDuration(bytes: Uint8Array<ArrayBuffer>, durationMs: number): Uint8Array<ArrayBuffer> {
  const header = ebmlElement(bytes, 0)
  if (header?.id !== 0x1a45dfa3 || header.size === null) return bytes
  const segment = ebmlElement(bytes, header.dataEnd)
  if (segment?.id !== 0x18538067 || segment.size !== null) return bytes
  const info = ebmlElement(bytes, segment.dataStart)
  if (info?.id !== 0x1549a966 || info.size === null || info.dataEnd > bytes.length) return bytes
  let scale = 1_000_000
  for (let at = info.dataStart; at < info.dataEnd;) {
    const child = ebmlElement(bytes, at)
    if (!child || child.size === null || child.dataEnd > info.dataEnd || child.id === 0x4489) return bytes
    if (child.id === 0x2ad7b1) scale = bytes.subarray(child.dataStart, child.dataEnd).reduce((value, byte) => value * 256 + byte, 0)
    at = child.dataEnd
  }
  if (scale <= 0 || !(durationMs > 0)) return bytes
  const duration = new Uint8Array(11)
  duration.set([0x44, 0x89, 0x88])
  new DataView(duration.buffer).setFloat64(3, (durationMs * 1_000_000) / scale)
  const parts = [bytes.subarray(0, info.sizeStart), ebmlSize(info.size + duration.length), bytes.subarray(info.dataStart, info.dataEnd), duration, bytes.subarray(info.dataEnd)]
  const out = new Uint8Array(parts.reduce((total, part) => total + part.length, 0))
  parts.reduce((at, part) => (out.set(part, at), at + part.length), 0)
  return out
}

export const VOICE_RATES = [1, 1.5, 2] as const

/** Recording needs MediaRecorder and microphone access (secure contexts only). */
export function voiceRecordingSupported(): boolean {
  return typeof window !== 'undefined' && window.isSecureContext && typeof window.MediaRecorder === 'function' && typeof navigator.mediaDevices?.getUserMedia === 'function'
}
