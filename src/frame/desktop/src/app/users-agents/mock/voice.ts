// The caller's personal voices in the prototype runtime: what AICC answers for `audio.voice.*`, with its refusal of a
// recording that is not a WAV of at most 30 seconds (this mock does not read MP3).
import { VOICE_MAX_SECONDS, wavSeconds, type VoiceCreateRequest, type VoiceInfo } from '../datamodel/voice'

export const MOCK_VOICE_REFUSED = 'reference_audio must be a WAV or MP3 recording of at most 30 seconds'

export class MockVoiceWorld {
  private voices: VoiceInfo[] = [
    { voice_ref: 'voice-7c1e0f3a', exact_model: 'qwen3-tts-12hz-1.7b-base@local', name: 'Reading voice', created_at_ms: Date.now() - 3 * 86_400_000 },
  ]
  private seq = 0

  list(): VoiceInfo[] {
    return [...this.voices].sort((a, b) => b.created_at_ms - a.created_at_ms)
  }

  create(request: VoiceCreateRequest): VoiceInfo {
    if (!request.exact_model.endsWith('@local')) throw new Error(`${request.exact_model} cannot register a personal voice: the Provider instance is not a local inference device`)
    if (!request.reference_text.trim()) throw new Error('reference_text must be the transcript of reference_audio')
    const bytes = Uint8Array.from(atob(request.reference_audio.data_base64), (c) => c.charCodeAt(0))
    const seconds = wavSeconds(bytes)
    if (seconds === null || seconds <= 0 || seconds > VOICE_MAX_SECONDS) throw new Error(MOCK_VOICE_REFUSED)
    const voice: VoiceInfo = { voice_ref: `voice-${(++this.seq).toString(16).padStart(8, '0')}`, exact_model: request.exact_model, created_at_ms: Date.now(), ...(request.name ? { name: request.name } : {}) }
    this.voices.push(voice)
    return voice
  }

  delete(voiceRef: string) {
    if (!this.voices.some((voice) => voice.voice_ref === voiceRef)) throw new Error(`voice ${voiceRef} not found`)
    this.voices = this.voices.filter((voice) => voice.voice_ref !== voiceRef)
  }
}

let world: MockVoiceWorld | null = null
export const mockVoiceWorld = () => (world ??= new MockVoiceWorld())
