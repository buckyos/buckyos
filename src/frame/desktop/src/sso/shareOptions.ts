import type { CurrentIdentity, SsoPublicConfig } from 'buckyos'
import {
  parseEntryService,
  type ResourceShareDescription,
  type ShareChoice,
  type ShareIdentities,
  type ShareSource,
} from '../api/sso'

export function shareMethods(share: ResourceShareDescription, identities: ShareIdentities, config: SsoPublicConfig) {
  const { methods, audience, target } = share
  const required = identities.required_source
  const providers = methods.oauth
    ? (config.oauth_sources ?? []).filter(provider => !required || provider.id === required)
    : []
  const service = audience.kind === 'open' && target.kind === 'system' ? parseEntryService(target.service_id) : null
  return {
    recipient: audience.kind === 'directed' ? audience.did : undefined,
    providers,
    password: !required && (methods.password || methods.self_register),
    did: !required && methods.did_login && config.did_login_enabled,
    register: methods.self_register && config.self_register_enabled ? service : null,
    guest: methods.guest && service === 'aiworkspace',
  }
}

export function shareChoices(methods: ReturnType<typeof shareMethods>, ids: ShareIdentities, identity: CurrentIdentity) {
  const choices: ShareChoice[] = []
  if (identity.kind === 'external' || ids.mismatches?.includes('session')) return choices

  function offer(source: ShareSource, enabled: boolean) {
    const did = ids[source]
    if (!enabled || !did || ids.mismatches?.includes(source)) return
    if (choices.some(choice => choice.did === did)) return
    choices.push({ source, did })
  }

  const oauth = methods.providers.length > 0
  if (identity.kind === 'account') {
    if (methods.recipient && ids.session !== methods.recipient) {
      offer('session', ids.required_source ? oauth : methods.did)
    } else if (identity.auth_method === 'oauth') {
      offer('session', methods.providers.some(p => p.id === identity.oauth_source_id))
    } else if (identity.auth_method === 'did_federation') {
      offer('session', methods.did)
    } else {
      offer('session', identity.auth_method !== 'cross_zone_assertion' && methods.password)
    }
  }
  offer('native', methods.did)
  offer('oauth', oauth)
  return choices
}
