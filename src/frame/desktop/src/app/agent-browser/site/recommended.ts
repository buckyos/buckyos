/* The recommended sources (`src/tools/buckyos-agent/site-sources/recommended.json`, Spider–garden split TODO §3.12
 * K15): what a new owner can start reading from with one press. Choosing one asks the Agent to install its sample
 * package as it is (`Preset: <id>` of the add request), without exploring the website. */

export interface RecommendedTopic {
  id: string
  /** By language. */
  title: Record<string, string>
}

export interface RecommendedSource {
  /** The sample package's directory under `site-sources/`, which is also the source's id once added. */
  id: string
  title: string
  lang: string
  needs: string
  topics: string[]
}

export interface Recommended {
  topics: RecommendedTopic[]
  sources: RecommendedSource[]
}

function isRecord(value: unknown): value is Record<string, unknown> {
  return !!value && typeof value === 'object' && !Array.isArray(value)
}

const texts = (value: unknown): string[] => (Array.isArray(value) ? value.filter((item): item is string => typeof item === 'string') : [])

export function parseRecommended(value: unknown): Recommended {
  if (!isRecord(value) || value.schema !== 'buckyos.spider.recommended/1') return { topics: [], sources: [] }
  const topics = (Array.isArray(value.topics) ? value.topics : []).filter(isRecord).filter((topic) => typeof topic.id === 'string').map((topic): RecommendedTopic => ({
    id: topic.id as string,
    title: isRecord(topic.title) ? Object.fromEntries(Object.entries(topic.title).filter((entry): entry is [string, string] => typeof entry[1] === 'string')) : {},
  }))
  const sources = (Array.isArray(value.sources) ? value.sources : []).filter(isRecord).filter((source) => typeof source.id === 'string' && /^[a-z0-9-]+$/.test(source.id)).map((source): RecommendedSource => ({
    id: source.id as string,
    title: typeof source.title === 'string' && source.title ? source.title : source.id as string,
    lang: typeof source.lang === 'string' ? source.lang : '',
    needs: typeof source.needs === 'string' ? source.needs : 'http',
    topics: texts(source.topics),
  }))
  return { topics, sources }
}
