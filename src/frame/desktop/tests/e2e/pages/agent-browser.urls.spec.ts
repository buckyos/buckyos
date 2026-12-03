import { readFileSync } from 'node:fs'
import { expect, test } from '@playwright/test'
import { normalizeUrl, rulesMatch, siteOfHost, type MatchRule } from '../../../src/app/agent-browser/site/urls'

/**
 * The address and match rules the App applies to the owner's Spider library (src/app/agent-browser/site/urls.ts) are
 * the rules of the `site` command and of the Agent Service: the shared vectors of
 * doc/opendan/protocol/fixtures/reflow_vectors.json say what they give. The page ids of the vectors are the reflow's,
 * which the App no longer has.
 */

interface Vectors {
  normalize: Array<{ url: string; normalized: string; site: string }>
  invalid: string[]
  match: Array<{ manifest_match: MatchRule[]; url: string; matches: boolean }>
}

const vectors = JSON.parse(readFileSync(new URL('../../../../../../doc/opendan/protocol/fixtures/reflow_vectors.json', import.meta.url), 'utf8')) as Vectors

/** An address the library can have a source for: its normalized URL and site name, or what is wrong with it. */
function addressOf(url: string): { normalized: string; site: string } {
  const address = normalizeUrl(url)
  return { normalized: address.url, site: siteOfHost(address.host) }
}

test('an address gives the normalized URL and the site name the vectors say', () => {
  expect(vectors.normalize.length).toBeGreaterThan(0)
  expect(vectors.normalize.map((vector) => ({ url: vector.url, ...addressOf(vector.url) }))).toEqual(vectors.normalize.map(({ url, normalized, site }) => ({ url, normalized, site })))
})

test('what is not an http(s) address of a host name is refused', () => {
  expect(vectors.invalid.length).toBeGreaterThan(0)
  expect(vectors.invalid.filter((url) => {
    try {
      addressOf(url)
      return true
    } catch {
      return false
    }
  })).toEqual([])
})

test('the match rules of a source cover the addresses the vectors say', () => {
  expect(vectors.match.length).toBeGreaterThan(0)
  expect(vectors.match.map((vector) => rulesMatch(vector.manifest_match, normalizeUrl(vector.url)))).toEqual(vectors.match.map((vector) => vector.matches))
})
