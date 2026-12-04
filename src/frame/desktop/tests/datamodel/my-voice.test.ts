import { bytesToBase64, clock, encodeWav, isRecordingRefused, mixToMono, nextVoiceName, validVoiceName, wavSeconds } from '../../src/app/users-agents/datamodel/voice.ts'
import { MOCK_VOICE_REFUSED, MockVoiceWorld } from '../../src/app/users-agents/mock/voice.ts'

function assertEquals<T>(actual: T, expected: T, message: string) {
  if (JSON.stringify(actual) !== JSON.stringify(expected)) throw new Error(`${message}: expected ${JSON.stringify(expected)}, got ${JSON.stringify(actual)}`)
}

Deno.test('WAV: 24 kHz mono 16-bit, its length read back from the header', () => {
  const wav = encodeWav(new Float32Array(24_000 * 2), 24_000)
  assertEquals(String.fromCharCode(...wav.subarray(0, 4)), 'RIFF', 'RIFF')
  assertEquals(new DataView(wav.buffer).getUint32(24, true), 24_000, 'sample rate')
  assertEquals(new DataView(wav.buffer).getUint16(22, true), 1, 'mono')
  assertEquals(wavSeconds(wav), 2, 'two seconds')
  assertEquals(wavSeconds(new Uint8Array([1, 2, 3])), null, 'not a WAV')
  const clipped = encodeWav(new Float32Array([2, -2]), 24_000)
  assertEquals([new DataView(clipped.buffer).getInt16(44, true), new DataView(clipped.buffer).getInt16(46, true)], [32767, -32768], 'clipped to 16 bits')
})

Deno.test('mixing to mono averages the channels and cuts at the limit', () => {
  const mono = mixToMono([new Float32Array([1, 1, 1, 1]), new Float32Array([0, 0, 0, 0])], 2, 1.5)
  assertEquals(Array.from(mono), [0.5, 0.5, 0.5], 'averaged, 1.5 s at 2 Hz')
})

Deno.test('names, clock, base64 and the refusal AICC gives', () => {
  assertEquals(nextVoiceName('My voice', [{ voice_ref: 'a', exact_model: 'm@local', name: 'My voice', created_at_ms: 0 }]), 'My voice 2', 'next free name')
  assertEquals([validVoiceName('  '), validVoiceName('x'.repeat(129)), validVoiceName('Me')], [false, false, true], 'name 1–128')
  assertEquals([clock(0), clock(29.9), clock(30)], ['0:00', '0:29', '0:30'], 'clock')
  assertEquals(bytesToBase64(new Uint8Array([104, 105])), 'aGk=', 'base64')
  assertEquals(isRecordingRefused('RPC call error: reference_audio must be a WAV or MP3 recording of at most 30 seconds'), true, 'refusal')
})

Deno.test('mock AICC keeps WAVs up to 30 seconds and refuses longer ones', () => {
  const world = new MockVoiceWorld()
  const before = world.list().length
  const ok = bytesToBase64(encodeWav(new Float32Array(24_000 * 5), 24_000))
  const voice = world.create({ exact_model: 'qwen3-tts-12hz-1.7b-base@local', reference_audio: { kind: 'base64', mime: 'audio/wav', data_base64: ok }, reference_text: 'Hello', name: 'Me' })
  assertEquals(world.list()[0].voice_ref, voice.voice_ref, 'newest first')
  const long = bytesToBase64(encodeWav(new Float32Array(24_000 * 31), 24_000))
  let refused = ''
  try { world.create({ exact_model: 'qwen3-tts-12hz-1.7b-base@local', reference_audio: { kind: 'base64', mime: 'audio/wav', data_base64: long }, reference_text: 'Hello' }) } catch (error) { refused = (error as Error).message }
  assertEquals(refused, MOCK_VOICE_REFUSED, '31 seconds refused')
  world.delete(voice.voice_ref)
  assertEquals(world.list().length, before, 'deleted')
})
