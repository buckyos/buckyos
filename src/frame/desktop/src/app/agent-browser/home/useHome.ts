import { useSyncExternalStore } from 'react'
import { useAgentBrowserStore } from '../store/context'
import { homeControllerOf, type HomeController, type HomeSnapshot } from './controller'

export function useHomeController(): HomeController {
  return homeControllerOf(useAgentBrowserStore())
}

/** The part of home's state a component shows; it re-renders when that part changes. */
export function useHome<T>(select: (snapshot: HomeSnapshot) => T): T {
  const controller = useHomeController()
  return useSyncExternalStore(controller.subscribe, () => select(controller.getSnapshot()))
}
