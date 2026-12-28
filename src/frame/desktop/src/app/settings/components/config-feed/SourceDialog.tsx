import { Alert, Button, Dialog, DialogActions, DialogContent, DialogTitle, FormControlLabel, Switch, TextField, useMediaQuery } from '@mui/material'
import { useState } from 'react'
import type { SourceConfig, SourcesView } from '../../../../api/config_feed'
import { useI18n } from '../../../../i18n/provider'
import { NAME_PATTERN, normalizeSourceUrl, validSourceUrl } from './model'

/** Adds a subscription address or edits one; the address of an existing entry is fixed. */
export function SourceDialog({ open, editing, takenUrls, limits, onClose, onSave }: {
  open: boolean
  editing: SourceConfig | null
  takenUrls: readonly string[]
  limits: SourcesView['limits']
  onClose: () => void
  onSave: (source: SourceConfig) => Promise<string | null>
}) {
  const { t } = useI18n()
  const fullScreen = useMediaQuery('(max-width: 599px)')
  const minMinutes = Math.ceil(limits.min_interval_secs / 60)
  const maxMinutes = Math.floor(limits.max_interval_secs / 60)
  const [url, setUrl] = useState(editing?.url ?? '')
  const [channel, setChannel] = useState(editing?.channel ?? limits.default_channel)
  const [minutes, setMinutes] = useState(String(Math.round((editing?.interval_secs ?? limits.default_interval_secs) / 60)))
  const [enabled, setEnabled] = useState(editing?.enabled ?? true)
  const [busy, setBusy] = useState(false)
  const [error, setError] = useState<string | null>(null)

  const urlText = url.trim()
  const urlError = editing || !urlText ? null
    : !validSourceUrl(urlText) ? t('settings.configFeed.urlInvalid', 'Use an http or https address without user name, password, query or fragment.')
      : takenUrls.includes(normalizeSourceUrl(urlText)) ? t('settings.configFeed.urlTaken', 'This address is already in the list.') : null
  const channelError = NAME_PATTERN.test(channel.trim()) ? null : t('settings.configFeed.channelInvalid', 'Lowercase letters, digits, _ and -.')
  const minuteValue = /^\d+$/.test(minutes.trim()) ? Number(minutes.trim()) : NaN
  const intervalError = minuteValue >= minMinutes && minuteValue <= maxMinutes ? null
    : t('settings.configFeed.intervalInvalid', 'Between {{min}} and {{max}} minutes.', { min: minMinutes, max: maxMinutes })
  const invalid = (!editing && !urlText) || !!urlError || !!channelError || !!intervalError

  const save = async () => {
    if (invalid) return
    setBusy(true)
    setError(null)
    const failure = await onSave({
      url: editing?.url ?? normalizeSourceUrl(urlText),
      channel: channel.trim(),
      interval_secs: minuteValue * 60,
      enabled,
    })
    setBusy(false)
    setError(failure)
  }

  return (
    <Dialog open={open} onClose={busy ? undefined : onClose} fullWidth maxWidth="sm" fullScreen={fullScreen} data-testid="config-feed-source-dialog">
      <DialogTitle>{editing ? t('settings.configFeed.editSource', 'Edit subscription address') : t('settings.configFeed.addSource', 'Add subscription address')}</DialogTitle>
      <DialogContent className="space-y-4">
        <TextField
          fullWidth
          size="small"
          margin="dense"
          label={t('settings.configFeed.url', 'Address')}
          placeholder="https://example.com/config_feed"
          value={url}
          disabled={!!editing || busy}
          error={!!urlError}
          helperText={urlError ?? undefined}
          onChange={(event) => setUrl(event.target.value)}
          slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, inputMode: 'url', 'data-testid': 'config-feed-source-url' } }}
        />
        <div className="flex flex-col gap-4 sm:flex-row">
          <TextField
            size="small"
            sx={{ flex: { sm: 1 } }}
            label={t('settings.configFeed.channel', 'Channel')}
            value={channel}
            disabled={busy}
            error={!!channelError}
            helperText={channelError ?? undefined}
            onChange={(event) => setChannel(event.target.value)}
            slotProps={{ htmlInput: { dir: 'ltr', spellCheck: false, 'data-testid': 'config-feed-source-channel' } }}
          />
          <TextField
            size="small"
            sx={{ flex: { sm: 1 } }}
            label={t('settings.configFeed.interval', 'Check interval (minutes)')}
            value={minutes}
            disabled={busy}
            error={!!intervalError}
            helperText={intervalError ?? undefined}
            onChange={(event) => setMinutes(event.target.value)}
            slotProps={{ htmlInput: { inputMode: 'numeric', dir: 'ltr', 'data-testid': 'config-feed-source-interval' } }}
          />
        </div>
        <FormControlLabel
          control={<Switch checked={enabled} disabled={busy} onChange={(event) => setEnabled(event.target.checked)} />}
          label={t('settings.configFeed.enabled', 'Download from this address')}
        />
        {error ? <Alert severity="error">{error}</Alert> : null}
      </DialogContent>
      <DialogActions>
        <Button variant="text" disabled={busy} onClick={onClose}>{t('settings.configFeed.cancel', 'Cancel')}</Button>
        <Button variant="contained" disabled={busy || invalid} onClick={() => void save()} data-testid="config-feed-source-save">
          {busy ? t('settings.configFeed.saving', 'Saving…') : t('settings.configFeed.save', 'Save')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
