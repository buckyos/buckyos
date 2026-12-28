import { buckyos } from 'buckyos'
import { DesktopApiError, readDesktopState, writeDesktopStateAt } from '../../api/desktop_state'
import { currentZoneHost } from '../../presentation/zone'
import { isMockRuntime } from '../../runtime'
import type { SessionScope, SessionSyncIo } from './sync.ts'

async function signedInAs(scope: SessionScope) {
  let user: string | undefined
  if (isMockRuntime()) {
    const { mockCurrentAccount } = await import('../../api/control_panel_mock')
    user = mockCurrentAccount()?.user_id
  } else {
    user = (await buckyos.getAccountInfo().catch(() => null))?.user_id
  }
  if (user !== scope.user || currentZoneHost() !== scope.zone) throw new DesktopApiError(401, 'another account is signed in')
}

export const desktopSessionIo: SessionSyncIo = {
  read: async (scope, key) => {
    await signedInAs(scope)
    return readDesktopState<unknown>(key, scope.type)
  },
  write: async (scope, key, value, revision) => {
    await signedInAs(scope)
    return writeDesktopStateAt<unknown>(scope.type, key, value, revision)
  },
}
