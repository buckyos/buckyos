/* ── The browser's own bar colour (`<meta name="theme-color">`) ──
 *
 * iOS Safari paints its status bar with it and Android Chrome its toolbar. It follows the ground at the top of the
 * page: the page background for the home screen and an immersive App, the title row's ground for a standard one, in
 * the theme the user chose here (not the system's). index.html's two static values only cover the first paint.
 */

import { useEffect } from 'react'

export type ThemeColorToken = '--cp-bg' | '--cp-surface-2-opaque'

export function useThemeColor(token: ThemeColorToken | null) {
  useEffect(() => {
    if (!token) return
    const root = document.documentElement
    const apply = () => {
      const color = getComputedStyle(root).getPropertyValue(token).trim()
      if (!color) return
      document.querySelectorAll('meta[name="theme-color"][media]').forEach((meta) => meta.remove())
      let meta = document.querySelector<HTMLMetaElement>('meta[name="theme-color"]')
      if (!meta) {
        meta = document.createElement('meta')
        meta.name = 'theme-color'
        document.head.appendChild(meta)
      }
      if (meta.content !== color) meta.content = color
    }
    apply()
    // The theme lands on the root element after this effect (the provider's own effect runs later).
    const observer = new MutationObserver(apply)
    observer.observe(root, { attributes: true, attributeFilter: ['data-theme', 'class'] })
    const frame = requestAnimationFrame(apply)
    return () => {
      observer.disconnect()
      cancelAnimationFrame(frame)
    }
  }, [token])
}
