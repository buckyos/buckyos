import { DESKTOP_USE_MOCK } from './desktopMock.ts'
export { DESKTOP_USE_MOCK }

export const isMockRuntime = () => DESKTOP_USE_MOCK

export const waitForMockLatency = async (ms = 80) => {
  if (ms <= 0) {
    return
  }
  await new Promise((resolve) => window.setTimeout(resolve, ms))
}
