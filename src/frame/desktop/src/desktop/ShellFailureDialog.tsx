import { Button, Dialog, DialogActions, DialogContent, DialogContentText } from '@mui/material'
import { useState } from 'react'
import { useI18n } from '../i18n/provider'
import { useDesktopUISnapshot, useDesktopUIStore } from '../models/DesktopUIDataModel'

/** A failure with nothing on screen to show it next to (a Desktop folder write, an app link): told in a dialog, as a file manager does. */
export function ShellFailureDialog() {
  const { t } = useI18n()
  const store = useDesktopUIStore()
  const { failure } = useDesktopUISnapshot().runtime
  // The text stays while the dialog fades out.
  const [shown, setShown] = useState(failure)
  if (failure && failure !== shown) setShown(failure)
  const close = () => store.setFailure(null)
  return (
    <Dialog open={failure !== null} onClose={close} maxWidth="xs" fullWidth data-testid="shell-failure-dialog">
      <DialogContent>
        <DialogContentText sx={{ color: 'var(--cp-text)' }}>{shown}</DialogContentText>
      </DialogContent>
      <DialogActions>
        <Button onClick={close} autoFocus>
          {t('common.close', 'Close')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
