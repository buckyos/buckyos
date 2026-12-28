import { OFFICIAL_PUBLISHERS } from '../../../../api/config_feed'

type Translate = (key: string, fallback?: string, variables?: Record<string, string | number>) => string

export const isOfficialPublisher = (did: string) => OFFICIAL_PUBLISHERS.some((official) => official === did)

/** A release date (`iat`, seconds) as YYYY-MM-DD in UTC, as publishers state it. */
export function releaseDate(iat: number): string {
  return iat > 0 ? new Date(iat * 1000).toISOString().slice(0, 10) : '—'
}

/** "openai Model Driver", "openrouter Provider rules", … */
export function metadataItemLabel(t: Translate, kind: string, id: string): string {
  switch (kind) {
    case 'model_driver': return t('aiCenter.configFeed.kind.model_driver', '{{id}} Model Driver', { id })
    case 'provider_rules': return t('aiCenter.configFeed.kind.provider_rules', '{{id}} Provider rules', { id })
    case 'provider_pricing': return t('aiCenter.configFeed.kind.provider_pricing', '{{id}} prices', { id })
    case 'known_provider': return t('aiCenter.configFeed.kind.known_provider', '{{id}} Known Provider', { id })
    case 'logical_tree': return t('aiCenter.configFeed.kind.logical_tree', 'usecase tree ({{id}})', { id })
    default: return `${kind}/${id}`
  }
}

/** Where the default usecase tree came from, for the "Source" line of a default-layer row. */
export function defaultTreeLabel(t: Translate, tree: { kind: string; publisher?: string; iat: number }): string {
  const date = releaseDate(tree.iat)
  if (tree.kind === 'local') return t('aiCenter.usecases.defaultTree.local', 'local override')
  if (tree.kind === 'publisher' && tree.publisher) {
    return isOfficialPublisher(tree.publisher)
      ? t('aiCenter.usecases.defaultTree.official', 'official release {{date}}', { date })
      : t('aiCenter.usecases.defaultTree.publisher', '{{publisher}}, {{date}}', { publisher: tree.publisher, date })
  }
  return t('aiCenter.usecases.defaultTree.preinstalled', 'built in, {{date}}', { date })
}
