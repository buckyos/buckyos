import { useEffect, useState } from 'react'

/**
 * How much of the bottom of the screen the page cannot paint. An iOS 26 Home Screen web app (status bar
 * `black-translucent`, `viewport-fit=cover`) lays the page out from the top edge in a viewport as tall as the screen
 * less the status bar (812 of 874 pt on an iPhone 17), so `position: fixed; inset: 0` ends that far above the bottom and
 * the strip below shows only the document's background; the home indicator lies in it. 0 in a browser tab and wherever
 * the viewport is the whole screen.
 */
export function viewportGap(): number {
  const standalone = (navigator as Navigator & { standalone?: boolean }).standalone === true
    || window.matchMedia?.('(display-mode: standalone)').matches
  if (!standalone || !document.body) return 0
  const probe = document.createElement('div')
  probe.style.cssText = 'position:absolute;top:0;left:0;width:0;height:100lvh;visibility:hidden;pointer-events:none'
  document.body.appendChild(probe)
  const screenHeight = probe.getBoundingClientRect().height
  probe.remove()
  return Math.max(0, Math.round(screenHeight - window.innerHeight))
}

/**
 * Reads env(safe-area-inset-*) values for immersive fullscreen on mobile. The bottom one counts only what lies inside
 * the viewport (`viewportGap`); with a gap, `--sab` on the document says the same to CSS.
 */
export function useSafeAreaInsets() {
  const [insets, setInsets] = useState({ top: 0, bottom: 0, left: 0, right: 0 })

  useEffect(() => {
    const probe = document.createElement('div')
    probe.style.cssText =
      'position:fixed;top:0;left:0;right:0;bottom:0;' +
      'padding-top:env(safe-area-inset-top,0px);' +
      'padding-bottom:env(safe-area-inset-bottom,0px);' +
      'padding-left:env(safe-area-inset-left,0px);' +
      'padding-right:env(safe-area-inset-right,0px);' +
      'pointer-events:none;visibility:hidden;z-index:-9999;'
    document.body.appendChild(probe)

    const update = () => {
      const cs = getComputedStyle(probe)
      const top = parseFloat(cs.paddingTop) || 0
      const gap = viewportGap()
      const bottom = Math.max(0, (parseFloat(cs.paddingBottom) || 0) - gap)
      const left = parseFloat(cs.paddingLeft) || 0
      const right = parseFloat(cs.paddingRight) || 0
      if (gap) document.documentElement.style.setProperty('--sab', `${bottom}px`)
      else document.documentElement.style.removeProperty('--sab')
      setInsets((prev) => {
        if (prev.top === top && prev.bottom === bottom && prev.left === left && prev.right === right) {
          return prev
        }
        return { top, bottom, left, right }
      })
    }

    update()
    window.addEventListener('resize', update)
    window.addEventListener('orientationchange', update)
    // iOS changes the bottom inset as Safari's floating toolbar shows and hides, without a window resize.
    window.visualViewport?.addEventListener('resize', update)

    return () => {
      window.removeEventListener('resize', update)
      window.removeEventListener('orientationchange', update)
      window.visualViewport?.removeEventListener('resize', update)
      document.body.removeChild(probe)
    }
  }, [])

  return insets
}
