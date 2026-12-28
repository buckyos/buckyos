// "My voice" (local-model-phase2-todo §4.12.4): the caller's personal voices kept by AICC (`audio.voice.list`,
// `audio.voice.create`, `audio.voice.delete` through the WebSDK `AiccClient`; the request and result types mirror
// `buckyos_api::aicc_client`), and the pure helpers the page uses. AICC keeps a recording of at most 30 seconds, WAV or
// MP3; the page always sends a 24 kHz mono 16-bit WAV. There is no rename and no consent field in the API.

export interface VoiceInfo {
  voice_ref: string
  /** `<model>@local`: the local TTS model the voice was registered on. */
  exact_model: string
  name?: string
  created_at_ms: number
}

export interface VoiceCreateRequest {
  exact_model: string
  reference_audio: { kind: 'base64'; mime: string; data_base64: string }
  /** Word-for-word transcript of the recording. */
  reference_text: string
  name?: string
}

export interface VoiceApi {
  list(): Promise<VoiceInfo[]>
  create(request: VoiceCreateRequest): Promise<VoiceInfo>
  delete(voiceRef: string): Promise<void>
}

export const VOICE_MAX_SECONDS = 30
export const VOICE_SAMPLE_RATE = 24_000
export const VOICE_NAME_MAX = 128
export const VOICE_TEXT_MAX = 2000

/** A 16-bit PCM WAV of mono samples in [-1, 1]. */
export function encodeWav(samples: Float32Array, sampleRate: number): Uint8Array {
  const bytes = new Uint8Array(44 + samples.length * 2)
  const view = new DataView(bytes.buffer)
  const text = (offset: number, value: string) => { for (let i = 0; i < value.length; i += 1) bytes[offset + i] = value.charCodeAt(i) }
  text(0, 'RIFF')
  view.setUint32(4, 36 + samples.length * 2, true)
  text(8, 'WAVE')
  text(12, 'fmt ')
  view.setUint32(16, 16, true)
  view.setUint16(20, 1, true)
  view.setUint16(22, 1, true)
  view.setUint32(24, sampleRate, true)
  view.setUint32(28, sampleRate * 2, true)
  view.setUint16(32, 2, true)
  view.setUint16(34, 16, true)
  text(36, 'data')
  view.setUint32(40, samples.length * 2, true)
  for (let i = 0; i < samples.length; i += 1) {
    const value = Math.max(-1, Math.min(1, samples[i]))
    view.setInt16(44 + i * 2, value < 0 ? value * 0x8000 : value * 0x7fff, true)
  }
  return bytes
}

/** Seconds of a PCM WAV from its `fmt ` and `data` chunks; null when it is not one. */
export function wavSeconds(bytes: Uint8Array): number | null {
  const view = new DataView(bytes.buffer, bytes.byteOffset, bytes.byteLength)
  const text = (offset: number) => String.fromCharCode(...bytes.subarray(offset, offset + 4))
  if (bytes.length < 12 || text(0) !== 'RIFF' || text(8) !== 'WAVE') return null
  let byteRate = 0
  for (let offset = 12; offset + 8 <= bytes.length;) {
    const id = text(offset)
    const size = view.getUint32(offset + 4, true)
    if (id === 'fmt ' && offset + 16 <= bytes.length) byteRate = view.getUint32(offset + 16, true)
    if (id === 'data') return byteRate > 0 ? Math.min(size, bytes.length - offset - 8) / byteRate : null
    offset += 8 + size + (size % 2)
  }
  return null
}

/** Mono samples from channels (their average), cut to `maxSeconds` at `sampleRate`. */
export function mixToMono(channels: readonly Float32Array[], sampleRate: number, maxSeconds = Infinity): Float32Array {
  const length = Math.min(channels[0]?.length ?? 0, Number.isFinite(maxSeconds) ? Math.floor(maxSeconds * sampleRate) : Infinity)
  const out = new Float32Array(length)
  for (const channel of channels) for (let i = 0; i < length; i += 1) out[i] += channel[i] / channels.length
  return out
}

export function bytesToBase64(bytes: Uint8Array): string {
  let binary = ''
  for (let i = 0; i < bytes.length; i += 0x8000) binary += String.fromCharCode(...bytes.subarray(i, i + 0x8000))
  return btoa(binary)
}

/** `0:12` */
export function clock(seconds: number): string {
  const whole = Math.max(0, Math.floor(seconds))
  return `${Math.floor(whole / 60)}:${String(whole % 60).padStart(2, '0')}`
}

/** AICC refused the recording (not WAV/MP3, longer than 30 seconds, empty): its message ends this way. */
export const isRecordingRefused = (message: string) => /at most 30 seconds/i.test(message)

/** The name the create form starts with: "My voice", then "My voice 2", … while the name is taken. */
export function nextVoiceName(base: string, voices: readonly VoiceInfo[]): string {
  const taken = new Set(voices.map((voice) => voice.name?.trim()).filter(Boolean))
  if (!taken.has(base)) return base
  for (let n = 2; ; n += 1) if (!taken.has(`${base} ${n}`)) return `${base} ${n}`
}

export const validVoiceName = (name: string) => {
  const trimmed = name.trim()
  return trimmed.length > 0 && [...trimmed].length <= VOICE_NAME_MAX
}
