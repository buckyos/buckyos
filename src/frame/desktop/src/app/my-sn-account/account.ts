import { useSyncExternalStore } from 'react'
import { buckyos, type BuckyApi } from 'buckyos'
import { callControlPanel } from '@buckyos/desktop-shared/controlPanel/call'
import type { SnProviderStatus } from '../../api/aicc_mgr'
import { shellChannel } from '../../api/channel'
import { translateNow } from '../../i18n/translate'
import { desktopUIStore, useDesktopUIStore } from '../../models/DesktopUIDataModel'
import { isMockRuntime } from '../../runtime'

export interface SnAccountStatus {
  account_name: string
  sn: string
  relay: string | null
  balance: { unit: 'cent' | 'credit'; balance: string } | null
  balance_error: 'unavailable' | 'not_ready' | 'unsupported' | null
  provider: SnProviderStatus | null
  upstream: { state: string; base_url?: string | null; message?: string | null } | null
  can_recharge: boolean
  can_manage: boolean
}

type Target = 'recharge' | 'manage'

export function useHasSnAccount() {
  const store = useDesktopUIStore()
  return useSyncExternalStore(store.subscribe, () => store.getSnapshot().apps.some(app => app.id === 'my-sn-account'))
}

export async function readSnAccount(): Promise<SnAccountStatus> {
  if (!isMockRuntime()) return callControlPanel(shellChannel, 'sn.account.status')
  const { mockSnUpstream, MOCK_SN_HOST } = await import('../ai-center/mock/seed')
  const { mockZoneOwner } = await import('../../api/control_panel_mock')
  const { mockSnProviderStatus } = await import('../../api/aicc_mgr')
  const provider = mockSnProviderStatus()
  const upstream = mockSnUpstream()
  return {
    account_name: mockZoneOwner(),
    sn: MOCK_SN_HOST,
    relay: 'relay-1.buckyos.ai',
    balance: upstream.recharge_url ? { unit: 'cent', balance: '1250' } : null,
    balance_error: upstream.recharge_url ? null : 'unsupported',
    provider,
    upstream: provider.state === 'enabled' ? upstream : null,
    can_recharge: !!upstream.recharge_url,
    can_manage: !!upstream.manage_url,
  }
}

async function pageUrl(target: Target) {
  if (!isMockRuntime()) return (await callControlPanel<{ url: string }>(shellChannel, 'sn.account.open', { target })).url
  const { mockSnUpstream } = await import('../ai-center/mock/seed')
  return mockSnUpstream()[`${target}_url`] ?? ''
}

export async function openSnAccount(target: Target) {
  let popup: Window | null = null
  try {
    const bridge = (window as Window & { BuckyApi?: Partial<BuckyApi> }).BuckyApi
    if (typeof bridge?.openExternalUrl !== 'function') {
      popup = window.open('about:blank', '_blank')
      if (!popup) {
        desktopUIStore.setFailure(translateNow('snAccount.popupBlocked'))
        return
      }
      popup.opener = null
    }
    const url = new URL(await pageUrl(target))
    if (url.protocol !== 'https:' || url.username || url.password) throw new Error()
    if (!popup) await buckyos.openExternalUrl(url.href)
    else if (!popup.closed && popup.location.href === 'about:blank') popup.location.replace(url.href)
  } catch {
    popup?.close()
    desktopUIStore.setFailure(translateNow('snAccount.openFailed'))
  }
}
