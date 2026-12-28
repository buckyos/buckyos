import { useWindowDialog } from '../../desktop/windows/dialogs'
import { useI18n } from '../../i18n/provider'
import { terminalId, type Tab } from './rpc'
import type { TerminalWindow } from './store'
import { Devices, Rename } from './dialogs'

export function useTerminalDialogs() {
  const { t } = useI18n()
  const dialog = useWindowDialog()
  function confirm(title: string, body: string, accept: string, danger = false) {
    return dialog.open<boolean>({
      title, size: 'sm',
      renderBody: () => <p className="text-sm leading-6">{body}</p>,
      renderActions: ({ close, dismiss }) => <>
        <button autoFocus className="terminal-dialog-btn" onClick={dismiss}>{t('common.cancel')}</button>
        <button className={'terminal-dialog-btn ' + (danger ? 'danger' : 'primary')} onClick={() => close(true)}>{accept}</button>
      </>,
    })
  }
  return {
    isOpen: dialog.isOpen,
    dismissTop: dialog.dismissTop,
    async choose(store: TerminalWindow) {
      const device_id = await dialog.open<string>({
        title: t('terminal.choose'), size: 'sm', closeOnBackdrop: true,
        renderBody: ({ close }) => <Devices store={store} close={close} />,
      })
      if (device_id) void store.mutate('create', { id: terminalId(), device_id })
    },
    async rename(store: TerminalWindow, tab: Tab) {
      const title = await dialog.open<string>({
        title: t('terminal.rename'), size: 'sm', renderBody: controls => <Rename tab={tab} controls={controls} />,
      })
      if (title !== undefined && title !== tab.title) void store.mutate('rename', { id: tab.id, title })
    },
    async close(store: TerminalWindow, tab: Tab) {
      const session = store.sessions.get(tab.id)
      const snapshot = session?.snapshot()
      const frame = snapshot?.frame
      const lease = frame?.lease
      if (tab.kind === 'local' && (!frame || frame.state === 'running')) {
        if (!lease || snapshot?.paused) {
          void store.mutate('select', { id: tab.id })
          return
        }
        if (!await confirm(t('terminal.end') + ' · ' + (tab.title || tab.name), t('terminal.warning'), t('terminal.end'), true)) return
      }
      if (tab.kind === 'remote' && (!frame || snapshot?.paused || snapshot?.executing || frame.commands?.some(command => command.state === 'running' || command.state === 'unknown'))) {
        if (!await confirm(t('terminal.close'), t('terminal.continues'), t('terminal.close'), true)) return
      }
      if (session === store.sessions.get(tab.id)) void store.mutate('close', { id: tab.id, lease })
    },
    async paste(text: string, local: boolean) {
      if (!/[\r\n]/.test(text)) return text
      const count = text.split(/\r\n?|\n/).length
      const accepted = await confirm(t('terminal.pasteTitle'), t('terminal.pasteWarning', '', { count }), t(local ? 'terminal.paste' : 'terminal.pasteSingle'))
      return accepted ? text.replace(/\r\n?|\n/g, local ? '\r' : ' ') : ''
    },
  }
}
