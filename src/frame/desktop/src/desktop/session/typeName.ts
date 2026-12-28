import { useI18n } from '../../i18n/provider'
import { useDeviceType, type DeviceType } from './deviceType.ts'
import { deviceTypeStore } from './store.ts'

export const deviceTypeNames: Record<DeviceType, string> = { phone: 'Phone', pad: 'Pad', pc: 'PC' }

export function useDeviceTypeName(): string {
  const { t } = useI18n()
  const { type } = useDeviceType(deviceTypeStore)
  return t(`settings.desktop.device.${type}`, deviceTypeNames[type])
}
