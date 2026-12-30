/* Trusted package publishers (PIKG round 2, Rule B): the `pikg` domain of the publisher trust table in
 * Settings › Configuration subscription, and why the installer dialog calls a signature trusted. */

const messages: Record<string, [string, string]> = {
  'settings.configFeed.knownDomains': ['Known domains', '已知领域'],
  'settings.configFeed.knownDomain.any': ['every domain without its own value', '没有单独设置的所有领域'],
  'settings.configFeed.knownDomain.aicc': ['AI Center model and provider configuration', 'AI 中心的模型与 Provider 配置'],
  'settings.configFeed.knownDomain.pikg': ['package signatures: above 0 (for pikg, or for * when pikg is not listed) makes packages signed with these keys “Trusted signature” in the installer; below 0 means never', '软件包签名：信用大于 0（看 pikg，没有单独设置 pikg 时看 *）时，用这里的公钥签名的软件包在安装时是“可信签名”；小于 0 表示从不信任'],
  'settings.configFeed.addKnownDomain': ['Add {{domain}}', '添加 {{domain}}'],
  'settings.configFeed.packagesTrusted': ['Trusted package signer', '可信的软件包签名人'],
  'settings.configFeed.packagesHint': ['The same table decides whose package signatures are trusted: the domain pikg.', '同一张表也决定信任谁签名的软件包：领域 pikg。'],
  'settings.configFeed.packagePublishers': ['Trusted package publishers (pikg)', '可信的软件包发布者（pikg）'],
  'appInstaller.trustedBy': ['Trusted because', '可信的依据'],
  'appInstaller.trustedBy.publisher_table': ['Publisher trust table of this Zone', '本 Zone 的发布者信任表'],
  'appInstaller.trustedBy.origin.default': ['built in', '系统内置'],
  'appInstaller.trustedBy.origin.system': ['added by an administrator', '管理员添加'],
  'appInstaller.trustedBy.tableDetail': ['Key {{kid}} · trust {{trust}} for {{domain}}', '公钥 {{kid}} · {{domain}}的信用 {{trust}}'],
  'appInstaller.trustedBy.domain.pikg': ['packages', '软件包'],
  'appInstaller.trustedBy.domain.any': ['all domains', '所有领域'],
  'appInstaller.trustedBy.manage': ['Administrators manage it in Settings › Network & Security › Configuration subscription.', '管理员在“设置 › 网络与安全 › 配置订阅”里管理。'],
  'appInstaller.trustedBy.resolution': ['Published identity', '公开发布的身份'],
  'appInstaller.trustedBy.resolutionDetail': ['{{publisher}} resolves with authoritative evidence.', '{{publisher}} 的解析有权威证据。'],
}

export const pikgPublishersEn = Object.fromEntries(Object.entries(messages).map(([key, value]) => [key, value[0]]))
export const pikgPublishersZh = Object.fromEntries(Object.entries(messages).map(([key, value]) => [key, value[1]]))
