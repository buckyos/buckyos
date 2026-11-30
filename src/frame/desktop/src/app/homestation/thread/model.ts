import { useCallback } from 'react'
import useSWR from 'swr'
import type { RuleWhen } from '../datamodel/types'
import { useHomeStationStore, useStoreRevalidate } from '../store/context'

/** The wizard's choices as a rule's `when`: empty fields are left out (they don't take part). */
export function whenOf(keywords: string[], excludes: string[], sources: string[], withinDays?: number): RuleWhen {
  return {
    ...(keywords.length ? { keywords_any: keywords } : {}),
    ...(excludes.length ? { exclude_keywords: excludes } : {}),
    ...(sources.length ? { sources } : {}),
    ...(withinDays ? { within_days: withinDays } : {}),
  }
}

export function useThreads() {
  const store = useHomeStationStore()
  // Pages remount on return (the nav stack renders only its top): read again, what changed meanwhile shows.
  const swr = useSWR(['hs-threads', store.id], () => store.listThreads(), { revalidateOnFocus: false, revalidateOnMount: true, dedupingInterval: 0, shouldRetryOnError: false })
  const { mutate } = swr
  useStoreRevalidate(['threads', 'reading'], useCallback(() => void mutate(), [mutate]))
  return swr
}

export function useRecommendedTopics() {
  const store = useHomeStationStore()
  return useSWR(['hs-recommended', store.id], () => store.recommendedTopics(), { revalidateOnFocus: false, shouldRetryOnError: false })
}

const DISMISSED_KEY = 'homestation.threadStarter.dismissed'

export function starterDismissed(owner: string) {
  try {
    return window.localStorage.getItem(`${DISMISSED_KEY}:${owner}`) === '1'
  } catch {
    return false
  }
}

export function dismissStarter(owner: string) {
  try {
    window.localStorage.setItem(`${DISMISSED_KEY}:${owner}`, '1')
  } catch {
    // A private window keeps it for this visit only.
  }
}
