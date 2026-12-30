import { useEffect, useState } from 'react'
import { useI18n } from '../i18n/provider'
import type { AppDefinition } from '../models/ui'
import { headerKind, type HeaderKind } from '@buckyos/desktop-shared/appframe/header'
import { desktopWindowTitleBarHeight } from './windows/geometry'

// Desktop has no status bar: a floating avatar in the top-left corner opens
// a narrow taskbar (dock) on the left, which can be pinned open. The avatar
// fits inside the title-bar row of a maximized window and lands centred in
// the taskbar's top slot.
export const desktopTaskbarWidth = 60
export const desktopAvatarSize = 28
export const desktopAvatarRowHeight = desktopWindowTitleBarHeight
export const desktopAvatarOffset = {
  left: (desktopTaskbarWidth - desktopAvatarSize) / 2,
  top: (desktopAvatarRowHeight - desktopAvatarSize) / 2,
} as const

/** Space the desktop shell takes from the window workspace. */
export function desktopWorkspaceInsets(taskbarPinned: boolean) {
  return { top: 0, left: taskbarPinned ? desktopTaskbarWidth : 0 }
}

/**
 * The phone home keeps a row for the page dots above its bottom (the safe area, or the client's tabs); the wallpaper
 * runs edge to edge under it, as on a phone home screen.
 */
export const mobilePagerRowHeight = 24

export type ConnectionState = 'online' | 'offline'

/** The App's phone title row (`immersive` unless it declares `standard`). */
export function mobileHeaderKind(app?: AppDefinition): HeaderKind {
  return headerKind(app?.manifest.mobileStatusBarMode)
}

export function connectionTone(state: ConnectionState) {
  return state === 'online' ? 'var(--cp-success)' : 'var(--cp-danger)'
}

type TranslateFn = ReturnType<typeof useI18n>['t']

export function sessionLabel(runtimeContainer: string, state: ConnectionState, t: TranslateFn) {
  const runtime = t(`runtime.${runtimeContainer}`, runtimeContainer)
  return state === 'online' ? runtime : `${runtime} · ${t('shell.offline', 'Offline')}`
}

export function useMinuteClock() {
  const [now, setNow] = useState(() => new Date())

  useEffect(() => {
    let timeoutId: number
    function refresh() {
      window.clearTimeout(timeoutId)
      const current = new Date()
      setNow(current)
      timeoutId = window.setTimeout(refresh, 60_000 - (current.getTime() % 60_000))
    }
    function onVisibilityChange() {
      if (document.visibilityState === 'visible') refresh()
    }

    refresh()
    window.addEventListener('focus', refresh)
    document.addEventListener('visibilitychange', onVisibilityChange)
    return () => {
      window.clearTimeout(timeoutId)
      window.removeEventListener('focus', refresh)
      document.removeEventListener('visibilitychange', onVisibilityChange)
    }
  }, [])

  return now
}
