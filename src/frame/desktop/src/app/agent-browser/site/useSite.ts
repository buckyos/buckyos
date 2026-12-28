import { useSyncExternalStore } from 'react'
import { useI18n } from '../../../i18n/provider'
import { useAgentBrowserStore } from '../store/context'
import { siteControllerOf, type SiteController, type SiteSnapshot } from './controller'
import { gardensOf } from './data'
import { gardenName } from './services'

export function useSiteController(): SiteController {
  return siteControllerOf(useAgentBrowserStore())
}

/** The part of the reading's state a component shows; it re-renders when that part changes. */
export function useSite<T>(select: (snapshot: SiteSnapshot) => T): T {
  const controller = useSiteController()
  return useSyncExternalStore(controller.subscribe, () => select(controller.getSnapshot()))
}

/** The names of the gardens that read a source, as the owner knows them. */
export function useGardenNames(source: string): string[] {
  const { locale } = useI18n()
  const spider = useSite((snapshot) => snapshot.spider)
  const gardens = useSite((snapshot) => snapshot.gardens)
  if (!spider) return []
  return gardensOf(spider, source).map((id) => {
    const app = gardens?.find((item) => item.id === id)
    return app ? gardenName(app, locale, spider.gardens[id]?.title) : spider.gardens[id]?.title || id
  })
}
