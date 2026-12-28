// Browser audio for "My voice": any recording or file the browser can decode becomes the WAV AICC keeps.
import { encodeWav, mixToMono, VOICE_SAMPLE_RATE } from '../datamodel/voice'

export interface VoiceAudio {
  wav: Uint8Array
  /** Length of what was decoded, before any cut. */
  seconds: number
}

/** Decodes `blob`, resamples it to 24 kHz mono and encodes a 16-bit WAV; `maxSeconds` cuts what is longer. */
export async function toVoiceWav(blob: Blob, maxSeconds?: number): Promise<VoiceAudio> {
  const context = new OfflineAudioContext(1, 1, VOICE_SAMPLE_RATE)
  const decoded = await context.decodeAudioData(await blob.arrayBuffer())
  const channels = Array.from({ length: decoded.numberOfChannels }, (_, index) => decoded.getChannelData(index))
  return { wav: encodeWav(mixToMono(channels, decoded.sampleRate, maxSeconds), decoded.sampleRate), seconds: decoded.duration }
}
