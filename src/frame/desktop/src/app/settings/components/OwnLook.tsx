import { FormControlLabel, Switch } from '@mui/material'
import { useI18n } from '../../../i18n/provider'
import { useDesktopSession } from '../../../desktop/session/store'
import { deviceLook, useDeviceLook, type LookField } from '../../../desktop/session/look'
import { useDeviceTypeName } from '../../../desktop/session/typeName'

export function OwnLook({ field }: { field: LookField }) {
  const { t } = useI18n()
  const type = useDeviceTypeName()
  const { scope } = useDesktopSession()
  const own = useDeviceLook().own[field]
  if (!scope) return null
  return (
    <div data-testid={`settings-own-${field}`}>
      <FormControlLabel
        control={<Switch size="small" checked={own} onChange={(event) => deviceLook.setOwn(field, event.target.checked)} />}
        label={<span className="text-sm">{t('settings.desktop.own', 'Only for {{type}} devices', { type })}</span>}
      />
      <p className="text-xs leading-5" style={{ color: 'var(--cp-muted)' }}>
        {own
          ? t('settings.desktop.ownOn', 'Only your {{type}} devices use this. Turn it off to go back to what all your devices share.', { type })
          : t('settings.desktop.ownOff', 'All your devices share this, except the kinds you set apart.')}
      </p>
    </div>
  )
}
