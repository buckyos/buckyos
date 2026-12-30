import { Button, Dialog, DialogActions, DialogContent, DialogContentText } from '@mui/material'
import { useState } from 'react'
import { useCopyText } from '../components/useCopyText'
import { useI18n } from '../i18n/provider'
import { useDesktopUISnapshot, useDesktopUIStore } from '../models/DesktopUIDataModel'

/** A failure with nothing on screen to show it next to (a Desktop folder write, an app link): told in a dialog, as a file manager does. */
export function ShellFailureDialog() {
  const { t } = useI18n()
  const store = useDesktopUIStore()
  const { failure } = useDesktopUISnapshot().runtime
  const { state, copy } = useCopyText()
  // The text stays while the dialog fades out.
  const [shown, setShown] = useState(failure)
  if (failure && failure !== shown) setShown(failure)
  const close = () => store.setFailure(null)
  const site = shown && typeof shown !== 'string' ? shown : null
  return (
    <Dialog open={failure !== null} onClose={close} maxWidth="xs" fullWidth data-testid="shell-failure-dialog">
      <DialogContent>
        <DialogContentText sx={{ color: 'var(--cp-text)' }}>{typeof shown === 'string' ? shown : site?.message}</DialogContentText>
        {site?.blocked && <DialogContentText role="alert">{t('snAccount.popupBlocked')}</DialogContentText>}
        {site && (site.blocked || state === 'failed') && <p className="mt-2 select-all break-all text-sm">{site.appAddress}</p>}
      </DialogContent>
      <DialogActions sx={{ flexWrap: 'wrap' }}>
        <Button onClick={close} autoFocus>
          {t('common.close', 'Close')}
        </Button>
        {site && <>
          <Button onClick={() => void copy(site.appAddress)}>{t(state === 'copied' ? 'common.copied' : 'webFrame.copyAddress')}</Button>
          <Button variant="contained" onClick={() => {
            if (site.openTab()) close()
            else store.setFailure({ ...site, blocked: true })
          }}>{t('filebrowser.menu.openNewTab')}</Button>
        </>}
      </DialogActions>
    </Dialog>
  )
}
