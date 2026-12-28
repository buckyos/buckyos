import type { DesktopPayload, FormFactor, MockScenario } from '../models/ui'
import { buildDesktopPayload } from '../models/desktopDefaults'
import { waitForMockLatency } from '../runtime'
import { contentFixtureApps, contentFixtureEnabled } from './content'

export { contentFixtureEnabled, mockContentRegistry } from './content'

interface ProviderArgs {
  formFactor: FormFactor
  scenario: MockScenario
}

export async function fetchDesktopPayload({
  formFactor,
  scenario,
}: ProviderArgs): Promise<DesktopPayload> {
  await waitForMockLatency(scenario === 'normal' ? 360 : 420)

  if (scenario === 'error') {
    throw new Error('mock.provider.desktop_unavailable')
  }

  const payload = structuredClone(buildDesktopPayload(formFactor))
  if (contentFixtureEnabled()) payload.apps.push(...contentFixtureApps(payload.apps.find(app => app.id === 'files')!))
  return payload
}
