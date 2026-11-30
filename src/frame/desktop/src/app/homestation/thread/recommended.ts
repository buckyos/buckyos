import type { RecommendedTopic, ThreadDraftSource } from '../datamodel/types'

/** A value of the recommended list that may come per language (K15): the UI's language, its base, English, then any. */
export function localized<T>(value: T | Record<string, T>, locale: string, fallback: T): T {
  if (typeof value === 'string' || Array.isArray(value)) return value as T
  const map = value as Record<string, T>
  return map[locale] ?? map[locale.split('-')[0]] ?? map.en ?? Object.values(map)[0] ?? fallback
}

export function topicTitle(topic: RecommendedTopic, locale: string) {
  return localized(topic.title, locale, topic.id)
}

export function topicSources(topic: RecommendedTopic): ThreadDraftSource[] {
  return topic.sources.map(source => (typeof source === 'string' ? { id: source, title: source, from: 'spider' } : { ...source, from: 'spider' }))
}
