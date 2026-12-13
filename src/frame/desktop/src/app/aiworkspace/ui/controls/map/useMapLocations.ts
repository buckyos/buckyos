import { useCallback, useEffect, useRef, useState } from 'react'
import { fetchUserDetail } from '../../../../../api/user_mgr'
import { AVATAR_IMAGE, imageFileToDataUrl } from '../../../../../presentation/imageFile'
import { presentUser } from '../../../../../presentation/model'
import { isGuestPrincipal } from '../../../api/transport'
import type { MapLocation, MapLocations, SharedLocation } from '../../../api/types'
import { useSessionStatus, useStore } from '../../../state/hooks'
import { useAiwsText } from '../../../useAiwsText'

const EMPTY: SharedLocation[] = []

async function avatarFor(principal: string | null) {
  if (!principal) return null
  try {
    const { data } = await fetchUserDetail()
    if (data?.user_id !== principal) return null
    const url = presentUser({ userId: principal, profile: data.profile, document: data.did_document }).icons[0]
    if (!url || !/^data:image\/(jpeg|png|webp);base64,/.test(url)) return null
    const blob = await (await fetch(url)).blob()
    return await imageFileToDataUrl(new File([blob], 'avatar', { type: blob.type }), { ...AVATAR_IMAGE, maxPx: 64 })
  } catch {
    return null
  }
}

export function useMapLocations(entityId: string, enabled: boolean) {
  const store = useStore()
  const { session } = store
  const { t } = useAiwsText()
  const live = useSessionStatus().kind === 'live' && enabled
  const [result, setResult] = useState<{ id: string; data: MapLocations; received: number } | null>(null)
  const [saving, setSaving] = useState(false)
  const generation = useRef(0)
  const invalidate = useCallback(() => ++generation.current, [])
  const writing = useRef(false)
  const data = live && result?.id === entityId ? result.data : null
  const principal = session.principal
  const canShare = live && !!principal && !isGuestPrincipal(principal) && data?.can_share !== false

  useEffect(() => {
    if (!live) return
    let loading = false
    const refresh = async () => {
      if (loading || writing.current || document.hidden) return
      loading = true
      const request = generation.current
      try {
        const next = await session.mapLocations(entityId)
        if (request === generation.current) setResult({ id: entityId, data: next, received: Date.now() })
      } catch {
        if (request === generation.current) setResult(null)
      } finally { loading = false }
    }
    void refresh()
    const timer = window.setInterval(refresh, 10000)
    document.addEventListener('visibilitychange', refresh)
    return () => {
      invalidate()
      window.clearInterval(timer)
      document.removeEventListener('visibilitychange', refresh)
    }
  }, [entityId, session, live, invalidate])

  useEffect(() => {
    if (!result?.data.locations.length) return
    const { data, received } = result
    const expires = Math.min(...data.locations.map((p) => p.expires_ms))
    const timer = window.setTimeout(() => {
      setResult((current) => current === result
        ? { ...result, data: { ...data, locations: data.locations.filter((p) => p.expires_ms > expires) } }
        : current)
    }, Math.max(0, expires - data.server_ms - (Date.now() - received)))
    return () => window.clearTimeout(timer)
  }, [result])

  const save = async (point: MapLocation | null) => {
    if (writing.current || !canShare) return false
    writing.current = true
    setSaving(true)
    const request = invalidate()
    try {
      const location = point && { lat: point.lat, lon: point.lon, avatar: await avatarFor(principal) }
      if (request !== generation.current || session.principal !== principal) return false
      const next = await session.setMapLocation(entityId, location)
      if (request !== generation.current) return false
      setResult({ id: entityId, data: next, received: Date.now() })
      return true
    } catch {
      if (request === generation.current) store.notify('error', t('aiworkspace.map.shareFailed'))
      return false
    } finally {
      writing.current = false
      setSaving(false)
    }
  }
  return { locations: data?.locations ?? EMPTY, principal, canShare, saving, save }
}
