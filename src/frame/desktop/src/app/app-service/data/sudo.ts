import { useCallback, useRef } from 'react'
import { useSudoByPassword, type SudoByPasswordParams, type SudoGrant } from '../../../components/sudo'
import { useI18n } from '../../../i18n/provider'
import { isMockRuntime } from '../../../runtime'
import { getSharedAppServiceStore } from '../hooks/use-app-service-store'
import type { Authorization } from './types'

const SUDO_SECONDS = 10 * 60
/** A grant this close to its end is not used for another call. */
const SPARE_MS = 15_000

/** The prototype's administrator password, as the installer prototype takes it. */
async function mockGrant(params: SudoByPasswordParams): Promise<SudoGrant> {
  await new Promise((resolve) => window.setTimeout(resolve, 200))
  const scope = getSharedAppServiceStore().scope
  if (scope.role !== 'admin' || params.username !== scope.user_id) throw new Error('ADMIN_REQUIRED')
  if (params.password !== 'prototype-admin') throw new Error('INCORRECT_PASSWORD')
  const expiresAtMs = Date.now() + SUDO_SECONDS * 1000
  return { sessionToken: `sudo-${crypto.randomUUID()}`, expiresAtMs, expiresInSeconds: SUDO_SECONDS, username: params.username, appid: params.appid }
}

/**
 * The sudo session for App Service's administrator actions (§3.7, I4): one grant kept in memory for the page and used
 * for each action until it nearly expires. Null when the user cancels.
 */
export function useManagementSudo(): (reason: string, confirmLabel: string) => Promise<Authorization | null> {
  const { t } = useI18n()
  const requestSudo = useSudoByPassword()
  const grant = useRef<SudoGrant | null>(null)
  return useCallback(async (reason, confirmLabel) => {
    const held = grant.current
    if (held && held.expiresAtMs - SPARE_MS > Date.now()) return { sessionToken: isMockRuntime() ? null : held.sessionToken }
    grant.current = await requestSudo({
      appid: 'control-panel',
      expiresInSecs: SUDO_SECONDS,
      title: t('appServiceManage.sudo.title'),
      reason,
      confirmLabel,
      ...(isMockRuntime() ? { username: getSharedAppServiceStore().scope.user_id, requestPassword: mockGrant } : {}),
    }).catch(() => null)
    if (!grant.current) return null
    return { sessionToken: isMockRuntime() ? null : grant.current.sessionToken }
  }, [requestSudo, t])
}
