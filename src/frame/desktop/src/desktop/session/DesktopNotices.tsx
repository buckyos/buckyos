import { Button, Dialog, DialogActions, DialogContent, DialogTitle } from '@mui/material'
import { useState } from 'react'
import { useI18n } from '../../i18n/provider'
import { useDesktopUISnapshot, useDesktopUIStore } from '../../models/DesktopUIDataModel'
import type { SessionStateKey } from './model'
import { desktopSession, useDesktopSession } from './store'

const conflictText: Record<SessionStateKey, [string, string]> = {
  layout: ['desktop.session.conflict.layout', 'Another device of this kind also rearranged the desktop.'],
  taskbar: ['desktop.session.conflict.taskbar', 'Another device of this kind also changed the taskbar.'],
  appearance: ['desktop.session.conflict.appearance', 'Another device of this kind also changed the icon size or wallpaper.'],
}

export function SessionConflict({ stateKey }: { stateKey: SessionStateKey }) {
  const { t } = useI18n()
  return (
    <div className="flex flex-wrap items-center gap-x-3 gap-y-1" data-testid={`desktop-session-conflict-${stateKey}`}>
      <span className="min-w-0 flex-1 basis-56">{t(...conflictText[stateKey])}</span>
      <span className="flex shrink-0 gap-1">
        <Button size="small" onClick={() => desktopSession.resolve(stateKey, 'remote')} data-testid="desktop-session-use-remote">
          {t('desktop.session.useRemote', 'Use the other one')}
        </Button>
        <Button size="small" onClick={() => desktopSession.resolve(stateKey, 'local')} data-testid="desktop-session-keep-local">
          {t('desktop.session.keepLocal', 'Keep this one')}
        </Button>
      </span>
    </div>
  )
}

export function DesktopNotices({ top }: { top: number }) {
  const { t } = useI18n()
  const store = useDesktopUIStore()
  const { desktopFolder } = useDesktopUISnapshot().runtime
  const { status } = useDesktopSession()
  const [retrying, setRetrying] = useState(false)
  const conflict = status.conflicts[0]
  if (desktopFolder === 'ready' && !conflict) return null
  const retry = async () => {
    setRetrying(true)
    await store.refreshDesktopFolder({ force: true }).catch(() => {})
    setRetrying(false)
  }
  return (
    <div className="pointer-events-none absolute inset-x-0 z-20 flex flex-col items-center gap-2 px-3" style={{ top }}>
      {desktopFolder === 'ready' ? null : (
        <div
          role="status"
          className="shell-panel pointer-events-auto flex max-w-xl flex-wrap items-center gap-x-3 gap-y-1 px-3 py-2 text-sm leading-5"
          data-testid="desktop-folder-notice"
          data-state={desktopFolder}
        >
          <span className="min-w-0 flex-1 basis-56">
            {desktopFolder === 'cached'
              ? t('desktop.folder.kept', 'The Desktop folder cannot be read right now. This is the desktop as it was last time: you can rearrange it, but not add or remove items.')
              : t('desktop.folder.temporary', 'The Desktop folder cannot be read right now. These are the default items, and what you change here is not saved.')}
          </span>
          <Button size="small" disabled={retrying} onClick={() => void retry()} data-testid="desktop-folder-retry">
            {t('desktop.folder.retry', 'Try again')}
          </Button>
        </div>
      )}
      {conflict ? (
        <div role="status" className="shell-panel pointer-events-auto max-w-xl px-3 py-2 text-sm leading-5">
          <SessionConflict stateKey={conflict} />
        </div>
      ) : null}
    </div>
  )
}

export function RemoveDesktopItemDialog() {
  const { t } = useI18n()
  const store = useDesktopUIStore()
  const { removingItemId } = useDesktopUISnapshot().runtime
  const [shown, setShown] = useState(removingItemId)
  if (removingItemId && removingItemId !== shown) setShown(removingItemId)
  const entry = shown ? store.getDesktopEntry(shown) : undefined
  const name = (shown ?? '').replace(/\.(lnk|widget)$/i, '')
  const close = () => store.askRemoveDesktopItem(null)
  return (
    <Dialog open={removingItemId !== null} onClose={close} fullWidth maxWidth="xs" data-testid="desktop-remove-dialog">
      <DialogTitle>{t('desktop.remove.title', 'Remove “{{name}}” from the desktop?', { name })}</DialogTitle>
      <DialogContent>
        <p className="text-sm leading-6" style={{ color: 'var(--cp-muted)' }}>
          {entry?.kind === 'widget'
            ? t('desktop.remove.widget', 'It is removed from the desktop of all your devices, together with what it holds.')
            : t('desktop.remove.shortcut', 'It is removed from the desktop of all your devices. The app itself stays.')}
        </p>
      </DialogContent>
      <DialogActions>
        <Button variant="text" onClick={close}>{t('common.cancel', 'Cancel')}</Button>
        <Button variant="contained" onClick={() => { if (shown) void store.removeDesktopItem(shown) }} data-testid="desktop-remove-confirm">
          {t('desktop.remove.action', 'Remove')}
        </Button>
      </DialogActions>
    </Dialog>
  )
}
