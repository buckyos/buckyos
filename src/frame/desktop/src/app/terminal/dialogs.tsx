import { useEffect, useState } from 'react'
import { ChevronRight, Monitor, SquareTerminal } from 'lucide-react'
import type { WindowDialogControls } from '../../desktop/windows/dialogs'
import { useI18n } from '../../i18n/provider'
import { reason, type Device, type Tab } from './rpc'
import type { TerminalWindow } from './store'

export function Devices({ store, close }: { store: TerminalWindow; close: (id: string) => void }) {
  const { t } = useI18n()
  const [items, setItems] = useState<Device[]>()
  const [error, setError] = useState('')
  const [reload, setReload] = useState(0)
  useEffect(() => {
    let live = true
    store.devices().then(devices => {
      if (live) setItems(devices.sort((a, b) => a.kind.localeCompare(b.kind)))
    }, cause => { if (live) setError(reason(cause)) })
    return () => { live = false }
  }, [store, reload])
  if (error) return <div role="alert">{t('terminal.error.' + error, t('terminal.error.unavailable'))}
    <button className="terminal-dialog-btn" onClick={() => { setError(''); setReload(reload + 1) }}>{t('common.retry')}</button>
  </div>
  if (!items) return <div role="status">{t('terminal.connecting')}</div>
  return <div className="terminal-devices">
    {items.map(device => {
      const local = device.kind === 'local'
      const Icon = local ? SquareTerminal : Monitor
      const duplicate = items.some(item => item !== device && item.name === device.name)
      return <button key={device.device_id} disabled={!!device.reason} onClick={() => close(device.device_id)}>
        <Icon size={20} aria-hidden />
        <span className="min-w-0 flex-1">
          <strong>{device.name}{duplicate ? ' · ' + device.device_id.slice(-8) : ''} · {t(local ? 'terminal.local' : 'terminal.remote')}</strong>
          <small>{[device.os, device.reason ? t('terminal.error.' + device.reason, t('terminal.error.unavailable')) : t('terminal.available')].filter(Boolean).join(' · ')}</small>
        </span>
        {!device.reason && <ChevronRight size={16} aria-hidden />}
      </button>
    })}
  </div>
}

export function Rename({ tab, controls }: { tab: Tab; controls: WindowDialogControls<string> }) {
  const { t } = useI18n()
  return <form onSubmit={event => {
    event.preventDefault()
    controls.close(String(new FormData(event.currentTarget).get('title')).trim())
  }}>
    <input name="title" className="terminal-rename" aria-label={t('terminal.rename')} maxLength={64} defaultValue={tab.title}
      placeholder={tab.name} autoFocus autoComplete="off" onFocus={event => event.target.select()} />
    <div className="mt-5 flex justify-end gap-2">
      <button className="terminal-dialog-btn" type="button" onClick={controls.dismiss}>{t('common.cancel')}</button>
      <button className="terminal-dialog-btn primary" type="submit">{t('common.save')}</button>
    </div>
  </form>
}
