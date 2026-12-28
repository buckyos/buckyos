import { createElement, lazy, type ComponentType } from 'react'

export type RenewableComponent<P> = ComponentType<P> & { renew: () => void }

/** `lazy` whose module can be asked for again after it did not load: React keeps the first rejection for good. */
export function renewableLazy<P extends object>(load: () => Promise<{ default: ComponentType<P> }>): RenewableComponent<P> {
  let failed = false
  const create = () => lazy<ComponentType<P>>(() => load().catch((error: unknown) => {
    failed = true
    throw error
  }))
  let Loaded: ComponentType<P> = create()
  return Object.assign((props: P) => createElement(Loaded, props), {
    renew: () => {
      if (!failed) return
      failed = false
      Loaded = create()
    },
  })
}
