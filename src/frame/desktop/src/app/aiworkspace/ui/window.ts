import { createContext, useCallback, useContext } from 'react'
import { desktopUIStore } from '../../../models/DesktopUIDataModel'

export const TransferWindowContext = createContext<string | undefined>(undefined)
export const WorkspaceRoot = createContext<HTMLElement | null>(null)

export function useWorkspaceRoot(): HTMLElement {
  return useContext(WorkspaceRoot) ?? document.body
}

export function useWorkspaceWindow() {
  return useContext(TransferWindowContext)
}

export function inFront(windowId?: string) {
  return !windowId || desktopUIStore.getWindowLayerModel().topWindow?.id === windowId
}

// Clicking a Desktop window's maximize button leaves focus on its title bar.
export function windowBackground(windowId: string | undefined, target: Element | null) {
  if (target === document.body || target === document.documentElement) return true
  return !!windowId && target?.closest<HTMLElement>('[data-window-id]')?.dataset.windowId === windowId
    && !target.closest('[data-window-content], [role="dialog"]')
}

export function useWorkspaceEvent() {
  const windowId = useWorkspaceWindow()
  const root = useWorkspaceRoot()
  return useCallback((event: Event) => {
    if (!windowId) return true
    if (event.type === 'keydown') return inFront(windowId)
    return event.target instanceof Node && root.contains(event.target)
  }, [root, windowId])
}
