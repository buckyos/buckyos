import { useI18n } from '../../i18n/provider'
import type { WireAppDoc, WireBucketDecl, WireServiceSetting } from './wire'

type Tips = NonNullable<WireAppDoc['service_config_tips']>

/** Who reaches a service from outside, in the terms the gateway enforces: `allow_guest` is the only switch of a web route. */
export function useServiceReach() {
  const { t } = useI18n()
  return (setting: WireServiceSetting): string => {
    if (!setting.enabled || !setting.expose) return t('appInstaller.app.serviceOff', 'off')
    const { route, allow_guest: guest } = setting.expose
    if (route.type === 'port') return t('appInstaller.access.port', 'Port {{port}} of your Zone leads to it', { port: route.expose_port })
    return guest
      ? t('appInstaller.access.anyone', 'Anyone who has its address can open it, without signing in')
      : t('appInstaller.access.signIn', 'People sign in to your Zone to open it')
  }
}

const BUCKET_TEXT: Record<string, [string, string]> = {
  documents: ['appInstaller.buckets.documents', 'Your documents. They show in Files, in the Apps folder, and stay when the App is removed'],
  collected: ['appInstaller.buckets.collected', 'What you collect. It shows in Files, in the Collected folder, and stays when the App is removed'],
  app_data: ['appInstaller.buckets.appData', 'The App’s own data, not shown in Files'],
  ambient: ['appInstaller.buckets.ambient', 'Copies of related content, not shown in Files'],
  temp: ['appInstaller.buckets.temp', 'Temporary files, cleaned up by themselves'],
  cache: ['appInstaller.buckets.cache', 'Cache, cleaned up by itself'],
}

/** What the App keeps in storage of its own: no permission on the user's files comes with it. */
export function useBucketTexts(tips: Tips): string[] {
  const { t } = useI18n()
  const text = ({ data_policy: policy, scope }: WireBucketDecl) => {
    const [key, fallback] = BUCKET_TEXT[policy] ?? [policy, policy]
    return scope === 'zone' ? `${t(key, fallback)} · ${t('appInstaller.buckets.zone', 'shared by everyone in the Zone')}` : t(key, fallback)
  }
  return [...new Set(Object.values(tips.buckets ?? {}).map(text))]
}
