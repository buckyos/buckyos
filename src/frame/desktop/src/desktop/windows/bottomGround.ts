import { useEffect, useState, type RefObject } from 'react'
import { viewportGap } from '../safeArea'

/** A computed background colour that hides what is behind it (`rgb()`, `rgba()` or `color(srgb …)` with its alpha). */
function opaque(colour: string): boolean {
  if (!colour || colour === 'transparent') return false
  const slash = colour.match(/\/\s*([\d.]+)(%?)\s*\)$/)
  if (slash) return (slash[2] ? Number(slash[1]) / 100 : Number(slash[1])) >= 0.95
  const rgba = colour.match(/^rgba\((?:[^,]+,){3}\s*([\d.]+)\s*\)$/)
  if (rgba) return Number(rgba[1]) >= 0.95
  return true
}

const SAMPLE_DELAY_MS = 150

/**
 * The colour the App in a phone window shows at its bottom edge: the first opaque background under the point just
 * above the strip the window keeps clear at its bottom (`inset`), from the element there up to the window. Null when
 * nothing in the window has one there.
 *
 * The window paints that strip in it, and so do the document's and the body's backgrounds while a part of the screen's
 * bottom lies outside the viewport (`viewportGap`, an iOS Home Screen web app), where nothing else can paint: the App
 * seems to run to the bottom edge instead of ending above a band of another colour. It is taken again whenever the
 * window's content changes (another page, a viewer over it) and when the viewport does.
 */
export function useBottomGround(windowRef: RefObject<HTMLElement | null>, inset: number, hidden = false): string | null {
  const [ground, setGround] = useState<string | null>(null)

  useEffect(() => {
    const element = windowRef.current
    if (!element || hidden) return
    let timer = 0
    const sample = () => {
      timer = 0
      const rect = element.getBoundingClientRect()
      // At the left edge: clear of a centred floating tab bar or toast.
      let node = document.elementFromPoint(rect.left + 2, rect.bottom - inset - 1)
      let found: string | null = null
      while (node && node !== element && element.contains(node)) {
        const colour = getComputedStyle(node).backgroundColor
        if (opaque(colour)) {
          found = colour
          break
        }
        node = node.parentElement
      }
      setGround(found)
    }
    const schedule = () => {
      if (!timer) timer = window.setTimeout(sample, SAMPLE_DELAY_MS)
    }
    sample()
    const observer = new MutationObserver(schedule)
    observer.observe(element, { subtree: true, childList: true, attributes: true, attributeFilter: ['class', 'style', 'data-presentation'] })
    window.addEventListener('resize', schedule)
    return () => {
      window.clearTimeout(timer)
      observer.disconnect()
      window.removeEventListener('resize', schedule)
    }
  }, [inset, windowRef, hidden])

  // Below the viewport only the document's background shows: iOS takes it from the body (a moment later), not the root.
  useEffect(() => {
    if (hidden || !ground || !viewportGap()) return
    const targets = [document.documentElement, document.body]
    const before = targets.map((target) => target.style.backgroundColor)
    targets.forEach((target) => { target.style.backgroundColor = ground })
    return () => {
      targets.forEach((target, index) => { target.style.backgroundColor = before[index] })
    }
  }, [ground, hidden])

  return ground
}
