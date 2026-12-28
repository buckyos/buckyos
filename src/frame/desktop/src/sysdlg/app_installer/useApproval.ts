import { useCallback } from 'react'
import { fetchCurrentAccount } from '../../api/account'
import { useSudoByPassword } from '../../components/sudo'
import { useI18n } from '../../i18n/provider'

/**
 * The administrator's sudo password for one approval (I4). The token lives for this approval only: it is not kept,
 * shown or sent anywhere but with the calls it was asked for. Null when the person cancels.
 */
export function useApproval(): (aud: string, name: string) => Promise<string | null> {
  const requestSudo = useSudoByPassword()
  const { t } = useI18n()
  return useCallback(async (aud: string, name: string) => {
    const account = await fetchCurrentAccount().catch(() => null)
    const grant = await requestSudo({
      ...(account?.user_id ? { username: account.user_id } : {}),
      appid: 'control-panel',
      aud,
      title: t('app22.authorize'),
      reason: t('app22.authReason', undefined, { name }),
      confirmLabel: t('app22.authConfirm'),
    })
    return grant?.sessionToken ?? null
  }, [requestSudo, t])
}
