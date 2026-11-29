import { BarChart3, Coins, Home, KeyRound, Plug, HardDrive, GitFork, FlaskConical, Layers3, ListChecks, ShieldCheck, Tags } from 'lucide-react'
import { useViewerIsAdmin } from '../../../settings/hooks/use-viewer-is-admin'
import { useMyEffective } from '../../hooks/use-policy-api'

export const navItems = [
  { key: 'home', icon: Home, labelKey: 'aiCenter.nav.home', label: 'Home', adminOnly: false },
  { key: 'providers', icon: Plug, labelKey: 'aiCenter.nav.providers', label: 'Providers', adminOnly: false },
  { key: 'models', icon: HardDrive, labelKey: 'aiCenter.nav.models', label: 'Models', adminOnly: false },
  { key: 'usecases', icon: ListChecks, labelKey: 'aiCenter.nav.usecases', label: 'Usecases', adminOnly: false },
  { key: 'routing-groups', icon: Layers3, labelKey: 'aiCenter.nav.routingGroups', label: 'Routing groups', adminOnly: false },
  { key: 'routing', icon: GitFork, labelKey: 'aiCenter.nav.routingDetails', label: 'Routing details', adminOnly: false },
  { key: 'playground', icon: FlaskConical, labelKey: 'aiCenter.playground.title', label: 'Playground', adminOnly: false },
  { key: 'usage', icon: BarChart3, labelKey: 'aiCenter.nav.usage', label: 'Usage', adminOnly: false },
  { key: 'policies', icon: ShieldCheck, labelKey: 'aiCenter.nav.policies', label: 'Quota policies', adminOnly: false },
  { key: 'prices', icon: Tags, labelKey: 'aiCenter.nav.prices', label: 'Price list', adminOnly: true },
  { key: 'credit', icon: Coins, labelKey: 'aiCenter.nav.credit', label: 'AI Credit', adminOnly: false },
  { key: 'api-tokens', icon: KeyRound, labelKey: 'aiCenter.nav.apiTokens', label: 'API Tokens', adminOnly: false },
] as const

export type AICenterPage = (typeof navItems)[number]['key'] | 'providers/add'

/** Navigation entries the viewer may open (the price list is for administrators; API Tokens for administrators
 * and for users whose policy allows use from outside). */
export function useNavItems() {
  const isAdmin = useViewerIsAdmin() === true
  const providerAccess = useMyEffective()?.provider_access === true
  return navItems.filter((item) => (!item.adminOnly || isAdmin) && (item.key !== 'api-tokens' || isAdmin || providerAccess))
}
