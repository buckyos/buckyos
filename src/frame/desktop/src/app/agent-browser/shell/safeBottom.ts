import { useEffect, type RefObject } from 'react'
import { useSafeAreaInsets } from '../../../desktop/safeArea'

/**
 * Writes `--ab-safe-bottom` on the App's root: how far its bottom edge reaches into the screen's bottom safe area (the
 * home indicator). The Desktop's phone window already keeps its content above that area and gets 0; the App's own
 * page in a phone browser runs to the screen's edge and gets the whole inset. The status strip and the panels at the
 * bottom keep that room, with `--buckyos-inset-bottom` (what the host's bars cover) on top of it.
 */
export function useSafeBottomOverlap(ref: RefObject<HTMLElement | null>) {
  const safe = useSafeAreaInsets().bottom
  useEffect(() => {
    const root = ref.current
    if (!root) return
    const measure = () => {
      const gap = window.innerHeight - root.getBoundingClientRect().bottom
      root.style.setProperty('--ab-safe-bottom', `${Math.min(safe, Math.max(0, Math.round(safe - gap)))}px`)
    }
    measure()
    const observer = new ResizeObserver(measure)
    observer.observe(root)
    window.addEventListener('resize', measure)
    return () => {
      observer.disconnect()
      window.removeEventListener('resize', measure)
      root.style.removeProperty('--ab-safe-bottom')
    }
  }, [ref, safe])
}
