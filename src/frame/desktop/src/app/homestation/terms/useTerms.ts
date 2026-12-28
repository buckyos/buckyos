/* The publishing agreement gate (L2): browsing is free, publishing needs the user's agreement. */
import { createContext, useContext } from 'react'
import type { TermsAcceptance } from '../datamodel/types'

/** Version of the BuckyOS HomeStation publishing agreement the app presents; raising it asks everyone again (L3). */
export const TERMS_VERSION = 1

export interface TermsGate {
  /** The version the user agreed to; null before they do; undefined where this page can't tell (an anonymous portal visitor). */
  acceptance: TermsAcceptance | null | undefined
  require: () => Promise<boolean>
  /** Agree from the agreement page itself; absent where nobody can agree (no one signed in). */
  accept?: () => Promise<void>
}

export const TermsGateContext = createContext<TermsGate>({ acceptance: undefined, require: () => Promise.resolve(false) })

export function isTermsCurrent(acceptance: TermsAcceptance | null | undefined) {
  return !!acceptance && acceptance.version >= TERMS_VERSION
}

export function useTermsGate() {
  return useContext(TermsGateContext)
}

/** Resolves `true` once the user has agreed (asking first when needed), `false` when they decline. Call before any publication. */
export function useRequireTerms(): () => Promise<boolean> {
  return useContext(TermsGateContext).require
}
