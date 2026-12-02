/**
 * Opens a row's context menu: right click with a mouse, long press with a
 * finger. `consume()` tells the row's click handler that the press already
 * opened the menu, so the tap that ends it does not also navigate.
 */

import { useCallback, useEffect, useMemo, useRef } from 'react'

export interface MenuPoint {
  left: number
  top: number
}

const LONG_PRESS_MS = 500
const TOLERANCE = 10

export function useRowMenu(open?: (point: MenuPoint) => void) {
  const timer = useRef<number | null>(null)
  const fired = useRef(false)
  const origin = useRef({ x: 0, y: 0 })
  const cancel = useCallback(() => {
    if (timer.current !== null) {
      window.clearTimeout(timer.current)
      timer.current = null
    }
  }, [])
  useEffect(() => cancel, [cancel])

  const handlers = useMemo(() => {
    if (!open) return {}
    return {
      onContextMenu: (event: React.MouseEvent) => {
        event.preventDefault()
        event.stopPropagation()
        // A long press also raises `contextmenu` on touch screens; the timer already answered it.
        if (fired.current) return
        cancel()
        open({ left: event.clientX, top: event.clientY })
      },
      onPointerDown: (event: React.PointerEvent) => {
        fired.current = false
        if (event.pointerType === 'mouse') return
        origin.current = { x: event.clientX, y: event.clientY }
        cancel()
        timer.current = window.setTimeout(() => {
          timer.current = null
          fired.current = true
          open({ left: origin.current.x, top: origin.current.y })
        }, LONG_PRESS_MS)
      },
      onPointerMove: (event: React.PointerEvent) => {
        if (timer.current === null) return
        const dx = event.clientX - origin.current.x
        const dy = event.clientY - origin.current.y
        if (dx * dx + dy * dy > TOLERANCE * TOLERANCE) cancel()
      },
      onPointerUp: cancel,
      onPointerCancel: cancel,
    }
  }, [open, cancel])

  const consume = useCallback(() => {
    const was = fired.current
    fired.current = false
    return was
  }, [])

  return { handlers, consume }
}
