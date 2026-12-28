import { layoutStorageKey, readJson } from '../../models/layout'
import type { FormFactor, LayoutState } from '../../models/ui'
import { SESSION_FORMAT, arrangementOf, layoutModel, type SessionLayout } from './model.ts'

const formFactors: readonly FormFactor[] = ['desktop', 'mobile']

export function legacyLayout(formFactor: FormFactor, user: string): LayoutState | null {
  const stored = readJson<LayoutState>(layoutStorageKey(formFactor, user))
  return stored && Array.isArray(stored.pages) && stored.pages.every((page) => Array.isArray(page?.items)) ? stored : null
}

export function legacyLayoutSeed(user: string): SessionLayout | undefined {
  const seed: Record<string, unknown> = { v: SESSION_FORMAT, reset: 0 }
  for (const formFactor of formFactors) {
    const stored = legacyLayout(formFactor, user)
    if (stored) seed[formFactor] = arrangementOf(stored)
  }
  const layout = layoutModel.read(seed)
  return layout && (layout.desktop?.length || layout.mobile?.length) ? layout : undefined
}
