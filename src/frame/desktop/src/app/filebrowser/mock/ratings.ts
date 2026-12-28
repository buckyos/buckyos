/**
 * Mock rating source: the signed-in user's own ratings, in memory by path.
 * One photo starts rated. `?fbFail=rating` makes the first change fail;
 * trying again succeeds.
 */

import { mockDelay } from '../data/mockReader'
import { registerRatingSource } from '../data/ratings'
import type { Rating } from '../data/ratings'
import { mockEntryByPath } from './data'

const ratings = new Map<string, Rating>([['/home/Pictures/Trips/Kyoto/kyoto-temple-0412.jpg', 4]])
let failedOnce = false

function failRequested(): boolean {
  try {
    return (new URLSearchParams(window.location.search).get('fbFail') ?? '').split(',').includes('rating')
  } catch {
    return false
  }
}

export function registerMockRatingSource() {
  return registerRatingSource({
    async get(paths) {
      await mockDelay(20, 60)
      const out = new Map<string, Rating | null>()
      for (const path of paths) {
        if (mockEntryByPath(path)) out.set(path, ratings.get(path) ?? null)
      }
      return out
    },
    async set(path, value) {
      await mockDelay(40, 90)
      if (failRequested() && !failedOnce) {
        failedOnce = true
        throw new Error('Mock rating failure (?fbFail=rating) — trying again succeeds')
      }
      if (value === null) ratings.delete(path)
      else ratings.set(path, value)
      return value
    },
  })
}
