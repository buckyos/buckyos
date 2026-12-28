// `audio.voice.*` through the WebSDK `AiccClient`; the prototype runtime answers from MockVoiceWorld.
import { buckyos } from 'buckyos'
import { isMockRuntime } from '../../../runtime'
import { mockVoiceWorld } from '../mock/voice'
import type { VoiceApi, VoiceCreateRequest } from '../datamodel/voice'

const errorText = (error: unknown) => (error instanceof Error ? error.message : String(error)).replace(/^RPC call (error|failed): /, '')

class RpcVoiceApi implements VoiceApi {
  private async run<T>(work: () => Promise<T>): Promise<T> {
    try {
      return await work()
    } catch (error) {
      throw new Error(errorText(error))
    }
  }

  list() { return this.run(async () => (await buckyos.getAiccClient().audioVoiceList()).voices) }
  create(request: VoiceCreateRequest) { return this.run(() => buckyos.getAiccClient().audioVoiceCreate(request)) }
  async delete(voiceRef: string) { await this.run(() => buckyos.getAiccClient().audioVoiceDelete(voiceRef)) }
}

class MockVoiceApi implements VoiceApi {
  private async run<T>(work: () => T): Promise<T> {
    await new Promise((resolve) => setTimeout(resolve, 80))
    return structuredClone(work())
  }

  list() { return this.run(() => mockVoiceWorld().list()) }
  create(request: VoiceCreateRequest) { return this.run(() => mockVoiceWorld().create(request)) }
  async delete(voiceRef: string) { await this.run(() => mockVoiceWorld().delete(voiceRef)) }
}

let api: VoiceApi | null = null
export const getVoiceApi = (): VoiceApi => (api ??= isMockRuntime() ? new MockVoiceApi() : new RpcVoiceApi())
