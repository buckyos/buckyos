import { buckyos } from 'buckyos'
import { originInZone } from 'buckyos/app-frame'
import { isMockRuntime } from '../../../runtime'

export function acceptEmbedder(origin: string): boolean {
  if (isMockRuntime()) return /^https?:\/\/([a-z0-9-]+\.)*(localhost|127\.0\.0\.1)(:\d+)?$/.test(origin)
  const zone = buckyos.getZoneHostName()
  return !!zone && originInZone(origin, zone)
}
