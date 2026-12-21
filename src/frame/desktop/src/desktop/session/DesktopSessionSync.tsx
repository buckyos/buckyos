import { useEffect } from 'react'
import { onZoneRecovered } from '../../api/zone_link'
import { desktopSession } from './store'

export function DesktopSessionSync() {
  useEffect(() => {
    const shown = () => {
      if (document.visibilityState === 'visible') void desktopSession.refresh()
      else void desktopSession.flush()
    }
    const focused = () => void desktopSession.refresh()
    const leaving = () => void desktopSession.flush()
    const stopRecovered = onZoneRecovered(() => void desktopSession.refresh(true))
    document.addEventListener('visibilitychange', shown)
    window.addEventListener('focus', focused)
    window.addEventListener('pagehide', leaving)
    return () => {
      stopRecovered()
      document.removeEventListener('visibilitychange', shown)
      window.removeEventListener('focus', focused)
      window.removeEventListener('pagehide', leaving)
    }
  }, [])
  return null
}
